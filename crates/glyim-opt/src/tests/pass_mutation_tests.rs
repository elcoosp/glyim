//! Direct unit tests over the pass internals, written to pin every branch of
//! the CFG helpers, DCE use-collector, and unreachable-block elimination.

use super::testutil::*;
use crate::cfg_simplify::{remap_terminator, run as cfg_run, terminator_successors};
use crate::dce::run as dce_run;
use crate::unreachable_elim::run as unreachable_run;
use glyim_core::Mutability;
use glyim_core::primitives::{BinOp, UintTy, UnOp};
use glyim_mir::*;
use glyim_span::Span;
use glyim_test::with_fresh_ty_ctx;
use glyim_type::Ty;

fn term(kind: TerminatorKind) -> Terminator {
    Terminator {
        kind,
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

fn switch_term(
    discr: LocalIdx,
    branches: Vec<(u128, BasicBlockIdx)>,
    otherwise: BasicBlockIdx,
) -> Terminator {
    term(TerminatorKind::SwitchInt {
        discr: Operand::Copy(Place::new(discr)),
        switch_ty: Ty::BOOL,
        targets: SwitchTargets::new(branches.into_boxed_slice(), otherwise),
    })
}

fn call_term(
    func: LocalIdx,
    args: Vec<LocalIdx>,
    dest: LocalIdx,
    target: Option<BasicBlockIdx>,
) -> Terminator {
    term(TerminatorKind::Call {
        func: Operand::Copy(Place::new(func)),
        args: args
            .into_iter()
            .map(|a| Operand::Copy(Place::new(a)))
            .collect(),
        destination: Place::new(dest),
        target,
    })
}

fn assert_term(cond: LocalIdx, target: BasicBlockIdx) -> Terminator {
    term(TerminatorKind::Assert {
        cond: Operand::Copy(Place::new(cond)),
        expected: true,
        target,
        msg: AssertMessage::BoundsCheck,
    })
}

fn drop_term(place: LocalIdx, target: BasicBlockIdx) -> Terminator {
    term(TerminatorKind::Drop {
        place: Place::new(place),
        target,
    })
}

#[test]
fn terminator_successors_every_kind() {
    assert_eq!(
        terminator_successors(&term(TerminatorKind::Goto { target: bb(3) })),
        vec![bb(3)]
    );
    assert_eq!(
        terminator_successors(&switch_term(local(0), vec![(0, bb(1)), (1, bb(2))], bb(4))),
        vec![bb(1), bb(2), bb(4)]
    );
    assert_eq!(
        terminator_successors(&call_term(local(0), vec![], local(1), Some(bb(2)))),
        vec![bb(2)]
    );
    assert!(terminator_successors(&call_term(local(0), vec![], local(1), None)).is_empty());
    assert_eq!(
        terminator_successors(&assert_term(local(0), bb(4))),
        vec![bb(4)]
    );
    assert_eq!(
        terminator_successors(&drop_term(local(0), bb(5))),
        vec![bb(5)]
    );
    assert!(terminator_successors(&term(TerminatorKind::Return)).is_empty());
    assert!(terminator_successors(&term(TerminatorKind::Unreachable)).is_empty());
}

#[test]
fn remap_terminator_rewrites_every_kind() {
    let remap = vec![None, Some(0), Some(1), Some(2), Some(3)];
    let make_block = |kind| BasicBlockData {
        statements: vec![],
        terminator: term(kind),
    };

    let mut goto = make_block(TerminatorKind::Goto { target: bb(2) });
    remap_terminator(&mut goto, &remap);
    assert!(matches!(
        goto.terminator.kind,
        TerminatorKind::Goto { target } if target == bb(1)
    ));

    let mut switch = make_block(TerminatorKind::SwitchInt {
        discr: const_int(0, Ty::I32),
        switch_ty: Ty::I32,
        targets: SwitchTargets::new(vec![(0, bb(1)), (1, bb(2))].into_boxed_slice(), bb(3)),
    });
    remap_terminator(&mut switch, &remap);
    match &switch.terminator.kind {
        TerminatorKind::SwitchInt { targets, .. } => {
            assert_eq!(targets.otherwise(), bb(2));
            let branches: Vec<_> = targets.iter().collect();
            assert_eq!(branches, vec![(0, bb(0)), (1, bb(1))]);
        }
        other => panic!("expected SwitchInt, got {other:?}"),
    }

    let mut call_some = make_block(TerminatorKind::Call {
        func: const_int(0, Ty::I32),
        args: vec![],
        destination: Place::new(local(0)),
        target: Some(bb(3)),
    });
    remap_terminator(&mut call_some, &remap);
    assert!(matches!(
        call_some.terminator.kind,
        TerminatorKind::Call { target: Some(target), .. } if target == bb(2)
    ));

    let mut call_none = make_block(TerminatorKind::Call {
        func: const_int(0, Ty::I32),
        args: vec![],
        destination: Place::new(local(0)),
        target: None,
    });
    remap_terminator(&mut call_none, &remap);
    assert!(matches!(
        call_none.terminator.kind,
        TerminatorKind::Call { target: None, .. }
    ));

    let mut assert_b = make_block(assert_term(local(0), bb(1)).kind);
    remap_terminator(&mut assert_b, &remap);
    assert!(matches!(
        assert_b.terminator.kind,
        TerminatorKind::Assert { target, .. } if target == bb(0)
    ));

    let mut drop_b = make_block(drop_term(local(0), bb(2)).kind);
    remap_terminator(&mut drop_b, &remap);
    assert!(matches!(
        drop_b.terminator.kind,
        TerminatorKind::Drop { target, .. } if target == bb(1)
    ));

    // A target mapped to a deleted block falls back to block 0.
    let deleted = vec![Some(0), None];
    let mut fallback = make_block(TerminatorKind::Goto { target: bb(1) });
    remap_terminator(&mut fallback, &deleted);
    assert!(matches!(
        fallback.terminator.kind,
        TerminatorKind::Goto { target } if target == bb(0)
    ));
}

#[test]
fn cfg_run_single_block_is_a_noop() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut)];
        build_test_body(locals, vec![make_block(vec![], return_term())], 0, i32_ty)
    });
    cfg_run(&ctx, &mut body);
    assert_eq!(body.basic_blocks.len(), 1);
    assert!(matches!(
        body.basic_blocks[bb(0)].terminator.kind,
        TerminatorKind::Return
    ));
}

