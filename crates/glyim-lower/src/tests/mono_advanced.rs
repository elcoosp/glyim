//! Targeted fixtures for `mono.rs` paths not covered by the collection tests:
//! builtin-id filtering, extern skipping, def→module mapping, rvalue
//! scanning, layout-intrinsic folding, and devirtualization.

use crate::mono::{MonoCtx, MonoItem};
use glyim_core::arena::IndexVec;
use glyim_core::def_id::*;
use glyim_core::primitives::*;
use glyim_mir::*;
use glyim_span::Span;
use glyim_test::test_ty_ctx;
use glyim_type::*;
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::sync::Arc;

fn empty_def(fn_id: FnDefId) -> DefId {
    DefId::new(
        CrateId::from_usize(0),
        LocalDefId::from_usize(fn_id.index()),
    )
}

fn loc(ty: Ty) -> LocalDecl {
    LocalDecl {
        ty,
        mutability: Mutability::Not,
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

fn body_from(stmts: Vec<Statement>, term: TerminatorKind, locals: Vec<Ty>) -> Body {
    let mut local_decls = IndexVec::new();
    local_decls.push(loc(Ty::UNIT));
    for t in locals {
        local_decls.push(loc(t));
    }
    let mut blocks = IndexVec::new();
    blocks.push(BasicBlockData {
        statements: stmts,
        terminator: Terminator {
            kind: term,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    });
    Body {
        owner: empty_def(FnDefId::from_usize(1)),
        basic_blocks: blocks,
        locals: local_decls,
        arg_count: 0,
        return_ty: Ty::UNIT,
        span: Span::DUMMY,
        var_debug_info: vec![],
    }
}

fn assign_stmt(rv: Rvalue) -> Statement {
    Statement {
        kind: StatementKind::Assign(Place::new(LocalIdx::from_usize(1)), rv),
        source_info: SourceInfo::new(Span::DUMMY),
    }
}

fn dummy_body() -> Arc<Body> {
    Arc::new(Body::dummy(empty_def(FnDefId::from_usize(99))))
}

fn item_fn(fn_id: FnDefId, substs: Substitution) -> MonoItem {
    MonoItem::Fn {
        def_id: fn_id,
        substs,
    }
}

fn collect_body(body: &Body) -> MonoCtx<'static> {
    let mut ctx = MonoCtx::new();
    ctx.collect_from_body(body, &|_, _| dummy_body(), &|_| dummy_body());
    ctx
}

// ---- is_builtin_fn_id ----

fn fn_const(id: FnDefId, substs: Substitution) -> MirConst {
    MirConst {
        kind: MirConstKind::Fn(id, substs),
        ty: Ty::UNIT,
        span: Span::DUMMY,
    }
}

#[test]
fn synthetic_builtin_fn_is_not_enqueued_by_body_scan() {
    let body = body_from(
        vec![assign_stmt(Rvalue::Use(Operand::Constant(fn_const(
            FnDefId::from_usize((u32::MAX - 100) as usize),
            Substitution::empty(),
        ))))],
        TerminatorKind::Return,
        vec![Ty::UNIT],
    );
    let ctx = collect_body(&body);
    assert_eq!(ctx.item_count(), 0, "synthetic builtin must be skipped");
}

#[test]
fn ctor_range_fn_is_not_enqueued_by_body_scan() {
    let body = body_from(
        vec![assign_stmt(Rvalue::Use(Operand::Constant(fn_const(
            FnDefId::from_usize(500_000),
            Substitution::empty(),
        ))))],
        TerminatorKind::Return,
        vec![Ty::UNIT],
    );
    let ctx = collect_body(&body);
    assert_eq!(ctx.item_count(), 0, "500_000 entry is a ctor/builtin range");
}

#[test]
fn ordinary_fn_is_enqueued_by_body_scan() {
    let body = body_from(
        vec![assign_stmt(Rvalue::Use(Operand::Constant(fn_const(
            FnDefId::from_usize(5),
            Substitution::empty(),
        ))))],
        TerminatorKind::Return,
        vec![Ty::UNIT],
    );
    let ctx = collect_body(&body);
    assert_eq!(ctx.item_count(), 1, "ordinary fn must be enqueued");
}

// ---- with_ty_ctx / extern skipping ----

#[test]
fn with_ty_ctx_skips_extern_fn_on_collect_and_scan() {
    let mut ctx_mut = test_ty_ctx();
    let empty = ctx_mut.intern_substitution(vec![]);
    let extern_id = FnDefId::from_usize(42);
    ctx_mut.extern_fns.insert(extern_id, "puts".to_string());
    let ty_ctx = ctx_mut.freeze();

    let mut ctx = MonoCtx::new();
    ctx.with_ty_ctx(&ty_ctx);
    ctx.collect(&[item_fn(extern_id, empty)], &|_, _| dummy_body(), &|_| {
        dummy_body()
    });
    assert_eq!(ctx.item_count(), 0, "extern fn must be skipped on collect");

    let body = body_from(
        vec![assign_stmt(Rvalue::Use(Operand::Constant(fn_const(
            extern_id, empty,
        ))))],
        TerminatorKind::Return,
        vec![Ty::UNIT],
    );
    let mut ctx2 = MonoCtx::new();
    ctx2.with_ty_ctx(&ty_ctx);
    ctx2.collect_from_body(&body, &|_, _| dummy_body(), &|_| dummy_body());
    assert_eq!(ctx2.item_count(), 0, "extern fn must be skipped on scan");
}

// ---- with_def_to_module ----

#[test]
fn with_def_to_module_maps_source_module_per_item_kind() {
    let mut ctx_mut = test_ty_ctx();
    let empty = ctx_mut.intern_substitution(vec![]);
    let ty_ctx = ctx_mut.freeze();

    let mut map: FxHashMap<LocalDefId, u32> = FxHashMap::default();
    map.insert(LocalDefId::from_usize(5), 7);
    map.insert(LocalDefId::from_usize(6), 9);
    map.insert(LocalDefId::from_usize(7), 11);

    let mut ctx = MonoCtx::new();
    ctx.with_ty_ctx(&ty_ctx);
    ctx.with_def_to_module(&map);
    ctx.collect(
        &[
            item_fn(FnDefId::from_usize(5), empty),
            MonoItem::Const {
                def_id: ConstDefId::from_usize(6),
                substs: empty,
            },
            MonoItem::Static {
                def_id: StaticDefId::from_usize(7),
            },
            MonoItem::DropGlue { ty: Ty::UNIT },
        ],
        &|_, _| dummy_body(),
        &|_| dummy_body(),
    );
    assert_eq!(ctx.item_count(), 4);
    let modules: Vec<u32> = ctx.items().iter().map(|d| d.source_module).collect();
    assert_eq!(
        modules,
        vec![7, 9, 11, 0],
        "per-kind def-to-module lookups must all apply; drop glue defaults to 0"
    );
}

// ---- collect / collect_from_body / enqueue duplicate guard ----

#[test]
fn collect_from_body_enqueues_referenced_callees() {
    let body = body_from(
        vec![assign_stmt(Rvalue::Use(Operand::Constant(fn_const(
            FnDefId::from_usize(12),
            Substitution::empty(),
        ))))],
        TerminatorKind::Return,
        vec![Ty::UNIT],
    );
    let ctx = collect_body(&body);
    assert_eq!(ctx.item_count(), 1);
    assert!(
        ctx.lookup(&item_fn(FnDefId::from_usize(12), Substitution::empty()))
            .is_some()
    );
}

#[test]
fn collect_dedups_seen_items() {
    let mut ctx_mut = test_ty_ctx();
    let empty = ctx_mut.intern_substitution(vec![]);
    let _ = ctx_mut.freeze();
    let item = item_fn(FnDefId::from_usize(21), empty);
    let mut ctx = MonoCtx::new();
    ctx.collect(&[item.clone(), item], &|_, _| dummy_body(), &|_| {
        dummy_body()
    });
    assert_eq!(ctx.item_count(), 1);
    // A second collect must not add the cached item again.
    let item2 = item_fn(FnDefId::from_usize(21), empty);
    ctx.collect(&[item2], &|_, _| dummy_body(), &|_| dummy_body());
    assert_eq!(ctx.item_count(), 1);
}

// ---- scan_rvalue arms ----

#[test]
fn scan_rvalue_covers_every_operand_bearing_variant() {
    let c = |id: FnDefId| Operand::Constant(fn_const(id, Substitution::empty()));
    let stmts = vec![
        assign_stmt(Rvalue::Use(c(FnDefId::from_usize(31)))),
        assign_stmt(Rvalue::BinaryOp(
            BinOp::Add,
            [c(FnDefId::from_usize(32)), c(FnDefId::from_usize(33))],
        )),
        assign_stmt(Rvalue::UnaryOp(UnOp::Neg, c(FnDefId::from_usize(34)))),
        assign_stmt(Rvalue::Aggregate(
            AggregateKind::Tuple,
            vec![c(FnDefId::from_usize(35)), c(FnDefId::from_usize(36))],
        )),
        assign_stmt(Rvalue::Cast(
            CastKind::IntToInt,
            c(FnDefId::from_usize(37)),
            Ty::UNIT,
        )),
        assign_stmt(Rvalue::Repeat(
            c(FnDefId::from_usize(38)),
            MirConst {
                kind: MirConstKind::Unit,
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
        )),
    ];
    let body = body_from(stmts, TerminatorKind::Return, vec![Ty::UNIT]);
    let ctx = collect_body(&body);
    assert_eq!(
        ctx.item_count(),
        8,
        "all eight referenced fns must be enqueued"
    );
    for id in 31..=38 {
        assert!(
            ctx.lookup(&item_fn(FnDefId::from_usize(id), Substitution::empty()))
                .is_some(),
            "fn {id} must be collected"
        );
    }
}

#[test]
fn scan_terminator_enqueues_switch_int_discriminant_const() {
    let body = body_from(
        vec![],
        TerminatorKind::SwitchInt {
            discr: Operand::Constant(fn_const(FnDefId::from_usize(41), Substitution::empty())),
            switch_ty: Ty::UNIT,
            targets: SwitchTargets::new(Box::new([]), BasicBlockIdx::from_usize(0)),
        },
        vec![Ty::UNIT],
    );
    let ctx = collect_body(&body);
    assert_eq!(ctx.item_count(), 1);
}

#[test]
fn scan_terminator_enqueues_assert_condition_const() {
    let body = body_from(
        vec![],
        TerminatorKind::Assert {
            cond: Operand::Constant(fn_const(FnDefId::from_usize(42), Substitution::empty())),
            expected: true,
            msg: glyim_mir::AssertMessage::BoundsCheck,
            target: BasicBlockIdx::from_usize(0),
        },
        vec![Ty::UNIT],
    );
    let ctx = collect_body(&body);
    assert_eq!(ctx.item_count(), 1);
}

#[test]
fn scan_const_static_ref_recurses_into_initializer() {
    let init = fn_const(FnDefId::from_usize(51), Substitution::empty());
    let st = MirConst {
        kind: MirConstKind::StaticRef {
            def_id: StaticDefId::from_usize(1),
            init: Box::new(init),
            is_mut: false,
        },
        ty: Ty::UNIT,
        span: Span::DUMMY,
    };
    let body = body_from(
        vec![assign_stmt(Rvalue::Use(Operand::Constant(st)))],
        TerminatorKind::Return,
        vec![Ty::UNIT],
    );
    let ctx = collect_body(&body);
    assert_eq!(ctx.item_count(), 1);
    assert!(
        ctx.lookup(&item_fn(FnDefId::from_usize(51), Substitution::empty()))
            .is_some(),
        "static initializer fn must be enqueued"
    );
}

// ---- scan_const substitution choice ----

#[test]
fn scan_const_uses_fn_def_ty_substitution_when_available() {
    let mut ctx_mut = test_ty_ctx();
    let i32_ty = ctx_mut.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
    let substs = ctx_mut.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
    let fn_id = FnDefId::from_usize(61);
    let fn_ty = ctx_mut.mk_ty(TyKind::FnDef(fn_id, substs));
    let empty = ctx_mut.intern_substitution(vec![]);
    let ty_ctx = ctx_mut.freeze();

    let c = MirConst {
        kind: MirConstKind::Fn(fn_id, empty),
        ty: fn_ty,
        span: Span::DUMMY,
    };
    let body = body_from(
        vec![assign_stmt(Rvalue::Use(Operand::Constant(c)))],
        TerminatorKind::Return,
        vec![Ty::UNIT],
    );
    let mut ctx = MonoCtx::new();
    ctx.with_ty_ctx(&ty_ctx);
    ctx.collect_from_body(&body, &|_, _| dummy_body(), &|_| dummy_body());
    assert!(
        ctx.lookup(&item_fn(fn_id, substs)).is_some(),
        "the FnDef type substitution must win over the constant's own substs"
    );
}

#[test]
fn scan_const_skips_generic_fn_def_substitution() {
    let mut ctx_mut = test_ty_ctx();
    let name = ctx_mut.resolver().intern("T");
    let param = ctx_mut.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }));
    let substs = ctx_mut.intern_substitution(vec![GenericArg::Ty(param)]);
    let fn_id = FnDefId::from_usize(62);
    let fn_ty = ctx_mut.mk_ty(TyKind::FnDef(fn_id, substs));
    let ty_ctx = ctx_mut.freeze();

    let c = MirConst {
        kind: MirConstKind::Fn(fn_id, substs),
        ty: fn_ty,
        span: Span::DUMMY,
    };
    let body = body_from(
        vec![assign_stmt(Rvalue::Use(Operand::Constant(c)))],
        TerminatorKind::Return,
        vec![Ty::UNIT],
    );
    let mut ctx = MonoCtx::new();
    ctx.with_ty_ctx(&ty_ctx);
    ctx.collect_from_body(&body, &|_, _| dummy_body(), &|_| dummy_body());
    assert_eq!(
        ctx.item_count(),
        0,
        "a substitution still containing Param must not be enqueued"
    );
}

