//! GSX blueprint static minting: `glyim_gsx::blueprint::Blueprint` → MIR
//! constants (the MIR half of `Blueprint::to_static_source`).
//!
//! `to_static_source` emits the F10 shape as Rust text — three statics:
//! `<P>_OPS: [u32; N]`, `<P>_STRS: [&str; M]`, `<P>_SLOT_COUNT: u32`. The
//! MIR analogue minted here is a single immutable static whose initializer
//! is the tuple-shaped aggregate
//! `([u32; N], [String; M], u32)`:
//!
//! ```text
//! MirConstKind::StaticRef {
//!     def_id, is_mut: false,
//!     init: Aggregate([
//!         Aggregate([Uint(op_word), ..]),        // ops
//!         Aggregate([String(name), ..]),        // string table
//!         Uint(slot_count),
//!     ]),
//! }
//! ```
//!
//! Downstream already supports both halves: monomorphization scans
//! `StaticRef` initializers (`mono.rs`), and LLVM lowers `StaticRef` to a
//! lazily-emitted `__glyim_static_<id>` global and `Aggregate` by
//! per-index insertion (`glyim-codegen-llvm`). The `def_id` is taken as a
//! parameter because the def-map has no synthetic-static mint API yet (see
//! the call-site blockers in the originating work item): callers that can
//! allocate a real `StaticDefId` pass it in; nothing here invents one.
//!
//! This module is deliberately not wired into lowering yet: typeck folds
//! every GSX view to an SSR `String` (or the stage hand-off error), so
//! there is no THIR/MIR node a minted static could attach to without a
//! Retained host/mount call — out of scope for this slice. The functions
//! are pure (validate, then build) and have no SSR behavior of their own.

use glyim_core::def_id::StaticDefId;
use glyim_core::primitives::UintTy;
use glyim_gsx::blueprint::{Blueprint, BlueprintError};
use glyim_gsx::emit::HostFlavor;
use glyim_gsx::vir::Vir;
use glyim_mir::{MirConst, MirConstKind};
use glyim_span::Span;
use glyim_type::{Const, ConstKind, GenericArg, TyCtx, TyKind};

/// Build the `([u32; N], [String; M], u32)` aggregate initializer for a
/// validated blueprint: op words as `Uint`, string-table entries as
/// interned `String` names, and the slot count as a trailing `Uint`.
///
/// # Errors
/// Returns the blueprint's [`BlueprintError`] unchanged when
/// [`Blueprint::validate`] rejects the raw words (unknown tag, string id
/// out of range, unbalanced `Enter`/`Leave`) — an invalid blueprint never
/// becomes a MIR constant.
pub fn blueprint_const_aggregate(
    ctx: &TyCtx,
    blueprint: &Blueprint,
    span: Span,
) -> Result<MirConst, BlueprintError> {
    blueprint.validate()?;

    let usize_ty = ctx.mk_ty(TyKind::Uint(UintTy::Usize));
    let u32_ty = ctx.mk_ty(TyKind::Uint(UintTy::U32));
    let str_ty = ctx.mk_ty(TyKind::String);
    let len_const = |len: usize| Const {
        kind: ConstKind::Uint(len as u128),
        ty: usize_ty,
    };
    let ops_ty = ctx.mk_ty(TyKind::Array(u32_ty, len_const(blueprint.ops.len())));
    let strs_ty = ctx.mk_ty(TyKind::Array(str_ty, len_const(blueprint.strings.len())));
    let tuple_ty = ctx.mk_ty(TyKind::Tuple(ctx.intern_substitution(vec![
        GenericArg::Ty(ops_ty),
        GenericArg::Ty(strs_ty),
        GenericArg::Ty(u32_ty),
    ])));

    let word = |w: u32| MirConst {
        kind: MirConstKind::Uint(u128::from(w)),
        ty: u32_ty,
        span,
    };
    let ops_const = MirConst {
        kind: MirConstKind::Aggregate(blueprint.ops.iter().copied().map(word).collect()),
        ty: ops_ty,
        span,
    };
    let strs_const = MirConst {
        kind: MirConstKind::Aggregate(
            blueprint
                .strings
                .iter()
                .map(|s| MirConst {
                    kind: MirConstKind::String(ctx.resolver().intern(s)),
                    ty: str_ty,
                    span,
                })
                .collect(),
        ),
        ty: strs_ty,
        span,
    };
    let slot_count_const = MirConst {
        kind: MirConstKind::Uint(blueprint.slot_count() as u128),
        ty: u32_ty,
        span,
    };

    Ok(MirConst {
        kind: MirConstKind::Aggregate(vec![ops_const, strs_const, slot_count_const]),
        ty: tuple_ty,
        span,
    })
}

