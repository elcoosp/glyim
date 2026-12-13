// CT-5 negative fixture (GAP-0012 closed): `to_string` on a concrete receiver
// with no real implementation is an honest error, not a silently-empty String.
// (The trait-generic `impl Display` case remains the documented §3.5.22 gap.)
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct S { v: i32 }
fn main() -> i32 {
    let t = true.to_string(); //~ ERROR no method `to_string` found
    let u = S { v: 1 }.to_string(); //~ ERROR no method `to_string` found
    0
}
