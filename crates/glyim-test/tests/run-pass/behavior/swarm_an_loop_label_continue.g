// Labeled `loop` with `continue 'outer` and `break 'outer <value>`:
// n counts up to 42, skipping nothing but re-entering through the label
// each iteration, and the loop's value is n itself.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-LOOP-BREAK, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut n = 0;
    let v = 'outer: loop {
        n = n + 1;
        if n < 42 {
            continue 'outer;
        }
        break 'outer n;
    };
    v
}
