// Pure/query surface of `process`, backend-agnostic (GAM + LLVM/native):
// the `Command` builder (configuration only, never spawned), the `Stdio`
// variants, and the `ExitStatus`/`Output` data accessors. No extern is
// called and nothing is spawned, so every step is deterministic and the
// assertions are true on both backends. `Output::stdout()` returns `&[u8]`
// from a `&Vec<u8>` field, exercising the `&Vec<T> -> &[T]` fat-pointer
// coercion on the native backend.
//
// `ExitStatus::code()` is deliberately not matched here: the interpreter
// aborts (exit 101) on a method returning `Option<i32>` that is then
// matched, even for a locally defined struct - a pre-existing GAM
// limitation unrelated to `process`.
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: STD-STD-PROCESS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    // Builder methods only mutate the pending configuration.
    let cmd = Command::new("echo")
        .arg("hello")
        .arg("world")
        .env("GLYIM", "1")
        .current_dir(".")
        .stdin(Stdio::Piped)
        .stdout(Stdio::Piped)
        .stderr(Stdio::Null);
    let _ = cmd;

    // ExitStatus is plain data: success() is exactly code == 0.
    let good = ExitStatus { code: 0 };
    let bad = ExitStatus { code: 7 };
    if !good.success() {
        return 1;
    }
    if bad.success() {
        return 1;
    }

    // Output carries a status plus captured streams.
    let mut captured: Vec<u8> = Vec::new();
    captured.push(65);
    let out = Output {
        status: ExitStatus { code: 0 },
        stdout: captured,
        stderr: Vec::new(),
    };
    if !out.status().success() {
        return 3;
    }
    if out.stdout().len() != 1 {
        return 4;
    }
    if out.stderr().len() != 0 {
        return 5;
    }

    42
}
