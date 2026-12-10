//! M4.11 reference oracle — the brute-force layout core (plan §6 M4.11 / §5.3 CO-10).
//!
//! Plan acceptance line (M4.11): *"Reference oracles prototypes: Datalog
//! borrowck core, naive unifier, brute-force layout (CO-10) | `DoD`:
//! differential tests run in nightly tier."* The naive-unifier third
//! shipped in `glyim-solve`; the borrowck core in `glyim-borrowck`; this
//! module delivers the **brute-force layout** third: for a corpus of type
//! shapes it derives — by exhaustive search over byte offsets — the
//! *minimal valid* layout (every field in `[0, S)` at an aligned,
//! non-overlapping offset, `S` a multiple of the type align) and demands
//! that [`SimpleLayoutComputer`] produce exactly that size, plus offsets
//! that are themselves the minimal valid sequential placement.
//!
//! The brute-force face (`brute_force_layout_ref`) shares no code with
//! production: it scans candidate sizes and offset assignments directly
//! from the field size/align table, so any disagreement is a semantic
//! signal (CO-10: "readily checkable"). The nightly tier scales the case
//! count through `GLYIM_ORACLE_CASES`.

use crate::brute_force::{
    brute_force_array_stride, brute_force_direct_tag_min_size, brute_force_min_offsets,
    brute_force_min_size, brute_force_min_size_sequential, validate_aggregate_layout,
};
use crate::*;
use glyim_core::AdtId;
use glyim_core::arena::IndexVec;
use glyim_core::primitives::*;
use glyim_test::with_fresh_ty_ctx;
use glyim_type::{FieldIdx, Ty, TyKind};
use proptest::prelude::*;

// ---------------------------------------------------------------------------
// Type minting (same idioms as `struct_layout.rs` / `enum_layout.rs`).
// ---------------------------------------------------------------------------

fn mint_struct(ctx: &mut glyim_type::TyCtxMut, adt: usize, field_tys: Vec<Ty>) -> Ty {
    let mut fields: IndexVec<FieldIdx, glyim_type::FieldDef> = IndexVec::new();
    for (i, ty) in field_tys.iter().enumerate() {
        fields.push(glyim_type::FieldDef {
            name: ctx.resolver().intern(&format!("f{i}")),
            ty: *ty,
        });
    }
    let def = glyim_type::AdtDef {
        kind: glyim_type::AdtKind::Struct,
        fields,
        variants: vec![glyim_type::VariantDef {
            name: ctx.resolver().intern("S"),
            style: glyim_type::adt_def::VariantStyle::Unit,
            fields: IndexVec::new(),
        }],
        generic_params: vec![],
    };
    ctx.register_adt(AdtId::from_usize(adt), def);
    let substs = ctx.intern_substitution(vec![]);
    ctx.mk_adt(AdtId::from_usize(adt), substs)
}

fn mint_union(ctx: &mut glyim_type::TyCtxMut, adt: usize, field_tys: Vec<Ty>) -> Ty {
    let mut fields: IndexVec<FieldIdx, glyim_type::FieldDef> = IndexVec::new();
    for (i, ty) in field_tys.iter().enumerate() {
        fields.push(glyim_type::FieldDef {
            name: ctx.resolver().intern(&format!("u{i}")),
            ty: *ty,
        });
    }
    let def = glyim_type::AdtDef {
        kind: glyim_type::AdtKind::Union,
        fields,
        variants: vec![glyim_type::VariantDef {
            name: ctx.resolver().intern("U"),
            style: glyim_type::adt_def::VariantStyle::Unit,
            fields: IndexVec::new(),
        }],
        generic_params: vec![],
    };
    ctx.register_adt(AdtId::from_usize(adt), def);
    let substs = ctx.intern_substitution(vec![]);
    ctx.mk_adt(AdtId::from_usize(adt), substs)
}

/// A `variant_count`-variant enum whose `payload` variant carries one
/// field of the given type and every other variant is fieldless.
fn mint_enum(
    ctx: &mut glyim_type::TyCtxMut,
    adt: usize,
    variant_count: usize,
    payload: usize,
    payload_ty: Ty,
) -> Ty {
    let mut variants: Vec<glyim_type::VariantDef> = Vec::new();
    let mut top_fields: IndexVec<FieldIdx, glyim_type::FieldDef> = IndexVec::new();
    for v in 0..variant_count {
        let mut fields: IndexVec<FieldIdx, glyim_type::FieldDef> = IndexVec::new();
        if v == payload {
            fields.push(glyim_type::FieldDef {
                name: ctx.resolver().intern(&format!("v{v}_f0")),
                ty: payload_ty,
            });
            top_fields.push(glyim_type::FieldDef {
                name: ctx.resolver().intern(&format!("v{v}_top")),
                ty: payload_ty,
            });
        }
        variants.push(glyim_type::VariantDef {
            name: ctx.resolver().intern(&format!("V{v}")),
            style: glyim_type::adt_def::VariantStyle::Unit,
            fields,
        });
    }
    let def = glyim_type::AdtDef {
        kind: glyim_type::AdtKind::Enum,
        fields: top_fields,
        variants,
        generic_params: vec![],
    };
    ctx.register_adt(AdtId::from_usize(adt), def);
    let substs = ctx.intern_substitution(vec![]);
    ctx.mk_adt(AdtId::from_usize(adt), substs)
}

