//! Compile-time regression witnesses for the competitor benchmark's sieve
//! case. A large array literal (`[1u8; N]`) used to be stored as an SSA
//! aggregate value (one `insertvalue` chain, then a single huge `store`),
//! which LLVM's `SelectionDAG` folded quadratically: N = 8000 took ~20 s just
//! to emit an object in a dev build. Initializing the local from a private
//! constant global via `memcpy` keeps the compile linear.

use std::process::Command;
use std::time::{Duration, Instant};

fn tempdir(tag: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "glyim_compile_time_regressions_{tag}_{}_{}",
        std::process::id(),
        n
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// The sieve case from `perf/competitor/cases/sieve.g` scaled to `n` and
/// reduced to its observable answer (`count % 100`).
fn sieve_source(n: usize) -> String {
    format!(
        r"fn main() -> i32 {{
    let n = {n}usize;
    let mut sieve: [u8; {n}] = [1u8; {n}];
    sieve[0] = 0;
    sieve[1] = 0;
    let mut i = 2usize;
    while i * i < n {{
        if sieve[i] == 1 {{
            let mut j = i * i;
            while j < n {{
                sieve[j] = 0;
                j = j + i;
            }}
        }}
        i = i + 1;
    }}
    let mut count = 0i32;
    let mut k = 0usize;
    while k < n {{
        if sieve[k] == 1 {{ count = count + 1; }}
        k = k + 1;
    }}
    count % 100
}}
"
    )
}

#[test]
fn large_array_literal_compiles_within_budget() {
    let dir = tempdir("large_array");
    let n = 8000;
    let src = dir.join("large_array.g");
    std::fs::write(
        &src,
        format!("fn main() -> i32 {{ let a: [u8; {n}] = [1u8; {n}]; a[0] as i32 }}\n"),
    )
    .unwrap();
    let obj = dir.join("large_array.o");
    let start = Instant::now();
    let out = Command::new(env!("CARGO_BIN_EXE_glyim-cli"))
        .env("GLYIM_CACHE_DIR", dir.join("cache"))
        .args([
            src.to_str().unwrap(),
            "--emit=obj",
            "-O2",
            "-o",
            obj.to_str().unwrap(),
        ])
        .output()
        .expect("spawn glyim-cli");
    let elapsed = start.elapsed();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "compiling the {n}-element array literal failed; stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "compiling a {n}-element array literal took {elapsed:?}, expected < 10 s \
         (quadratic aggregate-store codegen regression?)"
    );
}

#[test]
fn sieve_program_runs_with_reference_answer() {
    let dir = tempdir("sieve");
    let src = dir.join("sieve.g");
    std::fs::write(&src, sieve_source(5000)).unwrap();
    let bin = dir.join("sieve_bin");
    let compile = Command::new(env!("CARGO_BIN_EXE_glyim-cli"))
        .env("GLYIM_CACHE_DIR", dir.join("cache"))
        .args([
            src.to_str().unwrap(),
            "--emit=exec",
            "-O2",
            "-o",
            bin.to_str().unwrap(),
        ])
        .output()
        .expect("spawn glyim-cli");
    assert!(
        compile.status.success(),
        "sieve compile failed; stderr:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin).output().expect("run produced binary");
    let _ = std::fs::remove_dir_all(&dir);
    // There are 669 primes below 5000; 669 % 100 == 69.
    assert_eq!(run.status.code(), Some(69));
}
