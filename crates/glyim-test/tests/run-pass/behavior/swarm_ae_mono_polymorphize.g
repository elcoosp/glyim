// COMPILER-MONO-POLYMORPHIZE: `Holder<T>` stores no `T` (its only field is
// i32), so polymorphization gives the i32 and bool instantiations the same
// canonical placeholder layout and shares the monomorphized `get` body; the
// values still read back correctly (21 + 21).
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: -A unused_generics
//@ feature: COMPILER-MONO-POLYMORPHIZE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Holder<T> { v: i32 }
impl<T> Holder<T> { fn get(&self) -> i32 { self.v } }
fn main() -> i32 { Holder::<i32> { v: 21 }.get() + Holder::<bool> { v: 21 }.get() }
