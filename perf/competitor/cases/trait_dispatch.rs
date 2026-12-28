trait Compute {
    fn compute(&self, x: i32) -> i32;
}
struct Adder { k: i32 }
impl Compute for Adder {
    fn compute(&self, x: i32) -> i32 { x + self.k }
}
fn main() {
    let a = Adder { k: 7 };
    let mut i: i32 = 0;
    let mut sum: i32 = 0;
    while i < 4_000_000 {
        sum = (sum + a.compute(i)) % 1_000_003;
        i += 1;
    }
    std::process::exit(sum % 100);
}
