//! Textual MIR round-trip bench (plan §6 M5.7 / CO-2).
//!
//! Dependency-free (`harness = false`), mirroring the other watch
//! benches: pins the cost of one full `render → parse` cycle over a
//! fixed corpus of generated multi-block bodies — the throughput a
//! data-driven pass suite (and the `glyim-mir-opt` CLI) pays per body.
//! The pinned budget is a *watch*, not a gate.
//! Run with:
//!
//! ```text
//! cargo bench -p glyim-test --bench mir_text
//! ```

use std::hint::black_box;
use std::time::Instant;

use glyim_core::def_id::{CrateId, DefId, LocalDefId};
use glyim_core::primitives::IntTy;
use glyim_mir::text::{bodies_equal, parse_body, render_body};
use glyim_test::property::mir::MirBodyGenerator;
use glyim_test::test_ty_ctx;
use glyim_type::{TyCtxMut, TyKind};

fn owner() -> DefId {
    DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut ctx: TyCtxMut = test_ty_ctx();
    let int_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
    let bodies: Vec<_> = (0..32)
        .map(|seed| MirBodyGenerator::new(seed).generate_multi_block_body(owner(), int_ty))
        .collect();

    let start = Instant::now();
    let mut total_bytes = 0usize;
    let mut texts = Vec::new();
    for body in &bodies {
        let text = render_body(body, &ctx).map_err(|err| format!("render failed: {err:?}"))?;
        total_bytes += text.len();
        texts.push(text);
    }
    let render = start.elapsed();

    let start = Instant::now();
    let mut parsed = Vec::new();
    for text in &texts {
        parsed.push(parse_body(text, &mut ctx).map_err(|err| format!("parse failed: {err:?}"))?);
    }
    let parse = start.elapsed();

    let mut equal = 0usize;
    for (body, parsed) in bodies.iter().zip(parsed.iter()) {
        if bodies_equal(body, parsed, &ctx) {
            equal += 1;
        }
    }
    println!("textual MIR bench (plan M5.7 / CO-2)");
    println!(
        "  render: {render:?} over {} bodies ({total_bytes} bytes)",
        bodies.len()
    );
    println!("  parse:  {parse:?} over {} bodies", texts.len());
    println!("  round-trip agreement: {equal}/{}", bodies.len());
    assert_eq!(equal, bodies.len(), "bench corpus must round-trip");
    black_box((texts, parsed));
    Ok(())
}
