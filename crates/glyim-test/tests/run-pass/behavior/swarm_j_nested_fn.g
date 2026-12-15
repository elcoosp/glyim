// LANG-SYN-NESTED-FN: a `fn` item inside a function body is a plain
// (non-capturing) item like in Rust: it can be recursive (`fib`), can
// call sibling nested items defined later in the same body (`get` calls
// `add`), and is callable from the enclosing body. Expected exit:
// fib(10) = 55; add(55, -13) = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-NESTED-FN, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    fn fib(n: i32) -> i32 {
        if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
    }
    fn get() -> i32 { add(fib(10), -13) }
    fn add(a: i32, b: i32) -> i32 { a + b }
    get()
}