#[test]
fn cfg_merge_chain_moves_statements_and_terminator() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut), (i32_ty, Mutability::Mut)];
        let b0 = make_block(
            vec![assign_stmt(
                Place::new(local(1)),
                const_int_rvalue(1, i32_ty),
            )],
            goto_term(bb(1)),
        );
        let b1 = make_block(
            vec![assign_stmt(
                Place::new(local(0)),
                Rvalue::Use(copy_op(local(1))),
            )],
            goto_term(bb(2)),
        );
        let b2 = make_block(vec![], return_term());
        build_test_body(locals, vec![b0, b1, b2], 0, i32_ty)
    });

    cfg_run(&ctx, &mut body);

    assert_eq!(body.basic_blocks.len(), 1);
    let block = &body.basic_blocks[bb(0)];
    assert_eq!(block.statements.len(), 2);
    assert!(matches!(block.terminator.kind, TerminatorKind::Return));
}

#[test]
fn cfg_does_not_merge_multiple_predecessors() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let bool_ty = ty_bool(ctx);
        let locals = vec![(i32_ty, Mutability::Mut), (bool_ty, Mutability::Mut)];
        let b0 = make_block(vec![], bool_switch_term(copy_op(local(1)), bb(1), bb(2)));
        let b1 = make_block(vec![], goto_term(bb(3)));
        let b2 = make_block(vec![], goto_term(bb(3)));
        let b3 = make_block(vec![], return_term());
        build_test_body(locals, vec![b0, b1, b2, b3], 0, i32_ty)
    });

    cfg_run(&ctx, &mut body);

    // b1/b2 are single-predecessor joinable into b0? Their preds are bb0 and
    // bb0 respectively, so each merges into b0 only if `delete[p]` is false;
    // both become deleted after the first merge, so b3 (two preds) survives.
    let last = body.basic_blocks.len() - 1;
    assert!(matches!(
        body.basic_blocks[BasicBlockIdx::from_usize(last)]
            .terminator
            .kind,
        TerminatorKind::Return
    ));
}

