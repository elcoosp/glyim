trait Compute {
    fn compute(&self, x: i32) -> i32;
}
struct Adder { k: i32 }
impl Compute for Adder {
    fn compute(&self, x: i32) -> i32 { x + self.k }
}
fn main() -> i32 {
    let a = Adder { k: 7 };
    let mut i = 0i32;
    let mut sum = 0i32;
    while i < 4000000 {
        sum = (sum + a.compute(i)) % 1000003;
        i = i + 1;
    }
    sum % 100
}
