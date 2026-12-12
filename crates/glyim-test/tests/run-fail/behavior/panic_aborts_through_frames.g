// ADR-0005 regression fixture (was the GAP-0003 strict-xfail witness
// `panic_no_unwind_exit_101_known_gap.g`): panic = abort, across
// frames. `boom` panics inside `outer`, which owns a `Guard`; with
// abort semantics the panic exits 101 immediately — `glyim_panic`
// never unwinds into `outer`'s frame, so `Guard::drop` does not run
// and `DROPS` stays `0` (read into a local before the panicking call
// and printed; exit code `101`). If unwinding is ever implemented
// under a superseding ADR, this fixture must flip with it (DROPS=1).
//@ mode: run-fail
//@ expect-exit: 101
//@ expect-stdout: DROPS=0
//@ compile-flags: --with-stdlib
//@ feature: LANG-UNWIND-CLEANUP, STD-CORE-OPS, STD-CORE-PANIC, TOOL-TEST-RUN-FAIL
//@ backends: gam, llvm
static mut DROPS: i32 = 0;

struct Guard {}

impl Drop for Guard {
    fn drop(&mut self) { unsafe { DROPS = DROPS + 1; } }
}

// Callee that panics. The panic must exit the process directly
// (ADR-0005 abort); `outer`'s `_g` destructor is never reached.
fn boom() -> i32 { panic!("boom") }

fn outer() -> i32 {
    let _g = Guard {};
    boom()
}

fn main() -> i32 {
    // Read the counter into a local BEFORE the panicking call so the
    // printed value reflects the pre-panic state (`DROPS=0`).
    let observed: i32 = unsafe { DROPS };
    println!("DROPS={}", observed);
    outer();
    0
}
