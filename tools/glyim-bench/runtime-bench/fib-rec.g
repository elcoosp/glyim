fn fib(n: i32) -> i32 {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}
fn main() -> i32 {
    let v = fib(34) % 1000003;
    if v == 702872 { 0 } else { 1 }
}
