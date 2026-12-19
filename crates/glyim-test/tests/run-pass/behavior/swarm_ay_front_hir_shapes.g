// HIR shapes in one program: struct update, by-value array `for`, `while`,
// a typed closure and a match guard destructuring a struct pattern.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-FRONT-HIR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct P { x: i32, y: i32 }
fn main() -> i32 {
    let base = P { x: 10, y: 20 };
    let p = P { x: 12, ..base };
    let xs = [1, 2, 3];
    let mut sum = 0;
    for v in xs { sum = sum + v; }
    let mut i = 0;
    while i < 3 { i = i + 1; }
    let f = |a: i32| -> i32 { a + 1 };
    match p { P { x, y } if x + y == 32 => f(x) + 29 + sum - 6, _ => 0 }
}
