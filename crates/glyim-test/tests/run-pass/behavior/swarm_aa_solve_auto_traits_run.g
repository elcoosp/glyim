// POSITIVE side of auto-trait computation: `Send`/`Sync` obligations are
// discharged by the trait solver for concrete Send/Sync types, so generic
// functions bounded on them, an auto-Send ADT, and a blanket impl gated on
// `Send` all check and run.
//@ mode: run-pass
//@ expect-exit: 40
//@ feature: COMPILER-SOLVE-AUTO-TRAITS, TOOL-TEST-RUN-PASS
//@ backends: gam
struct Pair {
    a: i32,
    b: i32,
}

// Generic forwarders: the bound is discharged per instantiation.
fn id_send<T: Send>(x: T) -> T {
    x
}

fn id_sync<T: Sync>(x: T) -> T {
    x
}

trait IntoCode {
    fn code(self) -> i32;
}

// Blanket impl gated on `Send`: it may apply only when the solver can prove
// the self type is `Send`.
impl<T: Send> IntoCode for T {
    fn code(self) -> i32 {
        7
    }
}

fn main() -> i32 {
    let a: i32 = id_send(10); // i32: Send
    let b: i32 = id_sync(20); // i32: Sync
    // `Pair` is auto-Send because every field is Send.
    let p = Pair { a: 1, b: 2 };
    let q = id_send(p);
    // Blanket-impl method on a concrete Send type.
    let n: i32 = 5;
    let c = n.code();
    // 10 + 20 + 1 + 2 + 7 = 40
    a + b + q.a + q.b + c
}
