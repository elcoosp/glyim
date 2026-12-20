// TOOL-CLI-LTO: the `--lto off` strategy (the default, and the one the
// GAM path can honor) is accepted by the driver config and the linked
// program still runs with unchanged semantics. The flag is pinned in
// compile-flags; `double(add(19, 2))` = 42 is a deterministic exit code.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --lto off
//@ feature: TOOL-CLI-LTO, TOOL-TEST-RUN-PASS
//@ backends: gam
fn add(a: i32, b: i32) -> i32 { a + b }
fn double(x: i32) -> i32 { x * 2 }
fn main() -> i32 { double(add(19, 2)) }
