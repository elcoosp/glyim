fn main() {
    let mut buf: [u8; 4096] = [0u8; 4096];
    let mut n = 0usize;
    let mut i: i32 = 0;
    while i < 4000 {
        let x = i % 10;
        buf[n] = 48u8 + (x as u8);
        n += 1;
        i += 1;
    }
    let mut acc: i32 = 0;
    let mut k = 0usize;
    while k < n {
        let b = buf[k];
        acc = (acc * 31 + (b as i32)) % 1_000_003;
        k += 1;
    }
    std::process::exit(acc % 100);
}