/// Mint a validated blueprint as an immutable `StaticRef` MIR constant:
/// the [`blueprint_const_aggregate`] initializer wrapped in
/// `StaticRef { def_id, is_mut: false }`, mirroring the three F10 statics
/// of [`Blueprint::to_static_source`] as one tuple-typed static.
///
/// `def_id` is the caller-minted static id (the def-map has no synthetic
/// mint API yet; see the module docs). The returned constant's type is
/// the initializer's tuple type; codegen returns the global's address for
/// a `StaticRef`, so consumers must load through a `Deref` projection for
/// by-value reads, exactly as for user `static` items.
///
/// # Errors
/// Propagates [`blueprint_const_aggregate`]'s validation error; an
/// invalid blueprint mints nothing.
pub fn mint_blueprint_static(
    ctx: &TyCtx,
    blueprint: &Blueprint,
    def_id: StaticDefId,
    span: Span,
) -> Result<MirConst, BlueprintError> {
    let init = blueprint_const_aggregate(ctx, blueprint, span)?;
    Ok(MirConst {
        ty: init.ty,
        kind: MirConstKind::StaticRef {
            def_id,
            init: Box::new(init),
            is_mut: false,
        },
        span,
    })
}

/// Mint the static for a view's **Retained** emission: encode the VIR via
/// `emit(vir, HostFlavor::Retained)` and mint the resulting blueprint.
/// (The blueprint encoding is flavor-independent — the flavor only gates
/// SSR/patch artifacts — so this is `encode_view` + [`mint_blueprint_static`].)
///
/// # Errors
/// Propagates the blueprint validation error from [`mint_blueprint_static`].
pub fn mint_retained_blueprint_static(
    ctx: &TyCtx,
    vir: &Vir,
    def_id: StaticDefId,
    span: Span,
) -> Result<MirConst, BlueprintError> {
    let artifacts = glyim_gsx::emit::emit(vir, HostFlavor::Retained);
    mint_blueprint_static(ctx, &artifacts.blueprint, def_id, span)
}

