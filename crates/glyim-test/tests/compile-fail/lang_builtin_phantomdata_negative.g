// A struct literal that owns a `PhantomData<T>` field must initialize it.
//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-BUILTIN-PHANTOMDATA, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
struct Marker<T> { value: i32, _marker: PhantomData<T> }
fn main() -> i32 {
    let m: Marker<i32> = Marker { value: 3 }; //~ ERROR missing field
    m.value
}
