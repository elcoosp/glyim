//@ mode: compile-pass
//@ feature: LANG-SYN-LOOP-BREAK, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let mut i = 0;
    loop {
        if i == 3 { break; }
        i = i + 1;
    }
    i
}
