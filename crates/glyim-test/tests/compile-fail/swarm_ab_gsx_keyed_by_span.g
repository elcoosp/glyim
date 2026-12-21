// A keyed-region `by` key that does not resolve is reported at the key's own
// span, not at fixture EOF, after the harness rebases `--with-stdlib`
// diagnostics onto fixture lines.
//@ mode: compile-fail
//@ compile-flags: --with-stdlib
//@ expect-error-code: T0001
//@ feature: LANG-VIEW-KEYED-ITER, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() {
    let v = [1, 2].to_vec();
    let view = <ul>{for item in v by nope {<li>"x"</li>}}</ul>; //~ ERROR unresolved name `nope`
}