// ---- polymorphize_and_deduplicate ----

#[test]
fn polymorphize_and_deduplicate_on_empty_is_noop() {
    let mut ty_ctx_mut = test_ty_ctx();
    let empty_map = BTreeMap::new();
    let mut ctx = MonoCtx::new();
    ctx.with_pre_subst_bodies(&empty_map);
    ctx.polymorphize_and_deduplicate(&mut ty_ctx_mut);
    assert_eq!(ctx.item_count(), 0);
}

#[test]
fn polymorphize_and_deduplicate_keeps_distinct_used_params() {
    let mut ctx_mut = test_ty_ctx();
    let i32_ty = ctx_mut.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
    let bool_ty = ctx_mut.bool_ty();
    let s_i32 = ctx_mut.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
    let s_bool = ctx_mut.intern_substitution(vec![GenericArg::Ty(bool_ty)]);
    let name = ctx_mut.resolver().intern("T");
    let param = ctx_mut.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }));

    let body = Arc::new(body_from(vec![], TerminatorKind::Return, vec![param]));
    let mut pre = BTreeMap::new();
    pre.insert(empty_def(FnDefId::from_usize(71)), body.clone());

    let mut ctx = MonoCtx::new();
    ctx.with_pre_subst_bodies(&pre);
    ctx.collect(
        &[
            item_fn(FnDefId::from_usize(71), s_i32),
            item_fn(FnDefId::from_usize(71), s_bool),
        ],
        &|_, _| body.clone(),
        &|_| dummy_body(),
    );
    ctx.polymorphize_and_deduplicate(&mut ctx_mut);
    assert_eq!(
        ctx.item_count(),
        2,
        "pre-subst body referencing Param(0) keeps both instantiations distinct"
    );
}

