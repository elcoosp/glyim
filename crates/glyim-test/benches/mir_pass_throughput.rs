//! M4.6 structured-fuzzing throughput bench.
//!
//! Dependency-free (`harness = false`), mirroring the reduction-throughput
//! bench: pins the cost of one seeded generate → optimize → validate →
//! interpret cycle. The fuzz farm's budget accounting (RG-01 CPU-hours)
//! and the CI smoke budget both price these cycles, so a sudden jump in
//! per-cycle cost changes the smoke tier's real coverage even with the
//! same `-runs` budget. Run with:
//!
//! ```text
//! cargo bench -p glyim-test --bench mir_pass_throughput
//! ```

use std::hint::black_box;
use std::time::Instant;

use glyim_core::CrateId;
use glyim_core::def_id::{DefId, LocalDefId};
use glyim_test::property::mir::MirBodyGenerator;
use glyim_test::property::mir_passes::drive_body_through_passes;
use glyim_test::test_ty_ctx;
use glyim_type::Ty;

const ITERATIONS: u32 = 200;

fn main() {
    let ctx = test_ty_ctx().freeze();
    let owner = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(1));

    // Warm-up + correctness pre-condition: the benched chain must be in
    // its contractual state (every generated body accepted) before timing.
    {
        let mut generator = MirBodyGenerator::new(0);
        let body = generator.generate_multi_block_body(owner, Ty::I32);
        drive_body_through_passes(&ctx, black_box(body))
            .expect("the benched chain must accept generated bodies");
    }

    let start = Instant::now();
    let mut acc = 0u64;
    for seed in 0..u64::from(ITERATIONS) {
        let mut generator = MirBodyGenerator::new(seed);
        let body = generator.generate_multi_block_body(owner, Ty::I32);
        let outcome =
            drive_body_through_passes(&ctx, black_box(body)).expect("generated body must drive");
        acc = acc.wrapping_add(outcome.statements_after as u64);
    }
    let elapsed = start.elapsed();

    println!(
        "generate+optimize+validate+interp x{ITERATIONS}: {elapsed:?} total, {:?} per cycle",
        elapsed / ITERATIONS
    );
    println!(
        "cycles/s: {}",
        u64::from(ITERATIONS) * 1_000_000_000 / elapsed.as_nanos() as u64
    );
    println!("post-opt statement acc: {acc}");
}
