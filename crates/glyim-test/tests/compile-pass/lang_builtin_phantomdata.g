// `PhantomData<T>` is a compiler-known zero-sized builtin usable as a
// struct field without any stdlib import.
//@ mode: compile-pass
//@ feature: LANG-BUILTIN-PHANTOMDATA, TOOL-TEST-COMPILE-PASS
//@ backends: gam
struct Marker<T> { value: i32, _marker: PhantomData<T> }
fn main() -> i32 {
    let m: Marker<i32> = Marker { value: 3, _marker: PhantomData };
    m.value
}
