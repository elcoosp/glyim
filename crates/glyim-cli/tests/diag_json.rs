//! `--error-format=json` end-to-end: a malformed program must exit 1 and
//! emit one parseable JSON diagnostic object per line on stdout, each
//! carrying a `code` (the `TOOL-CLI-DIAG-JSON` contract). Drives the real
//! `glyim-cli` binary like `emit_modes.rs` does.

use std::io::Write;
use std::process::Command;

#[test]
fn error_format_json_emits_parseable_json_diagnostics() {
    let dir = std::env::temp_dir().join(format!(
        "glyim_diag_json_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let src = dir.join("bad.g");
    let mut f = std::fs::File::create(&src).expect("source file");
    writeln!(f, "fn main() {{{{").expect("write source");
    drop(f);

    let output = Command::new(env!("CARGO_BIN_EXE_glyim-cli"))
        .args(["--error-format=json", src.to_str().expect("utf8 path")])
        .output()
        .expect("spawn glyim-cli");
    assert!(
        !output.status.success(),
        "malformed program must fail; stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut records = 0_usize;
    for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
        let value: serde_json::Value =
            serde_json::from_str(line).unwrap_or_else(|e| panic!("line is not JSON ({e}): {line}"));
        let code = value
            .get("code")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("JSON diagnostic without a string code: {line}"));
        assert!(
            !code.is_empty(),
            "diagnostic code must be non-empty: {line}"
        );
        records += 1;
    }
    assert!(
        records >= 1,
        "expected JSON diagnostics on stdout: {stdout}"
    );
}

/// Compile-pass companion: a *valid* program under `--error-format=json`
/// exits 0 (and, having no diagnostics, prints no JSON records). This is
/// the positive half of the `TOOL-CLI-DIAG-JSON` contract; the test above
/// is the negative (compile-fail) half.
#[test]
fn error_format_json_valid_program_exits_zero() {
    let dir = std::env::temp_dir().join(format!(
        "glyim_diag_json_ok_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let src = dir.join("ok.g");
    let mut f = std::fs::File::create(&src).expect("source file");
    writeln!(f, "fn main() {{}}").expect("write source");
    drop(f);

    let output = Command::new(env!("CARGO_BIN_EXE_glyim-cli"))
        .args(["--error-format=json", src.to_str().expect("utf8 path")])
        .output()
        .expect("spawn glyim-cli");
    assert!(
        output.status.success(),
        "valid program under --error-format=json must exit 0; exit={:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let _ = std::fs::remove_dir_all(&dir);
}
