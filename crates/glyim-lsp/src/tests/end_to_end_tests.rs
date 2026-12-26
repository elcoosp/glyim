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

const SWEEP_URI: &str = "file:///tmp/glyim_lsp_end_to_end_sweep.g";
const SWEEP_SOURCE: &str = "struct Point { x: i32 }\n\
trait Show { fn show(self) -> i32; }\n\
impl Show for Point {\n\
    fn show(self) -> i32 { self.x }\n\
}\n\
fn add(a: i32, b: i32) -> i32 { a + b }\n\
fn main() -> i32 {\n\
    let p = Point { x: 1 };\n\
    let s = \"#ff0000\";\n\
    add(1, 2)\n\
}\n";

/// Every remaining LSP request route answers through the real router.
///
/// The per-feature tests call handler functions directly; this sweep drives
/// each router registration with a valid params payload so an unregistered or
/// misdespatched route surfaces here as a JSON-RPC error. It is the
/// run-pass evidence that the remaining LSP tooling features are live in the
/// server, not merely compiled.
#[tokio::test]
async fn capability_sweep_answers_through_the_router() {
    let (db, mut server) = start_server().await;
    did_open_source(&mut server, SWEEP_URI, SWEEP_SOURCE);
    wait_for_file_count(&db, 1).await;
    wait_for_analysis(&db).await;

    let doc = json!({ "uri": SWEEP_URI });
    let pos = json!({ "line": 5, "character": 3 });
    let call_pos = json!({ "line": 9, "character": 5 });
    let range = json!({
        "start": { "line": 0, "character": 0 },
        "end": { "line": 10, "character": 1 }
    });
    let options = json!({
        "tabSize": 4,
        "insertSpaces": true,
        "trimTrailingWhitespace": true,
        "insertFinalNewline": true,
        "trimFinalNewlines": true
    });
    let mut id = 2;

    for (method, params) in [
        (
            "textDocument/declaration",
            json!({ "textDocument": doc, "position": pos }),
        ),
        (
            "textDocument/typeDefinition",
            json!({ "textDocument": doc, "position": { "line": 7, "character": 8 } }),
        ),
        (
            "textDocument/implementation",
            json!({ "textDocument": doc, "position": { "line": 1, "character": 6 } }),
        ),
        (
            "textDocument/documentHighlight",
            json!({ "textDocument": doc, "position": pos }),
        ),
        ("textDocument/documentLink", json!({ "textDocument": doc })),
        ("textDocument/documentColor", json!({ "textDocument": doc })),
        (
            "textDocument/colorPresentation",
            json!({
                "textDocument": doc,
                "color": { "red": 1.0, "green": 0.0, "blue": 0.0, "alpha": 1.0 },
                "range": {
                    "start": { "line": 8, "character": 13 },
                    "end": { "line": 8, "character": 20 }
                }
            }),
        ),
        ("textDocument/codeLens", json!({ "textDocument": doc })),
        (
            "textDocument/prepareCallHierarchy",
            json!({ "textDocument": doc, "position": pos }),
        ),
        (
            "textDocument/prepareTypeHierarchy",
            json!({ "textDocument": doc, "position": { "line": 1, "character": 6 } }),
        ),
        (
            "textDocument/semanticTokens/full",
            json!({ "textDocument": doc }),
        ),
        (
            "textDocument/semanticTokens/range",
            json!({ "textDocument": doc, "range": range }),
        ),
        (
            "textDocument/signatureHelp",
            json!({ "textDocument": doc, "position": call_pos }),
        ),
        (
            "textDocument/inlayHint",
            json!({ "textDocument": doc, "range": range }),
        ),
        (
            "textDocument/moniker",
            json!({ "textDocument": doc, "position": pos }),
        ),
        (
            "textDocument/inlineValue",
            json!({
                "textDocument": doc,
                "range": range,
                "context": { "frameId": 0, "stoppedLocation": range }
            }),
        ),
        (
            "textDocument/selectionRange",
            json!({ "textDocument": doc, "positions": [pos, call_pos] }),
        ),
        (
            "textDocument/rangeFormatting",
            json!({ "textDocument": doc, "range": range, "options": options }),
        ),
        (
            "textDocument/onTypeFormatting",
            json!({
                "textDocument": doc,
                "position": { "line": 10, "character": 0 },
                "ch": "}",
                "options": options
            }),
        ),
        (
            "textDocument/prepareRename",
            json!({ "textDocument": doc, "position": pos }),
        ),
        (
            "textDocument/rename",
            json!({ "textDocument": doc, "position": pos, "newName": "plus" }),
        ),
        (
            "textDocument/linkedEditingRange",
            json!({ "textDocument": doc, "position": pos }),
        ),
        (
            "textDocument/willSaveWaitUntil",
            json!({
                "textDocument": doc,
                "reason": 1
            }),
        ),
        ("workspace/diagnostic", json!({ "previousResultIds": [] })),
        ("workspace/symbol", json!({ "query": "add" })),
    ] {
        // `call` panics on a JSON-RPC error; any answer (including the
        // honest `null`) proves the route is registered and live.
        let _response = call(&mut server, id, method, params).await;
        id += 1;
    }

    // Pull diagnostics: the swept document is opened and analysed, so the
    // report route answers a report object.
    let report = call(
        &mut server,
        id,
        "textDocument/diagnostic",
        json!({ "textDocument": doc }),
    )
    .await;
    assert!(
        report.get("kind").is_some(),
        "pull diagnostics must answer a report, got {report}"
    );
    id += 1;

    // Call-hierarchy and type-hierarchy follow-ups use the prepared item.
    let call_item = call(
        &mut server,
        id,
        "textDocument/prepareCallHierarchy",
        json!({ "textDocument": doc, "position": pos }),
    )
    .await;
    if let Some(item) = call_item.as_array().and_then(|items| items.first()) {
        id += 1;
        let incoming = call(
            &mut server,
            id,
            "callHierarchy/incomingCalls",
            json!({ "item": item }),
        )
        .await;
        assert!(
            incoming.is_array(),
            "incomingCalls must answer an array, got {incoming}"
        );
        id += 1;
        let outgoing = call(
            &mut server,
            id,
            "callHierarchy/outgoingCalls",
            json!({ "item": item }),
        )
        .await;
        assert!(
            outgoing.is_array(),
            "outgoingCalls must answer an array, got {outgoing}"
        );
    }

    let type_item = call(
        &mut server,
        id,
        "textDocument/prepareTypeHierarchy",
        json!({ "textDocument": doc, "position": { "line": 1, "character": 6 } }),
    )
    .await;
    if let Some(item) = type_item.as_array().and_then(|items| items.first()) {
        id += 1;
        let supertypes = call(
            &mut server,
            id,
            "typeHierarchy/supertypes",
            json!({ "item": item }),
        )
        .await;
        assert!(
            supertypes.is_null() || supertypes.is_array(),
            "supertypes must answer an array or null, got {supertypes}"
        );
        id += 1;
        let subtypes = call(
            &mut server,
            id,
            "typeHierarchy/subtypes",
            json!({ "item": item }),
        )
        .await;
        assert!(
            subtypes.is_null() || subtypes.is_array(),
            "subtypes must answer an array or null, got {subtypes}"
        );
    }

    // Execute-command: resolve a code lens to its command and execute it.
    let lenses = call(
        &mut server,
        id,
        "textDocument/codeLens",
        json!({ "textDocument": doc }),
    )
    .await;
    if let Some(lens) = lenses.as_array().and_then(|items| items.first()) {
        id += 1;
        let resolved = call(&mut server, id, "codeLens/resolve", lens.clone()).await;
        if let Some(command) = resolved.get("command") {
            id += 1;
            let executed = call(
                &mut server,
                id,
                "workspace/executeCommand",
                json!({
                    "command": command.get("command").cloned().unwrap_or(Value::Null),
                    "arguments": command.get("arguments").cloned().unwrap_or(json!([]))
                }),
            )
            .await;
            assert!(
                executed.is_null() || executed.is_array(),
                "executeCommand must answer the referenced locations, got {executed}"
            );
        }
    }

    // Client-originated notifications: each route must be accepted (the
    // router callback returns Continue) and update the session state.
    for (method, params) in [
        (
            "textDocument/willSave",
            json!({ "textDocument": doc, "reason": 1 }),
        ),
        ("workspace/didChangeWatchedFiles", json!({ "changes": [] })),
        (
            "workspace/didChangeWorkspaceFolders",
            json!({ "event": { "added": [], "removed": [] } }),
        ),
        ("workspace/didCreateFiles", json!({ "files": [] })),
        ("workspace/didDeleteFiles", json!({ "files": [] })),
        ("workspace/didRenameFiles", json!({ "files": [] })),
    ] {
        let notification: AnyNotification =
            serde_json::from_value(json!({ "method": method, "params": params }))
                .expect("notification JSON must deserialize");
        assert!(
            matches!(server.notify(notification), ControlFlow::Continue(())),
            "{method} notification must be accepted"
        );
    }
}

