//@ mode: compile-pass
//@ feature: LANG-ASYNC-AWAIT, TOOL-TEST-COMPILE-PASS
//@ backends: gam
enum Poll<T> {
    Ready(T),
    Pending,
}
trait Future {
    type Output;
    fn poll(&mut self) -> Poll<Self::Output>;
}
async fn tick(v: i32) -> i32 {
    v + 1
}
async fn work() -> i32 {
    tick(41).await
}
fn main() -> i32 {
    let mut f = work();
    loop {
        match f.poll() {
            Poll::Ready(v) => break v,
            Poll::Pending => {}
        }
    }
}