#[test]
fn polymorphize_without_pre_subst_merges_unused_param_instantiations() {
    let mut ctx_mut = test_ty_ctx();
    let i32_ty = ctx_mut.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
    let bool_ty = ctx_mut.bool_ty();
    let s_i32 = ctx_mut.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
    let s_bool = ctx_mut.intern_substitution(vec![GenericArg::Ty(bool_ty)]);

    let body = Arc::new(body_from(vec![], TerminatorKind::Return, vec![Ty::UNIT]));
    let mut ctx = MonoCtx::new();
    ctx.collect(
        &[
            item_fn(FnDefId::from_usize(72), s_i32),
            item_fn(FnDefId::from_usize(72), s_bool),
        ],
        &|_, _| body.clone(),
        &|_| dummy_body(),
    );
    ctx.polymorphize_and_deduplicate(&mut ctx_mut);
    assert_eq!(
        ctx.item_count(),
        1,
        "without a pre-subst body the unused parameter collapses to unit"
    );
}

// ---- fold_layout_intrinsics ----

fn call_body(locals: Vec<Ty>, func: MirConst) -> Body {
    let mut local_decls = IndexVec::new();
    local_decls.push(loc(Ty::UNIT));
    for t in locals {
        local_decls.push(loc(t));
    }
    let mut blocks = IndexVec::new();
    blocks.push(BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Call {
                func: Operand::Constant(func),
                args: vec![],
                destination: Place::new(LocalIdx::from_usize(1)),
                target: Some(BasicBlockIdx::from_usize(1)),
            },
            source_info: SourceInfo::new(Span::DUMMY),
        },
    });
    blocks.push(BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Return,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    });
    Body {
        owner: empty_def(FnDefId::from_usize(9000)),
        basic_blocks: blocks,
        locals: local_decls,
        arg_count: 0,
        return_ty: Ty::UNIT,
        span: Span::DUMMY,
        var_debug_info: vec![],
    }
}

