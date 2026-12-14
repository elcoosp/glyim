// Token builtins `concat!` and `stringify!` expand to string literals.
//@ mode: compile-pass
//@ feature: LANG-MACRO-BUILTIN-STR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let s = concat!("a", "b");
    let t = stringify!(1 + 2);
    if s == "ab" { 0 } else { 1 }
}
