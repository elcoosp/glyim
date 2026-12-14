// GAP-0017 witness: a fat `&str` literal stored into an ADT `String`
// struct field reads back with a garbage length word on LLVM (GAM's
// value model masks it). Pinned behaviour: len == 8 on GAM; the
// native side diverges until struct-literal field coercion
// normalizes fat→ADT String values.
//@ mode: run-pass
//@ expect-exit: 8
//@ known-gap-backend-divergence: GAP-0017
//@ compile-flags: --with-stdlib
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-RUN-PASS
//@ backends: gam
struct P { class: String }
fn main() -> i32 {
    let p = P { class: "greeting" };
    p.class.len() as i32
}
