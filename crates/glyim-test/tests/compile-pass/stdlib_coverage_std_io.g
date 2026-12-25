// RG-21 stdlib item coverage: std::io public items.
//@ mode: compile-pass
//@ compile-flags: --with-stdlib
//@ feature: STD-STD-IO, TOOL-TEST-COMPILE-PASS
//@ backends: gam
fn probe_buf_read<T: BufRead>(_x: T) {}
fn probe_write<T: Write>(_x: T) {}
fn probe_buf_reader(_r: BufReader<Stdin>) {}
fn probe_buf_writer(_w: BufWriter<Stdout>) {}
fn probe_repeat_bytes(_r: RepeatBytes) {}
fn probe_sink(_s: Sink) {}
fn probe_standard_streams(_s: Stdin, _o: Stdout, _e: Stderr) {}
fn probe_io_calls() {
    let mut reader = stdin();
    let mut writer = stdout();
    let _n = io::copy(&mut reader, &mut writer);
    let _s = io::sink();
    let _r = io::repeat(0u8);
    print("p");
    eprint("e");
    eprintln("e");
}
fn main() -> i32 {
    0
}