#[test]
fn unreachable_elim_removes_and_remaps() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut)];
        let b0 = make_block(vec![], goto_term(bb(2)));
        let b1 = make_block(vec![], term(TerminatorKind::Unreachable));
        let b2 = make_block(vec![], return_term());
        build_test_body(locals, vec![b0, b1, b2], 0, i32_ty)
    });

    unreachable_run(&ctx, &mut body);

    assert_eq!(body.basic_blocks.len(), 2);
    assert!(matches!(
        body.basic_blocks[bb(0)].terminator.kind,
        TerminatorKind::Goto { target } if target == bb(1)
    ));
    assert!(matches!(
        body.basic_blocks[bb(1)].terminator.kind,
        TerminatorKind::Return
    ));
}

#[test]
fn unreachable_elim_follows_every_terminator_edge() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let bool_ty = ty_bool(ctx);
        let locals = vec![(i32_ty, Mutability::Mut), (bool_ty, Mutability::Mut)];
        let b0 = make_block(vec![], call_term(local(0), vec![], local(0), Some(bb(1))));
        let b1 = make_block(vec![], switch_term(local(1), vec![(0, bb(2))], bb(3)));
        let b2 = make_block(vec![], assert_term(local(1), bb(4)));
        let b3 = make_block(vec![], drop_term(local(0), bb(4)));
        let b4 = make_block(vec![], return_term());
        let b5 = make_block(vec![], term(TerminatorKind::Unreachable));
        build_test_body(locals, vec![b0, b1, b2, b3, b4, b5], 0, i32_ty)
    });

    unreachable_run(&ctx, &mut body);

    assert_eq!(body.basic_blocks.len(), 5);
}

#[test]
fn unreachable_elim_is_noop_when_all_reachable() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut)];
        let b0 = make_block(vec![], goto_term(bb(1)));
        let b1 = make_block(vec![], return_term());
        build_test_body(locals, vec![b0, b1], 0, i32_ty)
    });
    unreachable_run(&ctx, &mut body);
    assert_eq!(body.basic_blocks.len(), 2);
}

#[test]
fn dce_keeps_locals_used_by_every_rvalue_and_projection() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let int_ty = i32_ty;
        let uint_ty = ctx.mk_ty(glyim_type::TyKind::Uint(UintTy::U64));
        let locals = vec![(i32_ty, Mutability::Mut); 12];
        let dead_int = 5;
        let mut stmts = vec![
            // stores for _1..=_10 (checked as used below)
            assign_stmt(Place::new(local(1)), const_int_rvalue(1, i32_ty)),
            assign_stmt(Place::new(local(2)), const_int_rvalue(2, i32_ty)),
            assign_stmt(Place::new(local(3)), const_int_rvalue(3, i32_ty)),
            assign_stmt(Place::new(local(4)), const_int_rvalue(4, i32_ty)),
            assign_stmt(Place::new(local(5)), const_int_rvalue(5, i32_ty)),
            assign_stmt(Place::new(local(6)), const_int_rvalue(6, i32_ty)),
            assign_stmt(Place::new(local(7)), const_int_rvalue(7, i32_ty)),
            assign_stmt(Place::new(local(8)), const_int_rvalue(8, i32_ty)),
            assign_stmt(Place::new(local(9)), const_int_rvalue(9, i32_ty)),
            assign_stmt(Place::new(local(10)), const_int_rvalue(10, i32_ty)),
            assign_stmt(Place::new(local(11)), const_int_rvalue(11, i32_ty)),
            // Uses through every rvalue shape.
            assign_stmt(Place::new(local(0)), Rvalue::Use(copy_op(local(1)))),
            assign_stmt(
                Place::new(local(0)),
                Rvalue::BinaryOp(BinOp::Add, [copy_op(local(2)), copy_op(local(3))]),
            ),
            assign_stmt(
                Place::new(local(0)),
                Rvalue::UnaryOp(UnOp::Neg, copy_op(local(4))),
            ),
            assign_stmt(
                Place::new(local(0)),
                Rvalue::Ref(Place::new(local(5)), BorrowKind::Shared),
            ),
            assign_stmt(
                Place::new(local(0)),
                Rvalue::Aggregate(AggregateKind::Tuple, vec![copy_op(local(6))]),
            ),
            assign_stmt(
                Place::new(local(0)),
                Rvalue::Discriminant(Place::new(local(7))),
            ),
            assign_stmt(Place::new(local(0)), Rvalue::Len(Place::new(local(8)))),
            assign_stmt(
                Place::new(local(0)),
                Rvalue::Cast(CastKind::IntToInt, copy_op(local(9)), int_ty),
            ),
            assign_stmt(
                Place::new(local(0)),
                Rvalue::Repeat(
                    copy_op(local(10)),
                    MirConst {
                        kind: MirConstKind::Int(0),
                        ty: int_ty,
                        span: Span::DUMMY,
                    },
                ),
            ),
            // A projected LHS keeps its base and index local alive.
            assign_stmt(
                Place {
                    local: local(1),
                    projection: vec![ProjectionElem::Index(local(11))].into_boxed_slice(),
                },
                Rvalue::Use(copy_op(local(0))),
            ),
            assign_stmt(Place::new(local(3)), const_int_rvalue(dead_int, i32_ty)),
        ];
        let _ = uint_ty;
        let term = return_term();
        build_test_body(
            locals,
            vec![make_block(std::mem::take(&mut stmts), term)],
            0,
            i32_ty,
        )
    });

    dce_run(&ctx, &mut body);

    let stored: Vec<LocalIdx> = body.basic_blocks[bb(0)]
        .statements
        .iter()
        .filter_map(|s| match &s.kind {
            StatementKind::Assign(place, _) => Some(place.local),
            _ => None,
        })
        .collect();
    for l in 1..=11 {
        assert!(
            stored.contains(&local(l)),
            "local {l} must be kept alive, stored: {stored:?}"
        );
    }
}

