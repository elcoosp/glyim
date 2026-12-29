fn main() -> i32 {
    let mut buf: [u8; 4096] = [0u8; 4096];
    let mut n = 0usize;
    let mut i = 0i32;
    while i < 4000 {
        let x = i % 10;
        buf[n] = 48u8 + (x as u8);
        n = n + 1;
        i = i + 1;
    }
    let mut acc = 0i32;
    let mut k = 0usize;
    while k < n {
        let b = buf[k];
        acc = (acc * 31 + (b as i32)) % 1000003;
        k = k + 1;
    }
    acc % 100
}
