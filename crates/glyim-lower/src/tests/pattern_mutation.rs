//! Direct `bind_pattern` fixtures: binding borrow kinds, tuple-variant field
//! indexing, slice prefix/suffix projections, and rest bindings.

use crate::builder::MirBuilder;
use crate::lower::{AdtDef, AdtKind, AdtVariant, LowerCtx};
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::def_id::{AdtId, LocalDefId};
use glyim_core::primitives::{IntTy, Mutability};
use glyim_mir::{
    AggregateKind, BorrowKind, Operand, ProjectionElem, Rvalue, StatementKind, TerminatorKind,
};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::adt_def::VariantStyle;
use glyim_type::*;
use glyim_typeck::thir::{self, PatternKind};

struct PatternCtx<'a> {
    ty_ctx: &'a TyCtx,
    adt: AdtDef,
}

impl LowerCtx for PatternCtx<'_> {
    fn ty_ctx(&self) -> &TyCtx {
        self.ty_ctx
    }
    fn adt_def(&self, _id: AdtId) -> AdtDef {
        self.adt.clone()
    }
    fn hir_body(&self, _owner: LocalDefId) -> Option<&glyim_hir::Body> {
        None
    }
    fn push_span(&self, _span: Span) {}
    fn pop_span(&self) {}
}

fn empty_body(return_ty: Ty) -> thir::Body {
    thir::Body {
        owner: glyim_core::def_id::DefId::new(
            glyim_core::def_id::CrateId::from_usize(0),
            LocalDefId::from_usize(0),
        ),
        params: vec![],
        return_ty,
        stmts: vec![],
        span: Span::DUMMY,
    }
}

fn binding_pat(ty: Ty, var_id: usize, name: glyim_core::interner::Name) -> thir::Pattern {
    thir::Pattern {
        kind: PatternKind::Binding {
            var_id: thir::LocalVarId::from_usize(var_id),
            name,
            mutability: Mutability::Not,
            binding_ty: None,
            subpattern: None,
        },
        ty,
        span: Span::DUMMY,
    }
}

fn collect_projections(b: &MirBuilder<'_>) -> Vec<ProjectionElem> {
    let mut out = Vec::new();
    for blk in b.basic_blocks.iter() {
        for st in blk.statements.iter() {
            if let StatementKind::Assign(place, rv) = &st.kind {
                out.extend(place.projection.iter().cloned());
                if let Rvalue::Use(Operand::Copy(p) | Operand::Move(p)) = rv {
                    out.extend(p.projection.iter().cloned());
                }
            }
        }
    }
    out
}

#[test]
fn ref_mut_binding_borrows_mutably() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let ref_mut_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Mut);
    let adt = AdtDef {
        variants: vec![],
        kind: AdtKind::Struct,
    };
    let ctx = m.freeze();
    let lctx = PatternCtx { ty_ctx: &ctx, adt };
    let body = empty_body(Ty::UNIT);
    let mut b = MirBuilder::new(&lctx, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let scrut = b.alloc_local(ref_mut_ty, Mutability::Mut, Span::DUMMY);
    let name = ctx.resolver().intern("v");
    let pat = thir::Pattern {
        kind: PatternKind::Binding {
            var_id: thir::LocalVarId::from_usize(9),
            name,
            mutability: Mutability::Not,
            binding_ty: Some(ref_mut_ty),
            subpattern: None,
        },
        ty: ref_mut_ty,
        span: Span::DUMMY,
    };
    b.bind_pattern(
        &pat,
        Some(glyim_mir::Place::new(scrut)),
        Some(glyim_mir::Place::new(scrut)),
        Span::DUMMY,
    );
    let has_mut = b.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                StatementKind::Assign(_, Rvalue::Ref(_, BorrowKind::Mut { .. }))
            )
        })
    });
    assert!(has_mut, "a ref-mut binding must emit a mutable borrow");
}

#[test]
fn shared_binding_borrows_shared() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let ref_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Not);
    let ctx = m.freeze();
    let lctx = PatternCtx {
        ty_ctx: &ctx,
        adt: AdtDef {
            variants: vec![],
            kind: AdtKind::Struct,
        },
    };
    let body = empty_body(Ty::UNIT);
    let mut b = MirBuilder::new(&lctx, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let scrut = b.alloc_local(ref_ty, Mutability::Not, Span::DUMMY);
    let pat = thir::Pattern {
        kind: PatternKind::Binding {
            var_id: thir::LocalVarId::from_usize(9),
            name: ctx.resolver().intern("v"),
            mutability: Mutability::Not,
            binding_ty: Some(ref_ty),
            subpattern: None,
        },
        ty: ref_ty,
        span: Span::DUMMY,
    };
    b.bind_pattern(
        &pat,
        Some(glyim_mir::Place::new(scrut)),
        Some(glyim_mir::Place::new(scrut)),
        Span::DUMMY,
    );
    let has_shared = b.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                StatementKind::Assign(_, Rvalue::Ref(_, BorrowKind::Shared))
            )
        })
    });
    assert!(has_shared);
}

