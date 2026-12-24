//! End-to-end proof for the M0.6 metrics ratchet: drives the real
//! `glyim-metrics` binary against a synthetic tree and the committed
//! `metrics/baseline.json` format. `cli_synthetic_baseline` writes a
//! baseline via `--write` and asserts the clean tree passes `--check`;
//! the regression tests edit the tree so a metric moves the wrong way and
//! assert `--check` exits non-zero naming the regressed metric.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_glyim-metrics")
}

/// A fresh synthetic project root with a single clean source file.
fn synthetic_tree() -> (PathBuf, PathBuf) {
    let serial = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "glyim-metrics-cli-test-{}-{serial}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).expect("create synthetic tree");
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"fake\"\n").expect("manifest");
    std::fs::write(
        root.join("src/lib.rs"),
        "/// Doc.\npub fn a() -> u8 { 1 }\n",
    )
    .expect("source");
    let baseline = root.join("baseline.json");
    (root, baseline)
}

fn run(root: &Path, baseline: &Path, write: bool) -> Output {
    let mut cmd = Command::new(bin());
    cmd.arg(root);
    if write {
        cmd.arg("--write").arg(baseline);
    } else {
        cmd.arg("--check").arg(baseline);
    }
    cmd.output().expect("spawn glyim-metrics")
}

fn write_baseline(root: &Path, baseline: &Path) {
    let out = run(root, baseline, true);
    assert!(
        out.status.success(),
        "`--write` must succeed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(baseline.is_file(), "baseline must be written");
}

#[test]
fn cli_write_then_check_roundtrips() {
    let (root, baseline) = synthetic_tree();
    let written = run(&root, &baseline, true);
    assert!(written.status.success());
    assert!(
        String::from_utf8_lossy(&written.stdout).starts_with("wrote "),
        "stdout: {}",
        String::from_utf8_lossy(&written.stdout)
    );

    let checked = run(&root, &baseline, false);
    assert!(
        checked.status.success(),
        "clean tree must pass the ratchet: {}",
        String::from_utf8_lossy(&checked.stderr)
    );
    assert!(
        String::from_utf8_lossy(&checked.stdout).starts_with("ratchet OK"),
        "stdout: {}",
        String::from_utf8_lossy(&checked.stdout)
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cli_check_accepts_a_clean_tree() {
    let (root, baseline) = synthetic_tree();
    write_baseline(&root, &baseline);
    let checked = run(&root, &baseline, false);
    assert!(checked.status.success());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cli_check_rejects_an_inline_allow_regression() {
    let (root, baseline) = synthetic_tree();
    write_baseline(&root, &baseline);
    std::fs::write(
        root.join("src/lib.rs"),
        "/// Doc.\npub fn a() -> u8 { 1 }\n#[allow(dead_code)]\nfn b() {}\n",
    )
    .expect("add an inline allow");
    let checked = run(&root, &baseline, false);
    assert!(
        !checked.status.success(),
        "an inline allow must fail the ratchet"
    );
    let stderr = String::from_utf8_lossy(&checked.stderr);
    assert!(
        stderr.contains("inline_allows"),
        "the failure must name the regressed metric, got: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cli_check_rejects_an_unwrap_regression() {
    let (root, baseline) = synthetic_tree();
    write_baseline(&root, &baseline);
    std::fs::write(
        root.join("src/lib.rs"),
        "/// Doc.\npub fn a(x: Option<u8>) -> u8 { x.unwrap() }\n",
    )
    .expect("add an unwrap");
    let checked = run(&root, &baseline, false);
    assert!(!checked.status.success(), "an unwrap must fail the ratchet");
    let stderr = String::from_utf8_lossy(&checked.stderr);
    assert!(
        stderr.contains("unwrap_count"),
        "the failure must name the regressed metric, got: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cli_unknown_flag_fails_with_help_text() {
    let out = Command::new(bin())
        .arg("--wat")
        .output()
        .expect("spawn glyim-metrics");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unknown flag"),
        "stderr must explain the flag: {stderr}"
    );
    assert!(
        stderr.contains("help:"),
        "stderr must render the typed help text: {stderr}"
    );
}