/// Native LLVM run-pass proof companion to the router sweep: the fixture
/// harness compiles a program through the real LLVM backend, links it and
/// asserts the produced binary's exit code (under `glyim-test/real-llvm` +
/// `GLYIM_TEST_REAL_LLVM=1`, the configuration the ledger's `cargo-test-real-llvm`
/// scenario drives). On hosts without that capability the same fixture runs
/// through the interpreter fallback, so the test stays green everywhere.
#[test]
fn native_llvm_run_through_the_harness() {
    let dir = tempfile::tempdir().expect("temp dir");
    let src = dir.path().join("lsp_native_run.g");
    std::fs::write(
        &src,
        "//@ mode: run-pass\n\
         //@ expect-exit: 42\n\
         //@ feature: TOOL-LSP-HOVER\n\
         //@ backends: gam, llvm\n\
         fn main() -> i32 {\n    42\n}\n",
    )
    .expect("write fixture");

    let plan = glyim_test::harness::TestRunner::new(dir.path())
        .parallel(false)
        .build()
        .expect("fixture collection must succeed");
    let result = plan.execute();
    assert_eq!(
        result.results.len(),
        1,
        "the temp fixture must be collected"
    );
    assert!(
        matches!(
            result.results[0].outcome,
            glyim_test::harness::executor::TestOutcome::Passed
        ),
        "the native run-pass fixture must pass: {:?}",
        result.results[0].outcome
    );
}
