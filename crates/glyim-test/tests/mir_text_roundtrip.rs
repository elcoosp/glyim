//! Textual MIR round-trip property — plan §6 M5.7 / §5.3 CO-2 ("parse(print(m))
//! == m ... for random valid MIR").
//!
//! Pairs the M4.6 generator (`MirBodyGenerator`) with the `.gmir` textual
//! face: every generated body is rendered, re-parsed into the same
//! arena, re-rendered and compared — the CO-2 property answered kind-wise
//! (Ty handles are arena-allocated; `bodies_equal` decomposes through the
//! context), plus render idempotence (`print(parse(print(m))) ==
//! print(m)`). The case count scales through `GLYIM_ORACLE_CASES`
//! (default 256; the nightly tier raises it) — the same seed-space
//! scaling the reference oracles use.
//!
//! The generator's multi-block bodies are primitive-typed by
//! construction (plan M4.6: GAP-0009-safe arithmetic, linear `Goto`
//! chains), so every body lands inside the `.gmir` v1 surface; the
//! single-block well-formed generator emits `Ty::UNIT` locals, which the
//! v1 grammar prints as `unit` too.

use glyim_core::def_id::{CrateId, DefId, LocalDefId};
use glyim_core::primitives::IntTy;
use glyim_mir::Body;
use glyim_mir::text::{bodies_equal, parse_body, render_body};
use glyim_test::property::mir::MirBodyGenerator;
use glyim_test::test_ty_ctx;
use glyim_type::{TyCtxMut, TyKind};
use proptest::prelude::*;

fn owner() -> DefId {
    DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0))
}

/// The CO-2 property on one generated body: render → parse →
/// `bodies_equal`, plus render idempotence.
fn assert_round_trip(body: &Body, ctx: &mut TyCtxMut) {
    let text = render_body(body, ctx).expect("v1 generator bodies must render");
    let parsed = parse_body(&text, ctx).expect("rendered v1 text must parse");
    let rendered_again = render_body(&parsed, ctx).expect("parsed body must re-render");
    assert_eq!(text, rendered_again, "render must be idempotent:\n{text}");
    assert!(
        bodies_equal(body, &parsed, ctx),
        "CO-2 property failed: parse(print(m)) != m\n{text}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(oracle_cases()))]

    /// Multi-block bodies (plan M4.6 generator): the "random valid MIR"
    /// leg of the `M5.7` definition of done.
    #[test]
    fn multi_block_bodies_round_trip(seed in 0u64..4096) {
        let mut ctx = test_ty_ctx();
        let int_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let body = MirBodyGenerator::new(seed).generate_multi_block_body(owner(), int_ty);
        assert_round_trip(&body, &mut ctx);
    }

    /// Single-block well-formed bodies: the declaredness-generator leg.
    #[test]
    fn well_formed_bodies_round_trip(seed in 0u64..4096) {
        let mut ctx = test_ty_ctx();
        let body = MirBodyGenerator::new(seed).generate_well_formed_body(owner());
        assert_round_trip(&body, &mut ctx);
    }
}

/// Property case count: `GLYIM_ORACLE_CASES` if set (nightly tier), else 256.
fn oracle_cases() -> u32 {
    std::env::var("GLYIM_ORACLE_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(256)
}
