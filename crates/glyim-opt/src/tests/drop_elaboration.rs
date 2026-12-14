//! Tests for drop elaboration: conditional drops, array loops, enum discriminants.

use glyim_core::primitives::Mutability;
use glyim_core::{CrateId, DefId, IndexVec, LocalDefId};
use glyim_mir::*;
use glyim_span::Span;
use glyim_type::{Const, ConstKind, Ty, TyCtxMut, TyKind};

// Helper to create a body with an array of a type that needs drop.
// Now takes a mutable context and uses it to build the types.
fn body_with_array_drop(ctx: &mut TyCtxMut, elem_ty: Ty, len: u64) -> Body {
    let const_len = Const {
        kind: ConstKind::Uint(len.into()),
        ty: ctx.mk_ty(TyKind::Uint(glyim_core::UintTy::Usize)),
    };
    let array_ty = ctx.mk_ty(TyKind::Array(elem_ty, const_len));
    let mut body = Body::dummy(DefId::new(
        CrateId::from_usize(0),
        LocalDefId::from_usize(0),
    ));
    let local = body.locals.push(LocalDecl {
        ty: array_ty,
        mutability: Mutability::Mut,
        source_info: SourceInfo::new(Span::DUMMY),
    });
    let stmt1 = Statement {
        kind: StatementKind::StorageLive(local),
        source_info: SourceInfo::new(Span::DUMMY),
    };
    let term = Terminator {
        kind: TerminatorKind::Drop {
            place: Place::new(local),
            target: BasicBlockIdx::from_usize(1),
        },
        source_info: SourceInfo::new(Span::DUMMY),
    };
    let block0 = BasicBlockData {
        statements: vec![stmt1],
        terminator: term,
    };
    let return_term = Terminator {
        kind: TerminatorKind::Return,
        source_info: SourceInfo::new(Span::DUMMY),
    };
    let block1 = BasicBlockData {
        statements: vec![],
        terminator: return_term,
    };
    body.basic_blocks = IndexVec::from_vec(vec![block0, block1]);
    body
}
#[test]
fn array_drop_creates_loop() {
    use glyim_core::AdtId;
    let mut ctx_mut = glyim_test::test_ty_ctx();
    // Create a type that needs drop (a struct with a String field)
    let string_ty = ctx_mut.mk_ty(TyKind::String);
    let adt_id = AdtId::from_usize(100);
    let subst = ctx_mut.intern_substitution(vec![]);
    // Register a struct with one field: String
    let field_defs = glyim_core::arena::IndexVec::from_vec(vec![glyim_type::FieldDef {
        name: ctx_mut.resolver().intern("s"),
        ty: string_ty,
    }]);
    let variant = glyim_type::VariantDef {
        name: ctx_mut.resolver().intern("S"),
        style: glyim_type::adt_def::VariantStyle::Unit,
        fields: field_defs.clone(),
    };
    let adt_def = glyim_type::AdtDef {
        kind: glyim_type::AdtKind::Struct,
        fields: field_defs.clone(),
        variants: vec![variant],
        generic_params: vec![],
    };
    ctx_mut.register_adt(adt_id, adt_def);
    let struct_ty = ctx_mut.mk_ty(TyKind::Adt(adt_id, subst));

    // Build array of that struct using the same context
    let len = 3;
    let mut body = body_with_array_drop(&mut ctx_mut, struct_ty, len);

    // Run drop elaboration (needs a mutable context to allocate flag types, §15.2)
    let ctx = ctx_mut.freeze();
    crate::elaborate_drops(&ctx, &mut body);

    // Assert that the Drop terminator is replaced by a loop (SwitchInt + Goto)
    let has_loop = body
        .basic_blocks
        .iter()
        .any(|block| matches!(block.terminator.kind, TerminatorKind::SwitchInt { .. }));
    assert!(has_loop, "Expected a SwitchInt loop for array drop");
    // Also ensure there is no direct Drop terminator on the array itself
    let has_array_drop = body.basic_blocks.iter().any(|block| {
        if let TerminatorKind::Drop { place, .. } = &block.terminator.kind {
            place.projection.is_empty()
        } else {
            false
        }
    });
    assert!(
        !has_array_drop,
        "Array Drop terminator should have been replaced"
    );
}

