//! Mutation-hardening tests (RG-08).
//!
//! Each block pins a boundary the mutation tool found the suite had left
//! unobserved: negative/`Int` array lengths, the niche-holder position rules,
//! every discriminant-width boundary, generic substitution through nested
//! ADTs/tuples, C/Glyim pass-mode boundaries, fat pointers to unsized
//! pointees, 32-bit target pointer sizes, and the brute-force search's
//! unpruned bound.

use crate::brute_force::brute_force_min_size;
use crate::*;
use glyim_core::arena::IndexVec;
use glyim_core::primitives::*;
use glyim_test::{test_frozen_ty_ctx, with_fresh_ty_ctx};

fn struct_def(ctx: &mut glyim_type::TyCtxMut, field_tys: Vec<Ty>) -> glyim_type::AdtDef {
    let mut fields: IndexVec<glyim_type::FieldIdx, glyim_type::FieldDef> = IndexVec::new();
    for (i, ty) in field_tys.into_iter().enumerate() {
        fields.push(glyim_type::FieldDef {
            name: ctx.resolver().intern(&format!("f{i}")),
            ty,
        });
    }
    glyim_type::AdtDef {
        kind: glyim_type::AdtKind::Struct,
        fields,
        variants: vec![glyim_type::VariantDef {
            name: ctx.resolver().intern("S"),
            style: glyim_type::adt_def::VariantStyle::Unit,
            fields: IndexVec::new(),
        }],
        generic_params: vec![],
    }
}

fn enum_def(ctx: &mut glyim_type::TyCtxMut, variants: Vec<Vec<Ty>>) -> glyim_type::AdtDef {
    let variant_defs: Vec<glyim_type::VariantDef> = variants
        .into_iter()
        .enumerate()
        .map(|(vi, field_tys)| {
            let mut fields: IndexVec<glyim_type::FieldIdx, glyim_type::FieldDef> = IndexVec::new();
            for (fi, ty) in field_tys.into_iter().enumerate() {
                fields.push(glyim_type::FieldDef {
                    name: ctx.resolver().intern(&format!("v{vi}_f{fi}")),
                    ty,
                });
            }
            glyim_type::VariantDef {
                name: ctx.resolver().intern(&format!("V{vi}")),
                style: glyim_type::adt_def::VariantStyle::Unit,
                fields,
            }
        })
        .collect();
    let mut top_fields: IndexVec<glyim_type::FieldIdx, glyim_type::FieldDef> = IndexVec::new();
    let mut i = 0;
    for v in &variant_defs {
        for f in v.fields.iter() {
            top_fields.push(glyim_type::FieldDef {
                name: ctx.resolver().intern(&format!("f{i}")),
                ty: f.ty,
            });
            i += 1;
        }
    }
    glyim_type::AdtDef {
        kind: glyim_type::AdtKind::Enum,
        fields: top_fields,
        variants: variant_defs,
        generic_params: vec![],
    }
}

fn adt_ty(ctx: &mut glyim_type::TyCtxMut, id: usize, args: Vec<GenericArg>) -> Ty {
    let substs = ctx.intern_substitution(args);
    ctx.mk_adt(glyim_core::AdtId::from_usize(id), substs)
}

fn make_enum(ctx: &mut glyim_type::TyCtxMut, id: usize, variants: Vec<Vec<Ty>>) -> Ty {
    let def = enum_def(ctx, variants);
    ctx.register_adt(glyim_core::AdtId::from_usize(id), def);
    adt_ty(ctx, id, vec![])
}

fn param_ty(ctx: &mut glyim_type::TyCtxMut, index: u32) -> Ty {
    ctx.mk_ty(TyKind::Param(glyim_type::ParamTy {
        index,
        name: ctx.resolver().intern(&format!("T{index}")),
    }))
}

fn array_ty(ctx: &mut glyim_type::TyCtxMut, elem: Ty, kind: glyim_type::ConstKind) -> Ty {
    let usize_ty = ctx.mk_ty(TyKind::Uint(UintTy::Usize));
    ctx.mk_ty(TyKind::Array(
        elem,
        glyim_type::Const { kind, ty: usize_ty },
    ))
}

