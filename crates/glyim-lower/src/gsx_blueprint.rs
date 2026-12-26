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
//! parameter for callers that already allocated one; callers that have not
//! can use the `*_synthetic` conveniences, which mint a collision-free ID
//! from a `glyim_def_map::SyntheticStaticAllocator` (reserved range above
//! `glyim_core::def_id::SYNTHETIC_STATIC_BASE`, disjoint from every
//! user-allocated def-map ID). The allocator is caller-owned — like the
//! builtin-FnDefId counter in `TyCtxMut`, mint state lives with the
//! compilation's owner, not in the immutable def-map or the frozen
//! `TyCtx` these functions receive — so wiring code holds one allocator
//! per compilation and passes `&mut` it here.
//!
//! This module is deliberately not wired into lowering yet: typeck folds
//! every GSX view to an SSR `String` (or the stage hand-off error), so
//! there is no THIR/MIR node a minted static could attach to without a
//! Retained host/mount call — out of scope for this slice. The functions
//! are pure (validate, then build) and have no SSR behavior of their own.

use glyim_core::def_id::StaticDefId;
use glyim_core::primitives::UintTy;
use glyim_def_map::SyntheticStaticAllocator;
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
/// `def_id` is the caller-allocated static id; prefer passing one minted
/// by a [`SyntheticStaticAllocator`] (see [`mint_blueprint_static_synthetic`])
/// so it cannot collide with a user `static` item. The returned constant's
/// type is the initializer's tuple type; codegen returns the global's
/// address for a `StaticRef`, so consumers must load through a `Deref`
/// projection for by-value reads, exactly as for user `static` items.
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
    Ok(wrap_static_ref(init, def_id, span))
}

/// Wrap a blueprint initializer in its immutable `StaticRef` constant.
fn wrap_static_ref(init: MirConst, def_id: StaticDefId, span: Span) -> MirConst {
    MirConst {
        ty: init.ty,
        kind: MirConstKind::StaticRef {
            def_id,
            init: Box::new(init),
            is_mut: false,
        },
        span,
    }
}

/// Error returned by the `*_synthetic` mint conveniences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlueprintMintError {
    /// The blueprint failed validation; no synthetic ID was consumed.
    Blueprint(BlueprintError),
    /// The reserved synthetic-static range is exhausted
    /// ([`glyim_core::def_id::SYNTHETIC_STATIC_BASE`]
    /// `..=u32::MAX` minted); nothing was minted.
    SyntheticStaticExhausted,
}

impl std::fmt::Display for BlueprintMintError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Blueprint(err) => write!(f, "invalid blueprint: {err}"),
            Self::SyntheticStaticExhausted => {
                write!(f, "synthetic static id range exhausted")
            }
        }
    }
}

impl std::error::Error for BlueprintMintError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Blueprint(err) => Some(err),
            Self::SyntheticStaticExhausted => None,
        }
    }
}

impl From<BlueprintError> for BlueprintMintError {
    fn from(err: BlueprintError) -> Self {
        Self::Blueprint(err)
    }
}