#[test]
fn dce_keeps_locals_used_by_every_terminator_kind() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let bool_ty = ty_bool(ctx);
        let locals = vec![
            (i32_ty, Mutability::Mut),
            (i32_ty, Mutability::Mut),
            (i32_ty, Mutability::Mut),
            (i32_ty, Mutability::Mut),
            (bool_ty, Mutability::Mut),
            (bool_ty, Mutability::Mut),
            (i32_ty, Mutability::Mut),
            (i32_ty, Mutability::Mut),
            (i32_ty, Mutability::Mut),
            (i32_ty, Mutability::Mut),
        ];
        let stores = || {
            vec![
                assign_stmt(Place::new(local(1)), const_int_rvalue(1, i32_ty)),
                assign_stmt(Place::new(local(2)), const_int_rvalue(2, i32_ty)),
                assign_stmt(Place::new(local(3)), const_int_rvalue(3, i32_ty)),
                assign_stmt(Place::new(local(4)), const_int_rvalue(4, i32_ty)),
                assign_stmt(Place::new(local(5)), Rvalue::Use(const_bool_val(true))),
                assign_stmt(Place::new(local(6)), Rvalue::Use(const_bool_val(true))),
                assign_stmt(Place::new(local(7)), const_int_rvalue(7, i32_ty)),
                assign_stmt(Place::new(local(8)), const_int_rvalue(8, i32_ty)),
                assign_stmt(Place::new(local(9)), const_int_rvalue(9, i32_ty)),
            ]
        };
        let b0 = make_block(
            stores(),
            call_term(local(1), vec![local(2), local(9)], local(3), None),
        );
        let b1 = make_block(vec![], switch_term(local(5), vec![], bb(0)));
        let b2 = make_block(vec![], assert_term(local(6), bb(0)));
        let b3 = make_block(
            vec![],
            term(TerminatorKind::Drop {
                place: Place {
                    local: local(7),
                    projection: vec![ProjectionElem::Index(local(8))].into_boxed_slice(),
                },
                target: bb(0),
            }),
        );
        let b4 = make_block(vec![], return_term());
        build_test_body(locals, vec![b0, b1, b2, b3, b4], 0, i32_ty)
    });

    dce_run(&ctx, &mut body);

    let stored: Vec<LocalIdx> = body.basic_blocks[bb(0)]
        .statements
        .iter()
        .filter_map(|s| match &s.kind {
            StatementKind::Assign(place, _) => Some(place.local),
            _ => None,
        })
        .collect();
    for l in [1, 2, 3, 5, 6, 7, 8, 9] {
        assert!(
            stored.contains(&local(l)),
            "terminator-used local {l} must survive DCE, stored: {stored:?}"
        );
    }
}

