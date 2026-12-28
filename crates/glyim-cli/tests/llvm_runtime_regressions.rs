//! Native-executable regressions for two LLVM miscompiles found by the
//! competitor benchmark: a no-stdlib `String::push_str` loop (stack
//! corruption from a zero-byte `String` layout) and a generic function with
//! a trait bound (missing auto-borrow on the trait method receiver).

use std::process::Command;

fn tempdir(tag: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "glyim_llvm_runtime_regressions_{tag}_{}_{}",
        std::process::id(),
        n
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn compile_and_run(tag: &str, source: &str) -> i32 {
    let dir = tempdir(tag);
    let src = dir.join("program.g");
    std::fs::write(&src, source).unwrap();
    let out = dir.join("program_bin");
    let compile = Command::new(env!("CARGO_BIN_EXE_glyim-cli"))
        .args([
            src.to_str().unwrap(),
            "--emit=exec",
            "-O2",
            "-o",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("spawn glyim-cli");
    assert!(
        compile.status.success(),
        "compile failed for {tag}; stderr:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&out).output().expect("run produced binary");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        run.status.code().is_some(),
        "produced binary crashed with signal for {tag}"
    );
    run.status.code().unwrap()
}

#[test]
fn string_push_str_loop_without_stdlib_runs() {
    let source = r#"
fn main() -> i32 {
    let mut s = String::new();
    let mut i = 0i32;
    while i < 100 {
        s.push_str("abcdefghij");
        i = i + 1;
    }
    if s.len() == 1000 { 0 } else { 1 }
}
"#;
    assert_eq!(compile_and_run("push_str", source), 0);
}

#[test]
fn generic_trait_bound_method_call_runs() {
    let source = r"
trait Compute {
    fn compute(&self, x: i32) -> i32;
}
struct Adder { k: i32 }
impl Compute for Adder {
    fn compute(&self, x: i32) -> i32 { x + self.k }
}
fn run<C: Compute>(c: C, n: i32) -> i32 {
    let mut i = 0i32;
    let mut sum = 0i32;
    while i < n {
        sum = sum + c.compute(i);
        i = i + 1;
    }
    sum
}
fn main() -> i32 {
    let a = Adder { k: 7 };
    run(a, 100) % 100
}
";
    assert_eq!(compile_and_run("generic_trait", source), 50);
}
