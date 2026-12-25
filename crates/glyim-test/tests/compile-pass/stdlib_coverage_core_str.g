// RG-21 stdlib item coverage: core::str public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-STR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_chars(_c: Chars) {}
fn probe_lines(_l: Lines) {}
fn probe_from_str<T: FromStr>(_x: T) {}
fn main() -> i32 {
    0
}