struct FoldOutcome {
    result: Option<MirConstKind>,
    is_goto: bool,
}

fn run_fold(intrinsic: &str, ty_maker: impl FnOnce(&mut TyCtxMut) -> Ty) -> FoldOutcome {
    let mut m = test_ty_ctx();
    let ty_arg = ty_maker(&mut m);
    let const_fn_id = FnDefId::from_usize(9101);
    m.const_fns.insert(const_fn_id, intrinsic.to_string());
    let call_substs = m.intern_substitution(vec![GenericArg::Ty(ty_arg)]);
    let call_fn_ty = m.mk_ty(TyKind::FnDef(const_fn_id, call_substs));
    let dest_ty = if intrinsic == "needs_drop" {
        m.bool_ty()
    } else {
        Ty::USIZE
    };
    let empty = m.intern_substitution(vec![]);
    let ty_ctx = m.freeze();

    let body = call_body(
        vec![dest_ty],
        MirConst {
            kind: MirConstKind::Fn(const_fn_id, empty),
            ty: call_fn_ty,
            span: Span::DUMMY,
        },
    );
    let mut ctx = MonoCtx::new();
    ctx.with_ty_ctx(&ty_ctx);
    ctx.collect(
        &[item_fn(FnDefId::from_usize(9000), empty)],
        &|_, _| Arc::new(body.clone()),
        &|_| dummy_body(),
    );
    let item_body = &ctx.items()[0].body;
    let block0 = &item_body.basic_blocks[BasicBlockIdx::from_usize(0)];
    let result = block0.statements.iter().find_map(|s| {
        if let StatementKind::Assign(_, Rvalue::Use(Operand::Constant(c))) = &s.kind {
            Some(c.kind.clone())
        } else {
            None
        }
    });
    FoldOutcome {
        result,
        is_goto: matches!(
            block0.terminator.kind,
            TerminatorKind::Goto {
                target: BasicBlockIdx { .. }
            }
        ),
    }
}

