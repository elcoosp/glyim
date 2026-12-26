//! Block-scope and drop-flag behaviour of `MirBuilder` that is only
//! observable through the builder API itself.

use crate::builder::MirBuilder;
use crate::lower::lower_body;
use crate::tests::mock_lower_ctx::TestLowerCtx;
use crate::tests::thir_builder::ThirBuilder;
use glyim_core::def_id::CrateId;
use glyim_core::def_id::{DefId, LocalDefId};
use glyim_core::primitives::{IntTy, Mutability};
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::*;
use glyim_typeck::thir;
use glyim_typeck::thir::ExprKind;

fn unit_body(return_ty: Ty) -> thir::Body {
    thir::Body {
        owner: DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0)),
        params: vec![],
        return_ty,
        stmts: vec![],
        span: Span::DUMMY,
    }
}

#[test]
fn enter_and_leave_block_scope_emits_drop_for_droppable_local() {
    let mut ctx_mut = test_ty_ctx();
    let name = ctx_mut.resolver().intern("T");
    let param = ctx_mut.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }));
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let body = unit_body(Ty::UNIT);
    let mut b = MirBuilder::new(&mock, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let after = b.new_block();
    b.enter_block_scope();
    let local = b.alloc_local(param, Mutability::Mut, Span::DUMMY);
    assert_eq!(
        b.block_scopes.len(),
        1,
        "enter_block_scope must push a frame"
    );
    assert!(
        b.block_scopes[0].contains(&local),
        "droppable local must be tracked by the block frame"
    );
    b.leave_block_scope(after, Span::DUMMY);
    assert!(b.block_scopes.is_empty(), "leave_block_scope must pop");
    assert!(
        b.dropped_at_block_scope.contains(&local),
        "block-scope local must be marked dropped"
    );
    let has_drop = b.basic_blocks.iter().any(|blk| {
        matches!(
            &blk.terminator.kind,
            glyim_mir::TerminatorKind::Drop { place, .. } if place.local == local
        )
    });
    assert!(has_drop, "leave_block_scope must emit a Drop terminator");
}

#[test]
fn ensure_entry_flag_inits_initializes_once() {
    let mut ctx_mut = test_ty_ctx();
    let name = ctx_mut.resolver().intern("T");
    let param = ctx_mut.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }));
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let body = unit_body(Ty::UNIT);
    let mut b = MirBuilder::new(&mock, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let local = b.alloc_local(param, Mutability::Mut, Span::DUMMY);
    b.register_drop_flag_init(local, Span::DUMMY);
    let flag = *b.drop_flags.get(&local).expect("flag must be allocated");
    let count_bool_false = |b: &MirBuilder<'_>| -> usize {
        b.basic_blocks[glyim_mir::BasicBlockIdx::from_usize(0)]
            .statements
            .iter()
            .filter(|s| {
                matches!(
                    &s.kind,
                    glyim_mir::StatementKind::Assign(place, rv)
                        if place.local == flag
                            && matches!(
                                rv,
                                glyim_mir::Rvalue::Use(glyim_mir::Operand::Constant(c))
                                    if matches!(c.kind, glyim_mir::MirConstKind::Bool(false))
                            )
                )
            })
            .count()
    };
    b.ensure_entry_flag_inits(Span::DUMMY);
    assert_eq!(count_bool_false(&b), 1);
    b.ensure_entry_flag_inits(Span::DUMMY);
    assert_eq!(
        count_bool_false(&b),
        1,
        "entry flag init must be idempotent"
    );
}

#[test]
fn register_drop_flag_init_creates_true_flag() {
    let mut ctx_mut = test_ty_ctx();
    let name = ctx_mut.resolver().intern("T");
    let param = ctx_mut.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }));
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let body = unit_body(Ty::UNIT);
    let mut b = MirBuilder::new(&mock, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let local = b.alloc_local(param, Mutability::Mut, Span::DUMMY);
    b.register_drop_flag_init(local, Span::DUMMY);
    assert!(b.drop_flags.contains_key(&local));
    let has_true = b.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                glyim_mir::StatementKind::Assign(_, rv)
                    if matches!(
                        rv,
                        glyim_mir::Rvalue::Use(glyim_mir::Operand::Constant(c))
                            if matches!(c.kind, glyim_mir::MirConstKind::Bool(true))
                    )
            )
        })
    });
    assert!(has_true, "drop flag must be initialized to true");
}

#[test]
fn note_move_out_registers_partial_move_for_noncopy_local() {
    let mut ctx_mut = test_ty_ctx();
    let name = ctx_mut.resolver().intern("T");
    let param = ctx_mut.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }));
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let body = unit_body(Ty::UNIT);
    let mut b = MirBuilder::new(&mock, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    let local = b.alloc_local(param, Mutability::Mut, Span::DUMMY);
    let rv = glyim_mir::Rvalue::Use(glyim_mir::Operand::Move(glyim_mir::Place::new(local)));
    b.note_move_out(&rv, Span::DUMMY);
    assert!(
        b.drop_flags.contains_key(&local),
        "moving a droppable local out must register a partial-move flag"
    );
}

