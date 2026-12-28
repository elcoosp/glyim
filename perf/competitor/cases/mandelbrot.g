fn main() -> i32 {
    let w = 400i32;
    let h = 400i32;
    let mut total = 0i32;
    let mut y = 0i32;
    while y < h {
        let ci = 2.0 * (y as f64) / (h as f64) - 1.0;
        let mut x = 0i32;
        while x < w {
            let cr = 2.0 * (x as f64) / (w as f64) - 1.5;
            let mut zr = 0.0;
            let mut zi = 0.0;
            let mut iter = 0i32;
            while iter < 50 {
                let t = zr * zr - zi * zi + cr;
                zi = 2.0 * zr * zi + ci;
                zr = t;
                if zr * zr + zi * zi > 4.0 { break; }
                iter = iter + 1;
            }
            total = (total + iter) % 1000003;
            x = x + 1;
        }
        y = y + 1;
    }
    total % 100
}
