fn id<T>(x: T) -> T { x }
fn main() -> i32 {
    let mut i = 0i32;
    let mut s = 0i32;
    while i < 4000000 {
        s = (s + id(i)) % 1000003;
        i = i + 1;
    }
    s % 100
}
