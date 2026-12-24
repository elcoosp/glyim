//! Compile-pass / compile-fail companions for the `--lto`,
//! `--codegen-units`, and `--opt-bisect-limit` flags, for the ledger-run
//! evidence producer (`tools/glyim-ledger/src/run.rs`).
//!
//! The run-pass evidence for these flags lives in `cli_tests.rs`
//! (`test_lto_fat_multi_cgu_links_and_runs`,
//! `test_emit_run_opt_bisect_limit_preserves_program_behavior`): those tests
//! link and *run* a program, so they are `run-pass` evidence and cannot also
//! be claimed as the `compile-pass` rung. These tests drive the real
//! `glyim-cli` binary with `--emit=obj` instead: a valid program must
//! compile (exit 0, non-empty object) *without being run*, and a malformed
//! program under the same flags must be rejected. The one rejection that is
//! about the flag value itself (an invalid `--lto`) is asserted here at the
//! binary level and in-process by
//! `cli_tests::test_lto_invalid_value_rejected`.

use std::io::Write;
use std::process::Command;

fn tempdir() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "glyim_flag_companions_{}_{}",
        std::process::id(),
        n
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn write_src(dir: &std::path::Path, name: &str, body: &str) -> std::path::PathBuf {
    let src = dir.join(name);
    let mut f = std::fs::File::create(&src).unwrap();
    writeln!(f, "{body}").unwrap();
    drop(f);
    src
}

fn run_cli(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_glyim-cli"))
        .args(args)
        .output()
        .expect("spawn glyim-cli")
}

