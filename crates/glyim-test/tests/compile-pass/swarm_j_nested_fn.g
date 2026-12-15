// LANG-SYN-NESTED-FN: nested `fn` items (recursive, sibling-calling)
// type-check and lower through the object-emission pipeline.
//@ mode: compile-pass
//@ feature: LANG-SYN-NESTED-FN, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    fn fib(n: i32) -> i32 {
        if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
    }
    fn get() -> i32 { add(fib(10), -13) }
    fn add(a: i32, b: i32) -> i32 { a + b }
    get()
}