fn tuple_ty(ctx: &mut glyim_type::TyCtxMut, field_tys: Vec<Ty>) -> Ty {
    let args: Vec<glyim_type::GenericArg> = field_tys
        .into_iter()
        .map(glyim_type::GenericArg::Ty)
        .collect();
    let substs = ctx.intern_substitution(args);
    ctx.mk_ty(TyKind::Tuple(substs))
}

fn array_ty(ctx: &mut glyim_type::TyCtxMut, elem: Ty, count: u64) -> Ty {
    let count_const = glyim_type::Const {
        kind: glyim_type::ConstKind::Uint(u128::from(count)),
        ty: ctx.mk_ty(TyKind::Uint(UintTy::Usize)),
    };
    ctx.mk_ty(TyKind::Array(elem, count_const))
}

/// The production layout of `ty` under the `x86_64` target.
fn production(ctx: &glyim_type::TyCtx, ty: Ty) -> Layout {
    SimpleLayoutComputer::new(ctx, TargetInfo::x86_64())
        .layout_of(ty)
        .expect("production layout must succeed on the oracle corpus")
}

/// Production size/align of a primitive, for building field tables.
fn prim_size_align(ctx: &glyim_type::TyCtx, ty: Ty) -> (u64, u64) {
    let l = production(ctx, ty);
    (l.size.as_u64(), l.align.as_u64())
}

// ---------------------------------------------------------------------------
// The curated palette: one case per shape family the brute force covers.
// ---------------------------------------------------------------------------

/// A struct whose alignment gap is forced by field order: `{u8, i32}`
/// must come out at size 8 (the brute-force minimum over all placements).
#[test]
fn palette_struct_u8_i32_agrees() {
    let (ctx, ty) = with_fresh_ty_ctx(|c| {
        let t = [
            c.mk_ty(TyKind::Uint(UintTy::U8)),
            c.mk_ty(TyKind::Int(IntTy::I32)),
        ];
        mint_struct(c, 700, t.to_vec())
    });
    let layout = production(&ctx, ty);
    assert_eq!(layout.size.as_u64(), 8);
    assert_eq!(layout.align.as_u64(), 4);
    let fields = primitive_table(&ctx, &ty);
    assert_eq!(
        brute_force_min_size_sequential(&fields),
        8,
        "sequential brute force must agree"
    );
    assert_eq!(brute_force_min_size(&fields), 8, "lower bound must agree");
    assert_aggregate(&layout, &fields);
}

/// Three-field struct with two gaps: `{i32, u8, u16}` → offsets
/// `[0, 4, 6]`, size 8.
#[test]
fn palette_struct_i32_u8_u16_agrees() {
    let (ctx, ty) = with_fresh_ty_ctx(|c| {
        let t = [
            c.mk_ty(TyKind::Int(IntTy::I32)),
            c.mk_ty(TyKind::Uint(UintTy::U8)),
            c.mk_ty(TyKind::Uint(UintTy::U16)),
        ];
        mint_struct(c, 701, t.to_vec())
    });
    let layout = production(&ctx, ty);
    assert_eq!(layout.size.as_u64(), 8);
    let fields = primitive_table(&ctx, &ty);
    assert_eq!(brute_force_min_size_sequential(&fields), 8);
    assert_eq!(brute_force_min_size(&fields), 8);
    assert_eq!(brute_force_min_offsets(&fields), vec![0, 4, 6]);
    assert_aggregate(&layout, &fields);
}

/// Trailing packing: `{u16, u8, u8, u32}` → offsets `[0, 2, 3, 4]`, size 8.
#[test]
fn palette_struct_packed_tail_agrees() {
    let (ctx, ty) = with_fresh_ty_ctx(|c| {
        let t = [
            c.mk_ty(TyKind::Uint(UintTy::U16)),
            c.mk_ty(TyKind::Uint(UintTy::U8)),
            c.mk_ty(TyKind::Uint(UintTy::U8)),
            c.mk_ty(TyKind::Uint(UintTy::U32)),
        ];
        mint_struct(c, 702, t.to_vec())
    });
    let layout = production(&ctx, ty);
    let fields = primitive_table(&ctx, &ty);
    assert_eq!(brute_force_min_size_sequential(&fields), 8);
    assert_eq!(brute_force_min_size(&fields), 8);
    assert_eq!(brute_force_min_offsets(&fields), vec![0, 2, 3, 4]);
    assert_aggregate(&layout, &fields);
}

