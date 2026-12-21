// RUNTIME-FFI-CONDVAR backend-agnostic run-pass witness (GAM + LLVM/native).
//
// Intent: declare the condition-variable FFI surface with the same raw
// extern "C" signatures as the compile-pass companion
// (swarm_u_runtime_condvar.g), allocate a condvar with
// `glyim_condvar_new`, and exercise the non-blocking notify calls on the
// resulting handle on BOTH backends.
//
// Why this fixture exists alongside swarm_ab_runtime_condvar_run.g: that
// GAM-only witness pins the interpreter's documented fidelity gap -- an
// unmodeled extern evaluates to zero, so it asserts handle == 0 and every
// notify result == 0. That assertion legitimately differs natively: the
// real glyim-runtime allocates a fresh (nonzero-id) condvar and notify
// returns its real success code. This fixture therefore asserts only
// facts that are true on BOTH backends:
//   * `glyim_condvar_new` returns a handle and control flows onward. The
//     handle value itself is deliberately NOT asserted: it is 0 on GAM
//     (unmodeled zero-substitution) and a real allocated id on LLVM.
//   * `glyim_condvar_notify_one` / `glyim_condvar_notify_all` return on
//     both backends for that freshly allocated handle and report success
//     (0): natively 0 is the runtime's success code for a valid id, and
//     on GAM the unmodeled call evaluates to 0. Reaching the line after
//     each call is itself the backend-true "notify returns" fact.
//   * `glyim_condvar_wait` is deliberately NOT declared or called: with
//     no waiter thread it would block forever natively, while merely
//     returning 0 on GAM, so it has no backend-true non-blocking fact.
//
// Exits 42 iff every backend-true fact above holds; codes 1/2 identify
// which notify call disagreed.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: RUNTIME-FFI-CONDVAR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
extern "C" {
    fn glyim_condvar_new() -> usize;
    fn glyim_condvar_notify_one(id: usize) -> i32;
    fn glyim_condvar_notify_all(id: usize) -> i32;
}

fn main() -> i32 {
    // Handle value differs by backend (0 on GAM, real id on LLVM);
    // intentionally not asserted -- only that new returns and the
    // handle can be handed to notify below.
    let id: usize = unsafe { glyim_condvar_new() };
    let one: i32 = unsafe { glyim_condvar_notify_one(id) };
    if one != 0 { return 1; }
    let all: i32 = unsafe { glyim_condvar_notify_all(id) };
    if all != 0 { return 2; }
    42
}
