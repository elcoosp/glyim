//! Differential test: for every `run-pass` fixture, compile **once** and run
//! BOTH backends:
//!
//!   1. the LLVM-native binary (`--emit=exec` path, real `LlvmBackend`), and
//!   2. the MIR interpreter (`glyim-mir-interp`, the portable fallback).
//!
//! and assert they agree on observable behaviour (exit code + stdout).
//!
//! This is the class of test the existing corpora cannot provide: each corpus
//! exercises *one* backend in isolation, so a silent miscompile (the §4 bug:
//! `Ok(0)` vs `Ok(n)` discriminant collision) passes every test that only
//! checks the interp, and ships. Here, if either backend emits wrong code that
//! the other doesn't, the assertions fail and point at the fixture.
//!
//! Gated on `GLYIM_TEST_REAL_LLVM=1` (and the `real-llvm` feature) so it is a
//! no-op on hosts without an LLVM toolchain — matching the existing
//! `test-linux-runtime` CI job's contract.

#![cfg(feature = "real-llvm")]
use glyim_test::harness::TestRunner;
use glyim_test::harness::collector::DiscoveredTest;
use glyim_test::harness::compiler::{PipelineCompiler, TestCompiler};
use glyim_test::harness::interpreter_runner::InterpRunner;
use glyim_test::harness::runner::ProgramRunner;
use glyim_test::mock::MockCodegen;

use rayon::prelude::*;
use std::sync::Arc;
use std::time::Duration;

// Interp + LLVM both run under load; a 10s wall-clock budget is tight
// enough that three consecutive full-suite re-runs (session 15) each
// flaked on a *different* fixture — always `llvm=true timeout`, always
// passing on isolated re-run. That's load-sensitive, not a disagreement.
// 30s gives the native path room under parallel load while still
// catching a genuine hang.
const TIMEOUT: Duration = Duration::from_secs(30);

fn corpus_root(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(name)
}

/// Output path the differential harness appends `glyim.differential-evidence/1`
/// records to when set (the RG-02 gate reads the merged store at
/// `ledger/evidence/differential.jsonl`). Unset means no evidence is written.
const EVIDENCE_ENV: &str = "GLYIM_DIFFERENTIAL_EVIDENCE";

/// LLVM optimization levels to compare, comma-separated. Defaults to `0`
/// (the PR-tier cost); the nightly run and release-candidate evidence runs
/// set `0,2` to cover the RG-02 criterion's `LLVM-O0` and `LLVM-O2`.
const OPT_LEVELS_ENV: &str = "GLYIM_DIFFERENTIAL_OPT_LEVELS";

fn opt_levels() -> Vec<u8> {
    match std::env::var(OPT_LEVELS_ENV) {
        Ok(value) if !value.trim().is_empty() => {
            let parsed: Vec<u8> = value
                .split(',')
                .filter_map(|part| part.trim().parse().ok())
                .collect();
            if parsed.is_empty() { vec![0] } else { parsed }
        }
        _ => vec![0],
    }
}

#[derive(serde::Serialize)]
struct DifferentialEvidence<'a> {
    schema: &'a str,
    corpus: &'a str,
    opt_level: u8,
    compared: u32,
    disagreements: u32,
    interp_only: u32,
    skipped: u32,
    generated_programs: u64,
    finished_at: String,
}

/// Civil date for `days` since 1970-01-01 (Howard Hinnant's algorithm) as
/// `YYYY-MM-DD`; keeps the harness date conversion dependency-free.
fn iso_date(days: i64) -> String {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn today_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    iso_date(secs.div_euclid(86_400))
}

