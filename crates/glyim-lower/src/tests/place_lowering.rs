//! Expression-to-place lowering arms (`StaticRef`, `Field`, `Ref`, `Deref`) and
//! field-move drop-flag registration on both ADT and generic parents.

use crate::builder::MirBuilder;
use crate::lower::{AdtDef, AdtKind, LowerCtx};
use crate::tests::mock_lower_ctx::TestLowerCtx;
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::def_id::{AdtId, ConstDefId, LocalDefId, StaticDefId};
use glyim_core::interner::Name;
use glyim_core::primitives::{IntTy, Mutability};
use glyim_mir::{MirConst, MirConstKind, Operand, ProjectionElem, Rvalue, StatementKind};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::*;
use glyim_typeck::thir::{self, ExprKind, Literal};

struct PlaceCtx<'a> {
    ty_ctx: &'a TyCtx,
    adt: AdtDef,
    field_name: Option<(Name, FieldIdx)>,
}

impl LowerCtx for PlaceCtx<'_> {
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
    fn field_index_by_name(
        &self,
        _adt_id: AdtId,
        _variant_idx: u32,
        name: Name,
    ) -> Option<FieldIdx> {
        match self.field_name {
            Some((n, idx)) if n == name => Some(idx),
            _ => None,
        }
    }
    fn const_value(&self, _def_id: ConstDefId, _substs: Substitution) -> Option<MirConst> {
        Some(MirConst {
            kind: MirConstKind::Unit,
            ty: Ty::UNIT,
            span: Span::DUMMY,
        })
    }
}

fn dest_place(b: &MirBuilder<'_>) -> Option<glyim_mir::Place> {
    b.basic_blocks.iter().find_map(|blk| {
        blk.statements.iter().find_map(|s| match &s.kind {
            StatementKind::Assign(place, _) => Some(place.clone()),
            _ => None,
        })
    })
}

#[test]
fn assignment_through_raw_deref_is_a_place() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let ptr_ty = m.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Not));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let mut b = ThirBuilder::new(Ty::UNIT, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("p", ptr_ty, None, &mut stmts);
    let lhs = b.expr(
        ExprKind::Unary {
            op: glyim_core::primitives::UnOp::Deref,
            operand: Box::new(b.var_ref_expr("p", ptr_ty)),
        },
        i32_ty,
    );
    let rhs = b.expr(ExprKind::Literal(Literal::Int(4, None)), i32_ty);
    stmts.push(thir::Stmt::Assign {
        lhs,
        rhs,
        span: Span::DUMMY,
    });
    let body = b.into_body(stmts, vec![]);
    let result = crate::lower::lower_body(&mock, &body);
    let has_deref = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(place, _) => place
                .projection
                .iter()
                .any(|p| matches!(p, ProjectionElem::Deref)),
            _ => false,
        })
    });
    assert!(has_deref, "*p = v must write through a Deref place");
}

#[test]
fn assignment_through_ref_expr_targets_inner_local() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let mut b = ThirBuilder::new(Ty::UNIT, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("x", i32_ty, None, &mut stmts);
    let name = b.make_name("x");
    let lhs = b.expr(
        ExprKind::Ref {
            mutability: Mutability::Not,
            operand: Box::new(b.var_ref_expr("x", i32_ty)),
        },
        m_ref(&ctx, i32_ty),
    );
    let rhs = b.expr(ExprKind::Literal(Literal::Int(4, None)), i32_ty);
    stmts.push(thir::Stmt::Assign {
        lhs,
        rhs,
        span: Span::DUMMY,
    });
    let body = b.into_body(stmts, vec![]);
    let mut mir = MirBuilder::new(&mock, &body);
    let entry = mir.new_block();
    mir.current_block = Some(entry);
    mir.lower_stmt(&body.stmts[0]);
    let x_local = *mir.var_map.get(&name).expect("x is bound");
    mir.lower_stmt(&body.stmts[1]);
    let dest = dest_place(&mir).expect("assignment emitted");
    assert_eq!(
        dest.local, x_local,
        "assigning through &x must target x itself, not a temp"
    );
}

fn m_ref(ctx: &TyCtx, ty: Ty) -> Ty {
    ctx.mk_ref(Region::Erased, ty, Mutability::Not)
}

