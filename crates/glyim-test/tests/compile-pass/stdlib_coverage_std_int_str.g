// RG-21 stdlib item coverage: std::int_str public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-INT-STR, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_int_str_calls() {
    let mut text = i32_to_string(1);
    text = __glyim_str_concat(text, "x");
    let _i64 = i64_to_string(1);
    let _i128 = i128_to_string(1);
    let _u16 = u16_to_string(1);
    let _u32 = u32_to_string(1);
    let _u64 = u64_to_string(1);
    let _u128 = u128_to_string(1);
    let _text = __glyim_escape_html_text("x");
    let _attr = __glyim_escape_html_attr("x");
    let _url = __glyim_escape_html_url("x");
}
fn main() -> i32 {
    0
}
