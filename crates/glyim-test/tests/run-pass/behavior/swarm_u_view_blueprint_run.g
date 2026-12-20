// LANG-VIEW-BLUEPRINTS runtime fixture: a component call is a Region slot in
// the View IR (§6.3). With every declared prop supplied and correctly typed,
// the region lowers to a valid blueprint and renders through the SSR fold.
// `<p><p>hi: 3</p></p>` is 19 bytes, pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 19
//@ compile-flags: --with-stdlib
//@ feature: LANG-VIEW-BLUEPRINTS, TOOL-TEST-RUN-PASS
//@ backends: gam
struct BadgeProps {
    label: String,
    count: i32,
}
fn Badge(p: BadgeProps) -> String {
    <p>"{p.label}: {p.count}"</p>
}
fn main() -> i32 {
    let label = "hi";
    let view = <p><Badge label={label} count={3} /></p>;
    view.len() as i32
}
