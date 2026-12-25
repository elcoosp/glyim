fn main() -> i32 {
    let mut i = 0;
    let mut sum = 0;
    while i < 4000000 {
        sum = (sum + i) % 1000003;
        i = i + 1;
    }
    if sum == 78 { 0 } else { 1 }
}
