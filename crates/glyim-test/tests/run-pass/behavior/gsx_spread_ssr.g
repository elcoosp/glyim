// LANG-GSX-VIEWS runtime fixture: a spread attribute (`{..props}`)
// expands the struct's fields as attributes in declaration order —
// `class` renders as the element's class attribute. `<p class="greeting">hi</p>`
// is 26 bytes, pinned as the exit code. (Dynamic SSR needs the stdlib
// string helpers, hence --with-stdlib.)
//@ mode: run-pass
//@ expect-exit: 26
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct P {
    class: String,
}
fn main() -> i32 {
    let p = P { class: String::from("greeting") };
    let view = <p {..p}>"hi"</p>;
    view.len() as i32
}
