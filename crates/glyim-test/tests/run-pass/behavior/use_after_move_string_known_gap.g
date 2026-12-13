// Strict-xfail witness for GAP-0013 (found 2026-12-13 while testing
// String concatenation): using a `String` after it was moved compiles
// without any diagnostic. `_b` takes ownership of `a`, then `a.len()`
// reads the moved-from value: the GAM value model silently returns the
// copied contents (exit 2), while the native backend reads freed /
// moved-out storage (use-after-move). Move analysis should reject the
// second use ("value used after move").
//
// While GAP-0013 is open this fixture pins the silent outcome (exit 2);
// when move analysis rejects the program it becomes a compile error and
// this fixture FAILS with `known-gap GAP-0013 closed` (strict xfail) —
// retire it and migrate to a compile-fail fixture in the same change.
//
// Root-cause note (2026-12-13): move analysis now checks terminator uses
// and keeps order-sensitive summaries, but this witness is still masked:
// lowering resolves the later `a.len()` read through the `_b` copy temp
// (`$4 = Move($1)` then reads `$4`), so the MIR never reads the moved
// local directly. The remaining hole is that temp-copy aliasing in
// lowering (cf. the match_ref_* fixtures), tracked here.
//@ mode: run-pass
//@ expect-exit: 2
//@ compile-flags: --with-stdlib
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-RUN-PASS
//@ backends: gam
//@ known-gap: GAP-0013
fn main() -> i32 {
    let a = String::from("ab");
    let _b = a;
    a.len() as i32
}
