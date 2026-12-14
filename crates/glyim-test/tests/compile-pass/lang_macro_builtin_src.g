// Source-location builtins `file!`, `line!` and `column!` expand to usable
// values at compile time.
//@ mode: compile-pass
//@ feature: LANG-MACRO-BUILTIN-SRC, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let f = file!();
    let l = line!();
    let c = column!();
    if l > 0 { 0 } else { 1 }
}
