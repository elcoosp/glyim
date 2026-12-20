// COMPILER-INCR-FINGERPRINT witness: a multi-item crate where every item but
// one is valid. The item-tree fingerprint is computed over signature-only
// content, so the valid items (the struct and the summing function) must keep
// their fingerprints stable while the single invalid item is the only source
// of diagnostics. The borrow conflict below is local to `broken`; it must not
// poison the diagnostics of the other items.
//@ mode: compile-fail
//@ expect-error-code: B0001
//@ feature: COMPILER-INCR-FINGERPRINT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Pair { left: i32, right: i32 }

fn sum(p: Pair) -> i32 { p.left + p.right }

fn broken() -> i32 {
    let mut x = 1;
    let a = &mut x;
    let b = &mut x; //~ ERROR cannot borrow
    *a = 2;
    *b = 3;
    *a
}

fn main() -> i32 {
    let _ = broken;
    sum(Pair { left: 1, right: 2 })
}
