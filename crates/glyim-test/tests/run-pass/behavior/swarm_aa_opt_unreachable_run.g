// COMPILER-OPT-UNREACHABLE-ELIM runtime witness: every helper below carries
// dead statements that the MIR unreachable-block elimination pass must delete
// without perturbing the live path. The shapes are code after `return`, after
// `break`, after `continue`, after a diverging call, after a `loop` with no
// break, and a constant-false branch. Nothing unreachable is ever executed, so
// main terminates and returns a deterministic i32.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-OPT-UNREACHABLE-ELIM, TOOL-TEST-RUN-PASS
//@ backends: gam

fn stop() -> ! {
    loop {}
}

// Dead code after `return`.
fn after_return(x: i32) -> i32 {
    if x > 0 {
        return x;
        x + 100;
    }
    x - 1
}

// Dead code after `break`.
fn after_break() -> i32 {
    let mut i = 0;
    loop {
        i = i + 1;
        if i > 3 {
            break;
            i = i + 100;
        }
    }
    i
}

// Dead code after `continue`.
fn after_continue() -> i32 {
    let mut i = 0;
    let mut sum = 0;
    while i < 4 {
        i = i + 1;
        if i == 2 {
            continue;
            sum = sum + 100;
        }
        sum = sum + i;
    }
    sum
}

// Dead code after a diverging call.
fn after_diverge() -> i32 {
    stop();
    99
}

// A `loop` with no `break` is itself diverging.
fn spin_forever() -> ! {
    let mut i = 0;
    loop {
        i = i + 1;
    }
}

// Dead code after a call to a provably-diverging function.
fn after_spin() -> i32 {
    spin_forever();
    7
}

fn main() -> i32 {
    let mut acc = 0;
    acc = acc + after_return(10); // 10
    acc = acc + after_break(); // +4  = 14
    acc = acc + after_continue(); // +8  = 22
    // Constant-false branch: the whole block is unreachable.
    if false {
        acc = acc + 1000;
        acc = acc + after_diverge();
        acc = acc + after_spin();
    }
    // Dead code after `return` in main itself.
    if acc > 100 {
        return 0;
        acc = acc + 500;
    }
    acc + 20 // 42
}
