//! Textual MIR consumer walkthrough (plan M5.7, CO-2).
//!
//! Runs the full `.gmir` story on a generated multi-block body: render →
//! print the text → parse back → kind-wise structural comparison → run
//! the pass pipeline over the round-tripped body and print the optimized
//! text. The runnable proof of the CO-2 property on random valid MIR
//! plus the `glyim-mir-opt` workflow the data-driven fixtures pin.
//!
//! Run with:
//!
//! ```text
//! cargo run -p glyim-test --example textual_mir_walkthrough
//! ```

use std::sync::Arc;

use glyim_core::def_id::{CrateId, DefId, LocalDefId};
use glyim_core::primitives::IntTy;
use glyim_mir::text::{bodies_equal, parse_body, render_body};
use glyim_opt::{BuiltinMirPass, PassPlan, optimize_with_plan};
use glyim_test::property::mir::MirBodyGenerator;
use glyim_test::test_ty_ctx;
use glyim_type::{TyCtxMut, TyKind};

fn main() {
    let mut ctx: TyCtxMut = test_ty_ctx();
    let int_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
    let owner = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0));
    let body = MirBodyGenerator::new(42).generate_multi_block_body(owner, int_ty);

    // 1. Render: the .gmir text.
    let text = render_body(&body, &ctx).expect("generator body must render");
    println!("M5.7 textual MIR walkthrough (CO-2)");
    println!("{}", "-".repeat(64));
    println!("{text}");

    // 2. Parse back and compare kind-wise (the CO-2 property).
    let parsed = parse_body(&text, &mut ctx).expect("rendered text must parse");
    let re_rendered = render_body(&parsed, &ctx).expect("parsed body re-renders");
    println!("{}", "-".repeat(64));
    println!(
        "round trip: bodies_equal = {}, render idempotent = {}",
        bodies_equal(&body, &parsed, &ctx),
        re_rendered == text
    );
    assert!(bodies_equal(&body, &parsed, &ctx), "CO-2 property");
    assert_eq!(re_rendered, text, "render idempotence");

    // 3. Run the pass pipeline over the round-tripped body — the
    // `glyim-mir-opt` workflow the data-driven fixtures pin. `freeze` is
    // by-ref, so the same mutable context later renders the result.
    let frozen = ctx.freeze();
    let plan = PassPlan::from_passes(&[BuiltinMirPass::ConstantProp, BuiltinMirPass::Dce])
        .expect("non-empty plan");
    let optimized = optimize_with_plan(&frozen, Arc::new(parsed), &plan)
        .expect("generated bodies optimize cleanly");
    let optimized_text = render_body(&optimized.body, &ctx).expect("optimized body renders");
    println!("optimized body: {} bytes of .gmir", optimized_text.len());
}
