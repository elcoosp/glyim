fn tree(d: i32) -> i32 {
    if d == 0 { 1 } else { 1 + tree(d - 1) + tree(d - 1) }
}
fn main() -> i32 {
    let v = tree(22) % 1000003;
    if v == 388583 { 0 } else { 1 }
}
