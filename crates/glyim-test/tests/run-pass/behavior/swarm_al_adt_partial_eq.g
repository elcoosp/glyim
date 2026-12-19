// `==`/`!=` on a user ADT that implements `PartialEq`: typeck desugars the
// operator to a call of the registered `eq` method instead of rejecting the
// operand shape. Covers both operators plus a match guard, on both backends.
// The trait is declared locally so the fixture does not depend on stdlib.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-SYN-OPERATORS, LANG-TRAIT-IMPL, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait PartialEq<Rhs = Self> {
    fn eq(&self, other: &Rhs) -> bool;
}

struct Duration {
    secs: u64,
    nanos: u32,
}

impl PartialEq for Duration {
    fn eq(&self, other: &Duration) -> bool {
        self.secs == other.secs && self.nanos == other.nanos
    }
}

fn main() -> i32 {
    let a = Duration { secs: 1, nanos: 500 };
    let b = Duration { secs: 1, nanos: 500 };
    let c = Duration { secs: 1, nanos: 501 };
    if a == b { } else { return 1; }
    if a != c { } else { return 2; }
    if a == c { return 3; }
    match a {
        _ if a == b => 42,
        _ => 4,
    }
}
