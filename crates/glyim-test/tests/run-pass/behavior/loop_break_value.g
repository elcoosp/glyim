// GAP-0007 minimized regression fixture: a plain `loop { break v }`
// (no async involved) used to segfault on the native LLVM backend —
// typeck typed the loop expression `!`, glyim-lower allocated the
// result place as never-typed, and LLVM stored the i32 break value
// through a null slot (`store i32 0, ptr null`), while the
// type-ignoring interpreter ran fine. Typeck now unifies the loop
// type from its break operands. Also covers the `let r = loop` shape
// and a guarded break in a second function.
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: LANG-SYN-LOOP-BREAK, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn count_to_three() -> i32 {
    let mut n = 0;
    let r = loop {
        n = n + 1;
        if n >= 3 { break n; }
    };
    r
}
fn main() -> i32 {
    let x = 2;
    let r = loop {
        match x {
            1 => break 10,
            _ => break 20,
        }
    };
    (r - 20) + (count_to_three() - 3)
}
