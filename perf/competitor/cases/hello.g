extern "C" {
    fn glyim_stdout_write(fd: i32, buf: *const u8, len: usize) -> isize;
}
fn main() -> i32 {
    let msg: [u8; 13] = [104, 101, 108, 108, 111, 44, 32, 119, 111, 114, 108, 100, 10];
    unsafe { glyim_stdout_write(1, &msg[0], 13); }
    0
}