#[test]
fn field_assignment_resolves_field_projection() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let adt = AdtId::from_usize(5005);
    let struct_ty = m.mk_ty(TyKind::Adt(adt, Substitution::empty()));
    let fname = m.resolver().intern("f");
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let lctx = PlaceCtx {
        ty_ctx: &ctx,
        adt: AdtDef {
            variants: vec![],
            kind: AdtKind::Struct,
        },
        field_name: Some((fname, FieldIdx::from_usize(0))),
    };
    let mut b = ThirBuilder::new(Ty::UNIT, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("s", struct_ty, None, &mut stmts);
    let lhs = b.expr(
        ExprKind::Field {
            receiver: Box::new(b.var_ref_expr("s", struct_ty)),
            field: fname,
            ty: i32_ty,
        },
        i32_ty,
    );
    let rhs = b.expr(ExprKind::Literal(Literal::Int(4, None)), i32_ty);
    let body = b.into_body(
        vec![thir::Stmt::Assign {
            lhs,
            rhs,
            span: Span::DUMMY,
        }],
        vec![],
    );
    let result = crate::lower::lower_body(&lctx, &body);
    let has_field = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(place, _) => place
                .projection
                .iter()
                .any(|p| matches!(p, ProjectionElem::Field(idx) if idx.index() == 0)),
            _ => false,
        })
    });
    assert!(has_field, "s.f = v must resolve to a Field(0) place");
}

#[test]
fn static_ref_assignment_materializes_deref_address_place() {
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let lctx = PlaceCtx {
        ty_ctx: &ctx,
        adt: AdtDef {
            variants: vec![],
            kind: AdtKind::Struct,
        },
        field_name: None,
    };
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let lhs = b.expr(ExprKind::StaticRef(StaticDefId::from_usize(3)), i32_ty);
    let rhs = b.expr(ExprKind::Literal(Literal::Int(4, None)), i32_ty);
    let body = b.into_body(
        vec![thir::Stmt::Assign {
            lhs,
            rhs,
            span: Span::DUMMY,
        }],
        vec![],
    );
    let result = crate::lower::lower_body(&lctx, &body);
    let has_static_ref = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(_, Rvalue::Use(Operand::Constant(c))) => {
                matches!(c.kind, MirConstKind::StaticRef { .. })
            }
            _ => false,
        })
    });
    let has_deref_place = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| match &s.kind {
            StatementKind::Assign(place, _) => place
                .projection
                .iter()
                .any(|p| matches!(p, ProjectionElem::Deref)),
            _ => false,
        })
    });
    assert!(
        has_static_ref,
        "StaticRef addr materialization must be emitted"
    );
    assert!(has_deref_place, "static write target must be a Deref place");
}

fn parent_adt_def() -> AdtDef {
    AdtDef {
        variants: vec![crate::lower::AdtVariant {
            fields: vec![],
            style: glyim_type::adt_def::VariantStyle::Struct,
        }],
        kind: AdtKind::Struct,
    }
}

