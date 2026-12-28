fn main() {
    let mut i: i32 = 0;
    let mut sum: i32 = 0;
    while i < 4_000_000 {
        sum = (sum + i) % 1_000_003;
        i += 1;
    }
    std::process::exit(sum % 100);
}