#[test]
fn tuple_variant_struct_pattern_binds_by_position() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let substs = m.intern_substitution(vec![]);
    let enum_ty = m.mk_ty(TyKind::Adt(AdtId::from_usize(5002), substs));
    let adt = AdtDef {
        variants: vec![AdtVariant {
            fields: vec![i32_ty, i32_ty],
            style: VariantStyle::Tuple,
        }],
        kind: AdtKind::Enum,
    };
    let ctx = m.freeze();
    let lctx = PatternCtx { ty_ctx: &ctx, adt };
    let body = empty_body(Ty::UNIT);
    let mut b = MirBuilder::new(&lctx, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let scrut = b.alloc_local(enum_ty, Mutability::Not, Span::DUMMY);
    let empty_name = ctx.resolver().intern("");
    let p0 = binding_pat(i32_ty, 1, ctx.resolver().intern("x"));
    let p1 = binding_pat(i32_ty, 2, ctx.resolver().intern("y"));
    let pat = thir::Pattern {
        kind: PatternKind::Struct {
            adt_id: AdtId::from_usize(5002),
            variant_idx: 0,
            fields: vec![
                thir::FieldPat {
                    field: empty_name,
                    pattern: p0,
                    span: Span::DUMMY,
                },
                thir::FieldPat {
                    field: empty_name,
                    pattern: p1,
                    span: Span::DUMMY,
                },
            ],
            rest: false,
        },
        ty: enum_ty,
        span: Span::DUMMY,
    };
    b.bind_pattern(
        &pat,
        Some(glyim_mir::Place::new(scrut)),
        Some(glyim_mir::Place::new(scrut)),
        Span::DUMMY,
    );
    let projs = collect_projections(&b);
    let has_field0 = projs
        .iter()
        .any(|p| matches!(p, ProjectionElem::Field(idx) if idx.index() == 0));
    let has_field1 = projs
        .iter()
        .any(|p| matches!(p, ProjectionElem::Field(idx) if idx.index() == 1));
    assert!(
        has_field0 && has_field1,
        "tuple variant binds Field(0) and Field(1)"
    );
    let has_downcast = projs
        .iter()
        .any(|p| matches!(p, ProjectionElem::Downcast(_)));
    assert!(has_downcast, "enum struct pattern must insert a Downcast");
}

fn slice_pat_ctx(ty_ctx: &TyCtx) -> PatternCtx<'_> {
    PatternCtx {
        ty_ctx,
        adt: AdtDef {
            variants: vec![],
            kind: AdtKind::Struct,
        },
    }
}

#[test]
fn slice_pattern_prefix_and_suffix_use_stable_projections() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let slice_ty = m.mk_ty(TyKind::Slice(i32_ty));
    let ctx = m.freeze();
    let lctx = slice_pat_ctx(&ctx);
    let tb = ThirBuilder::new(Ty::UNIT, ctx.resolver().clone());
    let body = empty_body(Ty::UNIT);
    let mut b = MirBuilder::new(&lctx, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let scrut = b.alloc_local(slice_ty, Mutability::Not, Span::DUMMY);
    let prefix = vec![
        binding_pat(i32_ty, 1, tb.make_name("a")),
        binding_pat(i32_ty, 2, tb.make_name("b")),
    ];
    let suffix = vec![
        binding_pat(i32_ty, 3, tb.make_name("c")),
        binding_pat(i32_ty, 4, tb.make_name("d")),
    ];
    let pat = thir::Pattern {
        kind: PatternKind::Slice {
            prefix,
            slice: None,
            suffix,
        },
        ty: slice_ty,
        span: Span::DUMMY,
    };
    b.bind_pattern(
        &pat,
        Some(glyim_mir::Place::new(scrut)),
        Some(glyim_mir::Place::new(scrut)),
        Span::DUMMY,
    );
    let projs = collect_projections(&b);
    let has_prefix_min = projs.iter().any(|p| {
        matches!(
            p,
            ProjectionElem::ConstantIndex {
                offset: 0,
                min_length: 4,
                from_end: false
            }
        )
    });
    let has_suffix = projs.iter().any(|p| {
        matches!(
            p,
            ProjectionElem::ConstantIndex {
                offset: 2,
                min_length: 4,
                from_end: true
            }
        )
    });
    let has_suffix2 = projs.iter().any(|p| {
        matches!(
            p,
            ProjectionElem::ConstantIndex {
                offset: 1,
                min_length: 4,
                from_end: true
            }
        )
    });
    assert!(
        has_prefix_min,
        "prefix constant index min_length must be prefix+suffix"
    );
    assert!(
        has_suffix && has_suffix2,
        "suffix constant indices must count from end"
    );
}

