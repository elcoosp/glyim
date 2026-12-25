// RG-21 stdlib item coverage: std::process public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-PROCESS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_child(_c: Child) {}
fn probe_child_stderr(_c: ChildStderr) {}
fn probe_child_stdin(_c: ChildStdin) {}
fn probe_child_stdout(_c: ChildStdout) {}
fn probe_exit() -> ! { exit(0) }
fn main() -> i32 {
    0
}
