// `mem::size_of` / `align_of` inside a generic body: lowering cannot fold the
// intrinsic while the type is the rigid `Param(T)`, so the call survives to
// mono and the interpreter evaluates it against the instantiated type.
// Before the fix this returned 0 for every instantiation.
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 16
//@ feature: COMPILER-INTERP-CONST-EVAL, TOOL-TEST-RUN-PASS
//@ backends: gam
fn sz<T>(_x: T) -> i32 {
    mem::size_of::<T>() as i32
}

fn al<T>(_x: T) -> i32 {
    mem::align_of::<T>() as i32
}

fn main() -> i32 {
    // i32 is 4 bytes / 4-aligned; a two-field i32 struct is 8 / 4.
    sz(5i32) + al(5i32) + sz((1i32, 2i32))
}
