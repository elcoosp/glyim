//! End-to-end LSP request execution through the built router.
//!
//! The per-feature tests call handler functions directly; these tests drive
//! the real `handler::build_router` dispatch (behind the server lifecycle
//! middleware) with JSON-RPC-shaped `AnyRequest`/`AnyNotification` values
//! and a live `AnalysisDriver`, so an advertisement/registration/handler
//! mismatch surfaces as a failed request instead of passing at the handler
//! unit level.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use async_lsp::router::Router;
use async_lsp::{AnyNotification, AnyRequest, LspService};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tower_service::Service;

use crate::database::AnalysisDatabase;
use crate::driver::{AnalysisDriver, AnalysisMessage};
use crate::handler::build_router;

type Server = Router<()>;

const URI: &str = "file:///tmp/glyim_lsp_end_to_end.g";
const SOURCE: &str = "fn add(a: i32, b: i32) -> i32 { a + b }\nfn main() -> i32 { add(1, 2) }\n";

fn request(id: i64, method: &str, params: Value) -> AnyRequest {
    serde_json::from_value(json!({ "id": id, "method": method, "params": params }))
        .expect("request JSON must deserialize into AnyRequest")
}

async fn call(server: &mut Server, id: i64, method: &str, params: Value) -> Value {
    server
        .call(request(id, method, params))
        .await
        .unwrap_or_else(|err| panic!("{method} failed: {err}"))
}

fn notify(server: &mut Server, method: &str, params: Value) {
    let notification: AnyNotification =
        serde_json::from_value(json!({ "method": method, "params": params }))
            .expect("notification JSON must deserialize into AnyNotification");
    assert!(
        matches!(server.notify(notification), ControlFlow::Continue(())),
        "{method} notification must be accepted"
    );
}

async fn start_server() -> (Arc<AnalysisDatabase>, Server) {
    let db = Arc::new(AnalysisDatabase::new());
    let (tx, rx) = mpsc::channel::<AnalysisMessage>(64);
    let router = build_router(db.clone(), tx.clone());
    let driver = AnalysisDriver::new(db.clone(), rx, tx, None);
    tokio::spawn(driver.run());

    let mut server = router;
    let init = call(
        &mut server,
        1,
        "initialize",
        json!({ "processId": null, "rootUri": null, "capabilities": {} }),
    )
    .await;
    assert!(
        init.get("capabilities").is_some(),
        "initialize must return ServerCapabilities, got {init}"
    );
    (db, server)
}

fn did_open(server: &mut Server) {
    notify(
        server,
        "textDocument/didOpen",
        json!({
            "textDocument": { "uri": URI, "languageId": "glyim", "version": 1, "text": SOURCE }
        }),
    );
}

fn did_open_source(server: &mut Server, uri: &str, text: &str) {
    notify(
        server,
        "textDocument/didOpen",
        json!({
            "textDocument": { "uri": uri, "languageId": "glyim", "version": 1, "text": text }
        }),
    );
}