#[test]
fn wild_rest_binding_is_skipped() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let slice_ty = m.mk_ty(TyKind::Slice(i32_ty));
    let arr_sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
    let len_const = glyim_type::Const {
        kind: glyim_type::ConstKind::Uint(2),
        ty: Ty::USIZE,
    };
    let arr_ty = m.mk_ty(TyKind::Array(i32_ty, len_const));
    let ctx = m.freeze();
    let lctx = slice_pat_ctx(&ctx);
    let tb = ThirBuilder::new(Ty::UNIT, ctx.resolver().clone());
    let body = empty_body(Ty::UNIT);
    let mut b = MirBuilder::new(&lctx, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let scrut = b.alloc_local(slice_ty, Mutability::Not, Span::DUMMY);
    let rest = thir::Pattern::wild(arr_ty, Span::DUMMY);
    let pat = thir::Pattern {
        kind: PatternKind::Slice {
            prefix: vec![binding_pat(i32_ty, 1, tb.make_name("a"))],
            slice: Some(Box::new(rest)),
            suffix: vec![],
        },
        ty: slice_ty,
        span: Span::DUMMY,
    };
    b.bind_pattern(
        &pat,
        Some(glyim_mir::Place::new(scrut)),
        Some(glyim_mir::Place::new(scrut)),
        Span::DUMMY,
    );
    let has_array_agg = b.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                StatementKind::Assign(_, Rvalue::Aggregate(AggregateKind::Array(_), _))
            )
        })
    });
    assert!(
        !has_array_agg,
        "a wild rest must not materialize an aggregate"
    );
    let _ = arr_sub;
}

#[test]
fn array_rest_binding_materializes_all_remaining_elements() {
    for int_kind in [false, true] {
        let mut m = test_ty_ctx();
        let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
        let arr_len_const = glyim_type::Const {
            kind: if int_kind {
                glyim_type::ConstKind::Int(3)
            } else {
                glyim_type::ConstKind::Uint(3)
            },
            ty: Ty::USIZE,
        };
        let rest_ty = m.mk_ty(TyKind::Array(i32_ty, arr_len_const));
        let scrut_len_const = glyim_type::Const {
            kind: glyim_type::ConstKind::Uint(4),
            ty: Ty::USIZE,
        };
        let scrut_ty = m.mk_ty(TyKind::Array(i32_ty, scrut_len_const));
        let ctx = m.freeze();
        let lctx = slice_pat_ctx(&ctx);
        let tb = ThirBuilder::new(Ty::UNIT, ctx.resolver().clone());
        let body = empty_body(Ty::UNIT);
        let mut b = MirBuilder::new(&lctx, &body);
        let entry = b.new_block();
        b.current_block = Some(entry);
        let scrut = b.alloc_local(scrut_ty, Mutability::Not, Span::DUMMY);
        let rest_pat = binding_pat(rest_ty, 9, tb.make_name("rest"));
        let pat = thir::Pattern {
            kind: PatternKind::Slice {
                prefix: vec![binding_pat(i32_ty, 1, tb.make_name("a"))],
                slice: Some(Box::new(rest_pat)),
                suffix: vec![],
            },
            ty: scrut_ty,
            span: Span::DUMMY,
        };
        b.bind_pattern(
            &pat,
            Some(glyim_mir::Place::new(scrut)),
            Some(glyim_mir::Place::new(scrut)),
            Span::DUMMY,
        );
        let agg_len = b.basic_blocks.iter().find_map(|blk| {
            blk.statements.iter().find_map(|s| match &s.kind {
                StatementKind::Assign(_, Rvalue::Aggregate(AggregateKind::Array(_), ops)) => {
                    Some(ops.len())
                }
                _ => None,
            })
        });
        assert_eq!(
            agg_len,
            Some(3),
            "array rest aggregate must contain every remaining element"
        );
    }
}