/// Tuples share the struct rules: `(u64, u8, u8)` → size 16 (align-8
/// rounding), offsets `[0, 8, 9]`.
#[test]
fn palette_tuple_agrees() {
    let (ctx, ty) = with_fresh_ty_ctx(|c| {
        let t = [
            c.mk_ty(TyKind::Uint(UintTy::U64)),
            c.mk_ty(TyKind::Uint(UintTy::U8)),
            c.mk_ty(TyKind::Uint(UintTy::U8)),
        ];
        tuple_ty(c, t.to_vec())
    });
    let layout = production(&ctx, ty);
    let fields = primitive_table(&ctx, &ty);
    assert_eq!(brute_force_min_size_sequential(&fields), 16);
    assert_eq!(brute_force_min_size(&fields), 16);
    assert_eq!(brute_force_min_offsets(&fields), vec![0, 8, 9]);
    assert_aggregate(&layout, &fields);
}

/// Unions keep their members: size/align = member maxima, every offset 0.
#[test]
fn palette_union_max_agrees() {
    let (ctx, ty) = with_fresh_ty_ctx(|c| {
        let t = [
            c.mk_ty(TyKind::Uint(UintTy::U8)),
            c.mk_ty(TyKind::Uint(UintTy::U32)),
        ];
        mint_union(c, 703, t.to_vec())
    });
    let layout = production(&ctx, ty);
    assert_eq!(layout.size.as_u64(), 4);
    assert_eq!(layout.align.as_u64(), 4);
    let fields = primitive_table(&ctx, &ty);
    let offsets: Vec<u64> = match &layout.fields {
        FieldsShape::Arbitrary { offsets } => offsets.iter().map(|o| o.as_u64()).collect(),
        _ => Vec::new(),
    };
    validate_aggregate_layout(
        layout.size.as_u64(),
        layout.align.as_u64(),
        &fields,
        &offsets,
        true,
    )
    .expect("union layout must satisfy the union invariants");
}

/// Arrays: stride = the minimal multiple of the element align that fits
/// the element; size = stride × count.
#[test]
fn palette_array_stride_agrees() {
    let (ctx, (ty, elem)) = with_fresh_ty_ctx(|c| {
        let elem = c.mk_ty(TyKind::Int(IntTy::I32));
        (array_ty(c, elem, 3), elem)
    });
    let layout = production(&ctx, ty);
    let (elem_size, elem_align) = prim_size_align(&ctx, elem);
    assert_eq!(
        brute_force_array_stride(elem_size, elem_align),
        4,
        "i32 array stride must be the brute-force minimum"
    );
    match &layout.fields {
        FieldsShape::Array { stride, count } => {
            assert_eq!(stride.as_u64(), 4);
            assert_eq!(*count, 3);
        }
        other => panic!("expected Array fields shape, got {other:?}"),
    }
    assert_eq!(layout.size.as_u64(), 12);
}

/// A two-variant direct-tag enum: tag u8 + i32 payload → size 8, align 4.
#[test]
fn palette_direct_tag_enum_agrees() {
    let (ctx, (ty, payload)) = with_fresh_ty_ctx(|c| {
        let payload = c.mk_ty(TyKind::Int(IntTy::I32));
        (mint_enum(c, 704, 2, 1, payload), payload)
    });
    let layout = production(&ctx, ty);
    let (payload_size, payload_align) = prim_size_align(&ctx, payload);
    // Tag: two variants need one byte of discriminant.
    assert_eq!(
        brute_force_direct_tag_min_size(1, &[(0, 1), (payload_size, payload_align)]),
        8,
        "direct-tag enum size must equal the brute-force minimum"
    );
    assert_eq!(layout.size.as_u64(), 8);
    assert_eq!(layout.align.as_u64(), 4);
}

