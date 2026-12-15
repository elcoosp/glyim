// Run-pass rung (L3, GAM) for LANG-SCOPE-SHADOWING: inner-block
// shadow bindings do not leak into the enclosing scope.
// x(11) + y(20) + z(15) = 46; the doubly-nested x = 99 must not escape.
//@ mode: run-pass
//@ expect-exit: 46
//@ feature: LANG-SCOPE-SHADOWING, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let x = 11;
    let y = { let x = 20; x };
    let z = {
        let x = 15;
        { let x = 99; }
        x
    };
    x + y + z
}
