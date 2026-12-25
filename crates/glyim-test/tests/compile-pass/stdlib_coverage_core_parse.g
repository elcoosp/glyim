// RG-21 stdlib item coverage: core::parse public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-CORE-PARSE, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_parse_int(_e: ParseIntError) {}
fn probe_parse_float(_e: ParseFloatError) {}
fn main() -> i32 {
    0
}
