fn main() -> i32 {
    let mut a = 0;
    let mut b = 1;
    let mut i = 0;
    while i < 4000000 {
        let t = (a + b) % 1000003;
        a = b;
        b = t;
        i = i + 1;
    }
    if a == 999016 { 0 } else { 1 }
}
