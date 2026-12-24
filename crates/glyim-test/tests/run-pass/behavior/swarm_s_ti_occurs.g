// The occurs check must reject only *infinite* types. Every type below is
// finite and well-founded, so each unification must be accepted:
//
// 1. a self-recursive nominal type (`Node` contains `Option<Box<Node>>`):
//    the inner `Node` is reached through two nominal constructors, not by
//    expanding a variable into itself;
// 2. mutually recursive nominal types (`Ping` <-> `Pong`);
// 3. a fresh type variable unified with a composite type in several steps
//    (`Option<?T>` first meets `Option<i32>` through `wrap(1)`);
// 4. re-unifying a variable that is already resolved (`?T = i32` is
//    unified with `i32` again on the next assignment).
//
// Exits 38 + 1 + 1 + 2 = 42 only if all four shapes type-check and run.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-TI-OCCURS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm

// 1. Self-recursive nominal type: the recursion goes through `Option` and
//    `Box`, so the occurs check sees a finite spine `Option<Box<Node>>`.
struct Node {
    value: i32,
    next: Option<Box<Node>>,
}

// 2. Mutually recursive nominal types: each mention of the other sits
//    behind `Option<Box<...>>`.
struct Ping {
    pong: Option<Box<Pong>>,
}

struct Pong {
    ping: Option<Box<Ping>>,
}

// 3. A generic constructor: calling it unifies the caller's variable with
//    a composite type built from the argument.
fn wrap<T>(x: T) -> Option<T> {
    Option::Some(x)
}

fn main() -> i32 {
    // 1. Build a two-element recursive list and read one level back out.
    let tail = Node { value: 38, next: Option::None };
    let head = Node { value: 2, next: Option::Some(Box::new(tail)) };
    let first = match head.next {
        Option::Some(b) => (*b).value,
        Option::None => 0,
    };

    // 2. Build a Ping holding a Pong and match through both levels.
    let p = Ping { pong: Option::Some(Box::new(Pong { ping: Option::None })) };
    let mutual = match p.pong {
        Option::Some(b) => match (*b).ping {
            Option::Some(_) => 0,
            Option::None => 1,
        },
        Option::None => 0,
    };

    // 3. `acc` starts as `Option<?T>`; the assignment resolves `?T` to i32.
    let mut acc = Option::None;
    acc = wrap(1);
    let a = match acc {
        Option::Some(v) => v,
        Option::None => 0,
    };

    // 4. `?T` is already i32 here; unifying it with i32 again is a no-op
    //    and must not be mistaken for a self-reference.
    acc = Option::Some(2);
    let b = match acc {
        Option::Some(v) => v,
        Option::None => 0,
    };

    first + mutual + a + b
}