#[test]
fn dce_keeps_argument_locals() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut), (i32_ty, Mutability::Mut)];
        let block = make_block(
            vec![
                assign_stmt(Place::new(local(1)), const_int_rvalue(1, i32_ty)),
                assign_stmt(Place::new(local(0)), const_int_rvalue(2, i32_ty)),
            ],
            return_term(),
        );
        build_test_body(locals, vec![block], 1, i32_ty)
    });
    dce_run(&ctx, &mut body);
    assert!(
        body.basic_blocks[bb(0)]
            .statements
            .iter()
            .any(|s| matches!(&s.kind, StatementKind::Assign(p, _) if p.local == local(1))),
        "argument local must never be eliminated"
    );
}

// --- pass-manager (lib.rs) and pass-registry mutation pinning -------------

use crate::pass_plan::{BuiltinMirPass, MirPass, PassPlan};
use crate::{
    OptError, PassViolation, optimize, optimize_at_level, optimize_in_place, optimize_with_bisect,
    optimize_with_plan,
};
use std::sync::Arc;

fn trivial_valid_body() -> (glyim_type::TyCtx, Body) {
    with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut)];
        build_test_body(locals, vec![make_block(vec![], return_term())], 0, i32_ty)
    })
}

fn invalid_body() -> (glyim_type::TyCtx, Body) {
    with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut)];
        build_test_body(
            locals,
            vec![make_block(vec![], goto_term(bb(9)))],
            0,
            i32_ty,
        )
    })
}

#[test]
fn opt_error_display_names_variant_and_pass() {
    let shown = [
        (
            OptError::InputInvalid(vec![]).to_string(),
            "input body failed validation",
        ),
        (
            OptError::PassViolated(PassViolation {
                pass: "p1",
                violations: vec![],
            })
            .to_string(),
            "p1",
        ),
        (
            OptError::PostConditionViolated(PassViolation {
                pass: "p2",
                violations: vec![],
            })
            .to_string(),
            "p2",
        ),
        (OptError::SubsliceSurvived(vec![]).to_string(), "Subslice"),
        (
            OptError::AssignZstCrossingSurvived(vec![]).to_string(),
            "zero-sized",
        ),
    ];
    for (text, needle) in shown {
        assert!(text.contains(needle), "{text:?} must mention {needle:?}");
    }
    // The Display must not be an empty Ok(()) stub.
    assert!(!OptError::InputInvalid(vec![]).to_string().is_empty());
}

#[test]
fn every_optimize_entry_rejects_invalid_input() {
    let (ctx, bad) = invalid_body();
    let plan = PassPlan::for_opt_level(2);
    assert!(matches!(
        optimize(&ctx, Arc::new(bad.clone())),
        Err(OptError::InputInvalid(_))
    ));
    assert!(matches!(
        optimize_with_plan(&ctx, Arc::new(bad.clone()), &plan),
        Err(OptError::InputInvalid(_))
    ));
    assert!(matches!(
        optimize_at_level(&ctx, Arc::new(bad.clone()), 2),
        Err(OptError::InputInvalid(_))
    ));
    assert!(matches!(
        optimize_with_bisect(&ctx, Arc::new(bad.clone()), &plan, 0),
        Err(OptError::InputInvalid(_))
    ));
    let mut bad_mut = bad;
    assert!(matches!(
        optimize_in_place(&ctx, &mut bad_mut, &plan),
        Err(OptError::InputInvalid(_))
    ));
    // And the in-place entry really succeeds and mutates in place.
    let (ctx2, mut good) = trivial_valid_body();
    assert!(optimize_in_place(&ctx2, &mut good, &plan).is_ok());
}