/// A valid program compiled with `--lto=fat --emit=obj` exits 0 and writes a
/// non-empty object. Compile-only: the object is never linked or run, which
/// is what makes this `compile-pass` evidence rather than `run-pass`.
#[test]
fn lto_fat_obj_compile_pass() {
    let dir = tempdir();
    let src = write_src(&dir, "hello.g", "fn main() {}");
    let out = dir.join("hello.o");
    let output = run_cli(&[
        "--emit=obj",
        "--backend=llvm",
        "--lto=fat",
        "-o",
        out.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    assert!(
        output.status.success(),
        "--lto=fat --emit=obj must compile a valid program; exit={:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(out.exists(), "--lto=fat --emit=obj must write the object");
    assert!(
        std::fs::metadata(&out).unwrap().len() > 0,
        "--lto=fat --emit=obj produced an empty object"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A valid program compiled with `--codegen-units=4 --emit=obj` exits 0 and
/// writes a non-empty object (compile-only, as above).
#[test]
fn codegen_units_obj_compile_pass() {
    let dir = tempdir();
    let src = write_src(&dir, "hello.g", "fn main() {}");
    let out = dir.join("hello.o");
    let output = run_cli(&[
        "--emit=obj",
        "--backend=llvm",
        "--codegen-units=4",
        "-o",
        out.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    assert!(
        output.status.success(),
        "--codegen-units=4 --emit=obj must compile a valid program; exit={:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        out.exists(),
        "--codegen-units=4 --emit=obj must write the object"
    );
    assert!(
        std::fs::metadata(&out).unwrap().len() > 0,
        "--codegen-units=4 --emit=obj produced an empty object"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A valid program compiled with `--opt-bisect-limit=2 --emit=obj` exits 0
/// and writes a non-empty object. The existing run-pass test
/// (`test_emit_run_opt_bisect_limit_preserves_program_behavior`) proves the
/// bisected program still *runs* identically; this compile-only companion
/// proves the flag threads through a plain compile.
#[test]
fn opt_bisect_obj_compile_pass() {
    let dir = tempdir();
    let src = write_src(&dir, "hello.g", "fn main() {}");
    let out = dir.join("hello.o");
    let output = run_cli(&[
        "--emit=obj",
        "--backend=llvm",
        "--opt-bisect-limit=2",
        "-o",
        out.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    assert!(
        output.status.success(),
        "--opt-bisect-limit=2 --emit=obj must compile a valid program; exit={:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        out.exists(),
        "--opt-bisect-limit=2 --emit=obj must write the object"
    );
    assert!(
        std::fs::metadata(&out).unwrap().len() > 0,
        "--opt-bisect-limit=2 --emit=obj produced an empty object"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A malformed program under `--codegen-units=4` must be rejected (non-zero
/// exit), not silently accepted or crashed on: the honest compile-fail
/// companion for the CGU flag.
#[test]
fn codegen_units_malformed_program_compile_fail() {
    let dir = tempdir();
    let src = write_src(&dir, "bad.g", "fn main() {");
    let out = dir.join("bad.o");
    let output = run_cli(&[
        "--emit=obj",
        "--backend=llvm",
        "--codegen-units=4",
        "-o",
        out.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    assert!(
        !output.status.success(),
        "malformed program under --codegen-units=4 must be rejected; stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A malformed program under `--opt-bisect-limit=2` must be rejected
/// (non-zero exit): the honest compile-fail companion for the bisect flag.
#[test]
fn opt_bisect_malformed_program_compile_fail() {
    let dir = tempdir();
    let src = write_src(&dir, "bad.g", "fn main() {");
    let out = dir.join("bad.o");
    let output = run_cli(&[
        "--emit=obj",
        "--backend=llvm",
        "--opt-bisect-limit=2",
        "-o",
        out.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    assert!(
        !output.status.success(),
        "malformed program under --opt-bisect-limit=2 must be rejected; stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A valid program compiled with `--opt-level=2 --emit=obj` exits 0 and
/// writes a non-empty object (compile-only companion for the opt-level
/// flag; the MIR pass-plan end-to-end proof lives in
/// `crates/glyim-pipeline/tests/opt_level_plans.rs`).
#[test]
fn opt_level_obj_compile_pass() {
    let dir = tempdir();
    let src = write_src(&dir, "hello.g", "fn main() {}");
    let out = dir.join("hello.o");
    let output = run_cli(&[
        "--emit=obj",
        "--backend=llvm",
        "--opt-level=2",
        "-o",
        out.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    assert!(
        output.status.success(),
        "--opt-level=2 --emit=obj must compile a valid program; exit={:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        out.exists(),
        "--opt-level=2 --emit=obj must write the object"
    );
    assert!(
        std::fs::metadata(&out).unwrap().len() > 0,
        "--opt-level=2 --emit=obj produced an empty object"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A malformed program under `--opt-level=2` must be rejected (non-zero
/// exit): the honest compile-fail companion for the opt-level flag.
#[test]
fn opt_level_malformed_program_compile_fail() {
    let dir = tempdir();
    let src = write_src(&dir, "bad.g", "fn main() {");
    let out = dir.join("bad.o");
    let output = run_cli(&[
        "--emit=obj",
        "--backend=llvm",
        "--opt-level=2",
        "-o",
        out.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    assert!(
        !output.status.success(),
        "malformed program under --opt-level=2 must be rejected; stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--opt-level` is a `u8`: a non-numeric value must be rejected by the
/// argument parser (exit 2), never silently defaulted.
#[test]
fn opt_level_invalid_value_rejected() {
    let output = run_cli(&["--opt-level=notanumber", "input.g"]);
    assert!(
        !output.status.success(),
        "a non-numeric --opt-level must be rejected"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--opt-level"),
        "the rejection must name the flag; stderr: {stderr}"
    );
}

/// A malformed program under `--debug-info` must be rejected (non-zero
/// exit): the honest compile-fail companion for the debug-info flag.
#[test]
fn debug_info_malformed_program_compile_fail() {
    let dir = tempdir();
    let src = write_src(&dir, "bad.g", "fn main() {");
    let out = dir.join("bad.o");
    let output = run_cli(&[
        "--emit=obj",
        "--backend=llvm",
        "--debug-info",
        "-o",
        out.to_str().unwrap(),
        src.to_str().unwrap(),
    ]);
    assert!(
        !output.status.success(),
        "malformed program under --debug-info must be rejected; stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--debug-info` is a boolean flag: an explicit value must be rejected by
/// the argument parser (exit 2), never silently ignored.
#[test]
fn debug_info_flag_rejects_value() {
    let output = run_cli(&["--debug-info=true", "input.g"]);
    assert!(
        !output.status.success(),
        "--debug-info must not accept a value"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--debug-info"),
        "the rejection must name the flag; stderr: {stderr}"
    );
}
