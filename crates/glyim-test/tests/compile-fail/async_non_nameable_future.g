// CT-5 negative fixture for T0061 (async lowering error): a body with
// two `.await`s where one awaits a future whose concrete type is not
// statically nameable at the HIR desugar stage (an `if`-expression, not
// a direct `async fn` call). The v1 state machine needs each suspended
// future's type to build its state enum, so this is a loud compile
// error, never a silent miscompile.
//@ mode: compile-fail
//@ expect-error-code: T0061
//@ feature: LANG-ASYNC-AWAIT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
async fn one() -> i32 { 1 }
async fn two() -> i32 { 2 }
async fn both(c: bool) -> i32 {
    let a = one().await; //~ ERROR multi-`.await` body awaits
    let b = if c { one() } else { two() }.await;
    b + a
}
fn main() -> i32 { 0 }
