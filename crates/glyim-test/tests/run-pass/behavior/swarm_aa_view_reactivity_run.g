// LANG-VIEW-REACTIVITY runtime fixture: `bind:value` is the §7.9 two-way
// binding on a declared prop (`input.value`), and the same reactive place
// is read by a text hole, so the SSR string is derived from the state.
// Directives are validated but omitted from the SSR slice, so the rendered
// value is `<p><input></input>Ada</p>` = 25 bytes, pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 25
//@ compile-flags: --with-stdlib
//@ feature: LANG-VIEW-REACTIVITY, TOOL-TEST-RUN-PASS
//@ backends: gam
fn main() -> i32 {
    let name = "Ada";
    let view = <p><input bind:value={name} />{name}</p>;
    view.len() as i32
}
