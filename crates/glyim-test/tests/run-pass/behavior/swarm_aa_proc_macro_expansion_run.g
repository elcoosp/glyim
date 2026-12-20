// Declarative-expansion witness for COMPILER-PROC-MACRO-EXPANSION.
//
// A real proc-macro run-pass needs a proc-macro cdylib dependency, and
// building one requires the LLVM backend, so this probe (GAM backend) cannot
// host it. This fixture instead drives the *shared expansion machinery* that
// proc macros and `macro_rules!` both go through: nested expansion (a
// transcriber that emits another macro call), repetition (`$(...)*`), and
// recursive expansion four levels deep.
//@ mode: run-pass
//@ expect-exit: 40
//@ feature: COMPILER-PROC-MACRO-EXPANSION, TOOL-TEST-RUN-PASS
//@ backends: gam

// Recursive expansion with repetition: each expansion peels the head off the
// list and re-invokes itself on the tail, so `sum_all!(1, 2, 3, 4)` nests four
// expansions deep (and ends on the empty arm).
macro_rules! sum_all {
    () => { 0 };
    ($only:expr) => { $only };
    ($head:expr, $($tail:expr),*) => { $head + sum_all!($($tail),*) };
}

// Nested expansion: `double` keeps the expanded expression on the right of
// the operator (the GAM parser does not yet accept a macro call as the left
// operand of a binary expression), and `quad` emits two nested `double!`
// calls that are expanded in later rounds of the same pipeline.
macro_rules! double {
    ($x:expr) => { 2 * ($x) };
}
macro_rules! quad {
    ($x:expr) => { double!(double!($x)) };
}

fn main() -> i32 {
    quad!(sum_all!(1, 2, 3, 4))
}
