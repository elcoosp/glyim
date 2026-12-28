fn main() {
    let n = 5000usize;
    let mut sieve: [u8; 5000] = [1u8; 5000];
    sieve[0] = 0;
    sieve[1] = 0;
    let mut i = 2usize;
    while i * i < n {
        if sieve[i] == 1 {
            let mut j = i * i;
            while j < n {
                sieve[j] = 0;
                j += i;
            }
        }
        i += 1;
    }
    let mut count: i32 = 0;
    let mut k = 0usize;
    while k < n {
        if sieve[k] == 1 { count += 1; }
        k += 1;
    }
    std::process::exit(count % 100);
}
