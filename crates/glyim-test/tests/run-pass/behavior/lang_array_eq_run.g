// LLVM lowering witness for structural equality on fixed-size arrays:
// `==` compares elementwise and `!=` is its negation, including nested
// arrays and differing contents. Late-bound array equality inside the
// stdlib's `net` address predicates depends on this.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-TY-ARRAY, LANG-SYN-OPERATORS, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let a: [u8; 4] = [1u8, 2u8, 3u8, 4u8];
    let b: [u8; 4] = [1u8, 2u8, 3u8, 4u8];
    let c: [u8; 4] = [1u8, 2u8, 3u8, 5u8];
    let n1: [[u8; 2]; 2] = [[1u8, 2u8], [3u8, 4u8]];
    let n2: [[u8; 2]; 2] = [[1u8, 2u8], [3u8, 4u8]];
    let n3: [[u8; 2]; 2] = [[1u8, 2u8], [3u8, 5u8]];
    if a == b && a != c && !(a == c) && n1 == n2 && n1 != n3 {
        42
    } else {
        0
    }
}