/// Appends one differential-evidence record for a corpus × opt-level slice.
fn emit_evidence(
    corpus: &str,
    opt_level: u8,
    compared: usize,
    disagreements: usize,
    interp_only: usize,
    skipped: usize,
) {
    let Ok(path) = std::env::var(EVIDENCE_ENV) else {
        return;
    };
    if path.trim().is_empty() {
        return;
    }
    let record = DifferentialEvidence {
        schema: "glyim.differential-evidence/1",
        corpus,
        opt_level,
        compared: u32::try_from(compared).unwrap_or(u32::MAX),
        disagreements: u32::try_from(disagreements).unwrap_or(u32::MAX),
        interp_only: u32::try_from(interp_only).unwrap_or(u32::MAX),
        skipped: u32::try_from(skipped).unwrap_or(u32::MAX),
        generated_programs: 0,
        finished_at: today_iso(),
    };
    let mut line = serde_json::to_string(&record).expect("serialize differential evidence");
    line.push('\n');
    if let Some(parent) = std::path::Path::new(&path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, line.as_bytes()));
    if let Err(err) = written {
        eprintln!("differential[{corpus}]: cannot write evidence to {path}: {err}");
    }
}

/// Result of comparing one fixture across the interpreter and the native
/// LLVM backend at one optimization level.
struct FixtureOutcome {
    /// Fixtures skipped by the differential contract, with the reason.
    skipped: Option<String>,
    /// Fixtures for which no native executable was produced.
    interp_only: Option<String>,
    /// Observed backend disagreements.
    disagreements: Vec<String>,
    /// Whether both sides ran and their observable behaviour was compared.
    compared: bool,
}

