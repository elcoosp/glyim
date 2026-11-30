//! Layout-parity oracle bench (plan M4.9).
//!
//! Dependency-free (`harness = false`), mirroring the `symbol_mangling`
//! bench: pins the cost of one full oracle pass over the fixed corpus —
//! canonical `glyim-layout` computation + production LLVM lowering +
//! LLVM `TargetData` measurement. The oracle is test/inspection
//! infrastructure, so the pinned budget is a *watch*, not a gate: a
//! sudden jump means the corpus grew or the lowering got heavier, both
//! worth knowing before a review leans on the oracle's runtime.
//! Run with:
//!
//! ```text
//! cargo bench -p glyim-codegen-llvm --bench layout_parity
//! ```

use std::hint::black_box;
use std::time::Instant;

use glyim_core::primitives::TargetInfo;
use glyim_test::with_fresh_ty_ctx;

use glyim_codegen_llvm::layout_oracle::{
    Disagreement, collect_layout_disagreements, parity_corpus,
};

const ITERATIONS: u32 = 64;

fn main() {
    let target = TargetInfo::x86_64();
    let (ctx, corpus) = with_fresh_ty_ctx(parity_corpus);
    println!("corpus types: {}", corpus.len());

    // Warm-up pass (also proves the corpus is disagreement-free before
    // timing it — a corpus that disagrees would make the bench lie).
    let warm = collect_layout_disagreements(&ctx, black_box(&corpus));
    assert!(
        warm.is_empty(),
        "the benched corpus must be in parity before timing; got {:?}",
        warm
    );

    let start = Instant::now();
    let mut acc = 0u64;
    for _ in 0..ITERATIONS {
        let disagreements: Vec<Disagreement> =
            collect_layout_disagreements(&ctx, black_box(&corpus));
        acc = acc.wrapping_add(disagreements.len() as u64);
    }
    let elapsed = start.elapsed();

    println!(
        "oracle pass x{ITERATIONS}: {:?} total, {:?} per pass, disagreement-acc {acc}",
        elapsed,
        elapsed / ITERATIONS
    );
    let per_type_ns = elapsed.as_nanos() / u128::from(ITERATIONS * corpus.len() as u32);
    println!("per-type oracle cost: ~{per_type_ns} ns");
}
