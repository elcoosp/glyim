fn main() -> i32 {
    let k = 7;
    let f = |x: i32| -> i32 { x + k };
    let mut i = 0;
    let mut sum = 0;
    while i < 4000000 {
        sum = (sum + f(i)) % 1000003;
        i = i + 1;
    }
    if sum == 999997 { 0 } else { 1 }
}
