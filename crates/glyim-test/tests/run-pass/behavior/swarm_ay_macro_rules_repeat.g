// `macro_rules!` repetition: `$(...),*` matches a comma-separated expression
// list and `$(...;)*` expands the accumulator once per match.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-MACRO-RULES, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
macro_rules! total { ($($x:expr),*) => {{ let mut t = 0; $(t = t + $x;)* t }}; }
fn main() -> i32 { total!(10, 12, 20) }
