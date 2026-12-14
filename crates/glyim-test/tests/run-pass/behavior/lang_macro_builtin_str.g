// `concat!` joins its literal arguments at compile time.
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: LANG-MACRO-BUILTIN-STR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let s = concat!("a", "b");
    if s == "ab" { 0 } else { 1 }
}
