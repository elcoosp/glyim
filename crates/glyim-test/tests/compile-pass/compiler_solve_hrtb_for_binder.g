// HRTB positive witness: the `for<'a>` binder is accepted in both type
// position (`for<'a> fn(&'a i32) -> &'a i32`) and bound position
// (`where F: for<'a> Fn(&'a i32) -> i32`), and the higher-ranked bound is
// usable to call the bounded parameter.
//@ mode: compile-pass
//@ feature: COMPILER-SOLVE-HRTB, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn same(x: &i32) -> &i32 { x }

fn apply<F>(f: F, x: i32) -> i32
where
    F: for<'a> Fn(&'a i32) -> i32,
{
    f(&x)
}

fn plus_one(x: &i32) -> i32 { *x + 1 }

fn main() {
    let f: for<'a> fn(&'a i32) -> &'a i32 = same;
    let _ = f;
    let _ = apply(plus_one, 41);
}
