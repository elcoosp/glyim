// `PhantomData<T>` occupies no storage: the field's i32 payload is 3.
// The bare `PhantomData` value's marker field is filled with the
// default value of its declared (substituted) type by MIR lowering.
//@ mode: run-pass
//@ expect-exit: 3
//@ feature: LANG-BUILTIN-PHANTOMDATA, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Marker<T> { value: i32, _marker: PhantomData<T> }
fn main() -> i32 {
    let m: Marker<i32> = Marker { value: 3, _marker: PhantomData };
    m.value
}