#[test]
fn array_int_count_positive_negative_and_unknown() {
    let (ctx, (pos, neg, unknown)) = with_fresh_ty_ctx(|c| {
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let pos = array_ty(c, i32_ty, glyim_type::ConstKind::Int(3));
        let neg = array_ty(c, i32_ty, glyim_type::ConstKind::Int(-1));
        let unknown = array_ty(c, i32_ty, glyim_type::ConstKind::Bool(true));
        (pos, neg, unknown)
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(pos).expect("positive Int count arrays");
    assert_eq!(layout.size, Size::bytes(12));
    match &layout.fields {
        FieldsShape::Array { stride, count } => {
            assert_eq!(*stride, Size::bytes(4));
            assert_eq!(*count, 3);
        }
        other => panic!("expected Array fields, got {other:?}"),
    }
    assert!(
        matches!(computer.layout_of(neg), Err(LayoutError::SizeOverflow(_))),
        "a negative Int array length must be refused, not wrapped"
    );
    assert!(
        matches!(
            computer.layout_of(unknown),
            Err(LayoutError::UnknownType(_))
        ),
        "a non-integer array length is an unknown type"
    );
}

#[test]
fn niche_holder_in_middle_variant_is_not_used() {
    let (ctx, enum_ty) = with_fresh_ty_ctx(|c| {
        let bool_ty = c.bool_ty();
        make_enum(c, 400, vec![vec![], vec![bool_ty], vec![]])
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(enum_ty).unwrap();
    match &layout.variants {
        VariantsShape::Multiple { tag_encoding, .. } => assert!(
            matches!(tag_encoding, TagEncoding::Direct),
            "a middle-variant niche holder is rejected, got {tag_encoding:?}"
        ),
        other => panic!("expected Multiple variants, got {other:?}"),
    }
    assert_eq!(layout.size, Size::bytes(2));
}

#[test]
fn niche_holder_in_last_variant_uses_lower_block() {
    let (ctx, enum_ty) = with_fresh_ty_ctx(|c| {
        let bool_ty = c.bool_ty();
        make_enum(c, 401, vec![vec![], vec![bool_ty]])
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(enum_ty).unwrap();
    assert_eq!(layout.size, Size::bytes(1));
    match &layout.variants {
        VariantsShape::Multiple { tag_encoding, .. } => match tag_encoding {
            TagEncoding::Niche {
                untagged_variant,
                niche_variants,
                niche_start,
            } => {
                assert_eq!(*untagged_variant, 1);
                assert_eq!(niche_variants.clone(), 0..=0);
                assert_eq!(*niche_start, 2);
            }
            other => panic!("expected niche encoding, got {other:?}"),
        },
        other => panic!("expected Multiple variants, got {other:?}"),
    }
}

#[test]
fn char_field_has_codepoint_niche() {
    let (ctx, enum_ty) = with_fresh_ty_ctx(|c| {
        let char_ty = c.mk_ty(TyKind::Char);
        make_enum(c, 402, vec![vec![char_ty], vec![]])
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(enum_ty).unwrap();
    assert_eq!(layout.size, Size::bytes(4));
    match &layout.variants {
        VariantsShape::Multiple { tag_encoding, .. } => match tag_encoding {
            TagEncoding::Niche { niche_start, .. } => assert_eq!(*niche_start, 0x110000),
            other => panic!("char field must expose the codepoint niche, got {other:?}"),
        },
        other => panic!("expected Multiple variants, got {other:?}"),
    }
}

#[test]
fn nested_direct_enum_free_tail_must_cover_outer_variants() {
    let (ctx, outer_ty) = with_fresh_ty_ctx(|c| {
        // 255-variant direct enum: full U8 tag = 256, used = 255, so the
        // direct-tag free tail has exactly 1 value.
        let inner = make_enum(c, 403, (0..255).map(|_| vec![]).collect());
        // Outer needs 2 discriminants; the inner tail (1) is too small.
        make_enum(c, 404, vec![vec![inner], vec![], vec![]])
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(outer_ty).unwrap();
    match &layout.variants {
        VariantsShape::Multiple { tag_encoding, .. } => assert!(
            matches!(tag_encoding, TagEncoding::Direct),
            "outer must not niche into an inner tail that is too small, got {tag_encoding:?}"
        ),
        other => panic!("expected Multiple variants, got {other:?}"),
    }
    assert_eq!(layout.size, Size::bytes(2));
}

#[test]
fn nested_niche_last_holder_exposes_low_block_at_start_one() {
    let (ctx, outer_ty) = with_fresh_ty_ctx(|c| {
        let bool_ty = c.bool_ty();
        // Inner: variants [None, Some(bool)] -> niche_variants 0..=0, so the
        // free block is [sv_end + 1, full) = [1, 256).
        let inner = make_enum(c, 405, vec![vec![], vec![bool_ty]]);
        make_enum(c, 406, vec![vec![inner], vec![]])
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(outer_ty).unwrap();
    assert_eq!(layout.size, Size::bytes(1));
    match &layout.variants {
        VariantsShape::Multiple { tag_encoding, .. } => match tag_encoding {
            TagEncoding::Niche {
                niche_variants,
                niche_start,
                ..
            } => {
                assert_eq!(niche_variants.clone(), 1..=1);
                assert_eq!(*niche_start, 1);
            }
            other => panic!("expected niche encoding, got {other:?}"),
        },
        other => panic!("expected Multiple variants, got {other:?}"),
    }
}

#[test]
fn nested_niche_first_holder_exposes_zero_block() {
    let (ctx, outer_ty) = with_fresh_ty_ctx(|c| {
        let bool_ty = c.bool_ty();
        // Inner: variants [Some(bool), None] -> niche_variants 1..=1, so the
        // free block is [0, 1).
        let inner = make_enum(c, 407, vec![vec![bool_ty], vec![]]);
        make_enum(c, 408, vec![vec![inner], vec![]])
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(outer_ty).unwrap();
    assert_eq!(layout.size, Size::bytes(1));
    match &layout.variants {
        VariantsShape::Multiple { tag_encoding, .. } => match tag_encoding {
            TagEncoding::Niche { niche_start, .. } => assert_eq!(*niche_start, 0),
            other => panic!("expected niche encoding, got {other:?}"),
        },
        other => panic!("expected Multiple variants, got {other:?}"),
    }
}

#[test]
fn discriminant_width_boundaries_exact() {
    let (ctx, (c256, c257)) = with_fresh_ty_ctx(|c| {
        let e256 = make_enum(c, 409, (0..256).map(|_| vec![]).collect());
        let e257 = make_enum(c, 410, (0..257).map(|_| vec![]).collect());
        (e256, e257)
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let l256 = computer.layout_of(c256).unwrap();
    assert_eq!(l256.size, Size::bytes(1), "256 variants fit a U8 tag");
    match &l256.variants {
        VariantsShape::Multiple { tag, .. } => assert_eq!(*tag, Ty::U8),
        other => panic!("expected Multiple variants, got {other:?}"),
    }
    let l257 = computer.layout_of(c257).unwrap();
    assert_eq!(l257.size, Size::bytes(2), "257 variants need a U16 tag");
    match &l257.variants {
        VariantsShape::Multiple { tag, .. } => assert_eq!(*tag, Ty::U16),
        other => panic!("expected Multiple variants, got {other:?}"),
    }
}

#[test]
fn generic_struct_substitutes_param_field() {
    let (ctx, (concrete, missing)) = with_fresh_ty_ctx(|c| {
        let param = param_ty(c, 0);
        let def = struct_def(c, vec![param]);
        c.register_adt(glyim_core::AdtId::from_usize(411), def);
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let concrete = adt_ty(c, 411, vec![GenericArg::Ty(i32_ty)]);
        let missing = adt_ty(c, 411, vec![]);
        (concrete, missing)
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(concrete).unwrap();
    assert_eq!(layout.size, Size::bytes(4));
    assert_eq!(layout.align, Align::from_bytes(4).unwrap());
    assert!(matches!(
        computer.layout_of(missing),
        Err(LayoutError::UnknownType(_))
    ));
}

#[test]
fn generic_tuple_field_substitutes() {
    let (ctx, concrete) = with_fresh_ty_ctx(|c| {
        let param = param_ty(c, 0);
        let tuple_substs = c.intern_substitution(vec![GenericArg::Ty(param)]);
        let tuple = c.mk_ty(TyKind::Tuple(tuple_substs));
        let def = struct_def(c, vec![tuple]);
        c.register_adt(glyim_core::AdtId::from_usize(412), def);
        let i64_ty = c.mk_ty(TyKind::Int(IntTy::I64));
        adt_ty(c, 412, vec![GenericArg::Ty(i64_ty)])
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(concrete).unwrap();
    assert_eq!(layout.size, Size::bytes(8));
}

#[test]
fn generic_nested_adt_substitutes_recursively() {
    let (ctx, concrete) = with_fresh_ty_ctx(|c| {
        let param = param_ty(c, 0);
        let inner_def = struct_def(c, vec![param]);
        c.register_adt(glyim_core::AdtId::from_usize(413), inner_def);
        let inner = adt_ty(c, 413, vec![GenericArg::Ty(param)]);
        let outer_def = struct_def(c, vec![inner]);
        c.register_adt(glyim_core::AdtId::from_usize(414), outer_def);
        let i64_ty = c.mk_ty(TyKind::Int(IntTy::I64));
        adt_ty(c, 414, vec![GenericArg::Ty(i64_ty)])
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    let layout = computer.layout_of(concrete).unwrap();
    assert_eq!(layout.size, Size::bytes(8));
}

#[test]
fn c_abi_indirect_threshold_is_over_16_bytes() {
    let (ctx, (sig16, sig24, sig24_ret)) = with_fresh_ty_ctx(|c| {
        let i64_ty = c.mk_ty(TyKind::Int(IntTy::I64));
        let arr2 = array_ty(c, i64_ty, glyim_type::ConstKind::Int(2));
        let arr3 = array_ty(c, i64_ty, glyim_type::ConstKind::Int(3));
        let sig16 = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(arr2)]),
            output: c.unit_ty(),
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::C,
        };
        let sig24 = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(arr3)]),
            output: c.unit_ty(),
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::C,
        };
        let sig24_ret = FnSig {
            inputs: c.intern_substitution(vec![]),
            output: arr3,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::C,
        };
        (sig16, sig24, sig24_ret)
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    assert_eq!(
        computer.fn_abi_of(&sig16).unwrap().args[0].mode,
        PassMode::Direct
    );
    assert_eq!(
        computer.fn_abi_of(&sig24).unwrap().args[0].mode,
        PassMode::Indirect { meta_attrs: false }
    );
    assert_eq!(
        computer.fn_abi_of(&sig24_ret).unwrap().ret.mode,
        PassMode::Indirect { meta_attrs: false }
    );
}

#[test]
fn glyim_abi_composites_return_indirectly() {
    let (ctx, (tuple_sig, adt_sig)) = with_fresh_ty_ctx(|c| {
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let tuple_substs =
            c.intern_substitution(vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)]);
        let tuple = c.mk_ty(TyKind::Tuple(tuple_substs));
        let tuple_sig = FnSig {
            inputs: c.intern_substitution(vec![]),
            output: tuple,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let def = struct_def(c, vec![i32_ty, i32_ty]);
        c.register_adt(glyim_core::AdtId::from_usize(415), def);
        let adt = adt_ty(c, 415, vec![]);
        let adt_sig = FnSig {
            inputs: c.intern_substitution(vec![]),
            output: adt,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        (tuple_sig, adt_sig)
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    assert_eq!(
        computer.fn_abi_of(&tuple_sig).unwrap().ret.mode,
        PassMode::Indirect { meta_attrs: false }
    );
    assert_eq!(
        computer.fn_abi_of(&adt_sig).unwrap().ret.mode,
        PassMode::Indirect { meta_attrs: false }
    );
}

#[test]
fn fat_pointers_to_slices_and_str_are_two_words() {
    let (ctx, tys) = with_fresh_ty_ctx(|c| {
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let slice = c.mk_ty(TyKind::Slice(i32_ty));
        let string = c.mk_ty(TyKind::String);
        let ref_slice = c.mk_ref(Region::Erased, slice, Mutability::Not);
        let raw_slice = c.mk_ty(TyKind::RawPtr(slice, Mutability::Not));
        let ref_str = c.mk_ref(Region::Erased, string, Mutability::Not);
        let raw_str = c.mk_ty(TyKind::RawPtr(string, Mutability::Not));
        vec![ref_slice, raw_slice, ref_str, raw_str]
    });
    let computer = SimpleLayoutComputer::new(&ctx, TargetInfo::x86_64());
    for ty in tys {
        let layout = computer.layout_of(ty).unwrap();
        assert_eq!(layout.size, Size::bytes(16));
        assert_eq!(layout.align, Align::EIGHT);
        match &layout.fields {
            FieldsShape::Arbitrary { offsets } => {
                assert_eq!(offsets.len(), 2);
                assert_eq!(offsets[glyim_type::FieldIdx::from_usize(0)], Size::ZERO);
                assert_eq!(offsets[glyim_type::FieldIdx::from_usize(1)], Size::bytes(8));
            }
            other => panic!("expected Arbitrary offsets, got {other:?}"),
        }
    }
}

#[test]
fn target_info_reports_the_configured_target() {
    let ctx = test_frozen_ty_ctx();
    let computer =
        SimpleLayoutComputer::new(&ctx, TargetInfo::from_triple("i686-unknown-linux-gnu"));
    assert_eq!(computer.target_info().pointer_size(), 4);
    assert_eq!(computer.target_info().triple, "i686-unknown-linux-gnu");
    assert_eq!(computer.ptr_size(), Size::bytes(4));
    assert_eq!(computer.ptr_align(), Align::from_bytes(4).unwrap());
}

#[test]
fn align_as_u64_round_trips() {
    assert_eq!(Align::ONE.as_u64(), 1);
    assert_eq!(Align::from_bytes(4).unwrap().as_u64(), 4);
    assert_eq!(Align::EIGHT.as_u64(), 8);
    assert_eq!(Align::from_bytes(64).unwrap().as_u64(), 64);
}

#[test]
fn brute_force_unpruned_bound_covers_eight_aligned_fields() {
    let fields = vec![(1u64, 8u64); 8];
    assert_eq!(
        brute_force_min_size(&fields),
        64,
        "eight align-8 one-byte fields need 64 bytes"
    );
}