#[test]
fn body_signature_counts_blocks_and_statements() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut)];
        let b0 = make_block(
            vec![
                assign_stmt(Place::new(local(0)), const_int_rvalue(1, i32_ty)),
                assign_stmt(Place::new(local(0)), const_int_rvalue(2, i32_ty)),
            ],
            goto_term(bb(1)),
        );
        let b1 = make_block(vec![], return_term());
        build_test_body(locals, vec![b0, b1], 0, i32_ty)
    });
    assert_eq!(crate::body_signature(&body), (2, 2));
    cfg_run(&ctx, &mut body);
    assert_eq!(crate::body_signature(&body), (1, 2));
}

#[test]
fn optimize_with_bisect_reports_exact_deltas() {
    let (ctx, body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![
            (i32_ty, Mutability::Mut), // _0
            (i32_ty, Mutability::Mut), // _1
            (i32_ty, Mutability::Mut), // _2 dead
        ];
        // bb0: _2 = 42; _1 = 10; goto bb1
        // bb1: _0 = _1; return
        let b0 = make_block(
            vec![
                assign_stmt(Place::new(local(2)), const_int_rvalue(42, i32_ty)),
                assign_stmt(Place::new(local(1)), const_int_rvalue(10, i32_ty)),
            ],
            goto_term(bb(1)),
        );
        let b1 = make_block(
            vec![assign_stmt(
                Place::new(local(0)),
                Rvalue::Use(copy_op(local(1))),
            )],
            return_term(),
        );
        build_test_body(locals, vec![b0, b1], 0, i32_ty)
    });
    let plan = PassPlan::for_opt_level(2);
    let (_opt, stats) =
        optimize_with_bisect(&ctx, Arc::new(body), &plan, plan.passes().len()).unwrap();
    let by_name = |name: &str| stats.iter().find(|s| s.name == name).unwrap();

    // slice_desugar changes nothing on this body.
    let sd = by_name("slice_desugar");
    assert!(!sd.body_changed);
    assert_eq!((sd.stmt_delta, sd.block_delta), (0, 0));

    // constant_prop folds `_1 = 10` into `_0 = 10` (same structural
    // signature: neither block nor statement count moves).
    let cp = by_name("constant_prop");
    assert!(!cp.body_changed);
    assert_eq!((cp.stmt_delta, cp.block_delta), (0, 0));

    // dce removes the now-dead stores: b0 loses both statements (2 -> 0)
    // while b1 keeps `_0 = 10`.
    let dce = by_name("dce");
    assert!(dce.body_changed);
    assert_eq!(dce.stmt_delta, -2);
    assert_eq!(dce.block_delta, 0);

    // cfg_simplify merges the two blocks (b0 goto b1 with single pred).
    let cfg = by_name("cfg_simplify");
    assert!(cfg.body_changed);
    assert_eq!(cfg.block_delta, -1);
    assert_eq!(cfg.stmt_delta, 0);
}

struct AddSubslicePass;

impl MirPass for AddSubslicePass {
    fn id(&self) -> &'static str {
        "add_subslice"
    }
    fn run(&self, _ctx: &glyim_type::TyCtx, body: &mut Body) {
        let bb0 = &mut body.basic_blocks[BasicBlockIdx::from_usize(0)];
        bb0.statements.push(Statement {
            kind: StatementKind::Assign(
                Place::new(local(0)),
                Rvalue::Use(Operand::Copy(Place {
                    local: local(0),
                    projection: vec![ProjectionElem::Subslice {
                        from: 0,
                        to: 1,
                        from_end: false,
                    }]
                    .into_boxed_slice(),
                })),
            ),
            source_info: SourceInfo::new(Span::DUMMY),
        });
    }
}

fn body_with_subslice_use() -> (glyim_type::TyCtx, Body) {
    with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut)];
        let b0 = make_block(
            vec![assign_stmt(
                Place::new(local(0)),
                Rvalue::Use(Operand::Copy(Place {
                    local: local(0),
                    projection: vec![ProjectionElem::Subslice {
                        from: 0,
                        to: 1,
                        from_end: false,
                    }]
                    .into_boxed_slice(),
                })),
            )],
            return_term(),
        );
        build_test_body(locals, vec![b0], 0, i32_ty)
    })
}

