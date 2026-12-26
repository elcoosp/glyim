//! Tests for write conflicts — assigning to a place that is borrowed.

use crate::check_borrows;
use glyim_core::Mutability;
use glyim_mir::{BorrowKind, StatementKind};
use glyim_test::{assert_has_errors, assert_no_errors, with_fresh_ty_ctx};
use glyim_type::Region;

use super::mir_builder::{MirBodyBuilder, TestBorrowckCtx, assign_borrow, assign_copy, goto, ret};

/// Write to shared-borrowed place across blocks → error.
///
///   BB0: `local_2` = &shared `local_1`; goto BB1
///   BB1: `local_1` = copy `local_3`; `local_4` = copy `local_2`; return
///
/// Even a shared borrow prevents writes to the borrowed place.
#[test]
fn write_to_shared_borrowed_place_across_blocks_error() {
    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let bool_ty = ctx_mut.bool_ty();
        let ref_bool = ctx_mut.mk_ref(Region::Erased, bool_ty, Mutability::Not);

        let mut b = MirBodyBuilder::new(bool_ty);
        let local_1 = b.add_local(bool_ty, Mutability::Mut);
        let local_2 = b.add_local(ref_bool, Mutability::Not);
        let local_3 = b.add_local(bool_ty, Mutability::Not);
        let local_4 = b.add_local(bool_ty, Mutability::Not);

        let bb0 = b.push_block(goto(1));
        b.push_stmt(bb0, assign_borrow(local_2, local_1, BorrowKind::Shared));

        let bb1 = b.push_block(ret());
        b.push_stmt(
            bb1,
            StatementKind::Assign(
                glyim_mir::Place::new(local_1),
                glyim_mir::Rvalue::Use(glyim_mir::Operand::Copy(glyim_mir::Place::new(local_3))),
            ),
        );
        b.push_stmt(bb1, assign_copy(local_4, local_2));

        b.build()
    });

    let mock_ctx = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock_ctx, &body);
    assert_has_errors(&result.errors);
}

/// Write to shared-borrowed place after borrow expires → no error.
///
///   BB0: `local_2` = &shared `local_1`; `local_3` = copy `local_2`; goto BB1
///   BB1: `local_1` = copy `local_4`; return
///
#[test]
fn write_after_shared_borrow_expires_no_error() {
    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let bool_ty = ctx_mut.bool_ty();
        let ref_bool = ctx_mut.mk_ref(Region::Erased, bool_ty, Mutability::Not);

        let mut b = MirBodyBuilder::new(bool_ty);
        let local_1 = b.add_local(bool_ty, Mutability::Mut);
        let local_2 = b.add_local(ref_bool, Mutability::Not);
        let local_3 = b.add_local(bool_ty, Mutability::Not);
        let local_4 = b.add_local(bool_ty, Mutability::Not);

        let bb0 = b.push_block(goto(1));
        b.push_stmt(bb0, assign_borrow(local_2, local_1, BorrowKind::Shared));
        b.push_stmt(bb0, assign_copy(local_3, local_2)); // last use of local_2

        let bb1 = b.push_block(ret());
        b.push_stmt(
            bb1,
            StatementKind::Assign(
                glyim_mir::Place::new(local_1),
                glyim_mir::Rvalue::Use(glyim_mir::Operand::Copy(glyim_mir::Place::new(local_4))),
            ),
        );

        b.build()
    });

    let mock_ctx = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock_ctx, &body);
    assert_no_errors(&result.errors);
}

/// Write to mut-borrowed place across blocks → error.
///
///   BB0: `local_2` = &mut `local_1`; goto BB1
///   BB1: `local_1` = copy `local_3`; `local_4` = copy `local_2`; return
#[test]
fn write_to_mut_borrowed_place_across_blocks_error() {
    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let bool_ty = ctx_mut.bool_ty();
        let ref_mut_bool = ctx_mut.mk_ref(Region::Erased, bool_ty, Mutability::Mut);

        let mut b = MirBodyBuilder::new(bool_ty);
        let local_1 = b.add_local(bool_ty, Mutability::Mut);
        let local_2 = b.add_local(ref_mut_bool, Mutability::Mut);
        let local_3 = b.add_local(bool_ty, Mutability::Not);
        let local_4 = b.add_local(bool_ty, Mutability::Not);

        let bb0 = b.push_block(goto(1));
        b.push_stmt(
            bb0,
            assign_borrow(
                local_2,
                local_1,
                BorrowKind::Mut {
                    allow_two_phase_borrow: false,
                },
            ),
        );

        let bb1 = b.push_block(ret());
        b.push_stmt(
            bb1,
            StatementKind::Assign(
                glyim_mir::Place::new(local_1),
                glyim_mir::Rvalue::Use(glyim_mir::Operand::Copy(glyim_mir::Place::new(local_3))),
            ),
        );
        b.push_stmt(bb1, assign_copy(local_4, local_2));

        b.build()
    });

    let mock_ctx = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock_ctx, &body);
    assert_has_errors(&result.errors);
}

