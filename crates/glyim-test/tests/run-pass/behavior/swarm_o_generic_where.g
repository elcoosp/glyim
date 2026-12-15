// LANG-GENERIC-WHERE run-pass: same program as the compile-pass
// fixture — free-fn `where T: Clone` / `where T: Clone + Copy` and
// impl-block `where T: Foo` clauses — must compile *and* compute 42
// at run time (40 from the where-dispatched `foo()` plus 2 through
// the two generic identity functions).
//@ mode: run-pass
//@ expect-exit: 42
//@ feature: LANG-GENERIC-WHERE, TOOL-TEST-RUN-PASS
//@ backends: gam, llvm
trait Foo { fn foo(&self) -> i32; }
struct Bar { n: i32 }
impl Foo for Bar { fn foo(&self) -> i32 { self.n } }
struct Wrap<T> { v: T }
impl<T> Wrap<T> where T: Foo { fn get(&self) -> i32 { self.v.foo() } }
fn id_clone<T>(x: T) -> T where T: Clone { x }
fn id_copy<T>(x: T) -> T where T: Clone + Copy { x }
fn main() -> i32 { let w = Wrap { v: Bar { n: 40 } }; let a = id_clone(2); let b = id_copy(a); w.get() + b }