#[test]
fn drop_on_projected_place_is_not_skipped() {
    // A Drop on a place with a projection (e.g. `*p`) must still drop the
    // value at that place. Regression guard for the old `Goto` stub in
    // drop_elaboration that silently skipped drops on projected places.
    let mut ctx_mut = glyim_test::test_ty_ctx();
    // Use a String (needs drop) behind a local, and drop through a Deref.
    let string_ty = ctx_mut.mk_ty(TyKind::String);
    let ref_string_ty = ctx_mut.mk_ty(TyKind::Ref(
        glyim_type::Region::Erased,
        string_ty,
        Mutability::Mut,
    ));

    let body_def = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0));
    let mut body = Body::dummy(body_def);
    let local = body.locals.push(LocalDecl {
        ty: ref_string_ty,
        mutability: Mutability::Mut,
        source_info: SourceInfo::new(Span::DUMMY),
    });
    let drop_place = Place {
        local,
        projection: Box::new([ProjectionElem::Deref]),
    };
    let block0 = BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Drop {
                place: drop_place,
                target: BasicBlockIdx::from_usize(1),
            },
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    let block1 = BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Return,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    body.basic_blocks = IndexVec::from_vec(vec![block0, block1]);

    let ctx = ctx_mut.freeze();
    crate::drop_elaboration::run(&ctx, &mut body);

    // The elaborated block 0 must still be a Drop (not a Goto that skips it).
    let is_drop = matches!(
        body.basic_blocks[BasicBlockIdx::from_usize(0)]
            .terminator
            .kind,
        TerminatorKind::Drop { .. }
    );
    assert!(
        is_drop,
        "Drop on a projected place must NOT be turned into Goto (would leak)"
    );
}

