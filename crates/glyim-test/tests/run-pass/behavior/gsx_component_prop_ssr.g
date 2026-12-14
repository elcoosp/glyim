// LANG-GSX-VIEWS runtime fixture: a component taking a props struct
// (`fn Foo(p: FooProps)`) is called with named attributes, each checked
// against the matching field type. `<p><p>hi</p></p>` is 16 bytes,
// pinned as the exit code.
//@ mode: run-pass
//@ expect-exit: 16
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct FooProps {
    label: String,
}
fn Foo(p: FooProps) -> String {
    <p>{p.label}</p>
}
fn main() -> i32 {
    let name = "hi";
    let view = <p><Foo label={name} /></p>;
    view.len() as i32
}
