// `?` on `Some(4)` yields 4, then 5.
//@ mode: run-pass
//@ expect-exit: 5
//@ feature: LANG-ERR-TRY-OPTION, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn pick(o: Option<i32>) -> Option<i32> {
    let v = o?;
    Option::Some(v + 1)
}
fn main() -> i32 {
    match pick(Option::Some(4)) {
        Option::Some(x) => x,
        Option::None => 0,
    }
}
