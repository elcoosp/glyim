//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-OPT-CFG-SIMPLIFY, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() -> i32 {
    let mut i = 0;
    let mut acc = 0;
    loop {
        i = i + 1;
        if i > 3 {
            break;
        }
        if true {
            if false {
                acc = acc + 100;
            } else {
                continue;
            }
        } else {
            acc = acc + 1000;
        }
        acc = acc + i;
    }
    if false {
        return 1;
    }
    let bad: bool = acc; //~ ERROR mismatched types
    if bad {
        acc
    } else {
        0
    }
}