#[test]
fn fold_size_of_uses_size_not_alignment() {
    let out = run_fold("size_of", |m| {
        let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
        let sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)]);
        m.mk_ty(TyKind::Tuple(sub))
    });
    assert!(matches!(out.result, Some(MirConstKind::Uint(8))));
    assert!(out.is_goto, "folded call must become a Goto to target");
}

#[test]
fn fold_align_of_uses_alignment_not_size() {
    let out = run_fold("align_of", |m| {
        let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
        let sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)]);
        m.mk_ty(TyKind::Tuple(sub))
    });
    assert!(matches!(out.result, Some(MirConstKind::Uint(4))));
}

#[test]
fn fold_needs_drop_returns_bool() {
    let out = run_fold("needs_drop", |m| m.mk_ty(TyKind::String));
    assert!(matches!(out.result, Some(MirConstKind::Bool(true))));
}

#[test]
fn fold_skips_param_typed_argument() {
    let out = run_fold("size_of", |m| {
        let name = m.resolver().intern("T");
        m.mk_ty(TyKind::Param(glyim_type::ParamTy { index: 0, name }))
    });
    assert!(
        out.result.is_none(),
        "Param type argument must not be folded"
    );
}

#[test]
fn fold_ignores_unknown_intrinsic_name() {
    let out = run_fold("other_intrinsic", |m| m.mk_ty(TyKind::Int(IntTy::I32)));
    assert!(out.result.is_none());
}

// ---- devirtualize ----

fn devirt_fixture(
    register_impl: bool,
    receiver_maker: impl FnOnce(&mut TyCtxMut, TraitDefId, FnDefId) -> Ty,
    explicit_self_ty: bool,
) -> (TyCtx, FnDefId, FnDefId, TraitDefId, Ty) {
    let mut m = test_ty_ctx();
    let trait_id = TraitDefId::from_usize(3101);
    let mname = m.resolver().intern("poll");
    let self_ref = m.mk_ref(
        Region::Erased,
        Ty::UNIT,
        glyim_core::primitives::Mutability::Mut,
    );
    let sig = FnSig {
        inputs: m.intern_substitution(vec![GenericArg::Ty(self_ref)]),
        output: Ty::UNIT,
        c_variadic: false,
        unsafety: Safety::Safe,
        abi: Abi::Glyim,
    };
    m.register_trait_def(
        trait_id,
        TraitDef {
            name: m.resolver().intern("PollTrait"),
            methods: vec![MethodDef {
                name: mname,
                sig,
                fn_def_id: None,
                has_generic_params: false,
            }],
            associated_types: vec![],
        },
    );
    let impl_fn = FnDefId::from_usize(7101);
    let recv_ty = receiver_maker(&mut m, trait_id, impl_fn);
    if register_impl {
        m.register_impl_method(trait_id, recv_ty, mname, impl_fn);
    }
    let _ = explicit_self_ty;
    let ctx = m.freeze();
    (ctx, impl_fn, FnDefId::from_usize(7102), trait_id, recv_ty)
}

fn vcall_body(
    ctx: &TyCtx,
    trait_id: TraitDefId,
    self_ty: Option<Ty>,
    recv_arg: Option<Operand>,
    recv_local_ty: Option<Ty>,
) -> Body {
    let method_name = ctx.resolver().intern("poll");
    let func = MirConst {
        kind: MirConstKind::VirtualMethod {
            trait_def_id: trait_id,
            method_name,
            self_ty,
        },
        ty: Ty::UNIT,
        span: Span::DUMMY,
    };
    let mut local_decls = IndexVec::new();
    local_decls.push(loc(Ty::UNIT));
    local_decls.push(loc(recv_local_ty.unwrap_or(Ty::UNIT)));
    let mut blocks = IndexVec::new();
    blocks.push(BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Call {
                func: Operand::Constant(func),
                args: recv_arg.into_iter().collect(),
                destination: Place::new(LocalIdx::from_usize(0)),
                target: Some(BasicBlockIdx::from_usize(1)),
            },
            source_info: SourceInfo::new(Span::DUMMY),
        },
    });
    blocks.push(BasicBlockData {
        statements: vec![],
        terminator: Terminator {
            kind: TerminatorKind::Return,
            source_info: SourceInfo::new(Span::DUMMY),
        },
    });
    Body {
        owner: empty_def(FnDefId::from_usize(7100)),
        basic_blocks: blocks,
        locals: local_decls,
        arg_count: 0,
        return_ty: Ty::UNIT,
        span: Span::DUMMY,
        var_debug_info: vec![],
    }
}

fn find_call_fn(body: &Body) -> Option<(FnDefId, Substitution)> {
    body.basic_blocks.iter().find_map(|b| {
        if let TerminatorKind::Call {
            func: Operand::Constant(c),
            ..
        } = &b.terminator.kind
            && let MirConstKind::Fn(id, s) = &c.kind
        {
            Some((*id, *s))
        } else {
            None
        }
    })
}

