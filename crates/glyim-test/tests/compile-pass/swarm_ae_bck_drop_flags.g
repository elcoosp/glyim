// COMPILER-BCK-DROP-FLAGS: `h` is dropped only on the taken branch while
// `g` is always dropped, so drop-flag elaboration has to track the
// conditional initialization of each binding through the join point.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: COMPILER-BCK-DROP-FLAGS, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Guard { n: i32 }
impl Drop for Guard { fn drop(&mut self) {} }
fn maybe(flag: bool) -> i32 {
    let g = Guard { n: 1 };
    if flag { let h = Guard { n: 2 }; h.n } else { g.n }
}
fn main() -> i32 { maybe(true) + maybe(false) + 39 }