/// Every production layout over the corpus satisfies the validity
/// invariants the brute force is built from.
#[test]
fn palette_layouts_are_valid() {
    let (ctx, corpus) = with_fresh_ty_ctx(|c| {
        let i32t = c.mk_ty(TyKind::Int(IntTy::I32));
        let u8t = c.mk_ty(TyKind::Uint(UintTy::U8));
        let u64t = c.mk_ty(TyKind::Uint(UintTy::U64));
        vec![
            (tuple_ty(c, vec![u8t, i32t]), false),
            (tuple_ty(c, vec![u64t, u8t, u8t]), false),
            (mint_struct(c, 705, vec![i32t, u8t, u64t]), false),
            (mint_union(c, 706, vec![u64t, u8t]), true),
        ]
    });
    for (ty, is_union) in &corpus {
        let layout = production(&ctx, *ty);
        let fields = primitive_table(&ctx, ty);
        if let FieldsShape::Arbitrary { offsets } = &layout.fields {
            validate_aggregate_layout(
                layout.size.as_u64(),
                layout.align.as_u64(),
                &fields,
                &offsets.iter().map(|o| o.as_u64()).collect::<Vec<_>>(),
                *is_union,
            )
            .expect("production layout must satisfy the brute-force invariants");
        }
    }
}

// ---------------------------------------------------------------------------
// Property: random field tables — production tuple layout vs brute force.
// ---------------------------------------------------------------------------

fn field_strategy() -> impl Strategy<Value = (u64, u64)> {
    prop_oneof![
        2 => Just((1, 1)), // u8
        2 => Just((2, 2)), // i16
        3 => Just((4, 4)), // i32
        2 => Just((8, 8)), // i64
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(oracle_cases()))]

    /// Plan M4.11 differential: for every generated field table, the
    /// production tuple size equals the brute-force minimum and the
    /// offsets are the minimal sequential placement.
    #[test]
    fn production_matches_brute_force(
        fields in proptest::collection::vec(field_strategy(), 1..=3),
    ) {
        let (ctx, ty) = with_fresh_ty_ctx(|c| {
            let tys: Vec<Ty> = fields
                .iter()
                .map(|(size, _)| match size {
                    1 => c.mk_ty(TyKind::Uint(UintTy::U8)),
                    2 => c.mk_ty(TyKind::Int(IntTy::I16)),
                    4 => c.mk_ty(TyKind::Int(IntTy::I32)),
                    _ => c.mk_ty(TyKind::Int(IntTy::I64)),
                })
                .collect();
            tuple_ty(c, tys)
        });
        let layout = production(&ctx, ty);
        prop_assert_eq!(
            layout.size.as_u64(),
            brute_force_min_size_sequential(&fields),
            "sequential size"
        );
        prop_assert!(
            layout.size.as_u64() >= brute_force_min_size(&fields),
            "size below the reorderable lower bound"
        );
        prop_assert_eq!(layout.align.as_u64(), fields.iter().map(|(_, a)| *a).max().unwrap_or(1), "align");
        prop_assert_eq!(brute_force_min_offsets(&fields), production_offsets(&layout), "offsets");
    }
}

fn production_offsets(layout: &Layout) -> Vec<u64> {
    match &layout.fields {
        FieldsShape::Arbitrary { offsets } => offsets.iter().map(|o| o.as_u64()).collect(),
        _ => Vec::new(),
    }
}

fn primitive_table(ctx: &glyim_type::TyCtx, ty: &Ty) -> Vec<(u64, u64)> {
    let kinds: Vec<Ty> = match ctx.ty_kind(*ty) {
        TyKind::Tuple(substs) => ctx
            .substitution_args(*substs)
            .iter()
            .filter_map(|a| match a {
                glyim_type::GenericArg::Ty(t) => Some(*t),
                _ => None,
            })
            .collect(),
        TyKind::Adt(adt, _) => ctx
            .adt_def(*adt)
            .map(|def| def.fields.iter().map(|f| f.ty).collect())
            .unwrap_or_default(),
        _ => vec![*ty],
    };
    kinds.iter().map(|t| prim_size_align(ctx, *t)).collect()
}

/// Property case count: `GLYIM_ORACLE_CASES` if set (nightly tier), else 256.
fn oracle_cases() -> u32 {
    std::env::var("GLYIM_ORACLE_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(256)
}

/// Shared assertion: production aggregate layout is exactly the brute-force
/// minimum and satisfies every validity invariant.
fn assert_aggregate(layout: &Layout, fields: &[(u64, u64)]) {
    assert_eq!(
        layout.size.as_u64(),
        brute_force_min_size_sequential(fields),
        "size (sequential minimum)"
    );
    assert!(
        layout.size.as_u64() >= brute_force_min_size(fields),
        "size below the reorderable lower bound"
    );
    if let FieldsShape::Arbitrary { offsets } = &layout.fields {
        let offs: Vec<u64> = offsets.iter().map(|o| o.as_u64()).collect();
        assert_eq!(offs, brute_force_min_offsets(fields), "offsets");
        validate_aggregate_layout(
            layout.size.as_u64(),
            layout.align.as_u64(),
            fields,
            &offs,
            false,
        )
        .expect("invariants");
    }
}
