// Compile-pass companion for ADT equality: `Option<i32> == Option<i32>`
// typechecks today (enums are already accepted by the comparison gate), and
// the interpreter now has a structural `Aggregate` equality arm. This rung
// pins the front-end contract; the run-pass half is the struct fixture
// `swarm_al_adt_partial_eq.g` (an enum comparison has no LLVM aggregate
// lowering yet, so there is no two-backend run fixture).
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: LANG-SYN-OPERATORS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn main() -> i32 {
    let a = Some(1);
    let b = Some(1);
    if a == b { 42 } else { 1 }
}
