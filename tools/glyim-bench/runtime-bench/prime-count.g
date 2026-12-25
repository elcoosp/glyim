fn is_prime(n: i32) -> i32 {
    if n < 2 { return 0; }
    let mut d = 2;
    while d * d <= n {
        if n % d == 0 { return 0; }
        d = d + 1;
    }
    1
}
fn main() -> i32 {
    let mut i = 2;
    let mut count = 0;
    while i < 60000 {
        count = count + is_prime(i);
        i = i + 1;
    }
    if count == 6057 { 0 } else { 1 }
}
