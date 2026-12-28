fn main() -> i32 {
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
                j = j + i;
            }
        }
        i = i + 1;
    }
    let mut count = 0i32;
    let mut k = 0usize;
    while k < n {
        if sieve[k] == 1 { count = count + 1; }
        k = k + 1;
    }
    count % 100
}
