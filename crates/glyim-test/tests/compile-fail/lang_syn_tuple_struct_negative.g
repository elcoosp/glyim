//@ mode: compile-fail
//@ expect-error-code: T0001
//@ feature: LANG-SYN-TUPLE-STRUCT, TOOL-TEST-COMPILE-FAIL
//@ backends: gam
enum MyOpt<T> { S(T), N }
fn main() -> i32 {
    let a = MyOpt::S(7, 8); //~ ERROR takes 1 argument
    0
}
