// TOOL-CLI-CGU run-pass: the driver must accept `--codegen-units 2` and the
// program must still compile and run to a deterministic exit code when the
// monomorphized items are partitioned across two codegen units. The program
// forces several distinct instantiations of the same generic items so a CGU
// split that duplicates, drops, or mis-keys an instantiation (e.g. by DefId
// alone instead of (DefId, substitution)) changes the result:
//
//   * `id::<i32>` and `id::<bool>` of one generic fn;
//   * `Cell<T>` instantiated at i32 and bool, with `Cell::<T>::get`;
//   * `choose::<i32>` and `choose::<bool>` as two instantiations each.
//
// Each contribution is a distinct value, so any mis-partitioned
// instantiation changes the exit code.
//@ mode: run-pass
//@ expect-exit: 29
//@ compile-flags: --codegen-units 2
//@ feature: TOOL-CLI-CGU, TOOL-TEST-RUN-PASS
//@ backends: gam

fn id<T>(x: T) -> T {
    x
}

fn choose<T>(a: T, b: T, first: bool) -> T {
    if first { a } else { b }
}

struct Cell<T> {
    v: T,
}

impl<T> Cell<T> {
    fn get(self) -> T {
        self.v
    }
}

fn main() -> i32 {
    // id::<i32> = 11, id::<bool> = true.
    let a = id(11);
    let b = id(true);

    // Cell::<i32>::get = 7, Cell::<bool>::get = false.
    let ci = Cell { v: 7 };
    let c = ci.get();
    let cb = Cell { v: false };
    let d = cb.get();

    // choose::<i32> = 6, choose::<bool> = true, second choose::<i32> = 3.
    let e = choose(id(5), id(6), false);
    let f = choose(3, 9, true);
    let h = choose(false, true, false);

    // Cell::<i32>::get again = 2.
    let g2 = Cell { v: 2 };
    let g = g2.get();

    // 11 + 7 + 6 + 3 + 2 + 0 + 0 = 29
    let from_b = if b { 0 } else { 1 };
    let from_d = if d { 1 } else { 0 };
    let from_h = if h { 0 } else { 1 };
    a + c + e + f + g + from_b + from_d + from_h
}
