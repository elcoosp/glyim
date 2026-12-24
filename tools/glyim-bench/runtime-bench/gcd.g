fn gcd(a: i32, b: i32) -> i32 {
    let mut x = a;
    let mut y = b;
    while y != 0 {
        let t = x % y;
        x = y;
        y = t;
    }
    x
}
fn main() -> i32 {
    let mut a = 1;
    let mut sum = 0;
    while a <= 800 {
        let mut b = 1;
        while b <= 800 {
            sum = (sum + gcd(a, b)) % 1000003;
            b = b + 1;
        }
        a = a + 1;
    }
    if sum == 764810 { 0 } else { 1 }
}
