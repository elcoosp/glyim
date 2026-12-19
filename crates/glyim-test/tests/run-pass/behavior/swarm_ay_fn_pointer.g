// Function-pointer types are first-class values: a `fn(i32, i32) -> i32`
// binding passes through a parameter and is called indirectly.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-TY-FN-PTR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn add(a: i32, b: i32) -> i32 { a + b }
fn apply(f: fn(i32, i32) -> i32, a: i32, b: i32) -> i32 { f(a, b) }
fn main() -> i32 {
    let f: fn(i32, i32) -> i32 = add;
    apply(f, 20, 22)
}