fn compare_fixture(
    test: &DiscoveredTest,
    opt_level: u8,
    compiler: &PipelineCompiler,
) -> FixtureOutcome {
    let mut outcome = FixtureOutcome {
        skipped: None,
        interp_only: None,
        disagreements: Vec::new(),
        compared: false,
    };

    // ---- skip rules: same contract as the executor's `execute_test`. ----
    if test.config.ignore {
        outcome.skipped = Some(test.name.clone());
        return outcome;
    }
    // Skip `// needs-llvm` fixtures unconditionally in differential:
    // they declare that the *interpreter cannot run them* (ref-patterns,
    // slice iteration, filter, etc. panic in mir-interp by design). The
    // corpus already covers them via run_pass_corpus with
    // --features glyim-test/real-llvm; comparing against a backend
    // that is documented as unsupported for these fixtures is
    // architecturally meaningless.
    if test.config.needs_llvm {
        outcome.skipped = Some(format!("{}: // needs-llvm (interp unsupported)", test.name));
        return outcome;
    }
    // A fixture whose `//@ backends:` declaration omits either backend is
    // not a differential contract: e.g. a gam-only witness pins interpreter
    // behaviour the native runtime deliberately does not reproduce
    // (unmodelled externs evaluating to zero, and FFI that blocks natively
    // like `accept`/`condvar_wait`), while an llvm-only witness relies on
    // the real runtime. Comparing it against the other backend would report
    // designed divergence as a miscompile.
    if !test.config.backends.is_empty() {
        let missing: Vec<&str> = ["gam", "llvm"]
            .into_iter()
            .filter(|b| !test.config.backends.iter().any(|d| d == b))
            .collect();
        if !missing.is_empty() {
            outcome.skipped = Some(format!(
                "{}: //@ backends: {} (declares no {})",
                test.name,
                test.config.backends.join(", "),
                missing.join("/"),
            ));
            return outcome;
        }
    }
    if test.config.only_target.is_some() {
        outcome.skipped = Some(test.name.clone());
        return outcome;
    }
    // M1.7 strict-xfail witnesses (plan §3.3): a fixture carrying a
    // known-gap tag (pinned `//@ known-gap:` or class-b
    // `//@ known-gap-backend-divergence:`) is the registered witness
    // of an open gap (ledger/gaps/known/*.toml). Its disagreement IS
    // the witnessed debt — for the divergence shape the pinned
    // contract is literally "gam passes, llvm fails", and a pinned
    // run witness's behaviour change surfaces through the run corpus
    // as `known-gap closed`. Comparing the backends here would
    // re-report filed debt as a release blocker, so record the
    // witness (naming its declared contract) and skip — exactly like
    // the ledger's `gaps audit` face, which counts the witnessed
    // entry instead of failing on it.
    if let Some(witness) = test.config.known_gap_witness() {
        outcome.skipped = Some(format!(
            "{}: {witness:?} (witnessed debt, contract pins the backend disagreement)",
            test.name
        ));
        return outcome;
    }

    let mut flags = test.config.compile_flags.clone();
    for rev in &test.revisions {
        if let Some(rf) = test.config.revision_compile_flags.get(rev) {
            flags.extend(rf.iter().cloned());
        }
    }
    flags.push(format!("--opt-level={opt_level}"));

    let file_id = glyim_span::FileId::from_usize(0);
    // Per-fixture panic fence: the LLVM backend is currently known to ICE
    // on some monomorphizations (`fn_abi_of failed: UnknownType(Ty(NNN))`).
    // Without this, the first ICE aborts the whole test and we can't see
    // the rest of the disagreement inventory. Capture the panic and record
    // it as a disagreement so the report is complete.
    let compile_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        compiler.compile(&test.source, &test.path, file_id, &flags)
    }));
    let out = match compile_result {
        Ok(o) => o,
        Err(payload) => {
            let msg = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| {
                    payload
                        .downcast_ref::<&'static str>()
                        .map(|s| s.to_string())
                })
                .unwrap_or_else(|| "<non-string panic payload>".to_string());
            // Keep the fixture name + first line of the panic for the
            // report. Full backtraces go to stderr already.
            let first_line = msg.lines().next().unwrap_or("").to_string();
            outcome.disagreements.push(format!(
                "{}: LLVM backend panicked at -O{opt_level}: {}",
                test.name, first_line
            ));
            return outcome;
        }
    };

    // A fixture that fails to compile cannot be diffed; the run-pass
    // corpus already covers "compiles cleanly", so record it here to
    // keep the output honest rather than silently swallowing it.
    let errs: Vec<String> = out
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect();
    if !errs.is_empty() {
        outcome.disagreements.push(format!(
            "{}: compile errors at -O{opt_level}: {:?}",
            test.name, errs
        ));
        return outcome;
    }

    // ---- interp side: always runnable. ----
    let Some(ty_ctx) = out.ty_ctx.clone() else {
        outcome
            .disagreements
            .push(format!("{}: no ty_ctx produced", test.name));
        return outcome;
    };
    if std::env::var("GLYIM_INTERP_TRACE").is_ok() {
        eprintln!("[TRACE-FIXTURE] {}", test.name);
    }
    let interp = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        InterpRunner::new(out.mir_bodies.clone(), ty_ctx, out.entry_main).run(TIMEOUT)
    })) {
        Ok(r) => r,
        Err(payload) => {
            let msg = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| {
                    payload
                        .downcast_ref::<&'static str>()
                        .map(|s| s.to_string())
                })
                .unwrap_or_else(|| "<non-string panic payload>".to_string());
            outcome.disagreements.push(format!(
                "{}: interpreter panicked: {}",
                test.name,
                msg.lines().next().unwrap_or("")
            ));
            return outcome;
        }
    };

    // ---- LLVM side: only when the backend produced an executable. ----
    let Some(exe) = out.executable_path.as_deref() else {
        // The mock backend (or a host without a linker) doesn't emit an
        // executable. Record it; do not fail. This is the "no LLVM side
        // to compare against" bucket, distinct from a real disagreement.
        outcome.interp_only = Some(test.name.clone());
        return outcome;
    };
    let native = ProgramRunner::new(exe).run(TIMEOUT);

    if native.timed_out || interp.timed_out {
        outcome.disagreements.push(format!(
            "{}: timeout at -O{opt_level} (interp={}, llvm={})",
            test.name, interp.timed_out, native.timed_out
        ));
        return outcome;
    }

    // ---- compare observable behaviour. ----
    outcome.compared = true;
    if native.exit_code != interp.exit_code {
        outcome.disagreements.push(format!(
            "{}: exit mismatch at -O{opt_level} (interp={:?}, llvm={:?})",
            test.name, interp.exit_code, native.exit_code
        ));
    }
    if native.stdout != interp.stdout {
        outcome.disagreements.push(format!(
            "{}: stdout mismatch at -O{opt_level}\n    interp: {:?}\n    llvm:   {:?}",
            test.name, interp.stdout, native.stdout
        ));
    }
    outcome
}

