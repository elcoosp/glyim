fn id<T>(x: T) -> T { x }
fn main() {
    let mut i: i32 = 0;
    let mut s: i32 = 0;
    while i < 4_000_000 {
        s = (s + id(i)) % 1_000_003;
        i += 1;
    }
    std::process::exit(s % 100);
}
