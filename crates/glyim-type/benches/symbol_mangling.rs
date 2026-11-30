//! Symbol-mangling bench (plan M5.3 seam).
//!
//! Dependency-free (`harness = false`), mirroring the `intern_seed` bench:
//! pins the per-mangle cost of the [`glyim_type::Instance::symbol`] single
//! mangler and the [`glyim_type::Symbol::parse`] round-trip. The mangler
//! runs once per monomorphized item per compile and once per resolved call
//! site, so its per-call cost must stay flat. Run with:
//!
//! ```text
//! cargo bench -p glyim-type --bench symbol_mangling
//! ```

use std::hint::black_box;
use std::time::Instant;

use glyim_core::def_id::{FnDefId, StaticDefId};
use glyim_type::{Instance, ParsedSymbol, Substitution, Symbol};

const ITERATIONS: u32 = 1 << 16;

fn main() {
    // 1. The mangle face: the empty-substitution legacy form and the
    //    substituted form (the shape every generic instantiation pays).
    let start = Instant::now();
    let mut acc = 0u64;
    for i in 0..ITERATIONS {
        let substs = Substitution::from_parts(i & 0xff, (i & 0x0f) as u16);
        let symbol = Instance::new(FnDefId::from_usize(i as usize % 1024), substs).symbol();
        acc = acc.wrapping_add(symbol.as_str().len() as u64);
    }
    black_box(acc);
    let elapsed = start.elapsed();
    println!(
        "mangle: {ITERATIONS} in {elapsed:?} ({:.2} ns/mangle)",
        elapsed.as_nanos() as f64 / f64::from(ITERATIONS)
    );

    // 2. The static face (one format per static item).
    let start = Instant::now();
    let mut acc = 0u64;
    for i in 0..ITERATIONS {
        let symbol = Symbol::static_item(StaticDefId::from_usize(i as usize % 1024));
        acc = acc.wrapping_add(symbol.as_str().len() as u64);
    }
    black_box(acc);
    let elapsed = start.elapsed();
    println!(
        "static: {ITERATIONS} in {elapsed:?} ({:.2} ns/mangle)",
        elapsed.as_nanos() as f64 / f64::from(ITERATIONS)
    );

    // 3. The parse (round-trip) face — the property the linker-visible
    //    symbol table leans on.
    let start = Instant::now();
    let mut acc = 0u64;
    for i in 0..ITERATIONS {
        let substs = Substitution::from_parts(i & 0xff, (i & 0x0f) as u16);
        let symbol = Instance::new(FnDefId::from_usize(i as usize % 1024), substs).symbol();
        if let Some(ParsedSymbol::Fn { def_id, .. }) = Symbol::parse(symbol.as_str()) {
            acc = acc.wrapping_add(u64::from(def_id));
        }
    }
    black_box(acc);
    let elapsed = start.elapsed();
    println!(
        "parse: {ITERATIONS} in {elapsed:?} ({:.2} ns/parse)",
        elapsed.as_nanos() as f64 / f64::from(ITERATIONS)
    );
}
