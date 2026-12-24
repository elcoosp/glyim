//! Run-pass companions for the CLI tooling flags (`--emit`, `--backend`,
//! `--opt-level`, `--debug-info`, `--target`).
//!
//! The existing `cli_flag_companions.rs` tests prove the flags compile
//! (`--emit=obj`); these tests execute a real program instead, so the
//! ledger's run-pass rungs (GAM for L3, LLVM for L4) have honest evidence.
//! Each test spawns the real `glyim-cli` binary:
//!
//! * the GAM side runs the program through `--emit=run` (the in-process
//!   interpreter) and asserts the program's exit code propagates;
//! * the LLVM side compiles with `--emit=exec`, executes the produced
//!   native binary, and asserts the same exit code.

use std::process::Command;

fn tempdir(tag: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "glyim_tooling_run_pass_{tag}_{}_{}",
        std::process::id(),
        n
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn write_program(dir: &std::path::Path) -> std::path::PathBuf {
    let src = dir.join("program.g");
    std::fs::write(&src, "fn main() -> i32 {\n    42\n}\n").unwrap();
    src
}

fn run_cli(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_glyim-cli"))
        .args(args)
        .output()
        .expect("spawn glyim-cli")
}

fn host_target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        other => panic!("unsupported host for the target run-pass test: {other:?}"),
    }
}

fn assert_run_mode_exits_42(extra: &[&str], tag: &str) {
    let dir = tempdir(tag);
    let src = write_program(&dir);
    let mut args: Vec<&str> = extra.to_vec();
    args.push("--emit=run");
    args.push(src.to_str().unwrap());
    let output = run_cli(&args);
    assert_eq!(
        output.status.code(),
        Some(42),
        "--emit=run ({extra:?}) must propagate the program exit code; stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn assert_exec_mode_runs_42(extra: &[&str], tag: &str) {
    let dir = tempdir(tag);
    let src = write_program(&dir);
    let out = dir.join("program_bin");
    let mut args: Vec<&str> = vec!["--emit=exec"];
    if !extra.iter().any(|arg| arg.starts_with("--backend")) {
        args.push("--backend=llvm");
    }
    args.extend_from_slice(extra);
    args.push("-o");
    args.push(out.to_str().unwrap());
    args.push(src.to_str().unwrap());
    let output = run_cli(&args);
    assert!(
        output.status.success(),
        "--emit=exec ({extra:?}) must compile a valid program; exit={:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(out.exists(), "--emit=exec must produce an executable");
    let status = Command::new(&out)
        .status()
        .expect("execute the produced binary");
    assert_eq!(status.code(), Some(42), "native binary must exit 42");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn emit_run_mode_executes_program() {
    assert_run_mode_exits_42(&[], "emit_run");
}

#[test]
fn emit_exec_mode_links_and_runs_native_program() {
    assert_exec_mode_runs_42(&[], "emit_exec");
}

#[test]
fn backend_interp_run_executes_program() {
    assert_run_mode_exits_42(&["--backend=interp"], "backend_interp");
}

#[test]
fn backend_llvm_exec_runs_native_program() {
    assert_exec_mode_runs_42(&["--backend=llvm"], "backend_llvm");
}

#[test]
fn opt_level_run_executes_program() {
    assert_run_mode_exits_42(&["--opt-level=2"], "opt_level_run");
}

#[test]
fn opt_level_exec_runs_native_program() {
    assert_exec_mode_runs_42(&["--opt-level=2"], "opt_level_exec");
}

#[test]
fn debug_info_run_executes_program() {
    assert_run_mode_exits_42(&["--debug-info"], "debug_info_run");
}

#[test]
fn debug_info_exec_runs_native_program() {
    assert_exec_mode_runs_42(&["--debug-info"], "debug_info_exec");
}

#[test]
fn target_run_executes_program() {
    assert_run_mode_exits_42(&["--target", host_target()], "target_run");
}

#[test]
fn target_exec_runs_native_program() {
    assert_exec_mode_runs_42(&["--target", host_target()], "target_exec");
}
