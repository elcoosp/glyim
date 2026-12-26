//! Native LLVM run-pass companions for the measurement harness.
//!
//! These tests compile a Glyim program through the real LLVM backend (the
//! `glyim-test` harness `PipelineCompiler` with `with_real_llvm`, driving
//! `glyim-codegen-llvm`), link the produced object into an executable and
//! execute it natively. The measurement surfaces are then exercised over
//! that native binary: the corpus generator's reference exit, the iterated
//! runner's samples, the `CoV` stability gate and the counting allocator.
//!
//! The real-LLVM backend is compiled in only when `glyim-test/real-llvm` is
//! enabled (`cargo test -p glyim-bench --features glyim-test/real-llvm`).

use crate::alloc::{alloc_snapshot, reset_alloc_stats};
use crate::corpus::{CorpusFamily, generate};
use crate::report::BenchReport;
use crate::runner::{RunPlan, run_iterated};
use crate::source::MeasurementSource;
use crate::stats::{coefficient_of_variation, gate_passes};
use glyim_span::FileId;
use glyim_test::harness::compiler::{CompileOutput, PipelineCompiler, TestCompiler};
use glyim_test::mock::MockCodegen;
use std::path::PathBuf;
use std::sync::Arc;

/// Compiles `source` through the real LLVM backend, returning the compile
/// output (which owns the executable's temp dir) and the linked program.
/// The real-LLVM backend is opt-in in the harness (the `glyim-test/real-llvm`
/// feature plus `GLYIM_TEST_REAL_LLVM=1`). A plain workspace test run leaves
/// the env unset and these companions skip; the `cargo-test-real-llvm`
/// scenarios set it and exercise the native path.
fn real_llvm_enabled() -> bool {
    std::env::var("GLYIM_TEST_REAL_LLVM").is_ok()
}

fn compile_natively(source: &str, name: &str) -> (CompileOutput, PathBuf) {
    let compiler = PipelineCompiler::new(Arc::new(MockCodegen::new())).with_real_llvm();
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, source).expect("write fixture source");
    let output = compiler.compile(source, &path, FileId::from_usize(1), &[]);
    assert!(
        output.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        output.diagnostics
    );
    let executable = output
        .executable_path
        .clone()
        .expect("the real LLVM backend must link a native executable");
    (output, executable)
}

fn run_native(executable: &std::path::Path) -> i32 {
    let status = std::process::Command::new(executable)
        .status()
        .expect("the native executable must run");
    status
        .code()
        .expect("the native executable must exit normally")
}

fn trivial_binary() -> (CompileOutput, PathBuf) {
    compile_natively(
        "fn main() -> i32 {\n    0\n}\n",
        "glyim_bench_native_trivial.g",
    )
}

#[test]
fn corpus_generated_program_runs_natively() {
    if !real_llvm_enabled() {
        return;
    }
    let program = generate(CorpusFamily::Wide, 0, 8).expect("in-bounds corpus program");
    let (output, executable) = compile_natively(&program.source, "glyim_bench_corpus_wide.g");
    assert_eq!(
        run_native(&executable),
        program.reference_exit & 0xff,
        "the corpus generator's reference exit (masked to the POSIX 8-bit exit status) must match the native execution"
    );
    drop(output);
}

#[test]
fn bench_run_samples_native_llvm_binary() {
    if !real_llvm_enabled() {
        return;
    }
    let (output, executable) = trivial_binary();
    let plan = RunPlan::new(executable.to_string_lossy().to_string())
        .with_iterations(2)
        .with_source(MeasurementSource::WallOnly)
        .with_max_cov_pct(1_000.0);
    let report = run_iterated(&plan).expect("the runner must sample the native binary");
    assert_eq!(report.samples.len(), 2, "one sample per iteration");
    assert_eq!(report.iterations, 2);
    assert_eq!(report.program, executable.to_string_lossy());
    assert_eq!(report.gate.metric, "wall_ns");
    drop(output);
}

#[test]
fn stability_gate_agrees_with_native_run_samples() {
    if !real_llvm_enabled() {
        return;
    }
    let (output, executable) = trivial_binary();
    let budget = 1_000.0;
    let plan = RunPlan::new(executable.to_string_lossy().to_string())
        .with_iterations(3)
        .with_source(MeasurementSource::WallOnly)
        .with_max_cov_pct(budget);
    let report: BenchReport =
        run_iterated(&plan).expect("the runner must sample the native binary");
    let walls: Vec<u64> = report.samples.iter().map(|s| s.wall_ns).collect();
    let cov = coefficient_of_variation(&walls).expect("three samples yield a CoV");
    assert!(
        (report.gate.cov_pct - cov).abs() < 1e-9,
        "the gate must report the sampled CoV: {} vs {cov}",
        report.gate.cov_pct
    );
    assert_eq!(report.gate.max_cov_pct, budget);
    assert_eq!(
        report.gate.passed,
        gate_passes(cov, budget),
        "the gate verdict must follow the CoV budget"
    );
    drop(output);
}

#[test]
fn counting_allocator_counts_the_native_llvm_build() {
    if !real_llvm_enabled() {
        return;
    }
    reset_alloc_stats();
    let before = alloc_snapshot();
    let (output, executable) = trivial_binary();
    let after = alloc_snapshot();
    assert_eq!(run_native(&executable), 0);
    assert!(
        after.count > before.count,
        "the counting allocator must observe the LLVM compile's allocations: {before:?} -> {after:?}"
    );
    assert!(
        after.bytes > before.bytes,
        "gross allocated bytes must grow across the LLVM compile: {before:?} -> {after:?}"
    );
    drop(output);
}
