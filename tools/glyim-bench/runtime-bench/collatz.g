fn steps(n: i32) -> i32 {
    let mut x = n;
    let mut c = 0;
    while x != 1 {
        if x % 2 == 0 { x = x / 2; } else { x = 3 * x + 1; }
        c = c + 1;
    }
    c
}
fn main() -> i32 {
    let mut i = 1;
    let mut sum = 0;
    while i <= 6000 {
        sum = (sum + steps(i)) % 1000003;
        i = i + 1;
    }
    if sum == 475716 { 0 } else { 1 }
}