#[test]
fn slice_rest_binding_from_zero_has_no_offset_arithmetic() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let slice_ty = m.mk_ty(TyKind::Slice(i32_ty));
    let ref_slice_ty = m.mk_ref(Region::Erased, slice_ty, Mutability::Not);
    let ctx = m.freeze();
    let lctx = slice_pat_ctx(&ctx);
    let tb = ThirBuilder::new(Ty::UNIT, ctx.resolver().clone());
    let body = empty_body(Ty::UNIT);
    let mut b = MirBuilder::new(&lctx, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let scrut = b.alloc_local(ref_slice_ty, Mutability::Not, Span::DUMMY);
    let rest_ty = m_ref_slice_ty(&ctx, slice_ty, i32_ty);
    let rest_pat = binding_pat(rest_ty, 9, tb.make_name("rest"));
    let pat = thir::Pattern {
        kind: PatternKind::Slice {
            prefix: vec![],
            slice: Some(Box::new(rest_pat)),
            suffix: vec![],
        },
        ty: ref_slice_ty,
        span: Span::DUMMY,
    };
    b.bind_pattern(
        &pat,
        Some(glyim_mir::Place::new(scrut)),
        Some(glyim_mir::Place::new(scrut)),
        Span::DUMMY,
    );
    let has_sizeof = has_mir_const(&b, |k| matches!(k, glyim_mir::MirConstKind::SizeOf(_)));
    assert!(
        !has_sizeof,
        "a from=0 subslice must not emit an element-size constant"
    );
}

fn m_ref_slice_ty(ctx: &TyCtx, slice_ty: Ty, _elem: Ty) -> Ty {
    ctx.mk_ref(Region::Erased, slice_ty, Mutability::Not)
}

fn has_mir_const(b: &MirBuilder<'_>, pred: impl Fn(&glyim_mir::MirConstKind) -> bool) -> bool {
    b.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(_, rv) => rv_has_const(rv, &pred),
            _ => false,
        }) || term_has_const(&blk.terminator.kind, &pred)
    })
}

fn rv_has_const(rv: &Rvalue, pred: &impl Fn(&glyim_mir::MirConstKind) -> bool) -> bool {
    match rv {
        Rvalue::Use(op)
        | Rvalue::UnaryOp(_, op)
        | Rvalue::Cast(_, op, _)
        | Rvalue::Repeat(op, _) => op_has_const(op, pred),
        Rvalue::BinaryOp(_, ops) => ops.iter().any(|o| op_has_const(o, pred)),
        Rvalue::Aggregate(_, ops) => ops.iter().any(|o| op_has_const(o, pred)),
        _ => false,
    }
}

fn op_has_const(op: &Operand, pred: &impl Fn(&glyim_mir::MirConstKind) -> bool) -> bool {
    matches!(op, Operand::Constant(c) if pred(&c.kind))
}

fn term_has_const(term: &TerminatorKind, pred: &impl Fn(&glyim_mir::MirConstKind) -> bool) -> bool {
    match term {
        TerminatorKind::Call { func, args, .. } => {
            op_has_const(func, pred) || args.iter().any(|a| op_has_const(a, pred))
        }
        TerminatorKind::SwitchInt { discr, .. } => op_has_const(discr, pred),
        TerminatorKind::Assert { cond, .. } => op_has_const(cond, pred),
        _ => false,
    }
}

#[test]
fn slice_rest_binding_from_nonzero_uses_element_size() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let slice_ty = m.mk_ty(TyKind::Slice(i32_ty));
    let ref_slice_ty = m.mk_ref(Region::Erased, slice_ty, Mutability::Not);
    let ctx = m.freeze();
    let lctx = slice_pat_ctx(&ctx);
    let tb = ThirBuilder::new(Ty::UNIT, ctx.resolver().clone());
    let body = empty_body(Ty::UNIT);
    let mut b = MirBuilder::new(&lctx, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let scrut = b.alloc_local(ref_slice_ty, Mutability::Not, Span::DUMMY);
    let rest_pat = binding_pat(ref_slice_ty, 9, tb.make_name("rest"));
    let pat = thir::Pattern {
        kind: PatternKind::Slice {
            prefix: vec![binding_pat(i32_ty, 1, tb.make_name("a"))],
            slice: Some(Box::new(rest_pat)),
            suffix: vec![],
        },
        ty: ref_slice_ty,
        span: Span::DUMMY,
    };
    b.bind_pattern(
        &pat,
        Some(glyim_mir::Place::new(scrut)),
        Some(glyim_mir::Place::new(scrut)),
        Span::DUMMY,
    );
    let has_size = has_mir_const(&b, |k| matches!(k, glyim_mir::MirConstKind::Uint(4)));
    assert!(
        has_size,
        "a from=1 subslice over [i32] must advance by size_of::<i32>() == 4"
    );
}
