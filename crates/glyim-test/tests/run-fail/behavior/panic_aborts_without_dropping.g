// ADR-0005 regression fixture (was the GAP-0002 strict-xfail witness
// `seh_cleanup_edges_unreachable_known_gap.g`): panic = abort. When
// the program panics, the process exits 101 WITHOUT running
// destructors — no cleanup edges exist by design (ADR-0005 accepted
// 2026-12-12; the dead SEH machinery deletion is GAP-0011). A `Pair`
// with a `Drop` impl is in scope when `panic!` fires; its destructor
// must NOT run, so `DROPS` stays `0` (printed before the panic) and
// the exit code is `101`. If unwinding is ever implemented under a
// superseding ADR, this fixture must flip with it.
//@ mode: run-fail
//@ expect-exit: 101
//@ expect-stdout: DROPS=0
//@ compile-flags: --with-stdlib
//@ feature: LANG-UNWIND-CLEANUP, STD-CORE-OPS, STD-CORE-PANIC, STD-STD-IO, RUNTIME-FFI-IO, TOOL-TEST-RUN-FAIL
//@ backends: gam, llvm
static mut DROPS: i32 = 0;

struct Pair { a: i32, b: i32 }

impl Drop for Pair {
    fn drop(&mut self) { unsafe { DROPS = DROPS + 1; } }
}

fn main() -> i32 {
    let _p = Pair { a: 1, b: 2 };
    // ADR-0005: the panic path exits 101 without running `_p`'s
    // destructor. Reading the counter into a local before the panic
    // pins the value the run path actually observed; the `println!`
    // then surfaces it for the stdout matcher.
    let observed: i32 = unsafe { DROPS };
    println!("DROPS={}", observed);
    panic!("boom")
}
