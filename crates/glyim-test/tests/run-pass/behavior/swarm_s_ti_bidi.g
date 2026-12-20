// Bidirectional type inference: the expected type flows into the
// expression being checked. Each binding below is deliberately written so
// that the expression alone would be ambiguous and only the annotation /
// expected type pins it down:
//
//   a    integer literal checked against an annotated `i32`
//   inc  closure whose *parameter* type comes from the expected `fn` type
//   b    `if` arms checked against the expected `i32`
//   c    `match` arms checked against the expected `i32`
//   e    empty array literal checked against `[i32; 0]`
//   o    generic variant `Option::None` whose `T` comes only from the
//        annotation
//   v    generic call `Vec::new()` whose `T` comes only from the annotation
//   d    `match` over `o`, arms checked against the expected `i32`
//
// Returns 42 only if every checked value is what its annotation promised:
// 10 + 10 + 3 + 17 + 2 + 0 + 0 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ compile-flags: --with-stdlib
//@ feature: COMPILER-TI-BIDI, TOOL-TEST-RUN-PASS
//@ backends: gam

fn main() -> i32 {
    let a: i32 = 10;
    let inc: fn(i32) -> i32 = |x| x + 1;
    let b: i32 = if a > 0 { 10 } else { 20 };
    let c: i32 = match a { 10 => 3, _ => 4 };
    let e: [i32; 0] = [];
    let o: Option<i32> = Option::None;
    let v: Vec<i32> = Vec::new();
    let d: i32 = match o { Option::Some(n) => n, Option::None => 17 };
    a + b + c + d + inc(1) + e.len() as i32 + v.len() as i32
}
