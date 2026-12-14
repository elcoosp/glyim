// `?` on `Option` is accepted where the enclosing function returns
// `Option`, propagating `None` and unwrapping `Some`.
//@ mode: compile-pass
//@ feature: LANG-ERR-TRY-OPTION, TOOL-TEST-COMPILE-PASS
//@ backends: gam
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