#[test]
fn loop_built_array_uses_per_element_flags() {
    // Plan §15.2: an array built element-by-element via a loop (`arr[i] = ...`)
    // has a per-element drop-flag array so that, on early exit, only the
    // elements that were actually initialized get dropped. The elaborated drop
    // loop must therefore *gate* each element drop behind a `SwitchInt` on the
    // per-element flag — NOT unconditionally drop.
    use glyim_core::AdtId;
    let mut ctx_mut = glyim_test::test_ty_ctx();
    let string_ty = ctx_mut.mk_ty(TyKind::String);
    let adt_id = AdtId::from_usize(100);
    let subst = ctx_mut.intern_substitution(vec![]);
    let field_defs = glyim_core::arena::IndexVec::from_vec(vec![glyim_type::FieldDef {
        name: ctx_mut.resolver().intern("s"),
        ty: string_ty,
    }]);
    let variant = glyim_type::VariantDef {
        name: ctx_mut.resolver().intern("S"),
        style: glyim_type::adt_def::VariantStyle::Unit,
        fields: field_defs.clone(),
    };
    let adt_def = glyim_type::AdtDef {
        kind: glyim_type::AdtKind::Struct,
        fields: field_defs.clone(),
        variants: vec![variant],
        generic_params: vec![],
    };
    ctx_mut.register_adt(adt_id, adt_def);
    let struct_ty = ctx_mut.mk_ty(TyKind::Adt(adt_id, subst));

    let len = 3u64;
    let const_len = Const {
        kind: ConstKind::Uint(len.into()),
        ty: ctx_mut.mk_ty(TyKind::Uint(glyim_core::UintTy::Usize)),
    };
    let array_ty = ctx_mut.mk_ty(TyKind::Array(struct_ty, const_len));
    let body_def = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0));
    let mut body = Body::dummy(body_def);

    // arr: the loop-built array local.
    let arr = body.locals.push(LocalDecl {
        ty: array_ty,
        mutability: Mutability::Mut,
        source_info: SourceInfo::new(Span::DUMMY),
    });
    // i: the loop index local used both to write and to index arr.
    let idx = body.locals.push(LocalDecl {
        ty: ctx_mut.mk_ty(TyKind::Uint(glyim_core::UintTy::Usize)),
        mutability: Mutability::Mut,
        source_info: SourceInfo::new(Span::DUMMY),
    });

    // A store into arr[i] — this is what marks the array as loop-built and
    // triggers per-element flags (§15.2 detection).
    let store = Statement {
        kind: StatementKind::Assign(
            Place {
                local: arr,
                projection: vec![ProjectionElem::Index(idx)].into_boxed_slice(),
            },
            Rvalue::Use(Operand::Constant(MirConst {
                kind: MirConstKind::Unit,
                ty: struct_ty,
                span: Span::DUMMY,
            })),
        ),
        source_info: SourceInfo::new(Span::DUMMY),
    };

    // Drop the whole array at the end of the (only) block.
    let term = Terminator {
        kind: TerminatorKind::Drop {
            place: Place::new(arr),
            target: BasicBlockIdx::from_usize(1),
        },
        source_info: SourceInfo::new(Span::DUMMY),
    };
    let block0 = BasicBlockData {
        statements: vec![store],
        terminator: term,
    };
    let block1 = BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Return,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    body.basic_blocks = IndexVec::from_vec(vec![block0, block1]);

    let ctx = ctx_mut.freeze();
    crate::drop_elaboration::run(&ctx, &mut body);

    // The original whole-array Drop must be gone.
    let has_whole_array_drop = body.basic_blocks.iter().any(|b| {
        if let TerminatorKind::Drop { place, .. } = &b.terminator.kind {
            place.projection.is_empty() && place.local == arr
        } else {
            false
        }
    });
    assert!(
        !has_whole_array_drop,
        "whole-array Drop should be lowered to a per-element loop"
    );

    // The loop body block must gate each element drop behind a SwitchInt on a
    // per-element flag (bool), not drop unconditionally.
    let gated_on_flag = body.basic_blocks.iter().any(|b| {
        if let TerminatorKind::SwitchInt {
            discr, switch_ty, ..
        } = &b.terminator.kind
        {
            // The discriminator is `flag_arr[i]` (a bool), not the loop index.
            matches!(discr, Operand::Copy(p) if p.projection
                .iter()
                .any(|e| matches!(e, ProjectionElem::Index(_))))
                && *switch_ty == ctx_mut.bool_ty()
        } else {
            false
        }
    });
    assert!(
        gated_on_flag,
        "§15.2: loop-built array drop must be gated on per-element drop flags"
    );

    // Edge correctness (regression): the cond block's edges must land on
    // the blocks their precomputed indices named. Pre-fix, the cond's
    // non-zero edge hit the drop_elem block (Drop with no index
    // decrement → infinite loop) and its zero edge hit the dec+flag
    // body block. Assert: cond zero → Goto exit; cond nonzero → block
    // containing the index decrement.
    let cond_block = body
        .basic_blocks
        .iter()
        .find(|b| {
            matches!(
                &b.terminator.kind,
                TerminatorKind::SwitchInt {
                    discr: Operand::Copy(p),
                    switch_ty,
                    ..
                } if p.projection.is_empty() && *switch_ty == ctx_mut.mk_ty(TyKind::Uint(glyim_core::UintTy::Usize))
            )
        })
        .expect("loop cond block (SwitchInt on the index local)");
    let TerminatorKind::SwitchInt { targets, .. } = &cond_block.terminator.kind else {
        unreachable!()
    };
    let otherwise = targets.otherwise();
    let zero_target = targets
        .iter()
        .find(|(v, _)| *v == 0)
        .map(|(_, t)| t)
        .expect("cond has a zero edge");
    let zero_block = &body.basic_blocks[zero_target];
    assert!(
        matches!(zero_block.terminator.kind, TerminatorKind::Goto { .. }),
        "cond zero edge must land on the exit Goto block, got {:?}",
        zero_block.terminator.kind
    );
    let body_block = &body.basic_blocks[otherwise];
    let has_dec = body_block.statements.iter().any(|s| {
        matches!(
            &s.kind,
            StatementKind::Assign(_, Rvalue::BinaryOp(glyim_core::BinOp::Sub, _))
        )
    });
    assert!(
        has_dec,
        "cond non-zero edge must land on the decrement block, got {:?}",
        body_block.terminator.kind
    );
}