async fn wait_for_file_count(db: &AnalysisDatabase, count: usize) {
    for _ in 0..500 {
        if db.hirs.read().len() >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("analysis for {count} file(s) did not complete within 5s");
}

async fn wait_for_analysis(db: &AnalysisDatabase) {
    for _ in 0..500 {
        let analyzed = {
            let hirs = db.hirs.read();
            let index = db.symbol_index.read();
            !hirs.is_empty() && !index.lookup_by_name("add").is_empty()
        };
        if analyzed {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("analysis did not complete within 5s");
}

#[tokio::test]
async fn initialize_and_shutdown_round_trip_through_the_router() {
    let (_db, mut server) = start_server().await;
    let shutdown = call(&mut server, 2, "shutdown", Value::Null).await;
    assert!(shutdown.is_null(), "shutdown answers null, got {shutdown}");
}

#[tokio::test]
async fn hover_and_definition_requests_answer_through_the_router() {
    let (db, mut server) = start_server().await;
    did_open(&mut server);
    wait_for_analysis(&db).await;

    let hover = call(
        &mut server,
        2,
        "textDocument/hover",
        json!({
            "textDocument": { "uri": URI },
            "position": { "line": 0, "character": 4 }
        }),
    )
    .await;
    let text = hover["contents"]["value"].as_str().unwrap_or_default();
    assert!(
        text.contains("fn add"),
        "hover must describe add, got {hover}"
    );

    let definition = call(
        &mut server,
        3,
        "textDocument/definition",
        json!({
            "textDocument": { "uri": URI },
            "position": { "line": 1, "character": 21 }
        }),
    )
    .await;
    assert!(
        !definition.is_null(),
        "definition for add must be non-null, got {definition}"
    );
    assert!(
        definition.to_string().contains("glyim_lsp_end_to_end.g"),
        "definition must point back into the opened document: {definition}"
    );
}

#[tokio::test]
async fn symbol_completion_and_folding_requests_answer_through_the_router() {
    let (db, mut server) = start_server().await;
    did_open(&mut server);
    wait_for_analysis(&db).await;

    let symbols = call(
        &mut server,
        2,
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": URI } }),
    )
    .await;
    let names: Vec<String> = symbols
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    assert!(
        names.iter().any(|n| n == "add") && names.iter().any(|n| n == "main"),
        "documentSymbol must list add and main: {symbols}"
    );

    let completion = call(
        &mut server,
        3,
        "textDocument/completion",
        json!({
            "textDocument": { "uri": URI },
            "position": { "line": 1, "character": 20 }
        }),
    )
    .await;
    let items = completion
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| completion.as_array());
    let labels: Vec<&str> = items
        .into_iter()
        .flatten()
        .filter_map(|i| i.get("label").and_then(Value::as_str))
        .collect();
    assert!(
        labels.contains(&"add"),
        "completion must offer add: {completion}"
    );

    let folding = call(
        &mut server,
        4,
        "textDocument/foldingRange",
        json!({ "textDocument": { "uri": URI } }),
    )
    .await;
    assert!(
        folding.is_array(),
        "foldingRange must answer an array, got {folding}"
    );
}

#[tokio::test]
async fn formatting_references_and_code_actions_answer_through_the_router() {
    let (db, mut server) = start_server().await;
    did_open(&mut server);
    wait_for_analysis(&db).await;

    let formatting = call(
        &mut server,
        2,
        "textDocument/formatting",
        json!({
            "textDocument": { "uri": URI },
            "options": {
                "tabSize": 4,
                "insertSpaces": true,
                "trimTrailingWhitespace": true,
                "insertFinalNewline": true,
                "trimFinalNewlines": true
            }
        }),
    )
    .await;
    let edits = formatting
        .as_array()
        .unwrap_or_else(|| panic!("formatting must answer an edit array, got {formatting}"));
    assert!(
        !edits.is_empty(),
        "unformatted source must produce a formatting edit: {formatting}"
    );

    let references = call(
        &mut server,
        3,
        "textDocument/references",
        json!({
            "textDocument": { "uri": URI },
            "position": { "line": 1, "character": 21 },
            "context": { "includeDeclaration": true }
        }),
    )
    .await;
    let refs = references
        .as_array()
        .unwrap_or_else(|| panic!("references must answer locations, got {references}"));
    assert!(
        !refs.is_empty(),
        "references for add must be non-empty, got {references}"
    );

    let action_uri = "file:///tmp/glyim_lsp_end_to_end_actions.g";
    did_open_source(
        &mut server,
        action_uri,
        "use core::option::Option;\nfn main() {\n    let x = 1;\n}\n",
    );
    wait_for_file_count(&db, 2).await;

    let actions = call(
        &mut server,
        4,
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": action_uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 0 }
            },
            "context": { "diagnostics": [] }
        }),
    )
    .await;
    let titles: Vec<&str> = actions
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|action| action.get("title").and_then(Value::as_str))
        .collect();
    assert!(
        titles
            .iter()
            .any(|title| title.contains("Remove unused import")),
        "code actions must offer the unused-import quick fix, got {actions}"
    );
}
