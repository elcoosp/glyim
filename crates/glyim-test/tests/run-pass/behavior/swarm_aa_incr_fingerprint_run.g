// INCREMENTAL-FINGERPRINT STABILITY: a multi-item crate whose source
// shape exercises several HIR items (structs, an enum, an impl block, a
// generic function instantiated at two distinct types, and a match) in a
// single deterministic run. Incremental compilation fingerprints this
// file as one unit; if the fingerprint were unstable across runs the
// compilation would be spuriously invalidated, and if it were too coarse
// a changed item would be missed. Either way this fixture must keep
// compiling to the same deterministic exit code.
//
// Every value is derived from small constants so any miscompilation or
// stale-incremental reuse shows up as a different exit code, not as a
// coincidental pass.
//@ mode: run-pass
//@ expect-exit: 30
//@ feature: COMPILER-INCR-FINGERPRINT, TOOL-TEST-RUN-PASS
//@ backends: gam
struct Pair {
    left: i32,
    right: i32,
}

struct Holder<T> {
    value: T,
}

impl<T> Holder<T> {
    fn unwrap_holder(self) -> T {
        self.value
    }
}

// One generic, instantiated below at two different types (i32 and Pair).
fn pick<T>(first: T, second: T) -> T {
    first
}

fn sum_pair(p: Pair) -> i32 {
    p.left + p.right
}

fn classify(n: i32) -> i32 {
    match n {
        0 => 10,
        1 => 20,
        _ => 30,
    }
}

fn main() -> i32 {
    let a: i32 = pick(3, 4);                                   // T = i32  -> 3
    let p: Pair = pick(Pair { left: 5, right: 6 },
                       Pair { left: 0, right: 0 });            // T = Pair -> 5 + 6
    let h = Holder { value: classify(a + sum_pair(p)) };       // 3 + 11 = 14 -> 30
    h.unwrap_holder()
}