/// MIR-10 regression: after array-drop elaboration, the original block 0's
/// `Goto` must target the loop's *init* block, NOT block 0 (a self-loop that
/// hangs the interpreter and drops nothing). The old code remapped the
/// appended loop blocks through a map with no entries for them, so every edge
/// into an appended block (index >= `old_count`) hit the `None -> 0` fallback.
#[test]
fn array_drop_init_edge_is_not_a_self_loop() {
    use glyim_core::AdtId;
    let mut ctx_mut = glyim_test::test_ty_ctx();
    let string_ty = ctx_mut.mk_ty(TyKind::String);
    let adt_id = AdtId::from_usize(100);
    let subst = ctx_mut.intern_substitution(vec![]);
    let field_defs = glyim_core::arena::IndexVec::from_vec(vec![glyim_type::FieldDef {
        name: ctx_mut.resolver().intern("s"),
        ty: string_ty,
    }]);
    let variant = glyim_type::VariantDef {
        name: ctx_mut.resolver().intern("S"),
        style: glyim_type::adt_def::VariantStyle::Unit,
        fields: field_defs.clone(),
    };
    let adt_def = glyim_type::AdtDef {
        kind: glyim_type::AdtKind::Struct,
        fields: field_defs.clone(),
        variants: vec![variant],
        generic_params: vec![],
    };
    ctx_mut.register_adt(adt_id, adt_def);
    let struct_ty = ctx_mut.mk_ty(TyKind::Adt(adt_id, subst));

    let mut body = body_with_array_drop(&mut ctx_mut, struct_ty, 3);
    let ctx = ctx_mut.freeze();
    crate::elaborate_drops(&ctx, &mut body);

    // Old block 0's terminator (was `Drop(array)`) must now be a `Goto` into
    // the loop init block, which is a *new* block (index >= the original 2).
    let block0 = &body.basic_blocks[BasicBlockIdx::from_usize(0)];
    match &block0.terminator.kind {
        TerminatorKind::Goto { target } => {
            assert_ne!(
                target.to_raw(),
                0,
                "array-drop init edge must not be a self-loop (MIR-10): {:?}",
                block0.terminator.kind
            );
            // It must land on the init block, whose terminator is itself a
            // `Goto` into the condition block (which switches on the index).
            let init = &body.basic_blocks[*target];
            assert!(
                matches!(init.terminator.kind, TerminatorKind::Goto { .. }),
                "init block should Goto the condition block, got {:?}",
                init.terminator.kind
            );
            let TerminatorKind::Goto { target: cond } = init.terminator.kind else {
                unreachable!()
            };
            assert!(
                matches!(
                    body.basic_blocks[cond].terminator.kind,
                    TerminatorKind::SwitchInt { .. }
                ),
                "init's target must be the condition SwitchInt, got {:?}",
                body.basic_blocks[cond].terminator.kind
            );
        }
        other => panic!("block 0 should Goto the loop init, got {other:?}"),
    }

    // Every Goto target must be in range (no fallback-to-0 style aliasing).
    let n = body.basic_blocks.len() as u32;
    for blk in body.basic_blocks.iter() {
        if let TerminatorKind::Goto { target } = &blk.terminator.kind {
            assert!(target.to_raw() < n, "Goto target out of range");
        }
    }
}