/// Mint a validated blueprint as an immutable `StaticRef`, allocating the
/// static's ID from `mint` (a caller-owned [`SyntheticStaticAllocator`],
/// one per compilation) instead of taking it as a parameter. The minted
/// ID is in the reserved synthetic range and cannot collide with any
/// user `static` item. Validation runs before minting, so an invalid
/// blueprint consumes no ID.
///
/// # Errors
/// [`BlueprintMintError::Blueprint`] for an invalid blueprint,
/// [`BlueprintMintError::SyntheticStaticExhausted`] when the reserved
/// range is exhausted.
pub fn mint_blueprint_static_synthetic(
    ctx: &TyCtx,
    blueprint: &Blueprint,
    mint: &mut SyntheticStaticAllocator,
    span: Span,
) -> Result<MirConst, BlueprintMintError> {
    let init = blueprint_const_aggregate(ctx, blueprint, span)?;
    let def_id = mint
        .mint_synthetic_static()
        .ok_or(BlueprintMintError::SyntheticStaticExhausted)?;
    Ok(wrap_static_ref(init, def_id, span))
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

/// [`mint_retained_blueprint_static`] with the static ID minted from
/// `mint` instead of passed in; see [`mint_blueprint_static_synthetic`].
///
/// # Errors
/// Propagates [`mint_blueprint_static_synthetic`]'s errors.
pub fn mint_retained_blueprint_static_synthetic(
    ctx: &TyCtx,
    vir: &Vir,
    mint: &mut SyntheticStaticAllocator,
    span: Span,
) -> Result<MirConst, BlueprintMintError> {
    let artifacts = glyim_gsx::emit::emit(vir, HostFlavor::Retained);
    mint_blueprint_static_synthetic(ctx, &artifacts.blueprint, mint, span)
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

    /// Cross-crate reachability of the public typeck GSX bridge: a HIR
    /// `GsxExpr` (the exact shape `check_gsx` consumes, carrying names
    /// interned in the `Interner` the bridge resolves through) converts
    /// via `glyim_typeck::gsx_ast_bridge` — no `FnCtxt` involved — then
    /// VIR → `emit(Retained)` → synthetic blueprint static, end to end.
    /// This is the call shape the eventual pipeline/lower wiring uses
    /// (`gsx_ast_bridge(&hir.interner, g, ..)`): the bridge reads only
    /// the interner, so this test's standalone `Interner` stands in for
    /// `CrateHir::interner` without fabricating empty HIR arenas the
    /// bridge never reads.
    #[test]
    fn public_typeck_bridge_mints_retained_static_end_to_end() {
        use glyim_core::interner::Interner;
        use glyim_hir::{GsxAttrHIR, GsxAttrValue, GsxChildHIR, GsxExpr, GsxTag};

        let interner = Interner::new();
        let hir_view = GsxExpr {
            tag: GsxTag::Intrinsic(interner.intern("section")),
            attrs: vec![GsxAttrHIR::Plain {
                name: interner.intern("class"),
                value: GsxAttrValue::Lit(interner.intern("counter")),
            }],
            children: vec![GsxChildHIR::Node(Box::new(GsxExpr {
                tag: GsxTag::Intrinsic(interner.intern("h1")),
                attrs: Vec::new(),
                children: vec![GsxChildHIR::Text(interner.intern("Hi"))],
                self_closing: false,
            }))],
            self_closing: false,
        };

        let root = glyim_typeck::gsx_ast_bridge(&interner, &hir_view, false, &[])
            .expect("static intrinsic view bridges to a GSX AST node");
        assert!(
            matches!(&root, glyim_gsx::ast::GsxNode::Element { tag, .. }
                if matches!(tag, glyim_gsx::ast::TagName::Intrinsic(t) if t == "section")),
            "bridged root must be the <section> element, got {root:?}"
        );

        // The bridge's rejection path is reachable cross-crate too: a
        // non-fragment component needs def-map resolution, which the
        // static bridge does not do.
        let component_view = GsxExpr {
            tag: GsxTag::Component(vec![interner.intern("Counter")]),
            attrs: Vec::new(),
            children: Vec::new(),
            self_closing: true,
        };
        assert!(
            glyim_typeck::gsx_ast_bridge(&interner, &component_view, false, &[]).is_none(),
            "component tags must not bridge statically"
        );

        let registry = glyim_gsx::schema::SchemaRegistry::standard();
        let vir = glyim_gsx::vir::VirBuilder::new(glyim_gsx::vir::VirOptions::default(), &registry)
            .build(&root);
        let expected = glyim_gsx::emit::emit(&vir, HostFlavor::Retained).blueprint;
        assert_eq!(expected.validate(), Ok(()));

        let ctx = test_frozen_ty_ctx();
        let mut mint = SyntheticStaticAllocator::new();
        let minted =
            mint_retained_blueprint_static_synthetic(&ctx, &vir, &mut mint, Span::DUMMY).unwrap();
        let MirConstKind::StaticRef { def_id, .. } = &minted.kind else {
            panic!("expected StaticRef, got {:?}", minted.kind);
        };
        assert!(def_id.is_synthetic(), "minted id must be synthetic");
        assert_eq!(def_id.synthetic_index(), Some(0));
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

    /// The synthetic convenience mints its own collision-free ID: minted
    /// IDs are synthetic, in-range, and monotonic across calls.
    #[test]
    fn mint_synthetic_allocates_reserved_ids() {
        let ctx = test_frozen_ty_ctx();
        let bp = well_formed();
        let mut mint = SyntheticStaticAllocator::new();

        let first = mint_blueprint_static_synthetic(&ctx, &bp, &mut mint, Span::DUMMY).unwrap();
        let second = mint_blueprint_static_synthetic(&ctx, &bp, &mut mint, Span::DUMMY).unwrap();
        let (
            MirConstKind::StaticRef { def_id: id1, .. },
            MirConstKind::StaticRef { def_id: id2, .. },
        ) = (&first.kind, &second.kind)
        else {
            panic!("expected StaticRefs");
        };
        assert!(id1.is_synthetic() && id2.is_synthetic());
        assert_eq!(id1.synthetic_index(), Some(0));
        assert_eq!(id2.synthetic_index(), Some(1));
        assert_eq!(minted_op_words(&first), Some(bp.ops.clone()));
        assert_eq!(minted_op_words(&second), Some(bp.ops.clone()));
    }

    /// Validation runs before minting: a rejected blueprint consumes no
    /// synthetic ID, and an exhausted allocator reports exhaustion
    /// instead of minting a colliding ID.
    #[test]
    fn mint_synthetic_validation_and_exhaustion() {
        let ctx = test_frozen_ty_ctx();
        let mut mint = SyntheticStaticAllocator::new();

        let mut bad = Blueprint::default();
        bad.push_op(BpOp::Text(9));
        assert!(matches!(
            mint_blueprint_static_synthetic(&ctx, &bad, &mut mint, Span::DUMMY),
            Err(BlueprintMintError::Blueprint(
                BlueprintError::StringIdOutOfRange { index: 0, id: 9 }
            ))
        ));
        assert_eq!(mint.minted(), 0, "invalid blueprint must not consume an ID");

        let mut exhausted = SyntheticStaticAllocator::new();
        let capacity = u32::MAX - glyim_core::def_id::SYNTHETIC_STATIC_BASE + 1;
        for _ in 0..capacity {
            exhausted.mint_synthetic_static().unwrap();
        }
        assert!(matches!(
            mint_blueprint_static_synthetic(&ctx, &well_formed(), &mut exhausted, Span::DUMMY),
            Err(BlueprintMintError::SyntheticStaticExhausted)
        ));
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
    #[test]
    fn mint_error_display_and_source_are_informative() {
        let exhausted = BlueprintMintError::SyntheticStaticExhausted;
        assert_eq!(exhausted.to_string(), "synthetic static id range exhausted");
        assert!(std::error::Error::source(&exhausted).is_none());

        let bp_err = BlueprintError::StringIdOutOfRange { index: 0, id: 9 };
        let wrapped = BlueprintMintError::Blueprint(bp_err);
        let text = wrapped.to_string();
        assert!(
            text.starts_with("invalid blueprint:"),
            "unexpected display: {text}"
        );
        assert!(std::error::Error::source(&wrapped).is_some());
    }

    #[test]
    fn minted_op_words_accepts_aggregate_constant() {
        let ctx = test_frozen_ty_ctx();
        let words = MirConst {
            kind: MirConstKind::Aggregate(vec![
                MirConst {
                    kind: MirConstKind::Uint(1),
                    ty: ctx.unit_ty(),
                    span: Span::DUMMY,
                },
                MirConst {
                    kind: MirConstKind::Uint(2),
                    ty: ctx.unit_ty(),
                    span: Span::DUMMY,
                },
            ]),
            ty: ctx.unit_ty(),
            span: Span::DUMMY,
        };
        let outer = MirConst {
            kind: MirConstKind::Aggregate(vec![words]),
            ty: ctx.unit_ty(),
            span: Span::DUMMY,
        };
        assert_eq!(minted_op_words(&outer), Some(vec![1, 2]));
    }
}
