// Run-pass rung (L3) for COMPILER-FRONT-DEFTABLE: struct, impl method
// and free-function definitions all resolve through the def table and
// run to 42.
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: COMPILER-FRONT-DEFTABLE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
struct Pt { v: i32 }
impl Pt { fn get(&self) -> i32 { self.v } }
fn pick(p: Pt) -> i32 { p.get() }
fn main() -> i32 { let p = Pt { v: 42 }; pick(p) }
