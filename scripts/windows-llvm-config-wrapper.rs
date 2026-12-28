// Minimal Windows `llvm-config` shim for the RG-19 platform-matrix job.
//
// LLVM 23's Windows release archive emits broken `--system-libs` entries
// (llvm/llvm-project#240026): an absolute build-machine path to
// `zstd_static.lib` plus the mangled names `zs.lib` / `xml2s.lib`. The job
// extracts the archive, renames the real `llvm-config.exe` to
// `llvm-config-real.exe`, builds this shim into its place, and puts a
// locally built `zstd_static.lib` next to the LLVM libraries.
//
// Every invocation other than `--system-libs` is forwarded verbatim; a
// `--system-libs` answer keeps only the plain Windows SDK library names and
// adds the locally built `zlib.lib` and `zstd_static.lib` (which sit in the
// `--libdir` search path llvm-sys already adds).
//
// Build (in the job): `rustc -O scripts/windows-llvm-config-wrapper.rs -o
// <llvm-prefix>\bin\llvm-config.exe`.

use std::env;
use std::process::{Command, ExitCode};

fn filter_system_libs(stdout: &str) -> String {
    let mut names: Vec<&str> = stdout
        .split_whitespace()
        .filter(|token| {
            let lower = token.to_ascii_lowercase();
            let is_plain_win_sdk = lower.ends_with(".lib")
                && !token.contains('/')
                && !token.contains('\\')
                && !token.contains(':');
            is_plain_win_sdk && lower != "zs.lib" && lower != "xml2s.lib"
        })
        .collect();
    names.push("zlib.lib");
    names.push("zstd_static.lib");
    names.join(" ")
}

fn main() -> ExitCode {
    let exe = match env::current_exe() {
        Ok(exe) => exe,
        Err(err) => {
            eprintln!("llvm-config shim: cannot resolve own path: {err}");
            return ExitCode::from(1);
        }
    };
    let real = exe.with_file_name("llvm-config-real.exe");
    let args: Vec<String> = env::args().skip(1).collect();
    let system_libs = args.iter().any(|arg| arg == "--system-libs");
    let output = match Command::new(&real).args(&args).output() {
        Ok(output) => output,
        Err(err) => {
            eprintln!("llvm-config shim: cannot run {}: {err}", real.display());
            return ExitCode::from(1);
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    if system_libs && output.status.success() {
        println!("{}", filter_system_libs(&stdout));
    } else {
        print!("{stdout}");
    }
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    match output.status.code() {
        Some(code) if (0..=255).contains(&code) => ExitCode::from(code as u8),
        _ => ExitCode::from(1),
    }
}
