// LANG-VIEW-HOLES runtime fixture: URL-attribute holes (`href={...}`)
// percent-encode per `glyim_gsx::emit::escape_url` rules (unreserved
// bytes + `/` pass, everything else `%XX`). The rendered view is
// `<a href="https%3A//x.test/%3Fa%3D1%26b%3D2">hi</a>` = 50 bytes.
//@ mode: run-pass
//@ expect-exit: 50
//@ compile-flags: --with-stdlib
//@ feature: LANG-GSX-VIEWS, LANG-VIEW-HOLES, LANG-VIEW-SSR, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let u = "https://x.test/?a=1&b=2";
    let view = <a href={u}>"hi"</a>;
    view.len() as i32
}