#[test]
fn lower_body_routes_tail_expression_into_return_slot() {
    let mut ctx_mut = test_ty_ctx();
    let i32_ty = ctx_mut.mk_ty(TyKind::Int(IntTy::I32));
    let interner = ctx_mut.resolver().clone();
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(i32_ty, interner);
    let e1 = b.expr(ExprKind::Literal(thir::Literal::Int(1, None)), i32_ty);
    let e2 = b.expr(ExprKind::Literal(thir::Literal::Int(2, None)), i32_ty);
    let body = b.into_body(
        vec![
            thir::Stmt::Let {
                name: {
                    let bb = ThirBuilder::new(i32_ty, ctx.resolver().clone());
                    bb.make_name("x")
                },
                ty: i32_ty,
                pat: thir::Pattern::wild(i32_ty, Span::DUMMY),
                init: Some(e1),
                span: Span::DUMMY,
            },
            thir::Stmt::Expr { expr: e2 },
        ],
        vec![],
    );
    let result = lower_body(&mock, &body);
    let last_assign_to_ret = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                glyim_mir::StatementKind::Assign(place, _) if place.local.to_raw() == 0
            )
        })
    });
    assert!(
        last_assign_to_ret,
        "the final tail expression must be written into return place _0"
    );
}

#[test]
fn unit_returning_fn_discards_nonunit_tail_value() {
    let mut ctx_mut = test_ty_ctx();
    let i32_ty = ctx_mut.mk_ty(TyKind::Int(IntTy::I32));
    let interner = ctx_mut.resolver().clone();
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let e1 = b.expr(ExprKind::Literal(thir::Literal::Int(5, None)), i32_ty);
    let body = b.into_body(vec![thir::Stmt::Expr { expr: e1 }], vec![]);
    let result = lower_body(&mock, &body);
    let assigned_unit = result.body.basic_blocks.iter().any(|blk| {
        blk.statements.iter().any(|s| {
            matches!(
                &s.kind,
                glyim_mir::StatementKind::Assign(place, rv)
                    if place.local.to_raw() == 0
                        && matches!(
                            rv,
                            glyim_mir::Rvalue::Use(glyim_mir::Operand::Constant(c))
                                if matches!(c.kind, glyim_mir::MirConstKind::Unit)
                        )
            )
        })
    });
    assert!(
        assigned_unit,
        "a value-producing tail in a () fn must store Unit, not the value"
    );
}

#[test]
fn lower_body_binds_parameter_pattern() {
    let mut ctx_mut = test_ty_ctx();
    let i32_ty = ctx_mut.mk_ty(TyKind::Int(IntTy::I32));
    let interner = ctx_mut.resolver().clone();
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let b = ThirBuilder::new(Ty::UNIT, interner);
    let name = b.make_name("p");
    let var_id = thir::LocalVarId::from_usize(7);
    let pat = b.pat(
        thir::PatternKind::Binding {
            var_id,
            name,
            mutability: Mutability::Not,
            binding_ty: None,
            subpattern: None,
        },
        i32_ty,
    );
    let param_local = thir::LocalVarId::from_usize(3);
    let body = b.into_body(
        vec![],
        vec![thir::Param {
            name,
            pat,
            local: param_local,
            ty: i32_ty,
            span: Span::DUMMY,
        }],
    );
    let result = lower_body(&mock, &body);
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );
    assert!(
        result.body.locals.len() >= 2,
        "parameter local must be allocated"
    );
}

#[test]
fn terminate_downgrades_self_loop_goto_to_unreachable() {
    use crate::lower_terminator::TerminatorExt;
    let mut ctx_mut = test_ty_ctx();
    let _ = ctx_mut.mk_ty(TyKind::Int(IntTy::I32));
    let interner = ctx_mut.resolver().clone();
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let tb = ThirBuilder::new(Ty::UNIT, interner);
    let body = tb.into_body(vec![], vec![]);
    let mut b = MirBuilder::new(&mock, &body);
    let entry = b.new_block();
    b.current_block = Some(entry);
    b.terminate(
        glyim_mir::TerminatorKind::Goto { target: entry },
        Span::DUMMY,
    );
    assert!(matches!(
        b.basic_blocks[entry].terminator.kind,
        glyim_mir::TerminatorKind::Unreachable
    ));
}

#[test]
fn terminate_keeps_nonself_goto() {
    use crate::lower_terminator::TerminatorExt;
    let ctx_mut = test_ty_ctx();
    let interner = ctx_mut.resolver().clone();
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    let tb = ThirBuilder::new(Ty::UNIT, interner);
    let body = tb.into_body(vec![], vec![]);
    let mut b = MirBuilder::new(&mock, &body);
    let entry = b.new_block();
    let other = b.new_block();
    b.current_block = Some(entry);
    b.terminate(
        glyim_mir::TerminatorKind::Goto { target: other },
        Span::DUMMY,
    );
    assert!(matches!(
        b.basic_blocks[entry].terminator.kind,
        glyim_mir::TerminatorKind::Goto { target } if target == other
    ));
}

#[test]
fn default_variant_index_by_name_returns_none() {
    use crate::lower::LowerCtx;
    use glyim_core::def_id::AdtId;
    let ctx_mut = test_ty_ctx();
    let interner = ctx_mut.resolver().clone();
    let name = interner.intern("Variant");
    let ctx = ctx_mut.freeze();
    let mock = TestLowerCtx::new(&ctx);
    assert_eq!(
        mock.variant_index_by_name(AdtId::from_usize(5001), name),
        None
    );
}