/// Drive both backends over `corpus` at every LLVM optimization level the
/// RG-02 criterion names and assert they agree on observable behaviour
/// (exit code + stdout).
///
/// Run over both `run-pass` and `run-fail`. The `run-fail` half is what
/// catches backend divergence on *panics*: before it existed, three
/// independent bugs made a panicking program die by signal on the LLVM
/// backend (SIGABRT / SIGILL / SIGFPE) while the interpreter reported the
/// declared `exit-code: 101`, and nothing failed because the run-fail
/// corpus only ever ran the interpreter.
fn check_corpus_agreement(corpus: &str) {
    if std::env::var("GLYIM_TEST_REAL_LLVM").is_err() {
        eprintln!(
            "differential[{corpus}]: GLYIM_TEST_REAL_LLVM not set — skipping \
             (set it to 1 with the `real-llvm` feature to run the LLVM side)."
        );
        return;
    }

    let plan = TestRunner::new(corpus_root(corpus))
        .parallel(false)
        .build()
        .expect("corpus collection must succeed");

    assert!(
        !plan.tests.is_empty(),
        "the differential[{corpus}] corpus must not be empty (fixtures missing?)"
    );

    let compiler = PipelineCompiler::new(Arc::new(MockCodegen::new())).with_real_llvm();

    let mut all_disagreements: Vec<String> = Vec::new();
    let mut total_compared: usize = 0;

    for opt_level in opt_levels() {
        let mut disagreements: Vec<String> = Vec::new();
        let mut interp_only: Vec<String> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        let mut compared: usize = 0;

        let outcomes: Vec<FixtureOutcome> = plan
            .tests
            .par_iter()
            .map(|test| compare_fixture(test, opt_level, &compiler))
            .collect();
        for outcome in outcomes {
            if let Some(skip) = outcome.skipped {
                skipped.push(skip);
            }
            if let Some(only) = outcome.interp_only {
                interp_only.push(only);
            }
            disagreements.extend(outcome.disagreements);
            if outcome.compared {
                compared += 1;
            }
        }

        eprintln!(
            "differential[{corpus}][-O{opt_level}]: compared={} disagreements={} interp_only={} skipped={}",
            compared,
            disagreements.len(),
            interp_only.len(),
            skipped.len()
        );
        for d in &interp_only {
            eprintln!("  interp-only (no exec binary): {d}");
        }
        for d in &skipped {
            eprintln!("  skipped: {d}");
        }
        emit_evidence(
            corpus,
            opt_level,
            compared,
            disagreements.len(),
            interp_only.len(),
            skipped.len(),
        );
        total_compared += compared;
        all_disagreements.extend(disagreements);
    }

    assert!(
        all_disagreements.is_empty(),
        "LLVM/interp disagreement[{corpus}] on {} of {total_compared} compared fixture(s):\n  {}",
        all_disagreements.len(),
        all_disagreements.join("\n  "),
    );
}

#[test]
fn llvm_and_interp_agree_on_run_pass_corpus() {
    check_corpus_agreement("run-pass");
}

#[test]
fn llvm_and_interp_agree_on_run_fail_corpus() {
    check_corpus_agreement("run-fail");
}
