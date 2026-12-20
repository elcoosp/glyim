// LANG-VIEW-REACTIVITY negative fixture (L2 evidence): a two-way
// `bind:` is the §7.9 reactive place binding, so naming a prop the
// element schema does not declare is a hard error (GSX-in-Glyim §5.2,
// §7.9) rather than a silently dropped binding or a mis-render. The
// driver does not run the `glyim-gsx` stage yet, so the invalid binding
// is followed by the clean stage hand-off (annotated second).
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-VIEW-REACTIVITY, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
fn main() {
    let x = 0;
    let _view = <input bind:bogus={x} />; //~ ERROR GSX view expressions are compiled by the `glyim-gsx` pipeline stage
    //~| ERROR unknown prop `bogus` for `bind:`
}
