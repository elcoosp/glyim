fn classify(x: i32) -> i32 {
    match x { 0 => 3, 1 => 5, _ => 11 }
}
fn main() -> i32 {
    let mut i = 0;
    let mut sum = 0;
    while i < 4000000 {
        sum = (sum + classify(i % 3)) % 1000003;
        i = i + 1;
    }
    if sum == 333255 { 0 } else { 1 }
}