#[test]
fn devirtualize_resolves_adt_receiver_and_substs() {
    let (ctx, impl_fn, _, trait_id, recv_ty) = devirt_fixture(
        true,
        |m, _t, _f| {
            let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
            let s = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
            m.mk_ty(TyKind::Adt(AdtId::from_usize(6101), s))
        },
        false,
    );
    let adt_substs = match ctx.ty_kind(recv_ty) {
        TyKind::Adt(_, s) => *s,
        _ => panic!("not adt"),
    };
    let recv = Operand::Copy(Place::new(LocalIdx::from_usize(1)));
    let body = vcall_body(&ctx, trait_id, None, Some(recv), Some(recv_ty));
    let mut mctx = MonoCtx::new();
    mctx.with_ty_ctx(&ctx);
    let empty = ctx.intern_substitution(vec![]);
    mctx.collect(
        &[item_fn(FnDefId::from_usize(7100), empty)],
        &|_, _| Arc::new(body.clone()),
        &|_| dummy_body(),
    );
    let item_body = &mctx.items()[0].body;
    let (id, substs) = find_call_fn(item_body).expect("call must be rewritten to Fn");
    assert_eq!(id, impl_fn);
    assert_eq!(substs, adt_substs);
    assert!(
        mctx.lookup(&item_fn(impl_fn, adt_substs)).is_some(),
        "the resolved impl fn must be enqueued"
    );
}

#[test]
fn devirtualize_peels_ref_receiver_type() {
    let (ctx, impl_fn, _, trait_id, recv_ty) = devirt_fixture(
        true,
        |m, _t, _f| {
            let inner = m.mk_ty(TyKind::Adt(AdtId::from_usize(6102), Substitution::empty()));
            m.mk_ref(
                Region::Erased,
                inner,
                glyim_core::primitives::Mutability::Mut,
            )
        },
        false,
    );
    let _ = recv_ty;
    let recv = Operand::Copy(Place::new(LocalIdx::from_usize(1)));
    let body = vcall_body(&ctx, trait_id, None, Some(recv), Some(recv_ty));
    let mut mctx = MonoCtx::new();
    mctx.with_ty_ctx(&ctx);
    let empty = ctx.intern_substitution(vec![]);
    mctx.collect(
        &[item_fn(FnDefId::from_usize(7100), empty)],
        &|_, _| Arc::new(body.clone()),
        &|_| dummy_body(),
    );
    let (id, _) = find_call_fn(&mctx.items()[0].body).expect("must resolve through Ref");
    assert_eq!(id, impl_fn);
}

#[test]
fn devirtualize_uses_explicit_self_ty_without_receiver_arg() {
    let (ctx, impl_fn, _, trait_id, recv_ty) = devirt_fixture(
        true,
        |m, _t, _f| m.mk_ty(TyKind::Adt(AdtId::from_usize(6103), Substitution::empty())),
        true,
    );
    let body = vcall_body(&ctx, trait_id, Some(recv_ty), None, None);
    let mut mctx = MonoCtx::new();
    mctx.with_ty_ctx(&ctx);
    let empty = ctx.intern_substitution(vec![]);
    mctx.collect(
        &[item_fn(FnDefId::from_usize(7100), empty)],
        &|_, _| Arc::new(body.clone()),
        &|_| dummy_body(),
    );
    let (id, _) = find_call_fn(&mctx.items()[0].body).expect("explicit self_ty must resolve");
    assert_eq!(id, impl_fn);
}

#[test]
fn devirtualize_leaves_virtual_method_when_no_impl() {
    let (ctx, _, _, trait_id, recv_ty) = devirt_fixture(
        false,
        |m, _t, _f| m.mk_ty(TyKind::Adt(AdtId::from_usize(6104), Substitution::empty())),
        false,
    );
    let recv = Operand::Copy(Place::new(LocalIdx::from_usize(1)));
    let body = vcall_body(&ctx, trait_id, None, Some(recv), Some(recv_ty));
    let mut mctx = MonoCtx::new();
    mctx.with_ty_ctx(&ctx);
    let empty = ctx.intern_substitution(vec![]);
    mctx.collect(
        &[item_fn(FnDefId::from_usize(7100), empty)],
        &|_, _| Arc::new(body.clone()),
        &|_| dummy_body(),
    );
    assert!(
        find_call_fn(&mctx.items()[0].body).is_none(),
        "unresolved call keeps its VirtualMethod constant"
    );
}