/// Helper for the hardening witnesses below: a struct type that needs drop
/// (one `String` field), registered like the earlier tests in this module.
fn struct_needing_drop(ctx_mut: &mut TyCtxMut) -> Ty {
    use glyim_core::AdtId;
    let string_ty = ctx_mut.mk_ty(TyKind::String);
    let adt_id = AdtId::from_usize(100);
    let subst = ctx_mut.intern_substitution(vec![]);
    let field_defs = glyim_core::arena::IndexVec::from_vec(vec![glyim_type::FieldDef {
        name: ctx_mut.resolver().intern("s"),
        ty: string_ty,
    }]);
    let variant = glyim_type::VariantDef {
        name: ctx_mut.resolver().intern("S"),
        style: glyim_type::adt_def::VariantStyle::Unit,
        fields: field_defs.clone(),
    };
    let adt_def = glyim_type::AdtDef {
        kind: glyim_type::AdtKind::Struct,
        fields: field_defs.clone(),
        variants: vec![variant],
        generic_params: vec![],
    };
    ctx_mut.register_adt(adt_id, adt_def);
    ctx_mut.mk_ty(TyKind::Adt(adt_id, subst))
}

/// Witness (concern 1): moving an element out of a loop-built array
/// (`s = Move(arr[i])`) must clear that element's per-element drop flag, or
/// the scope-exit array drop loop drops `arr[i]` a second time after `s`
/// itself is dropped — a double-drop on any bare/unconditional element drop.
#[test]
fn per_element_move_out_clears_element_flag() {
    let mut ctx_mut = glyim_test::test_ty_ctx();
    let struct_ty = struct_needing_drop(&mut ctx_mut);
    let len = 3u64;
    let usize_ty = ctx_mut.mk_ty(TyKind::Uint(glyim_core::UintTy::Usize));
    let array_ty = ctx_mut.mk_ty(TyKind::Array(
        struct_ty,
        Const {
            kind: ConstKind::Uint(len.into()),
            ty: usize_ty,
        },
    ));
    let mut body = Body::dummy(DefId::new(
        CrateId::from_usize(0),
        LocalDefId::from_usize(0),
    ));
    let arr = body.locals.push(LocalDecl {
        ty: array_ty,
        mutability: Mutability::Mut,
        source_info: SourceInfo::new(Span::DUMMY),
    });
    let idx = body.locals.push(LocalDecl {
        ty: ctx_mut.mk_ty(TyKind::Uint(glyim_core::UintTy::Usize)),
        mutability: Mutability::Mut,
        source_info: SourceInfo::new(Span::DUMMY),
    });
    let s = body.locals.push(LocalDecl {
        ty: struct_ty,
        mutability: Mutability::Mut,
        source_info: SourceInfo::new(Span::DUMMY),
    });
    let elem_place = Place {
        local: arr,
        projection: vec![ProjectionElem::Index(idx)].into_boxed_slice(),
    };
    // arr[i] = <const>  (marks arr loop-built, sets per-element flag i)
    let store = Statement {
        kind: StatementKind::Assign(
            elem_place.clone(),
            Rvalue::Use(Operand::Constant(MirConst {
                kind: MirConstKind::Unit,
                ty: struct_ty,
                span: Span::DUMMY,
            })),
        ),
        source_info: SourceInfo::new(Span::DUMMY),
    };
    // s = Move(arr[i])  (partial move out of the element)
    let move_out = Statement {
        kind: StatementKind::Assign(Place::new(s), Rvalue::Use(Operand::Move(elem_place))),
        source_info: SourceInfo::new(Span::DUMMY),
    };
    let block0 = BasicBlockData {
        statements: vec![store, move_out],
        terminator: Terminator {
            kind: TerminatorKind::Drop {
                place: Place::new(arr),
                target: BasicBlockIdx::from_usize(1),
            },
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    let block1 = BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Return,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    body.basic_blocks = IndexVec::from_vec(vec![block0, block1]);

    let ctx = ctx_mut.freeze();
    crate::drop_elaboration::run(&ctx, &mut body);

    // The pass-created flag array is the `[bool; 3]` local.
    let flag_arr = body
        .locals
        .iter_enumerated()
        .find(|(_, decl)| {
            matches!(ctx.ty_kind(decl.ty), TyKind::Array(elem, _) if *elem == ctx.bool_ty())
        })
        .map(|(idx, _)| idx)
        .expect("per-element flag array local");
    let has_indexed_false_clear = body.basic_blocks.iter().any(|b| {
        b.statements.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StatementKind::Assign(place, Rvalue::Use(Operand::Constant(MirConst { kind: MirConstKind::Bool(false), .. })))
                    if place.local == flag_arr
                        && place.projection.iter().any(|e| matches!(e, ProjectionElem::Index(_)))
            )
        })
    });
    assert!(
        has_indexed_false_clear,
        "moving arr[i] out must emit `flag_arr[i] = false` so the array drop loop cannot double-drop it"
    );
}