#[test]
fn field_move_from_drop_implementing_parent_registers_drop_flag() {
    let mut m = test_ty_ctx();
    let string_ty = m.mk_ty(TyKind::String);
    let adt_id = AdtId::from_usize(5006);
    let parent_ty = m.mk_ty(TyKind::Adt(adt_id, Substitution::empty()));
    m.mark_has_drop(adt_id);
    let fname = m.resolver().intern("f");
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let lctx = PlaceCtx {
        ty_ctx: &ctx,
        adt: parent_adt_def(),
        field_name: Some((fname, FieldIdx::from_usize(0))),
    };
    let mut b = ThirBuilder::new(Ty::UNIT, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("p", parent_ty, None, &mut stmts);
    let field = b.expr(
        ExprKind::Field {
            receiver: Box::new(b.var_ref_expr("p", parent_ty)),
            field: fname,
            ty: string_ty,
        },
        string_ty,
    );
    stmts.push(thir::Stmt::Expr { expr: field });
    let body = b.into_body(stmts, vec![]);
    let mut mir = MirBuilder::new(&lctx, &body);
    let entry = mir.new_block();
    mir.current_block = Some(entry);
    let p_name = body
        .stmts
        .first()
        .and_then(|s| match s {
            thir::Stmt::Let { name, .. } => Some(*name),
            _ => None,
        })
        .expect("let name");
    // Bind the variable first.
    mir.lower_stmt(&body.stmts[0]);
    let p_local = *mir.var_map.get(&p_name).expect("p bound");
    mir.lower_stmt(&body.stmts[1]);
    assert!(
        mir.drop_flags.contains_key(&p_local),
        "moving a field out of a Drop parent must register a drop flag"
    );
}

#[test]
fn field_move_from_generic_parent_registers_drop_flag() {
    let mut m = test_ty_ctx();
    let name = m.resolver().intern("T");
    let param_ty = m.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }));
    let parent_adt_ty = m.mk_ty(TyKind::Adt(AdtId::from_usize(5007), Substitution::empty()));
    let fname = m.resolver().intern("f");
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let lctx = PlaceCtx {
        ty_ctx: &ctx,
        adt: AdtDef {
            variants: vec![],
            kind: AdtKind::Struct,
        },
        field_name: Some((fname, FieldIdx::from_usize(0))),
    };
    let mut b = ThirBuilder::new(Ty::UNIT, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("p", param_ty, None, &mut stmts);
    let mut recv = b.var_ref_expr("p", param_ty);
    recv.ty = parent_adt_ty;
    let field = b.expr(
        ExprKind::Field {
            receiver: Box::new(recv),
            field: fname,
            ty: param_ty,
        },
        param_ty,
    );
    stmts.push(thir::Stmt::Expr { expr: field });
    let body = b.into_body(stmts, vec![]);
    let mut mir = MirBuilder::new(&lctx, &body);
    let entry = mir.new_block();
    mir.current_block = Some(entry);
    let p_name = body
        .stmts
        .first()
        .and_then(|s| match s {
            thir::Stmt::Let { name, .. } => Some(*name),
            _ => None,
        })
        .expect("let name");
    mir.lower_stmt(&body.stmts[0]);
    let p_local = *mir.var_map.get(&p_name).expect("p bound");
    mir.lower_stmt(&body.stmts[1]);
    let _ = p_local;
    assert!(
        mir.drop_flags.contains_key(&p_local),
        "generic parent's drop flag must be kept even without a concrete Drop impl"
    );
}

#[test]
fn mut_ref_field_operand_emits_reborrow_temp() {
    use crate::tests::mock_lower_ctx::TestLowerCtx;
    let mut m = test_ty_ctx();
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let ref_mut_ty = m.mk_ref(Region::Erased, i32_ty, Mutability::Mut);
    let adt = AdtId::from_usize(5008);
    let struct_ty = m.mk_ty(TyKind::Adt(adt, Substitution::empty()));
    let fname = m.resolver().intern("f");
    let callee = glyim_core::def_id::FnDefId::from_usize(8100);
    let sig = FnSig {
        inputs: m.intern_substitution(vec![GenericArg::Ty(ref_mut_ty)]),
        output: Ty::UNIT,
        c_variadic: false,
        unsafety: glyim_core::primitives::Safety::Safe,
        abi: glyim_core::primitives::Abi::Glyim,
    };
    m.register_fn_sig(callee, sig);
    let empty = m.intern_substitution(vec![]);
    let fn_ty = m.mk_ty(TyKind::FnDef(callee, empty));
    let interner = m.resolver().clone();
    let ctx = m.freeze();
    let mut mock = TestLowerCtx::new(&ctx);
    mock.add_field_index(adt, 0, fname, FieldIdx::from_usize(0));
    let mut b = ThirBuilder::new(Ty::UNIT, interner);
    let mut stmts = Vec::new();
    b.add_let_binding("s", struct_ty, None, &mut stmts);
    let func = b.expr(ExprKind::FnRef(callee), fn_ty);
    let field = b.expr(
        ExprKind::Field {
            receiver: Box::new(b.var_ref_expr("s", struct_ty)),
            field: fname,
            ty: ref_mut_ty,
        },
        ref_mut_ty,
    );
    let call = b.expr(
        ExprKind::Call {
            func: Box::new(func),
            args: vec![field],
        },
        Ty::UNIT,
    );
    stmts.push(thir::Stmt::Expr { expr: call });
    let body = b.into_body(stmts, vec![]);
    let result = crate::lower::lower_body(&mock, &body);
    let has_mut_ref = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                StatementKind::Assign(_, Rvalue::Ref(_, glyim_mir::BorrowKind::Mut { .. }))
            )
        })
    });
    assert!(has_mut_ref, "&mut field operand must reborrow via a temp");
}
