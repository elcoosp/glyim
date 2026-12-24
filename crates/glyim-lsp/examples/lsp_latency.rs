//! RG-16 IDE latency probe: measures the LSP p95 for a single-body edit
//! (edit → re-analysis/diagnostics) and for a completion request, and prints
//! the `ide_latency` section of `perf/measurements.json`.
//!
//! The probe drives the real router (`handler::build_router`) and live
//! `AnalysisDriver` in-process, exactly like the end-to-end tests: it opens
//! a small document, waits for the first analysis, then for each sample
//! applies a single-body edit through `textDocument/didChange`, times until
//! the driver's new typeck result lands in the database, and times a
//! `textDocument/completion` request. The printed JSON feeds
//! `glyim-bench measure --ide-latency <file>`.

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_lsp::router::Router;
use async_lsp::{AnyNotification, AnyRequest, LspService};
use glyim_lsp::database::AnalysisDatabase;
use glyim_lsp::driver::{AnalysisDriver, AnalysisMessage};
use glyim_lsp::handler::build_router;
use glyim_span::FileId;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tower_service::Service;

const URI: &str = "file:///tmp/glyim_lsp_latency.g";
const PATH: &str = "/tmp/glyim_lsp_latency.g";
const SAMPLES: usize = 25;

fn source(constant: i32) -> String {
    format!(
        "fn add(a: i32, b: i32) -> i32 {{ a + b }}\nfn main() -> i32 {{ add({constant}, 2) }}\n"
    )
}

fn request(id: i64, method: &str, params: Value) -> Result<AnyRequest, Box<dyn std::error::Error>> {
    serde_json::from_value(json!({ "id": id, "method": method, "params": params }))
        .map_err(Into::into)
}

async fn call(
    server: &mut Router<()>,
    id: i64,
    method: &str,
    params: Value,
) -> Result<Value, Box<dyn std::error::Error>> {
    let request = request(id, method, params)?;
    server.call(request).await.map_err(|err| err.into())
}

fn notify(
    server: &mut Router<()>,
    method: &str,
    params: Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let notification: AnyNotification =
        serde_json::from_value(json!({ "method": method, "params": params }))?;
    if matches!(server.notify(notification), ControlFlow::Continue(())) {
        Ok(())
    } else {
        Err(format!("{method} notification was rejected").into())
    }
}

fn typeck_fingerprint(db: &AnalysisDatabase, file_id: FileId) -> Option<usize> {
    db.typeck
        .read()
        .get(&file_id)
        .map(|(ctx, _)| Arc::as_ptr(ctx) as usize)
}

async fn wait_for_typeck(
    db: &AnalysisDatabase,
    file_id: FileId,
    before: Option<usize>,
) -> Result<(), Box<dyn std::error::Error>> {
    for _ in 0..10_000 {
        if typeck_fingerprint(db, file_id) != before {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_micros(200)).await;
    }
    Err("analysis did not complete within the probe budget".into())
}

fn p95(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let index = ((samples.len() as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(samples.len().saturating_sub(1));
    samples.get(index).copied().unwrap_or(0.0)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = Arc::new(AnalysisDatabase::new());
    let (tx, rx) = mpsc::channel::<AnalysisMessage>(64);
    let router = build_router(db.clone(), tx.clone());
    let driver = AnalysisDriver::new(db.clone(), rx, tx, None);
    tokio::spawn(driver.run());
    let mut server = router;

    let _ = call(
        &mut server,
        1,
        "initialize",
        json!({ "processId": null, "rootUri": null, "capabilities": {} }),
    )
    .await?;

    notify(
        &mut server,
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": URI,
                "languageId": "glyim",
                "version": 1,
                "text": source(1)
            }
        }),
    )?;

    let path = PathBuf::from(PATH);
    let mut file_id = None;
    for _ in 0..10_000 {
        file_id = db.file_map.read().get_by_path(&path);
        if file_id.is_some_and(|id| typeck_fingerprint(&db, id).is_some()) {
            break;
        }
        tokio::time::sleep(Duration::from_micros(200)).await;
    }
    let file_id = file_id.ok_or("opened document never received a file id")?;
    wait_for_typeck(&db, file_id, None).await?;

    let mut diagnostics_ms = Vec::with_capacity(SAMPLES);
    let mut completion_ms = Vec::with_capacity(SAMPLES);
    for sample in 0..SAMPLES {
        let version = i64::from(sample as i32) + 2;
        let before = typeck_fingerprint(&db, file_id);
        let start = Instant::now();
        notify(
            &mut server,
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": URI, "version": version },
                "contentChanges": [{ "text": source(sample as i32 + 2) }]
            }),
        )?;
        wait_for_typeck(&db, file_id, before).await?;
        diagnostics_ms.push(start.elapsed().as_secs_f64() * 1000.0);

        let start = Instant::now();
        let completion = call(
            &mut server,
            100 + sample as i64,
            "textDocument/completion",
            json!({
                "textDocument": { "uri": URI },
                "position": { "line": 1, "character": 20 }
            }),
        )
        .await?;
        if completion.get("items").is_none() && !completion.is_array() {
            return Err(format!("completion returned an unexpected shape: {completion}").into());
        }
        completion_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }

    let document = json!({
        "samples": SAMPLES,
        "diagnostics_p95_ms": p95(diagnostics_ms),
        "completion_p95_ms": p95(completion_ms),
    });
    println!("{document}");
    Ok(())
}
