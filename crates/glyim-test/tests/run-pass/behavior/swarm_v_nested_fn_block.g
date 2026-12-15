// Nested fns are scoped to their innermost enclosing block: two sibling
// blocks each declare a same-named fn (each shadowed locally), and a fn
// nested in a block recurses. 20 + 22 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-NESTED-FN, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a = {
        fn value() -> i32 { 20 }
        value()
    };
    let b = {
        fn value() -> i32 { 22 }
        value()
    };
    let fib = {
        fn fib(n: i32) -> i32 {
            if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
        }
        fib(0)
    };
    a + b + fib
}
