//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: COMPILER-OPT-UNREACHABLE-ELIM, TOOL-TEST-COMPILE-FAIL
//@ backends: gam

// Unreachable-code shapes for the MIR unreachable-block elimination pass:
// statements after `return`, after `break`, after a diverging call, and a
// branch guarded by the constant `false`. The `bad` binding is the one
// genuine type error.

fn stop() -> ! {
    loop {}
}

fn after_return(x: i32) -> i32 {
    if x > 0 {
        return x;
        x + 1;
    }
    x - 1
}

fn count_to_break() -> i32 {
    let mut i = 0;
    loop {
        i = i + 1;
        if i > 2 {
            break;
            i = i + 100;
        }
    }
    i
}

fn after_diverge() -> i32 {
    stop();
    42
}

fn main() -> i32 {
    let mut acc = count_to_break();
    acc = acc + after_return(2);
    if false {
        acc = acc + 1000;
        acc = acc + after_diverge();
    }
    let bad: bool = acc; //~ ERROR mismatched types
    if bad {
        acc = acc + 1;
    }
    acc
}
