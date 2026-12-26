//! Native LLVM run-pass companions for the test-harness tooling features.
//!
//! Run with `cargo test -p glyim-test --features glyim-test/real-llvm` and
//! `GLYIM_TEST_REAL_LLVM=1` so the harness drives the real LLVM backend:
//! every fixture mode (compile-pass, compile-fail, ui) is exercised through
//! the real pipeline, the snapshot/MIR dump comes from a native compilation,
//! the mock phase seam is paired with a native execution, a property
//! generated program is run natively, and the hostile no-ICE inputs are fed
//! through the real LLVM pipeline without a panic.

#![cfg(feature = "real-llvm")]

use glyim_smith::{GeneratorProfile, generate, masked_exit};
use glyim_span::FileId;
use glyim_test::harness::TestRunner;
use glyim_test::harness::compiler::{CompileOutput, PipelineCompiler, TestCompiler};
use glyim_test::harness::executor::TestOutcome;
use glyim_test::mock::MockCodegen;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn fixture_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("temp dir")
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

fn run_native(executable: &Path) -> i32 {
    let status = std::process::Command::new(executable)
        .status()
        .expect("the native executable must run");
    status
        .code()
        .expect("the native executable must exit normally")
}

fn run_single_fixture(dir: &Path) -> TestOutcome {
    let plan = TestRunner::new(dir)
        .parallel(false)
        .build()
        .expect("fixture collection must succeed");
    assert_eq!(plan.tests.len(), 1, "exactly one fixture must be collected");
    let result = plan.execute();
    assert_eq!(result.results.len(), 1);
    result.results[0].outcome.clone()
}

fn committed_fixture(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

#[test]
fn compile_pass_mode_compiles_natively() {
    let dir = fixture_dir();
    std::fs::write(
        dir.path().join("cp_native.g"),
        "//@ mode: compile-pass\n\
         //@ feature: TOOL-TEST-COMPILE-PASS\n\
         //@ backends: gam, llvm\n\
         fn main() -> i32 {\n    42\n}\n",
    )
    .expect("write compile-pass fixture");
    let outcome = run_single_fixture(dir.path());
    assert!(
        matches!(outcome, TestOutcome::Passed),
        "compile-pass mode must accept the program through the real LLVM backend: {outcome:?}"
    );
}

#[test]
fn compile_fail_mode_rejects_invalid_program_natively() {
    let dir = fixture_dir();
    std::fs::write(
        dir.path().join("cf_native.g"),
        committed_fixture("compile-fail/break_outside_loop.g"),
    )
    .expect("write compile-fail fixture");
    let outcome = run_single_fixture(dir.path());
    assert!(
        matches!(outcome, TestOutcome::Passed),
        "compile-fail mode must reject the invalid program through the real LLVM pipeline: {outcome:?}"
    );
}

#[test]
fn ui_mode_matches_snapshot_natively() {
    let dir = fixture_dir();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ui/unknown_field.g"),
        dir.path().join("unknown_field.g"),
    )
    .expect("copy ui fixture");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ui/unknown_field.expected"),
        dir.path().join("unknown_field.expected"),
    )
    .expect("copy ui snapshot");
    let outcome = run_single_fixture(dir.path());
    assert!(
        matches!(outcome, TestOutcome::Passed),
        "ui mode must match the diagnostic snapshot with the real LLVM backend configured: {outcome:?}"
    );
}

#[test]
fn snapshot_mode_dumps_native_compiled_mir() {
    let source = "fn main() -> i32 {\n    let value: i32 = 40 + 2;\n    value\n}\n";
    let (output, executable) = compile_natively(source, "glyim_snapshot_native.g");
    let ty_ctx = output.ty_ctx.as_ref().expect("typeck ty ctx");
    let body = output.mir_bodies.first().expect("a MIR body");

    glyim_test::snapshot_mir("native_llvm_tooling", ty_ctx, body);

    assert_eq!(run_native(&executable), 42);
    drop(output);
}

#[test]
fn mocks_drive_the_phase_pipeline_alongside_native_llvm() {
    let source = "fn main() -> i32 {\n    7\n}\n";
    let path = std::env::temp_dir().join("glyim_mocks_native.g");
    std::fs::write(&path, source).expect("write fixture source");

    let mock = Arc::new(MockCodegen::new());
    let compiler = PipelineCompiler::new(mock.clone());
    let output = compiler.compile(source, &path, FileId::from_usize(2), &[]);
    assert!(
        output.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        output.diagnostics
    );
    assert_eq!(
        mock.calls().len(),
        1,
        "the mock codegen backend must receive the generate call"
    );

    let (llvm_output, executable) = compile_natively(source, "glyim_mocks_native_llvm.g");
    assert_eq!(run_native(&executable), 7);
    drop(llvm_output);
}

#[test]
fn property_generated_program_runs_natively() {
    let program = generate(GeneratorProfile::Scalars, 1, 8).expect("in-bounds property program");
    let (output, executable) = compile_natively(&program.source, "glyim_prop_native.g");
    assert_eq!(run_native(&executable), masked_exit(program.expected_exit));
    drop(output);
}

#[test]
fn no_ice_hostile_inputs_survive_the_native_llvm_pipeline() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let compiler = PipelineCompiler::new(Arc::new(MockCodegen::new())).with_real_llvm();
    let path = std::env::temp_dir().join("glyim_no_ice_native.g");
    let deep = format!("fn main() {{ {} }}", "(".repeat(256));
    let hostile: [(&str, &str); 5] = [
        ("unterminated_string", "fn main() { let s = \"oops"),
        ("unclosed_delimiter", "fn main() { if true { }"),
        ("deep_parens", &deep),
        ("keyword_ident", "fn fn() {}"),
        ("empty_item", "struct"),
    ];
    for (name, source) in hostile {
        let result = catch_unwind(AssertUnwindSafe(|| {
            compiler.compile(source, &path, FileId::from_usize(3), &[])
        }));
        assert!(
            result.is_ok(),
            "the compiler must not panic on hostile input {name}"
        );
    }
}