#[test]
fn devirtualize_blanket_impl_aligns_param_substitution() {
    let mut m = test_ty_ctx();
    let trait_id = TraitDefId::from_usize(3102);
    let mname = m.resolver().intern("poll");
    let self_ref = m.mk_ref(
        Region::Erased,
        Ty::UNIT,
        glyim_core::primitives::Mutability::Mut,
    );
    let sig = FnSig {
        inputs: m.intern_substitution(vec![GenericArg::Ty(self_ref)]),
        output: Ty::UNIT,
        c_variadic: false,
        unsafety: Safety::Safe,
        abi: Abi::Glyim,
    };
    m.register_trait_def(
        trait_id,
        TraitDef {
            name: m.resolver().intern("Blanket"),
            methods: vec![MethodDef {
                name: mname,
                sig,
                fn_def_id: None,
                has_generic_params: false,
            }],
            associated_types: vec![],
        },
    );
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let impl_fn = FnDefId::from_usize(7201);
    m.register_impl_method(trait_id, i32_ty, mname, impl_fn);
    let pname = m.resolver().intern("T");
    let param = m.mk_ty(TyKind::Param(glyim_type::ParamTy {
        index: 0,
        name: pname,
    }));
    let isig = FnSig {
        inputs: m.intern_substitution(vec![GenericArg::Ty(param)]),
        output: Ty::UNIT,
        c_variadic: false,
        unsafety: Safety::Safe,
        abi: Abi::Glyim,
    };
    m.register_fn_sig(impl_fn, isig);
    let ctx = m.freeze();
    let recv = Operand::Copy(Place::new(LocalIdx::from_usize(1)));
    let body = vcall_body(&ctx, trait_id, None, Some(recv), Some(i32_ty));
    let mut mctx = MonoCtx::new();
    mctx.with_ty_ctx(&ctx);
    let empty = ctx.intern_substitution(vec![]);
    mctx.collect(
        &[item_fn(FnDefId::from_usize(7100), empty)],
        &|_, _| Arc::new(body.clone()),
        &|_| dummy_body(),
    );
    let (id, substs) = find_call_fn(&mctx.items()[0].body).expect("blanket impl must resolve");
    assert_eq!(id, impl_fn);
    let args = ctx.substitution_args(substs);
    assert_eq!(args.len(), 1);
    assert!(matches!(args[0], GenericArg::Ty(t) if t == i32_ty));
}

#[test]
fn devirtualize_ref_to_adt_uses_adt_substitution() {
    let (ctx, impl_fn, _, trait_id, recv_ty) = devirt_fixture(
        true,
        |m, _t, _f| {
            let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
            let adt_sub = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
            let adt = m.mk_ty(TyKind::Adt(AdtId::from_usize(6105), adt_sub));
            m.mk_ref(Region::Erased, adt, glyim_core::primitives::Mutability::Mut)
        },
        false,
    );
    let adt_substs = match ctx.ty_kind(recv_ty) {
        TyKind::Ref(_, inner, _) => match ctx.ty_kind(*inner) {
            TyKind::Adt(_, s) => *s,
            _ => panic!("not adt"),
        },
        _ => panic!("not ref"),
    };
    let recv = Operand::Copy(Place::new(LocalIdx::from_usize(1)));
    let body = vcall_body(&ctx, trait_id, None, Some(recv), Some(recv_ty));
    let mut mctx = MonoCtx::new();
    mctx.with_ty_ctx(&ctx);
    let empty = ctx.intern_substitution(vec![]);
    mctx.collect(
        &[item_fn(FnDefId::from_usize(7100), empty)],
        &|_, _| Arc::new(body.clone()),
        &|_| dummy_body(),
    );
    let (id, substs) = find_call_fn(&mctx.items()[0].body).expect("must resolve");
    assert_eq!(id, impl_fn);
    assert_eq!(substs, adt_substs);
}

// ---- VTable constant scanning ----

#[test]
fn scan_const_vtable_enqueues_impl_methods_with_concrete_substs() {
    let mut m = test_ty_ctx();
    let trait_id = TraitDefId::from_usize(3201);
    let mname = m.resolver().intern("speak");
    let tname = m.resolver().intern("Speak");
    let meth_inputs = m.intern_substitution(vec![GenericArg::Ty(Ty::UNIT)]);
    m.register_trait_def(
        trait_id,
        TraitDef {
            name: tname,
            methods: vec![MethodDef {
                name: mname,
                sig: FnSig {
                    inputs: meth_inputs,
                    output: Ty::UNIT,
                    c_variadic: false,
                    unsafety: Safety::Safe,
                    abi: Abi::Glyim,
                },
                fn_def_id: None,
                has_generic_params: false,
            }],
            associated_types: vec![],
        },
    );
    let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
    let adt_substs = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
    let concrete_ty = m.mk_ty(TyKind::Adt(AdtId::from_usize(6200), adt_substs));
    let impl_fn = FnDefId::from_usize(7301);
    m.register_impl_method(trait_id, concrete_ty, mname, impl_fn);
    let ty_ctx = m.freeze();

    let c = MirConst {
        kind: MirConstKind::VTable {
            trait_def_id: trait_id,
            concrete_ty,
            substs: Substitution::empty(),
        },
        ty: Ty::UNIT,
        span: Span::DUMMY,
    };
    let body = body_from(
        vec![assign_stmt(Rvalue::Use(Operand::Constant(c)))],
        TerminatorKind::Return,
        vec![Ty::UNIT],
    );
    let mut ctx = MonoCtx::new();
    ctx.with_ty_ctx(&ty_ctx);
    ctx.collect_from_body(&body, &|_, _| dummy_body(), &|_| dummy_body());
    assert!(
        ctx.lookup(&item_fn(impl_fn, adt_substs)).is_some(),
        "vtable impl method must be enqueued with the ADT's substitution"
    );
}

