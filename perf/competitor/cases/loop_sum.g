fn main() -> i32 {
    let mut i = 0i32;
    let mut sum = 0i32;
    while i < 4000000 {
        sum = (sum + i) % 1000003;
        i = i + 1;
    }
    sum % 100
}
