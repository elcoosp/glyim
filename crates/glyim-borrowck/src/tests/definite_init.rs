//! GAP-0019: definite-initialization checking.
//!
//! A read of a `StorageLive`d local that no assignment initialized on
//! every reaching path is an error ("use of uninitialized value"),
//! while assigned-then-read locals (straight-line, both branches,
//! loop body assigning before the read) stay legal.

use crate::check_borrows;
use glyim_core::Mutability;
use glyim_mir::{Operand, Place, Rvalue, StatementKind};
use glyim_test::with_fresh_ty_ctx;

use super::mir_builder::{MirBodyBuilder, TestBorrowckCtx, assign_copy, goto, if_switch, ret};

fn const_assign(dest: glyim_mir::LocalIdx, ty: glyim_type::Ty) -> StatementKind {
    StatementKind::Assign(
        Place::new(dest),
        Rvalue::Use(Operand::Constant(glyim_mir::MirConst {
            kind: glyim_mir::MirConstKind::Int(1),
            ty,
            span: glyim_span::Span::DUMMY,
        })),
    )
}

fn has_uninitialized(errors: &[glyim_diag::GlyimDiagnostic]) -> bool {
    errors.iter().any(|e| e.message.contains("uninitialized"))
}

/// `StorageLive(x); _0 = x` — a deferred let read before assignment.
#[test]
fn read_before_assign_is_uninitialized() {
    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let i32_ty = ctx_mut.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32));
        let mut b = MirBodyBuilder::new(i32_ty);
        let x = b.add_local(i32_ty, Mutability::Mut);
        let bb0 = b.push_block(ret());
        b.push_stmt(bb0, StatementKind::StorageLive(x));
        b.push_stmt(bb0, assign_copy(glyim_mir::LocalIdx::from_usize(0), x));
        b.build()
    });
    let mock = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock, &body);
    assert!(
        has_uninitialized(&result.errors),
        "expected uninitialized error, got: {:?}",
        result.errors
    );
}

/// `StorageLive(x); x = 1; _0 = x` — assign before read is legal.
#[test]
fn assign_before_read_is_initialized() {
    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let i32_ty = ctx_mut.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32));
        let mut b = MirBodyBuilder::new(i32_ty);
        let x = b.add_local(i32_ty, Mutability::Mut);
        let bb0 = b.push_block(ret());
        b.push_stmt(bb0, StatementKind::StorageLive(x));
        b.push_stmt(bb0, const_assign(x, i32_ty));
        b.push_stmt(bb0, assign_copy(glyim_mir::LocalIdx::from_usize(0), x));
        b.build()
    });
    let mock = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock, &body);
    assert!(
        result.errors.is_empty(),
        "assign-before-read must be legal, got: {:?}",
        result.errors
    );
}

/// Assigned in only one branch, read after the join — uninitialized.
#[test]
fn assign_in_one_branch_only_is_uninitialized() {
    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let i32_ty = ctx_mut.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32));
        let bool_ty = ctx_mut.bool_ty();
        let mut b = MirBodyBuilder::new(i32_ty);
        let c = b.add_local(bool_ty, Mutability::Not);
        let x = b.add_local(i32_ty, Mutability::Mut);
        // bb0: live x, switch on c -> bb1 (assign) or bb2 (join)
        let bb0 = b.push_block(if_switch(c, bool_ty, 1, 2));
        b.push_stmt(bb0, StatementKind::StorageLive(x));
        let bb1 = b.push_block(goto(2));
        b.push_stmt(bb1, const_assign(x, i32_ty));
        let bb2 = b.push_block(ret());
        b.push_stmt(bb2, assign_copy(glyim_mir::LocalIdx::from_usize(0), x));
        b.build()
    });
    let mock = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock, &body);
    assert!(
        has_uninitialized(&result.errors),
        "one-branch assign then read must be uninitialized, got: {:?}",
        result.errors
    );
}

/// Assigned in both branches, read after the join — legal.
#[test]
fn assign_in_both_branches_is_initialized() {
    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let i32_ty = ctx_mut.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32));
        let bool_ty = ctx_mut.bool_ty();
        let mut b = MirBodyBuilder::new(i32_ty);
        let c = b.add_local(bool_ty, Mutability::Not);
        let x = b.add_local(i32_ty, Mutability::Mut);
        let bb0 = b.push_block(if_switch(c, bool_ty, 2, 1));
        b.push_stmt(bb0, StatementKind::StorageLive(x));
        let bb1 = b.push_block(goto(3));
        b.push_stmt(bb1, const_assign(x, i32_ty));
        let bb2 = b.push_block(goto(3));
        b.push_stmt(bb2, const_assign(x, i32_ty));
        let bb3 = b.push_block(ret());
        b.push_stmt(bb3, assign_copy(glyim_mir::LocalIdx::from_usize(0), x));
        b.build()
    });
    let mock = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock, &body);
    assert!(
        result.errors.is_empty(),
        "both-branch assign then read must be legal, got: {:?}",
        result.errors
    );
}

/// A loop that assigns before the in-body read stays legal (the read is
/// preceded by the assign on every iteration after the first, and the
/// back-edge must not poison the in-body state).
#[test]
fn loop_assign_before_read_is_initialized() {
    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let i32_ty = ctx_mut.mk_ty(glyim_type::TyKind::Int(glyim_core::primitives::IntTy::I32));
        let bool_ty = ctx_mut.bool_ty();
        let mut b = MirBodyBuilder::new(i32_ty);
        let c = b.add_local(bool_ty, Mutability::Not);
        let x = b.add_local(i32_ty, Mutability::Mut);
        let bb0 = b.push_block(goto(1));
        b.push_stmt(bb0, StatementKind::StorageLive(x));
        let bb1 = b.push_block(if_switch(c, bool_ty, 1, 2));
        b.push_stmt(bb1, const_assign(x, i32_ty));
        b.push_stmt(bb1, assign_copy(glyim_mir::LocalIdx::from_usize(0), x));
        let _bb2 = b.push_block(ret());
        b.build()
    });
    let mock = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock, &body);
    assert!(
        result.errors.is_empty(),
        "loop assign-before-read must be legal, got: {:?}",
        result.errors
    );
}
