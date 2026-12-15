// Run-pass rung (L3, GAM) for STD-CORE-PARSE: `str::parse::<i32>`
// returns the parsed values: 43 + 47 + 53 = 143.
//@ mode: run-pass
//@ expect-exit: 143
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-PARSE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a = "43".parse::<i32>().unwrap();
    let b = "47".parse::<i32>().unwrap();
    let c = "53".parse::<i32>().unwrap();
    a + b + c
}
