// Compile-fail rung (L2) for COMPILER-PROC-MACRO-ABI: the proc macro hands
// back a token whose `kind` is outside the compiler's kind space. The ABI
// boundary must treat the cdylib's word as untrusted: the decoder maps the
// unknown kind to `SyntaxKind::Error`, and the expander rejects the output
// with C0001 instead of letting the parser silently accept an error token
// nobody reported. Building the dep cdylib needs the real LLVM backend,
// hence `needs-llvm`.
//@ mode: compile-fail
//@ compile-flags: --proc-macro-deps swarm_pm_abi_bad_kind.g.inc
//@ needs-llvm
//@ expect-error-code: C0001
//@ feature: COMPILER-PROC-MACRO-ABI, TOOL-TEST-COMPILE-FAIL
//@ backends: gam, llvm
fn main() -> i32 { mk!(x) } //~ ERROR proc macro 'mk' returned an invalid token at index 0
    //~| ERROR unresolved name `mk`
    //~| ERROR unresolved name `x`
