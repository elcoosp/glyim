// CODEGEN-LLVM-EXEC evidence: the panic runtime (`glyim_panic`)
// links into the native executable and exits 101 with the message.
//@ mode: run-fail
//@ expect-exit: 101
//@ expect-stderr: thread 'main' panicked: link-boom
//@ compile-flags: --with-stdlib
//@ feature: CODEGEN-LLVM-EXEC, TOOL-TEST-RUN-FAIL
//@ backends: gam, llvm
fn main() -> i32 {
    let o: Option<i32> = None;
    o.expect("link-boom")
}
