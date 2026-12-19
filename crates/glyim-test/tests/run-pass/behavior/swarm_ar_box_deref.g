// `Box<T>` is represented inline as a one-field aggregate, so `*box`
// must unwrap that field and yield the boxed value. The interpreter
// previously rejected the aggregate as a non-reference
// (`unsupported unary op: Deref on Aggregate(...)`). Exits 42 only if
// the dereferenced value is correct on both backends.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-BUILTIN-BOX, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let b = Box::new(42);
    *b
}