/// Witness (concern 2): `StorageLive(s)` alone must not count as
/// initialization. A bare `Drop(s)` at a merge reached by a path that only
/// `StorageLive`'d `s` (no assignment) must be flag-guarded, not emitted
/// unconditionally.
#[test]
fn storage_live_alone_does_not_count_as_initialized() {
    let mut ctx_mut = glyim_test::test_ty_ctx();
    let string_ty = ctx_mut.mk_ty(TyKind::String);
    let mut body = Body::dummy(DefId::new(
        CrateId::from_usize(0),
        LocalDefId::from_usize(0),
    ));
    let s = body.locals.push(LocalDecl {
        ty: string_ty,
        mutability: Mutability::Mut,
        source_info: SourceInfo::new(Span::DUMMY),
    });
    // bb0: StorageLive(s); switch on true -> bb1 (init) / bb2 (merge, uninit)
    let bb0 = BasicBlockData {
        statements: vec![Statement {
            kind: StatementKind::StorageLive(s),
            source_info: SourceInfo::new(Span::DUMMY),
        }],
        terminator: Terminator {
            kind: TerminatorKind::SwitchInt {
                discr: Operand::Constant(MirConst {
                    kind: MirConstKind::Bool(true),
                    ty: ctx_mut.bool_ty(),
                    span: Span::DUMMY,
                }),
                switch_ty: ctx_mut.bool_ty(),
                targets: SwitchTargets::new(
                    vec![(0, BasicBlockIdx::from_usize(2))].into_boxed_slice(),
                    BasicBlockIdx::from_usize(1),
                ),
            },
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    // bb1: s = <init>; goto bb2
    let bb1 = BasicBlockData {
        statements: vec![Statement {
            kind: StatementKind::Assign(
                Place::new(s),
                Rvalue::Use(Operand::Constant(MirConst {
                    kind: MirConstKind::Unit,
                    ty: string_ty,
                    span: Span::DUMMY,
                })),
            ),
            source_info: SourceInfo::new(Span::DUMMY),
        }],
        terminator: Terminator {
            kind: TerminatorKind::Goto {
                target: BasicBlockIdx::from_usize(2),
            },
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    // bb2: Drop(s) -> bb3 (bare on entry; must become flag-guarded)
    let bb2 = BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Drop {
                place: Place::new(s),
                target: BasicBlockIdx::from_usize(3),
            },
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    let bb3 = BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Return,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    };
    body.basic_blocks = IndexVec::from_vec(vec![bb0, bb1, bb2, bb3]);

    let ctx = ctx_mut.freeze();
    crate::drop_elaboration::run(&ctx, &mut body);

    let merge = &body.basic_blocks[BasicBlockIdx::from_usize(2)];
    assert!(
        matches!(merge.terminator.kind, TerminatorKind::SwitchInt { .. }),
        "Drop(s) reachable from a StorageLive-only path must be flag-guarded, got {:?}",
        merge.terminator.kind
    );
}
