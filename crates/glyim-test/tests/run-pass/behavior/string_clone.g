// LANG-BUILTIN-STRING runtime fixture: cloning an owned String yields an
// equal, independent copy (clone of an owned String is its registered
// `to_string` copy builtin). Exit 10 = 5 + 5.
//@ mode: run-pass
//@ expect-exit: 10
//@ compile-flags: --with-stdlib
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let s = String::from("hello");
    let t = s.clone();
    (s.len() + t.len()) as i32
}
