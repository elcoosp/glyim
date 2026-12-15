// Run-pass rung (L3) for LANG-SYN-EXTERN-BLOCK: a function declared
// in an `extern "C"` block is actually called at runtime. The target
// is the runtime's real `glyim_process_abort` symbol (same shape as
// run-pass/core/abort_stops.g), which aborts with exit code 101.
//@ mode: run-pass
//@ expect-exit: 101
//@ feature: LANG-SYN-EXTERN-BLOCK, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn boom() -> ! {
    extern "C" { fn glyim_process_abort() -> !; }
    unsafe { glyim_process_abort() }
}
fn main() -> i32 { boom() }