// ---- Drop place-projection walking ----

#[test]
fn scan_drop_field_projection_resolves_dropper_ty() {
    let mut m = test_ty_ctx();
    let name = m.resolver().intern("field");
    let drop_name = m.resolver().intern("drop");
    let drop_trait = TraitDefId::from_usize(3202);
    let dropper_adt = AdtId::from_usize(6202);
    let dropper_ty = m.mk_ty(TyKind::Adt(dropper_adt, Substitution::empty()));
    let drop_fn = FnDefId::from_usize(7401);
    m.register_impl_method(drop_trait, dropper_ty, drop_name, drop_fn);

    let parent_adt = AdtId::from_usize(6203);
    let mut fields = IndexVec::new();
    fields.push(glyim_type::FieldDef {
        name,
        ty: dropper_ty,
    });
    m.register_adt(
        parent_adt,
        glyim_type::AdtDef {
            kind: glyim_type::AdtKind::Struct,
            fields,
            variants: vec![],
            generic_params: vec![],
        },
    );
    let parent_ty = m.mk_ty(TyKind::Adt(parent_adt, Substitution::empty()));
    let ty_ctx = m.freeze();

    let body = Body {
        owner: empty_def(FnDefId::from_usize(7400)),
        basic_blocks: {
            let mut b = IndexVec::new();
            b.push(BasicBlockData {
                statements: vec![],
                terminator: Terminator {
                    kind: TerminatorKind::Drop {
                        place: Place {
                            local: LocalIdx::from_usize(1),
                            projection: vec![ProjectionElem::Field(
                                glyim_type::FieldIdx::from_usize(0),
                            )]
                            .into_boxed_slice(),
                        },
                        target: BasicBlockIdx::from_usize(1),
                    },
                    source_info: SourceInfo::new(Span::DUMMY),
                },
            });
            b.push(BasicBlockData {
                statements: vec![],
                terminator: Terminator {
                    kind: TerminatorKind::Return,
                    source_info: SourceInfo::new(Span::DUMMY),
                },
            });
            b
        },
        locals: {
            let mut l = IndexVec::new();
            l.push(loc(Ty::UNIT));
            l.push(loc(parent_ty));
            l
        },
        arg_count: 0,
        return_ty: Ty::UNIT,
        span: Span::DUMMY,
        var_debug_info: vec![],
    };
    let mut ctx = MonoCtx::new();
    ctx.with_ty_ctx(&ty_ctx);
    ctx.collect_from_body(&body, &|_, _| dummy_body(), &|_| dummy_body());
    assert!(
        ctx.lookup(&item_fn(drop_fn, Substitution::empty()))
            .is_some(),
        "Field projection must walk to the field's dropper type"
    );
}

#[test]
fn scan_drop_deref_projection_resolves_inner_ty() {
    let mut m = test_ty_ctx();
    let drop_name = m.resolver().intern("drop");
    let drop_trait = TraitDefId::from_usize(3203);
    let inner_adt = AdtId::from_usize(6204);
    let inner_ty = m.mk_ty(TyKind::Adt(inner_adt, Substitution::empty()));
    let drop_fn = FnDefId::from_usize(7402);
    m.register_impl_method(drop_trait, inner_ty, drop_name, drop_fn);
    let ref_ty = m.mk_ref(
        Region::Erased,
        inner_ty,
        glyim_core::primitives::Mutability::Not,
    );
    let ty_ctx = m.freeze();

    let body = Body {
        owner: empty_def(FnDefId::from_usize(7403)),
        basic_blocks: {
            let mut b = IndexVec::new();
            b.push(BasicBlockData {
                statements: vec![],
                terminator: Terminator {
                    kind: TerminatorKind::Drop {
                        place: Place {
                            local: LocalIdx::from_usize(1),
                            projection: vec![ProjectionElem::Deref].into_boxed_slice(),
                        },
                        target: BasicBlockIdx::from_usize(1),
                    },
                    source_info: SourceInfo::new(Span::DUMMY),
                },
            });
            b.push(BasicBlockData {
                statements: vec![],
                terminator: Terminator {
                    kind: TerminatorKind::Return,
                    source_info: SourceInfo::new(Span::DUMMY),
                },
            });
            b
        },
        locals: {
            let mut l = IndexVec::new();
            l.push(loc(Ty::UNIT));
            l.push(loc(ref_ty));
            l
        },
        arg_count: 0,
        return_ty: Ty::UNIT,
        span: Span::DUMMY,
        var_debug_info: vec![],
    };
    let mut ctx = MonoCtx::new();
    ctx.with_ty_ctx(&ty_ctx);
    ctx.collect_from_body(&body, &|_, _| dummy_body(), &|_| dummy_body());
    assert!(
        ctx.lookup(&item_fn(drop_fn, Substitution::empty()))
            .is_some(),
        "Deref projection must walk to the pointee's dropper type"
    );
}