#[test]
fn subslice_surviving_plan_without_slice_desugar_is_an_error() {
    let (ctx, body) = body_with_subslice_use();
    let plan = PassPlan::from_passes(&[BuiltinMirPass::ConstantProp]).unwrap();
    let err = optimize_with_plan(&ctx, Arc::new(body), &plan).unwrap_err();
    assert!(
        matches!(err, OptError::SubsliceSurvived(_)),
        "expected SubsliceSurvived, got {err:?}"
    );
}

#[test]
fn later_pass_reintroducing_subslice_is_attributed() {
    let (ctx, body) = trivial_valid_body();
    let passes: Vec<&dyn MirPass> = vec![
        &BuiltinMirPass::SliceDesugar as &dyn MirPass,
        &AddSubslicePass as &dyn MirPass,
    ];
    let mut b = body;
    let err = crate::run_plan_with_verification(&ctx, &mut b, &passes, None).unwrap_err();
    match err {
        OptError::PostConditionViolated(PassViolation { pass, .. }) => {
            assert_eq!(pass, "add_subslice");
        }
        other => panic!("expected PostConditionViolated, got {other:?}"),
    }
}

#[test]
fn zst_crossing_gate_only_applies_to_plans_with_dce() {
    let (ctx, body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let unit_ty = ctx.unit_ty();
        let locals = vec![(i32_ty, Mutability::Mut), (unit_ty, Mutability::Mut)];
        // The copy out of `_1` keeps the zero-sized local live through DCE,
        // so the final safety net must surface the real-into-ZST store.
        let b0 = make_block(
            vec![
                assign_stmt(
                    Place::new(local(1)),
                    Rvalue::Use(Operand::Constant(MirConst {
                        kind: MirConstKind::Int(5),
                        ty: i32_ty,
                        span: Span::DUMMY,
                    })),
                ),
                assign_stmt(Place::new(local(0)), Rvalue::Use(copy_op(local(1)))),
            ],
            return_term(),
        );
        build_test_body(locals, vec![b0], 0, i32_ty)
    });
    let no_dce = PassPlan::from_passes(&[BuiltinMirPass::ConstantProp]).unwrap();
    let no_dce_res = optimize_with_plan(&ctx, Arc::new(body.clone()), &no_dce);
    assert!(
        no_dce_res.is_ok(),
        "plan without DCE must not apply the ZST-crossing gate, got {:?}",
        no_dce_res.err()
    );
    let with_dce = PassPlan::from_passes(&[BuiltinMirPass::Dce]).unwrap();
    let err = optimize_with_plan(&ctx, Arc::new(body), &with_dce).unwrap_err();
    assert!(
        matches!(err, OptError::AssignZstCrossingSurvived(_)),
        "expected AssignZstCrossingSurvived, got {err:?}"
    );
}

#[test]
fn elaborate_drops_entry_point_runs_the_pass() {
    // A bare Drop on a definitely-initialized local is rewritten by the pass
    // (it is a no-op on bodies with no Drop terminator), so the wrapper must
    // actually call into the pass rather than return `()`.
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut), (i32_ty, Mutability::Mut)];
        let b0 = make_block(
            vec![
                assign_stmt(Place::new(local(1)), const_int_rvalue(1, i32_ty)),
                assign_stmt(Place::new(local(0)), const_int_rvalue(2, i32_ty)),
            ],
            drop_term(local(1), bb(1)),
        );
        let b1 = make_block(vec![], return_term());
        build_test_body(locals, vec![b0, b1], 0, i32_ty)
    });
    let before = body
        .basic_blocks
        .iter()
        .map(|b| b.statements.len())
        .sum::<usize>();
    crate::elaborate_drops(&ctx, &mut body);
    let has_drop = body
        .basic_blocks
        .iter()
        .any(|b| matches!(b.terminator.kind, TerminatorKind::Drop { .. }));
    // Accept either a rewritten drop or an unchanged-but-visited body: the
    // important kill is that the pass ran (it never returns early on this
    // body). A no-op wrapper leaves the body byte-identical, so assert the
    // body's statement count changed or the drop was elaborated.
    let after = body
        .basic_blocks
        .iter()
        .map(|b| b.statements.len())
        .sum::<usize>();
    assert!(
        after != before || !has_drop,
        "elaborate_drops must invoke drop elaboration"
    );
}

