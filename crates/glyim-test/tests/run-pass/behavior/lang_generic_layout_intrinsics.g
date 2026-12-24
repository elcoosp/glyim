// `mem::size_of::<T>()` inside a generic body must fold against the
// instantiated type after monomorphization — the stub body left it
// uninitialized in native codegen.
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: STD-CORE-MEM, COMPILER-MONO-MONOMORPHIZE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn measure<T>() -> usize {
    mem::size_of::<T>()
}
fn main() -> i32 {
    let sz = measure::<i32>();
    if sz == 4usize { 42 } else { 1 }
}
