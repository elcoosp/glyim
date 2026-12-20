// COMPILER-MONO-CGU run-pass: a monomorphization-heavy program that must
// compile *and* run to a deterministic exit code under codegen-unit
// splitting. It forces several distinct instantiations of the same
// generic items so a CGU split that duplicates, drops, or mis-keys an
// instantiation (e.g. by DefId alone instead of (DefId, substitution))
// shows up as a wrong result rather than a silent pass:
//
//   * `id::<i32>`, `id::<bool>`, `id::<Marker>` and a nested
//     `id::<i32>(choose::<i32>(id::<i32>(..), ..))` of one generic fn;
//   * `Holder<T>` instantiated at i32, bool and Marker;
//   * `Holder::<T>::unpack` generic method monomorphized for each;
//   * `choose::<bool>` as a second instantiation of the same generic fn.
//
// Each contribution is a distinct prime-ish value, so any instantiation
// that resolves to the wrong body changes the exit code.
//@ mode: run-pass
//@ expect-exit: 35
//@ feature: COMPILER-MONO-CGU, TOOL-TEST-RUN-PASS
//@ backends: gam

fn id<T>(x: T) -> T {
    x
}

fn choose<T>(a: T, b: T, first: bool) -> T {
    if first { a } else { b }
}

struct Holder<T> {
    v: T,
}

impl<T> Holder<T> {
    fn unpack(self) -> T {
        self.v
    }
}

struct Marker {
    n: i32,
}

fn main() -> i32 {
    // One generic fn at three different types.
    let a = id(10);                       // id::<i32>    = 10
    let b = id(true);                     // id::<bool>   = true
    let m = id(Marker { n: 4 });          // id::<Marker>

    // Generic struct + generic method, each at multiple instantiations.
    let wi = Holder { v: 3 };
    let c = wi.unpack();                  // Holder::<i32>::unpack   = 3
    let wb = Holder { v: false };
    let f = wb.unpack();                  // Holder::<bool>::unpack  = false
    let wm = Holder { v: Marker { n: 5 } };
    let g = wm.unpack();                  // Holder::<Marker>::unpack

    // Nested generic calls: id(choose(id(7), id(9), false)) = 9.
    let d = id(choose(id(7), id(9), false));

    // Second instantiation of `choose`, at bool.
    let h = choose(true, false, true);    // choose::<bool> = true

    let e = if b { 1 } else { 0 };        // 1
    let e2 = if f { 0 } else { 2 };       // 2
    let e3 = if h { 1 } else { 0 };       // 1

    // 10 + 3 + 9 + 4 + 5 + 2 + 1 + 1 = 35
    a + c + d + m.n + g.n + e2 + e3 + e
}
