// Writes through an overloaded `DerefMut` must call `DerefMut::deref_mut`
// so `*w = v` / `*w += 1` mutate the pointee rather than a temporary copy.
//@ mode: run-pass
//@ compile-flags: --with-stdlib
//@ expect-exit: 42
//@ feature: STD-CORE-OPS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Wrapper {
    value: i32,
}

impl Deref for Wrapper {
    type Target = i32;
    fn deref(&self) -> &i32 { &self.value }
}

impl DerefMut for Wrapper {
    fn deref_mut(&mut self) -> &mut i32 { &mut self.value }
}

fn main() -> i32 {
    let mut w = Wrapper { value: 19 };
    *w = 40;
    *w += 1;
    *w + 1
}