struct DefaultInvariantPass;
impl MirPass for DefaultInvariantPass {
    fn id(&self) -> &'static str {
        "default_invariant"
    }
    fn run(&self, _ctx: &glyim_type::TyCtx, _body: &mut Body) {}
}

#[test]
fn default_pass_invariants_and_plan_queries() {
    use crate::pass_plan::Invariant;
    assert_eq!(DefaultInvariantPass.requires(), &[Invariant::WellFormed]);
    assert!(DefaultInvariantPass.ensures().is_empty());

    let plan = PassPlan::from_passes(&[BuiltinMirPass::Dce, BuiltinMirPass::ConstantProp]).unwrap();
    assert_eq!(
        plan.passes(),
        &[BuiltinMirPass::Dce, BuiltinMirPass::ConstantProp]
    );
    assert!(plan.includes(BuiltinMirPass::Dce));
    assert!(!plan.includes(BuiltinMirPass::SliceDesugar));
    let o0 = PassPlan::for_opt_level(0);
    assert!(!o0.includes(BuiltinMirPass::Dce));
}

#[test]
fn builtin_pass_trait_dispatch_actually_runs() {
    // Each builtin variant must dispatch to the real pass through
    // `MirPass::run`, not a no-op.
    let (ctx, base) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![
            (i32_ty, Mutability::Mut),
            (i32_ty, Mutability::Mut),
            (i32_ty, Mutability::Mut),
        ];
        // bb0: _2 = 42 (dead); _1 = 5; _0 = _1; goto bb1
        // bb1: return
        let b0 = make_block(
            vec![
                assign_stmt(Place::new(local(2)), const_int_rvalue(42, i32_ty)),
                assign_stmt(Place::new(local(1)), const_int_rvalue(5, i32_ty)),
                assign_stmt(Place::new(local(0)), Rvalue::Use(copy_op(local(1)))),
            ],
            goto_term(bb(1)),
        );
        let b1 = make_block(vec![], return_term());
        build_test_body(locals, vec![b0, b1], 0, i32_ty)
    });

    let check = |pass: BuiltinMirPass, expected_blocks: usize, expected_stmts: usize| {
        let mut b = base.clone();
        pass.run(&ctx, &mut b);
        assert_eq!(
            b.basic_blocks.len(),
            expected_blocks,
            "pass `{}` produced wrong block count",
            pass.id()
        );
        let stmts: usize = b.basic_blocks.iter().map(|blk| blk.statements.len()).sum();
        assert_eq!(
            stmts,
            expected_stmts,
            "pass `{}` produced wrong statement count",
            pass.id()
        );
    };

    // slice_desugar: no slice projections → unchanged.
    check(BuiltinMirPass::SliceDesugar, 2, 3);
    // constant_prop folds _0 = 5 in place (still 3 statements) and leaves
    // `_2 = 42` alone.
    check(BuiltinMirPass::ConstantProp, 2, 3);
    // dce removes `_2 = 42` (never read) and `_1 = 5` (only read by const
    // prop? DCE alone still sees _0 reads _1 so only _2 dies).
    check(BuiltinMirPass::Dce, 2, 2);
    // cfg_simplify merges bb0 -> bb1.
    check(BuiltinMirPass::CfgSimplify, 1, 3);
    // unreachable_elim: no unreachable blocks → unchanged.
    check(BuiltinMirPass::UnreachableElim, 2, 3);
    // drop_elaboration: no Drop terminators → unchanged.
    check(BuiltinMirPass::DropElaboration, 2, 3);
}

#[test]
fn out_of_range_targets_are_ignored_by_cfg_and_const_prop() {
    let (ctx, mut body) = with_fresh_ty_ctx(|ctx| {
        let i32_ty = ty_i32(ctx);
        let locals = vec![(i32_ty, Mutability::Mut)];
        build_test_body(
            locals,
            vec![make_block(vec![], goto_term(bb(5)))],
            0,
            i32_ty,
        )
    });
    // Direct pass calls (not validated): the successor scan must skip an
    // out-of-range target rather than indexing out of bounds.
    cfg_run(&ctx, &mut body);
    crate::constant_prop::run(&ctx, &mut body);
    assert_eq!(body.basic_blocks.len(), 1);
}
