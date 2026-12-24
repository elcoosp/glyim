//! No-ICE corpus: the compiler must never panic on any input.
//!
//! Each fixture under `tests/no-ice/` is fed through the full pipeline
//! inside a `catch_unwind`. A panic is a test failure — a language toolchain
//! that crashes on malformed input is not production-ready, whatever the
//! "correct" diagnostic for that input turns out to be. The corpus is
//! deliberately hostile: unterminated strings, unclosed delimiters, recursive
//! types, cyclic modules, empty items, keyword-as-identifier, huge literals,
//! deep nesting, invalid escapes, and so on.
//!
//! It asserts *only* that no panic occurs. What diagnostic (if any) is
//! produced is out of scope here — that belongs in the compile-fail / UI
//! corpora.
//!
//! Every fixture also yields one readiness-ledger `glyim.evidence/1` record
//! (same shape as the fixture harness's) written when `GLYIM_TEST_EVIDENCE`
//! names an output path. The corpus runs outside `TestPlan` (it is not a
//! compile-pass/compile-fail corpus), so the records are built here from the
//! parsed `//@ feature:`/`//@ backends:` header — the tags the ledger joins
//! on — and the observed no-ICE outcome.

use glyim_test::error::FailureReason;
use glyim_test::harness::collector::DiscoveredTest;
use glyim_test::harness::compiler::{CompileOutput, PipelineCompiler, TestCompiler};
use glyim_test::harness::config::{TestMode, parse_test_config};
use glyim_test::harness::evidence::{
    EVIDENCE_ENV, EvidenceBackend, EvidenceRecord, write_evidence,
};
use glyim_test::harness::executor::{TestOutcome, TestResult};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn corpus_root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("no-ice")
}

/// Collect every `.g` under `tests/no-ice/`, recursing into subdirectories
/// (so a fixture's external modules are discovered as their own tests too —
/// each is a valid input the compiler must not crash on).
fn collect_g_files(root: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().and_then(|s| s.to_str()) == Some("g") {
                out.push(p);
            }
        }
    }
    walk(root, &mut out);
    out.sort();
    out
}

/// Run one fixture through the full pipeline, returning its panic message if
/// any. The backend is the hermetic mock so the corpus needs no LLVM
/// toolchain (the panics this corpus defends against happen before codegen).
fn compile_fixture(file: &std::path::Path, source: &str) -> Option<String> {
    let backend: Arc<dyn glyim_codegen::CodegenBackend + Send + Sync> =
        Arc::new(glyim_test::mock::MockCodegen::new());
    let compiler = PipelineCompiler::new(backend);
    let file_clone = file.to_path_buf();
    let source_clone = source.to_string();
    match catch_unwind(AssertUnwindSafe(|| {
        let _out: CompileOutput = compiler.compile(
            &source_clone,
            &file_clone,
            glyim_span::FileId::from_usize(1),
            &[],
        );
    })) {
        Ok(()) => None,
        Err(payload) => Some(
            payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "<non-string panic payload>".to_string()),
        ),
    }
}

/// Execute the whole corpus and collect one `TestResult` per fixture. The
/// no-ICE contract is the hostile-input analogue of `compile-fail`: the
/// compiler must diagnose (never crash), so records carry that mode.
fn run_corpus(root: &std::path::Path) -> (Vec<TestResult>, Vec<String>) {
    let mut results = Vec::new();
    let mut panics = Vec::new();

    for file in collect_g_files(root) {
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        let rel = file.strip_prefix(root).unwrap_or(&file);
        let name = rel.to_string_lossy().replace('\\', "/");

        let mut config = parse_test_config(&source)
            .map(|parsed| parsed.config)
            .unwrap_or_default();
        config.mode = TestMode::CompileFail;

        let started = Instant::now();
        let panic = compile_fixture(&file, &source);
        let duration: Duration = started.elapsed();
        let outcome = match &panic {
            None => TestOutcome::Passed,
            Some(msg) => {
                panics.push(format!("{}: {msg}", rel.display()));
                TestOutcome::Failed {
                    reason: FailureReason::CompilationFailed {
                        phase: "no-ice".to_string(),
                        message: msg.clone(),
                    },
                }
            }
        };

        let test = Arc::new(DiscoveredTest {
            path: file,
            name,
            config,
            source: Arc::from(source.as_str()),
            revisions: vec!["default".to_string()],
        });
        results.push(TestResult {
            test,
            revision: "default".to_string(),
            outcome,
            duration,
            diagnostics: Vec::new(),
        });
    }

    (results, panics)
}

fn evidence_records(root: &std::path::Path) -> Vec<EvidenceRecord> {
    let (results, _) = run_corpus(root);
    results
        .iter()
        .map(|result| EvidenceRecord::from_result(result, EvidenceBackend::Gam, 0))
        .collect()
}

/// Persist the per-fixture evidence the environment asked for. The path is
/// resolved by the caller (`GLYIM_TEST_EVIDENCE`), matching `TestPlan`.
fn emit_requested_evidence(results: &[TestResult]) {
    if let Ok(path) = std::env::var(EVIDENCE_ENV) {
        let records: Vec<EvidenceRecord> = results
            .iter()
            .map(|result| EvidenceRecord::from_result(result, EvidenceBackend::Gam, 0))
            .collect();
        write_evidence(std::path::Path::new(&path), &records)
            .unwrap_or_else(|err| panic!("failed to write evidence to {path}: {err}"));
    }
}

#[test]
fn no_ice_corpus_produces_one_evidence_record_per_fixture() {
    let root = corpus_root();
    let files = collect_g_files(&root);
    let records = evidence_records(&root);
    assert_eq!(
        records.len(),
        files.len(),
        "every no-ice fixture must produce an evidence record"
    );
    for record in &records {
        assert!(
            !record.features.is_empty(),
            "no-ice fixture {} must carry a `//@ feature:` tag",
            record.name
        );
        assert!(
            !record.declared_backends.is_empty(),
            "no-ice fixture {} must carry a `//@ backends:` tag",
            record.name
        );
        assert_eq!(record.mode, "compile-fail");
        assert_eq!(record.backend, EvidenceBackend::Gam);
    }
}

#[test]
fn compiler_never_panics_on_no_ice_corpus() {
    let root = corpus_root();
    let files = collect_g_files(&root);
    assert!(
        !files.is_empty(),
        "the no-ice corpus must not be empty (fixtures missing?)"
    );

    let (results, panics) = run_corpus(&root);
    // Write evidence before asserting so a panicking run still records the
    // failing fixtures rather than silently dropping the whole corpus.
    emit_requested_evidence(&results);
    assert!(
        panics.is_empty(),
        "{} fixture(s) panicked — the compiler must never ICE on user input:\n  {}",
        panics.len(),
        panics.join("\n  "),
    );
}
