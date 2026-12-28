fn main() {
    let w: i32 = 400;
    let h: i32 = 400;
    let mut total: i32 = 0;
    let mut y: i32 = 0;
    while y < h {
        let ci = 2.0 * (y as f64) / (h as f64) - 1.0;
        let mut x: i32 = 0;
        while x < w {
            let cr = 2.0 * (x as f64) / (w as f64) - 1.5;
            let mut zr = 0.0f64;
            let mut zi = 0.0f64;
            let mut iter: i32 = 0;
            while iter < 50 {
                let t = zr * zr - zi * zi + cr;
                zi = 2.0 * zr * zi + ci;
                zr = t;
                if zr * zr + zi * zi > 4.0 { break; }
                iter += 1;
            }
            total = (total + iter) % 1_000_003;
            x += 1;
        }
        y += 1;
    }
    std::process::exit(total % 100);
}
