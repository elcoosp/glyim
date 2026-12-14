//@ mode: compile-pass
//@ feature: LANG-SYN-TUPLE-STRUCT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
enum MyOpt<T> { S(T), N }
fn main() -> i32 {
    let a = MyOpt::S(7);
    match a {
        MyOpt::S(x) => x,
        MyOpt::N => 0,
    }
}