/// Write to a different place while another is borrowed → no error.
///
///   BB0: `local_2` = &shared `local_1`; goto BB1
///   BB1: `local_3` = copy `local_4`; `local_5` = copy `local_2`; return
#[test]
fn write_to_different_place_while_borrowed_no_error() {
    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let bool_ty = ctx_mut.bool_ty();
        let ref_bool = ctx_mut.mk_ref(Region::Erased, bool_ty, Mutability::Not);

        let mut b = MirBodyBuilder::new(bool_ty);
        let local_1 = b.add_local(bool_ty, Mutability::Not);
        let local_2 = b.add_local(ref_bool, Mutability::Not);
        let local_3 = b.add_local(bool_ty, Mutability::Mut);
        let local_4 = b.add_local(bool_ty, Mutability::Not);
        let local_5 = b.add_local(bool_ty, Mutability::Not);

        let bb0 = b.push_block(goto(1));
        b.push_stmt(bb0, assign_borrow(local_2, local_1, BorrowKind::Shared));

        let bb1 = b.push_block(ret());
        b.push_stmt(
            bb1,
            StatementKind::Assign(
                glyim_mir::Place::new(local_3),
                glyim_mir::Rvalue::Use(glyim_mir::Operand::Copy(glyim_mir::Place::new(local_4))),
            ),
        );
        b.push_stmt(bb1, assign_copy(local_5, local_2));

        b.build()
    });

    let mock_ctx = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock_ctx, &body);
    assert_no_errors(&result.errors);
}

/// Reading through the borrowed reference itself (`*r`) is the use the
/// borrow exists for — it must not conflict with its own loan.
#[test]
fn read_through_mut_reference_no_error() {
    use glyim_mir::{Operand, Place, ProjectionElem, Rvalue};

    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let bool_ty = ctx_mut.bool_ty();
        let ref_mut_bool = ctx_mut.mk_ref(Region::Erased, bool_ty, Mutability::Mut);

        let mut b = MirBodyBuilder::new(bool_ty);
        let local_1 = b.add_local(bool_ty, Mutability::Mut);
        let local_2 = b.add_local(ref_mut_bool, Mutability::Mut);
        let local_3 = b.add_local(bool_ty, Mutability::Not);

        let bb0 = b.push_block(ret());
        b.push_stmt(
            bb0,
            assign_borrow(
                local_2,
                local_1,
                BorrowKind::Mut {
                    allow_two_phase_borrow: false,
                },
            ),
        );
        let deref = Place {
            local: local_2,
            projection: Box::new([ProjectionElem::Deref]),
        };
        b.push_stmt(
            bb0,
            StatementKind::Assign(Place::new(local_3), Rvalue::Use(Operand::Copy(deref))),
        );
        b.build()
    });

    let mock_ctx = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock_ctx, &body);
    assert_no_errors(&result.errors);
}

/// A `Call` terminator writes its destination local; that write must be
/// checked against a live loan on the destination.
#[test]
fn call_destination_write_conflicts_with_live_loan() {
    use glyim_mir::{Operand, Place, Terminator, TerminatorKind};

    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let bool_ty = ctx_mut.bool_ty();
        let ref_bool = ctx_mut.mk_ref(Region::Erased, bool_ty, Mutability::Not);

        let mut b = MirBodyBuilder::new(bool_ty);
        let local_1 = b.add_local(bool_ty, Mutability::Mut);
        let local_2 = b.add_local(ref_bool, Mutability::Not);
        let local_3 = b.add_local(bool_ty, Mutability::Not);
        let local_4 = b.add_local(bool_ty, Mutability::Not);

        let bb0 = b.push_block(Terminator {
            kind: TerminatorKind::Call {
                func: Operand::Copy(Place::new(local_4)),
                args: vec![],
                destination: Place::new(local_1),
                target: Some(glyim_mir::BasicBlockIdx::from_usize(1)),
            },
            source_info: glyim_mir::SourceInfo::new(glyim_span::Span::DUMMY),
        });
        b.push_stmt(bb0, assign_borrow(local_2, local_1, BorrowKind::Shared));

        let bb1 = b.push_block(ret());
        b.push_stmt(bb1, assign_copy(local_3, local_2));

        b.build()
    });

    let mock_ctx = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock_ctx, &body);
    assert_has_errors(&result.errors);
}

/// A `Drop` terminator moves out of its place; a live loan on that place
/// must survive the terminator check.
#[test]
fn drop_place_conflicts_with_live_loan() {
    use glyim_mir::{Place, Terminator, TerminatorKind};

    let (ty_ctx, body) = with_fresh_ty_ctx(|ctx_mut| {
        let bool_ty = ctx_mut.bool_ty();
        let ref_bool = ctx_mut.mk_ref(Region::Erased, bool_ty, Mutability::Not);

        let mut b = MirBodyBuilder::new(bool_ty);
        let local_1 = b.add_local(bool_ty, Mutability::Mut);
        let local_2 = b.add_local(ref_bool, Mutability::Not);
        let local_3 = b.add_local(bool_ty, Mutability::Not);

        let bb0 = b.push_block(Terminator {
            kind: TerminatorKind::Drop {
                place: Place::new(local_1),
                target: glyim_mir::BasicBlockIdx::from_usize(1),
            },
            source_info: glyim_mir::SourceInfo::new(glyim_span::Span::DUMMY),
        });
        b.push_stmt(bb0, assign_borrow(local_2, local_1, BorrowKind::Shared));

        let bb1 = b.push_block(ret());
        b.push_stmt(bb1, assign_copy(local_3, local_2));

        b.build()
    });

    let mock_ctx = TestBorrowckCtx::new(&ty_ctx, &body);
    let result = check_borrows(&mock_ctx, &body);
    assert_has_errors(&result.errors);
}
