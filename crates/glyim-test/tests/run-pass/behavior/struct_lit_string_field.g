// Regression (GAP-0017 closed): a fat `&str` literal stored into an
// ADT `String` struct field reads back correctly on both backends.
// Struct-literal field coercion normalizes fat→ADT String values
// (their layouts differ: 16-byte {ptr, len} vs 24-byte {[3 x i64]}).
//@ mode: run-pass
//@ expect-exit: 8
//@ compile-flags: --with-stdlib
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct P { class: String }
fn main() -> i32 {
    let p = P { class: "greeting" };
    p.class.len() as i32
}
