// Builtin `String` WITHOUT `--with-stdlib`: repeated `push_str` growth must
// keep the 24-byte `{ptr, cap, len}` header intact. A zero-field `String`
// ADT gave the local a zero-byte layout and the runtime helper wrote past
// the stack slot (SIGBUS/SIGSEGV on the LLVM backend).
//@ mode: run-pass
//@ expect-exit: 0
//@ feature: LANG-BUILTIN-STRING, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
fn main() -> i32 {
    let mut s = String::new();
    let mut i = 0;
    while i < 100 {
        s.push_str("abcdefghij");
        i = i + 1;
    }
    if s.len() == 1000 { 0 } else { 1 }
}
