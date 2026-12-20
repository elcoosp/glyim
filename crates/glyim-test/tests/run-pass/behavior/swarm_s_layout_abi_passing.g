// By-value aggregate passing across the ABI: a small struct, a
// mixed-field struct (i8/i64/i32), a tuple, a nested struct+tuple
// aggregate, an enum payload, and a call chain that forwards an
// aggregate all round-trip through parameter and return slots.
// 3 + 8 + 16 + 10 + 5 = 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-LAYOUT-ABI-PASSING, TOOL-TEST-RUN-PASS
//@ backends: gam

struct Small { a: i32, b: i32 }

struct Mixed { tag: i8, big: i64, small: i32 }

struct Nested { pair: Small, tup: (i32, i32) }

enum Maybe { Some(i32), None }

fn make_small(a: i32, b: i32) -> Small { Small { a: a, b: b } }

fn sum_small(s: Small) -> i32 { s.a + s.b }

fn make_mixed() -> Mixed { Mixed { tag: 1, big: 5, small: 2 } }

fn sum_mixed(m: Mixed) -> i32 { (m.tag as i32) + (m.big as i32) + m.small }

fn swap_pair(p: (i32, i32)) -> (i32, i32) { (p.1, p.0) }

fn make_nested() -> Nested { Nested { pair: make_small(1, 2), tup: (3, 4) } }

fn sum_nested(n: Nested) -> i32 { n.pair.a + n.pair.b + n.tup.0 + n.tup.1 }

fn forward(n: Nested) -> Nested { n }

fn wrap(x: i32) -> Maybe { Maybe::Some(x) }

fn unwrap_or_zero(m: Maybe) -> i32 {
    match m {
        Maybe::Some(x) => x,
        Maybe::None => 0,
    }
}

fn main() -> i32 {
    let s = sum_small(make_small(1, 2));
    let m = sum_mixed(make_mixed());
    let (x, y) = swap_pair((7, 9));
    let n = sum_nested(forward(make_nested()));
    let e = unwrap_or_zero(wrap(5));
    s + m + x + y + n + e
}