/// The op words of a minted blueprint static, in order — the inverse of
/// the ops aggregate inside the `StaticRef` initializer. Returns `None`
/// for any other constant shape. Exists so tests (and future mount-code
/// emitters) can read a minted static back without re-walking the nesting
/// by hand.
#[must_use]
pub fn minted_op_words(constant: &MirConst) -> Option<Vec<u32>> {
    let init = match &constant.kind {
        MirConstKind::StaticRef { init, .. } => init,
        MirConstKind::Aggregate(_) => constant,
        _ => return None,
    };
    let MirConstKind::Aggregate(parts) = &init.kind else {
        return None;
    };
    let ops = parts.first()?;
    let MirConstKind::Aggregate(words) = &ops.kind else {
        return None;
    };
    words
        .iter()
        .map(|w| match w.kind {
            MirConstKind::Uint(v) => u32::try_from(v).ok(),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyim_gsx::blueprint::BpOp;
    use glyim_test::test_frozen_ty_ctx;

    fn well_formed() -> Blueprint {
        let mut bp = Blueprint::default();
        let cls = bp.intern("counter");
        let txt = bp.intern("hi");
        bp.push_op(BpOp::Create(1));
        bp.push_op(BpOp::StaticProp(2, cls));
        bp.push_op(BpOp::Enter);
        bp.push_op(BpOp::Text(txt));
        bp.push_op(BpOp::SlotMarker(0));
        bp.push_op(BpOp::Leave);
        bp
    }

    /// A minted static is a `StaticRef` (immutable, caller-given id) whose
    /// initializer is `Aggregate([ops as Uint, strs as String, slot_count])`
    /// with the tuple/array types matching the F10 static shapes.
    #[test]
    fn mint_wraps_aggregate_in_static_ref() {
        let ctx = test_frozen_ty_ctx();
        let bp = well_formed();
        let def_id = StaticDefId::from_usize(4242);
        let minted = mint_blueprint_static(&ctx, &bp, def_id, Span::DUMMY).unwrap();

        let MirConstKind::StaticRef {
            def_id: got_id,
            init,
            is_mut,
        } = &minted.kind
        else {
            panic!("expected StaticRef, got {:?}", minted.kind);
        };
        assert_eq!(*got_id, def_id);
        assert!(!is_mut, "blueprint statics are immutable (F10 rodata)");

        // Tuple type ([u32; N], [String; M], u32).
        assert!(
            matches!(ctx.ty_kind(minted.ty), TyKind::Tuple(_)),
            "minted ty should be the ops/strs/slot-count tuple"
        );
        assert_eq!(minted.ty, init.ty);

        let MirConstKind::Aggregate(parts) = &init.kind else {
            panic!("expected Aggregate initializer, got {:?}", init.kind);
        };
        assert_eq!(parts.len(), 3);

        // Ops: Uint words identical to the blueprint's, typed [u32; N].
        let MirConstKind::Aggregate(words) = &parts[0].kind else {
            panic!("expected ops Aggregate");
        };
        let got_words: Vec<u32> = words
            .iter()
            .map(|w| match w.kind {
                MirConstKind::Uint(v) => v as u32,
                ref other => panic!("expected Uint op word, got {other:?}"),
            })
            .collect();
        assert_eq!(got_words, bp.ops);
        assert!(
            matches!(ctx.ty_kind(parts[0].ty), TyKind::Array(elem, len) if *elem == ctx.mk_ty(TyKind::Uint(UintTy::U32)) && len.kind == ConstKind::Uint(bp.ops.len() as u128)),
            "ops part must be [u32; N]"
        );

        // Strings: interned names resolving back to the blueprint table.
        let MirConstKind::Aggregate(strs) = &parts[1].kind else {
            panic!("expected strs Aggregate");
        };
        let got_strs: Vec<&str> = strs
            .iter()
            .map(|s| match s.kind {
                MirConstKind::String(name) => ctx.resolver().resolve(name),
                ref other => panic!("expected String table entry, got {other:?}"),
            })
            .collect();
        assert_eq!(
            got_strs,
            bp.strings.iter().map(String::as_str).collect::<Vec<_>>()
        );

        // Slot count trails as a u32 Uint.
        assert!(
            matches!(parts[2].kind, MirConstKind::Uint(1)),
            "slot count must be Uint(1), got {:?}",
            parts[2].kind
        );

        // The read-back helper agrees with the blueprint.
        assert_eq!(minted_op_words(&minted), Some(bp.ops.clone()));
    }

    /// Retained path: VIR → `emit(Retained)` → minted static whose words
    /// are exactly the retained artifacts' blueprint words.
    #[test]
    fn mint_retained_from_vir() {
        let ctx = test_frozen_ty_ctx();
        let wrapped = "fn __g() { <section class=\"counter\"><h1>\"Hi {s.name}\"</h1></section> }";
        let parsed = glyim_frontend::parse_to_syntax(wrapped, glyim_span::FileId::from_usize(0));
        let root = glyim_gsx::ast::gsx_from_parse(&parsed)
            .root
            .expect("test source has a GSX root");
        let registry = glyim_gsx::schema::SchemaRegistry::standard();
        let vir = glyim_gsx::vir::VirBuilder::new(glyim_gsx::vir::VirOptions::default(), &registry)
            .build(&root);

        let expected = glyim_gsx::emit::emit(&vir, HostFlavor::Retained).blueprint;
        assert_eq!(expected.validate(), Ok(()));
        assert!(expected.slot_count() >= 1, "the s.name hole is a slot");

        let def_id = StaticDefId::from_usize(7);
        let minted = mint_retained_blueprint_static(&ctx, &vir, def_id, Span::DUMMY).unwrap();
        assert!(
            matches!(&minted.kind, MirConstKind::StaticRef { def_id: id, .. } if *id == def_id)
        );
        assert_eq!(minted_op_words(&minted), Some(expected.ops.clone()));
    }

    /// Validation gate: unknown tags and out-of-range string ids mint
    /// nothing (no silently-decoded `Leave`, no dangling string index).
    #[test]
    fn mint_rejects_invalid_blueprints() {
        let ctx = test_frozen_ty_ctx();
        let def_id = StaticDefId::from_usize(1);

        let mut bad_tag = well_formed();
        bad_tag.ops.push(6 << 29);
        assert_eq!(
            mint_blueprint_static(&ctx, &bad_tag, def_id, Span::DUMMY).unwrap_err(),
            BlueprintError::UnknownTag {
                index: bad_tag.ops.len() - 1,
                tag: 6
            }
        );

        let mut bad_str = Blueprint::default();
        bad_str.push_op(BpOp::Text(9));
        assert_eq!(
            mint_blueprint_static(&ctx, &bad_str, def_id, Span::DUMMY).unwrap_err(),
            BlueprintError::StringIdOutOfRange { index: 0, id: 9 }
        );
    }

    /// Degenerate case: the empty blueprint mints empty aggregates and a
    /// zero slot count (mirroring `to_static_source`'s `[u32; 0]`/`[&str; 0]`).
    #[test]
    fn mint_empty_blueprint() {
        let ctx = test_frozen_ty_ctx();
        let minted = mint_blueprint_static(
            &ctx,
            &Blueprint::default(),
            StaticDefId::from_usize(0),
            Span::DUMMY,
        )
        .unwrap();
        assert_eq!(minted_op_words(&minted), Some(Vec::new()));
        let MirConstKind::StaticRef { init, .. } = &minted.kind else {
            panic!("expected StaticRef");
        };
        let MirConstKind::Aggregate(parts) = &init.kind else {
            panic!("expected Aggregate initializer");
        };
        assert!(matches!(parts[2].kind, MirConstKind::Uint(0)));
    }

    /// `minted_op_words` refuses non-blueprint constants.
    #[test]
    fn minted_op_words_rejects_other_shapes() {
        let ctx = test_frozen_ty_ctx();
        let other = MirConst {
            kind: MirConstKind::Uint(3),
            ty: ctx.bool_ty(),
            span: Span::DUMMY,
        };
        assert_eq!(minted_op_words(&other), None);
    }
}
