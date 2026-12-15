// LANG-GENERIC-WHERE: user-written `where` clauses on a free function
// (`where T: Clone`, `where T: Clone + Copy`) and on an impl block
// (`impl<T> Wrap<T> where T: Foo`) must compile. Before the fix,
// `process_where_clauses` pushed a well-formedness obligation for
// `Param(T): Clone` that the solver could never prove, failing every
// such program with a spurious `[T0001] trait bound not satisfied …
// TraitPredicate { … }`; the bound is an assumption discharged at
// instantiation. The impl method also exercises generic-receiver
// dispatch through the where-bound (`self.v.foo()`), which requires
// `param_bounds` to record the *trait* name for where-clause bounds.
//@ mode: compile-pass
//@ feature: LANG-GENERIC-WHERE, LANG-SYN-FN-DEF, TOOL-TEST-COMPILE-PASS
//@ backends: gam
trait Foo { fn foo(&self) -> i32; }
struct Bar { n: i32 }
impl Foo for Bar { fn foo(&self) -> i32 { self.n } }
struct Wrap<T> { v: T }
impl<T> Wrap<T> where T: Foo { fn get(&self) -> i32 { self.v.foo() } }
fn id_clone<T>(x: T) -> T where T: Clone { x }
fn id_copy<T>(x: T) -> T where T: Clone + Copy { x }
fn main() -> i32 { let w = Wrap { v: Bar { n: 40 } }; let a = id_clone(2); let b = id_copy(a); w.get() + b }
