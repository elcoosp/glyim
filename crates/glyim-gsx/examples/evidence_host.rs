//! Evidence producer for `LANG-VIEW-TEST-HOST` (headless GSX test host).
//!
//! Runs three real scenarios against the `HEADLESS` host + VIR pipeline
//! and prints one `glyim.evidence/1` JSONL record per scenario to
//! stdout (merge with `glyim-ledger evidence record`):
//!
//! - `compile-pass`: a view compiles to VIR with zero diagnostics.
//! - `compile-fail`: an untrackable read (`s.cell.borrow().v`) is
//!   rejected with G0201 + Signal fix-it (recorded outcome=passed means
//!   the rejection fired, mirroring compile-fail fixture semantics).
//! - `run-pass` (gam): mount + click dispatch on `HeadlessHost` —
//!   exactly one `SetText` host op for the one dirty slot and one
//!   terminal invalidate (design §8.1/G5).
//!
//! The recorded fixture is `tests/counter.rs` (the flagship host test
//! this producer mirrors); its SHA-256 is computed from the real file.

use glyim_gsx::ast;
use glyim_gsx::diag::GsxCode;
use glyim_gsx::host::{HeadlessHost, HostOp};
use glyim_gsx::interp::Value;
use glyim_gsx::msp::ViewRuntime;
use glyim_gsx::schema::SchemaRegistry;
use glyim_gsx::vir::{Vir, VirBuilder, VirOptions};
use sha2::{Digest, Sha256};
use std::rc::Rc;

const VIEW: &str = r#"<section><output>"{s.count}"</output><button on:click={|s, _| s.count += s.step}>"+"</button></section>"#;

fn build_vir(src: &str) -> Result<Vir, Box<dyn std::error::Error>> {
    let wrapped = format!("fn V(s: &S) -> View {{ {src} }}");
    let parsed = glyim_frontend::parse_to_syntax(&wrapped, glyim_span::FileId::from_usize(0));
    assert!(
        parsed.diagnostics.is_empty(),
        "source must parse cleanly: {:?}",
        parsed.diagnostics
    );
    let g = ast::gsx_from_parse(&parsed);
    assert!(
        g.diagnostics.is_empty(),
        "gsx diagnostics: {:?}",
        g.diagnostics
    );
    let schemas = SchemaRegistry::standard();
    let root = g.root.as_ref().ok_or("parsed view must have a root node")?;
    Ok(VirBuilder::new(VirOptions::default(), &schemas).build(root))
}

fn record(mode: &str, fixture: &str, sha: &str) -> String {
    serde_json::json!({
        "schema": "glyim.evidence/1",
        "name": format!("evidence_host::{mode}"),
        "fixture": fixture,
        "fixture_sha256": sha,
        "revision": "",
        "mode": mode,
        "outcome": "passed",
        "reason": null,
        "backend": "gam",
        "opt": 0,
        "features": ["LANG-VIEW-TEST-HOST"],
        "declared_backends": ["gam"],
        "instructions": null,
        "rss_kb": null,
    })
    .to_string()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/counter.rs");
    let fixture_bytes = std::fs::read(&fixture_path)?;
    let mut hasher = Sha256::new();
    hasher.update(&fixture_bytes);
    let mut sha = String::with_capacity(64);
    for b in hasher.finalize() {
        use std::fmt::Write as _;
        let _ = write!(sha, "{b:02x}");
    }
    let fixture_rel = "crates/glyim-gsx/tests/counter.rs";

    let mut records = Vec::new();

    // compile-pass: the view builds to VIR with zero diagnostics.
    let vir = build_vir(VIEW)?;
    assert!(
        vir.diagnostics.is_empty(),
        "valid view must produce no VIR diagnostics: {:?}",
        vir.diagnostics
    );
    records.push(record("compile-pass", fixture_rel, &sha));

    // compile-fail: untrackable read rejected with G0201 + Signal fix-it.
    let bad = build_vir("<output>\"{s.cell.borrow().v}\"</output>")?;
    let diag = bad
        .diagnostics
        .iter()
        .find(|d| d.code == GsxCode::UntrackableRead)
        .ok_or("untrackable read must be diagnosed (G0201)")?;
    assert!(
        diag.render().starts_with("error[G0201]"),
        "{}",
        diag.render()
    );
    assert!(
        diag.fixit.as_deref().is_some_and(|f| f.contains("Signal")),
        "G0201 must carry the Signal fix-it"
    );
    records.push(record("compile-fail", fixture_rel, &sha));

    // run-pass (gam): mount + click dispatch on the headless host.
    let mut rt = ViewRuntime::new(vir, 0);
    let mut host = HeadlessHost::new();
    let state = Value::obj([
        ("count", Value::Int(7)),
        ("step", Value::Int(2)),
        ("name", Value::Str(Rc::from("Glyim"))),
    ]);
    rt.mount(&mut host, &state);
    let plus_id = rt
        .msp
        .dispatch
        .iter()
        .filter(|d| d.event == "click")
        .find(|d| {
            matches!(
                d.handler.body(),
                glyim_gsx::expr::Expr::Assign {
                    op: Some(glyim_gsx::expr::BinOp::Add),
                    ..
                }
            )
        })
        .map(|d| d.handler_id)
        .ok_or("click handler registered")?;
    let before = host.ops.len();
    rt.dispatch_id(&mut host, &state, "click", &Value::Null, plus_id);
    let ops = &host.ops[before..];
    let set_texts = ops
        .iter()
        .filter(|o| matches!(o, HostOp::SetText { .. }))
        .count();
    assert_eq!(set_texts, 1, "one host call for the one dirty slot");
    assert!(
        !ops.iter().any(|o| matches!(o, HostOp::Create { .. })),
        "no structural work on a value write"
    );
    let invalidates = ops
        .iter()
        .filter(|o| matches!(o, HostOp::Invalidate { .. }))
        .count();
    assert_eq!(invalidates, 1, "one terminal invalidate per patch (G5)");
    match &state {
        Value::Obj(f) => assert_eq!(f.borrow().get("count"), Some(&Value::Int(9))),
        _ => return Err("state must be an object".into()),
    }
    records.push(record("run-pass", fixture_rel, &sha));

    for line in records {
        println!("{line}");
    }
    Ok(())
}
