// GAP-0008 (audit FE-11) regression fixture, migrated from the
// compile-fail strict-xfail witness
// `compile-fail/match-arm-leading-or-known-gap.g`: a leading `|` on a
// match arm is valid Glyim — `parse_pat` now consumes it and wraps the
// alternation in `PatOr`. The second arm exercises the combined shape
// (`| 2` with a further alternative would need a second scrutinee
// value; the plain leading-pipe form is pinned here and the
// `| 1 | 2 if guard` form by the parser unit test
// `parse_or_pattern_leading_pipe` in glyim-frontend).
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: LANG-MATCH-GUARDS, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let x = 2;
    let r = match x {
        | 1 => 10,
        | 2 => 20,
        _ => 30
    };
    r - 20
}
