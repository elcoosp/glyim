// HRTB witness (closest honest form): the `for<'a>` binder itself is not
// accepted by the front end, so this fixture exercises the pieces a
// higher-ranked trait bound is built from and that the trait solver must
// handle:
//
//   * a lifetime-generic function pointer, `fn(&i32) -> &i32` (the elided
//     form of `for<'a> fn(&'a i32) -> &'a i32`), stored in a variable;
//   * a function with an explicit generic lifetime parameter where both
//     arguments and the result share the same `'a`;
//   * a trait carrying a lifetime parameter, implemented for a borrowing
//     struct, with the lifetime threaded through the method signature;
//   * trait-object dispatch through `&dyn Speak`.
//
// Exit code: 40 + 40 + 2 + 1 - 1 = 82.
//@ mode: run-pass
//@ expect-exit: 82
//@ feature: COMPILER-SOLVE-HRTB, TOOL-TEST-RUN-PASS
//@ backends: gam

fn same(x: &i32) -> &i32 { x }

fn max_of<'a>(x: &'a i32, y: &'a i32) -> &'a i32 {
    if *x >= *y { x } else { y }
}

trait Borrowed<'a> {
    fn get(&self) -> &'a i32;
}

struct Holder<'a> {
    r: &'a i32,
}

impl<'a> Borrowed<'a> for Holder<'a> {
    fn get(&self) -> &'a i32 { self.r }
}

trait Speak {
    fn speak(&self) -> i32;
}

struct Dog {
    n: i32,
}

impl Speak for Dog {
    fn speak(&self) -> i32 { self.n }
}

fn main() -> i32 {
    let a = 40;
    let b = 2;
    let f: fn(&i32) -> &i32 = same;
    let r = f(&a);
    let m = max_of(&a, &b);
    let h = Holder { r: &b };
    let v = h.get();
    let dog = Dog { n: 1 };
    let d: &dyn Speak = &dog;
    *r + *m + *v + d.speak() - 1
}
