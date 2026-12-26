use glyim_diag::{DiagSeverity, GlyimDiagnostic, MultiSpan};
use glyim_mir::{MirConstKind, Operand, Rvalue, StatementKind, TerminatorKind};
use glyim_span::Span;
use glyim_type::{TyCtx, TyKind};

use crate::mono::MonoItem;
use crate::mono::MonoItemData;

/// Check for unsized locals in instantiated MIR bodies.
#[must_use]
pub fn check_unsized_locals(items: &[MonoItemData], ctx: &TyCtx) -> Vec<GlyimDiagnostic> {
    let mut diags = Vec::new();
    for item in items {
        for local_decl in item.body.locals.iter() {
            let ty = local_decl.ty;
            let kind = ctx.ty_kind(ty);
            if matches!(kind, TyKind::Slice(_) | TyKind::Dynamic(_, _)) {
                let msg = format!(
                    "unsized local variable of type `{}`",
                    glyim_type::PrintTy::new(ty, ctx)
                );
                diags.push(GlyimDiagnostic::type_error(
                    local_decl.source_info.span,
                    msg,
                ));
            }
        }
    }
    diags
}

/// Check for `MirConstKind::VirtualMethod` callees that survived
/// monomorphization undevirtualized.
///
/// A `VirtualMethod` constant names a trait method to be resolved against a
/// concrete receiver type during monomorphization. When the receiver's impl
/// cannot be found — an unsatisfied trait bound, e.g. `needs_foo::<Bar>(..)`
/// where `Bar: !Foo`, or `"42".parse::<i32>()` when there is no
/// `impl FromStr for i32` — the constant survives to codegen, which ICEs with
/// `MirConstKind::VirtualMethod reached LLVM codegen (not devirtualized)`.
///
/// That is an *error in the user's program*, not a compiler bug. Report it
/// here, at monomorphization time, as a clean spanned diagnostic so it never
/// reaches codegen. Mirrors rustc's `E0277` ("the trait bound `X: Trait` is
/// not satisfied").
///
/// PR1 exemption: `MirConstKind::DynMethod` callees are deliberately not
/// flagged — a dyn call's concrete type lives in the runtime vtable, so
/// there is no static impl to resolve (or miss) at mono time. GAM
/// dispatches them through the vtable; LLVM rejects them in codegen with
/// its own diagnostic.
#[must_use]
pub fn check_unresolved_virtual_methods(
    items: &[MonoItemData],
    ctx: &TyCtx,
) -> Vec<GlyimDiagnostic> {
    let mut diags = Vec::new();
    for item in items {
        for block in item.body.basic_blocks.iter() {
            let TerminatorKind::Call { func, .. } = &block.terminator.kind else {
                continue;
            };
            let Operand::Constant(mir_const) = func else {
                continue;
            };
            let MirConstKind::VirtualMethod {
                trait_def_id,
                method_name,
                self_ty,
            } = &mir_const.kind
            else {
                continue;
            };
            let trait_name = ctx.trait_def(*trait_def_id).map_or_else(
                || format!("#{}", trait_def_id.index()),
                |t| ctx.name_str(t.name).to_string(),
            );
            let self_name = match self_ty {
                Some(t) => glyim_type::PrintTy::new(*t, ctx).to_string(),
                None => "<unknown>".to_string(),
            };
            let method = ctx.name_str(*method_name);
            diags.push(GlyimDiagnostic::type_error(
                mir_const.span,
                format!(
                    "the trait bound `{self_name}: {trait_name}` is not satisfied: cannot resolve method `{method}` (no matching impl)"
                ),
            ));
        }
    }
    diags
}

/// Warn if the number of mono items exceeds the given threshold.
#[must_use]
pub fn check_large_mono_set(items: &[MonoItemData], threshold: usize) -> Vec<GlyimDiagnostic> {
    if items.len() > threshold {
        let msg = format!(
            "large number of mono items: {} (threshold: {}); consider reducing generic instantiations",
            items.len(),
            threshold
        );
        // No single source location owns a "the mono set is large" warning;
        // pointing at the first monomorphized item's span is the most useful
        // real location available (it names *a* function involved, which the
        // user can act on). Falls back to `Span::DUMMY` only when no item has
        // a usable span at all.
        let span = items
            .iter()
            .map(|it| it.body.span)
            .find(|s| !s.is_dummy())
            .unwrap_or(Span::DUMMY);
        vec![GlyimDiagnostic::new(
            glyim_diag::ErrorCode::from_registered(glyim_diag::ErrorCategory::Internal, 0),
            DiagSeverity::Warning,
            msg,
            MultiSpan::from_span(span),
        )]
    } else {
        vec![]
    }
}

/// Check for unused generic parameters in monomorphized items.
///
/// If a function has type parameters (substitution non-empty) but none of those
/// parameters appear in the body's types, a warning is emitted.
///
/// **The body must be the pre-substitution body.** `MonoItemData::body` is
/// post-substitution: `MonoCtx::collect` ran it through `substitute_body`,
/// which rewrites every `TyKind::Param(_)` to a concrete type. Checking that
/// body for `Param` always finds nothing and warns for *every* generic
/// function, however it used its parameters (e.g. `block_on<F: Future>` is
/// warned about even though `F` is used throughout its body).
///
/// `pre_mono_bodies` is the pre-substitution map (`mir_bodies_map` in the
/// pipeline), where `Param` references still appear. `None` (the unit tests'
/// path — their hand-built bodies already carry `Param` when relevant) falls
/// back to `item.body`.
#[must_use]
pub fn check_unused_generic_params(
    items: &[MonoItemData],
    pre_mono_bodies: Option<
        &std::collections::BTreeMap<glyim_core::def_id::DefId, std::sync::Arc<glyim_mir::Body>>,
    >,
    ctx: &TyCtx,
) -> Vec<GlyimDiagnostic> {
    let mut diags = Vec::new();
    for item in items {
        if let MonoItem::Fn { def_id, substs } = &item.item {
            if substs.is_empty() {
                continue;
            }
            let checked_body = pre_mono_bodies
                .and_then(|m| {
                    m.get(&glyim_core::def_id::DefId::new(
                        glyim_core::def_id::CrateId::from_usize(0),
                        glyim_core::def_id::LocalDefId::from_usize(def_id.index()),
                    ))
                })
                .map_or_else(|| item.body.as_ref(), std::convert::AsRef::as_ref);
            if !body_uses_any_param(checked_body, ctx) {
                // `item.symbol` is the mangler's typed spelling (plan M5.3)
                // for every family, so it is exactly the name the object
                // file carries — render it verbatim so the user can
                // cross-reference the artifact.
                let name = item.symbol.as_str().to_string();
                let msg = format!("unused generic parameter(s) in function `{name}`");
                diags.push(GlyimDiagnostic::new(
                    glyim_diag::ErrorCode::from_registered(glyim_diag::ErrorCategory::Type, 0),
                    DiagSeverity::Warning,
                    msg,
                    MultiSpan::from_span(item.body.span),
                ));
            }
        }
    }
    diags
}

fn body_uses_any_param(body: &glyim_mir::Body, ctx: &TyCtx) -> bool {
    // Check locals
    for local in body.locals.iter() {
        if ty_contains_param(local.ty, ctx) {
            return true;
        }
    }

    // Check statements and terminators
    for block in body.basic_blocks.iter() {
        for stmt in &block.statements {
            match &stmt.kind {
                StatementKind::Assign(_place, rvalue) => {
                    if rvalue_contains_param(rvalue, ctx) {
                        return true;
                    }
                }
                StatementKind::StorageLive(_)
                | StatementKind::StorageDead(_)
                | StatementKind::Nop => {}
            }
        }
        match &block.terminator.kind {
            TerminatorKind::Call { func, args, .. } => {
                if operand_contains_param(func, ctx) {
                    return true;
                }
                for arg in args {
                    if operand_contains_param(arg, ctx) {
                        return true;
                    }
                }
            }
            TerminatorKind::SwitchInt {
                discr, switch_ty, ..
            } => {
                if operand_contains_param(discr, ctx) {
                    return true;
                }
                if ty_contains_param(*switch_ty, ctx) {
                    return true;
                }
            }
            TerminatorKind::Assert { cond, .. } => {
                if operand_contains_param(cond, ctx) {
                    return true;
                }
            }
            TerminatorKind::Drop { .. }
            | TerminatorKind::Goto { .. }
            | TerminatorKind::Return
            | TerminatorKind::Unreachable => {}
        }
    }
    false
}

fn operand_contains_param(op: &Operand, ctx: &TyCtx) -> bool {
    match op {
        Operand::Copy(_) | Operand::Move(_) => false,
        Operand::Constant(mir_const) => {
            if ty_contains_param(mir_const.ty, ctx) {
                return true;
            }
            match &mir_const.kind {
                MirConstKind::Fn(_, substs) | MirConstKind::ConstRef(_, substs) => {
                    subst_args_contain_param(*substs, ctx)
                }
                _ => false,
            }
        }
    }
}

fn rvalue_contains_param(rv: &Rvalue, ctx: &TyCtx) -> bool {
    match rv {
        Rvalue::Use(op) => operand_contains_param(op, ctx),
        Rvalue::BinaryOp(_, ops) => {
            operand_contains_param(&ops[0], ctx) || operand_contains_param(&ops[1], ctx)
        }
        Rvalue::UnaryOp(_, op) => operand_contains_param(op, ctx),
        Rvalue::Ref(_, _) => false,
        Rvalue::Aggregate(kind, ops) => {
            if let glyim_mir::AggregateKind::Array(ty) = kind
                && ty_contains_param(*ty, ctx)
            {
                return true;
            }
            if let glyim_mir::AggregateKind::Adt(_, _, substs) = kind
                && subst_args_contain_param(*substs, ctx)
            {
                return true;
            }
            if let glyim_mir::AggregateKind::Closure(_, substs) = kind
                && subst_args_contain_param(*substs, ctx)
            {
                return true;
            }
            for op in ops {
                if operand_contains_param(op, ctx) {
                    return true;
                }
            }
            false
        }
        Rvalue::Discriminant(_) | Rvalue::Len(_) => false,
        Rvalue::Cast(_, op, ty) => operand_contains_param(op, ctx) || ty_contains_param(*ty, ctx),
        Rvalue::Repeat(op, _) => operand_contains_param(op, ctx),
    }
}

fn ty_contains_param(ty: glyim_type::Ty, ctx: &TyCtx) -> bool {
    let kind = ctx.ty_kind(ty);
    match kind {
        TyKind::Param(_) => true,
        TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) => ty_contains_param(*inner, ctx),
        TyKind::Slice(inner) => ty_contains_param(*inner, ctx),
        TyKind::Array(inner, _) => ty_contains_param(*inner, ctx),
        TyKind::Tuple(substs)
        | TyKind::Adt(_, substs)
        | TyKind::Closure(_, substs)
        | TyKind::Opaque(_, substs) => subst_args_contain_param(*substs, ctx),
        TyKind::FnDef(_, substs) => subst_args_contain_param(*substs, ctx),
        TyKind::FnPtr(sig) => {
            for input_ty in ctx.substitution_args(sig.inputs) {
                if let glyim_type::GenericArg::Ty(ty) = input_ty
                    && ty_contains_param(*ty, ctx)
                {
                    return true;
                }
            }
            ty_contains_param(sig.output, ctx)
        }
        TyKind::Dynamic(_binder, _) => {
            // binder contains predicates; simplified check
            false
        }
        TyKind::Projection(_) => false,
        _ => false,
    }
}

fn subst_args_contain_param(substs: glyim_type::Substitution, ctx: &TyCtx) -> bool {
    for arg in ctx.substitution_args(substs) {
        if let glyim_type::GenericArg::Ty(ty) = arg
            && ty_contains_param(*ty, ctx)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod param_helper_tests {
    use super::*;
    use glyim_core::def_id::{AdtId, ClosureId, ConstDefId, FnDefId, OpaqueTyId};
    use glyim_core::interner::Interner;
    use glyim_core::primitives::{Abi, IntTy, Mutability, Safety};
    use glyim_mir::{
        BasicBlockData, Body, LocalDecl, LocalIdx, MirConst, MirConstKind, Operand, Place, Rvalue,
        SourceInfo, Terminator, TerminatorKind,
    };
    use glyim_span::Span;
    use glyim_type::ty_ctx_mut::TyCtxMut;
    use glyim_type::{FnSig, GenericArg, ParamTy, Region, Substitution, Ty, TyKind};

    fn ctx_with_param() -> (TyCtxMut, Ty, Substitution) {
        let mut m = TyCtxMut::new(Interner::new());
        let name = m.resolver().intern("T");
        let param = m.mk_ty(TyKind::Param(ParamTy { index: 0, name }));
        let substs = m.intern_substitution(vec![GenericArg::Ty(param)]);
        (m, param, substs)
    }

    #[test]
    fn ty_contains_param_covers_every_walked_shape() {
        let (mut m, param, substs) = ctx_with_param();
        let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
        let ref_p = m.mk_ref(Region::Erased, param, Mutability::Not);
        let raw_p = m.mk_ty(TyKind::RawPtr(param, Mutability::Not));
        let slice_p = m.mk_ty(TyKind::Slice(param));
        let len_const = glyim_type::Const {
            kind: glyim_type::ConstKind::Int(3),
            ty: i32_ty,
        };
        let arr_p = m.mk_ty(TyKind::Array(param, len_const));
        let tuple_p = m.mk_ty(TyKind::Tuple(substs));
        let adt_p = m.mk_ty(TyKind::Adt(AdtId::from_usize(5001), substs));
        let closure_p = m.mk_ty(TyKind::Closure(ClosureId::from_usize(1), substs));
        let opaque_p = m.mk_ty(TyKind::Opaque(OpaqueTyId::from_usize(1), substs));
        let fndef_p = m.mk_ty(TyKind::FnDef(FnDefId::from_usize(1), substs));
        let fnptr_p = m.mk_ty(TyKind::FnPtr(FnSig {
            inputs: substs,
            output: Ty::UNIT,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        }));
        let empty = m.intern_substitution(vec![]);
        let fnptr_out_p = m.mk_ty(TyKind::FnPtr(FnSig {
            inputs: empty,
            output: param,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        }));
        let ctx = m.freeze();

        assert!(ty_contains_param(param, &ctx));
        assert!(ty_contains_param(ref_p, &ctx));
        assert!(ty_contains_param(raw_p, &ctx));
        assert!(ty_contains_param(slice_p, &ctx));
        assert!(ty_contains_param(arr_p, &ctx));
        assert!(ty_contains_param(tuple_p, &ctx));
        assert!(ty_contains_param(adt_p, &ctx));
        assert!(ty_contains_param(closure_p, &ctx));
        assert!(ty_contains_param(opaque_p, &ctx));
        assert!(ty_contains_param(fndef_p, &ctx));
        assert!(ty_contains_param(fnptr_p, &ctx));
        assert!(ty_contains_param(fnptr_out_p, &ctx));
        assert!(!ty_contains_param(i32_ty, &ctx));
    }

    #[test]
    fn subst_args_contain_param_reports_presence() {
        let (mut m, _p, substs) = ctx_with_param();
        let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
        let plain = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let ctx = m.freeze();
        assert!(subst_args_contain_param(substs, &ctx));
        assert!(!subst_args_contain_param(plain, &ctx));
    }

    #[test]
    fn operand_contains_param_walks_constant_ty_and_fn_substs() {
        let (mut m, param, substs) = ctx_with_param();
        let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
        let plain = m.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let ctx = m.freeze();

        let by_ty = Operand::Constant(MirConst {
            kind: MirConstKind::Unit,
            ty: param,
            span: Span::DUMMY,
        });
        assert!(operand_contains_param(&by_ty, &ctx));

        let by_fn = Operand::Constant(MirConst {
            kind: MirConstKind::Fn(FnDefId::from_usize(1), substs),
            ty: Ty::UNIT,
            span: Span::DUMMY,
        });
        assert!(operand_contains_param(&by_fn, &ctx));

        let by_constr = Operand::Constant(MirConst {
            kind: MirConstKind::ConstRef(ConstDefId::from_usize(1), substs),
            ty: Ty::UNIT,
            span: Span::DUMMY,
        });
        assert!(operand_contains_param(&by_constr, &ctx));

        let plain_const = Operand::Constant(MirConst {
            kind: MirConstKind::Fn(FnDefId::from_usize(1), plain),
            ty: Ty::UNIT,
            span: Span::DUMMY,
        });
        assert!(!operand_contains_param(&plain_const, &ctx));
        assert!(!operand_contains_param(
            &Operand::Copy(Place::new(LocalIdx::from_usize(0))),
            &ctx
        ));
    }

    #[test]
    fn rvalue_contains_param_covers_each_variant() {
        let (mut m, param, substs) = ctx_with_param();
        let i32_ty = m.mk_ty(TyKind::Int(IntTy::I32));
        let unit_const = Operand::Constant(MirConst {
            kind: MirConstKind::Unit,
            ty: param,
            span: Span::DUMMY,
        });
        let ctx = m.freeze();

        let cases: Vec<Rvalue> = vec![
            Rvalue::Use(unit_const.clone()),
            Rvalue::BinaryOp(
                glyim_core::primitives::BinOp::Add,
                [unit_const.clone(), unit_const.clone()],
            ),
            Rvalue::UnaryOp(glyim_core::primitives::UnOp::Neg, unit_const.clone()),
            Rvalue::Aggregate(glyim_mir::AggregateKind::Array(param), vec![]),
            Rvalue::Aggregate(
                glyim_mir::AggregateKind::Adt(
                    AdtId::from_usize(1),
                    glyim_mir::VariantIdx::from_usize(0),
                    substs,
                ),
                vec![],
            ),
            Rvalue::Aggregate(
                glyim_mir::AggregateKind::Closure(ClosureId::from_usize(1), substs),
                vec![],
            ),
            Rvalue::Aggregate(glyim_mir::AggregateKind::Tuple, vec![unit_const.clone()]),
            Rvalue::Cast(
                glyim_mir::CastKind::IntToInt,
                Operand::Constant(MirConst {
                    kind: MirConstKind::Unit,
                    ty: Ty::UNIT,
                    span: Span::DUMMY,
                }),
                param,
            ),
            Rvalue::Repeat(
                unit_const.clone(),
                MirConst {
                    kind: MirConstKind::Unit,
                    ty: i32_ty,
                    span: Span::DUMMY,
                },
            ),
        ];
        for (i, rv) in cases.iter().enumerate() {
            assert!(
                rvalue_contains_param(rv, &ctx),
                "case {i} must contain a param"
            );
        }
        assert!(!rvalue_contains_param(
            &Rvalue::Use(Operand::Copy(Place::new(LocalIdx::from_usize(0)))),
            &ctx
        ));
    }

    #[test]
    fn body_uses_any_param_detects_a_param_valued_local() {
        let (m, param, _substs) = ctx_with_param();
        let ctx = m.freeze();
        let mut locals = glyim_core::arena::IndexVec::new();
        locals.push(LocalDecl {
            ty: Ty::UNIT,
            mutability: Mutability::Mut,
            source_info: SourceInfo::new(Span::DUMMY),
        });
        locals.push(LocalDecl {
            ty: param,
            mutability: Mutability::Not,
            source_info: SourceInfo::new(Span::DUMMY),
        });
        let mut blocks = glyim_core::arena::IndexVec::new();
        blocks.push(BasicBlockData {
            statements: vec![],
            terminator: Terminator {
                kind: TerminatorKind::Return,
                source_info: SourceInfo::new(Span::DUMMY),
            },
        });
        let body = Body {
            owner: glyim_core::def_id::DefId::new(
                glyim_core::def_id::CrateId::from_usize(0),
                glyim_core::def_id::LocalDefId::from_usize(0),
            ),
            basic_blocks: blocks,
            locals,
            arg_count: 0,
            return_ty: Ty::UNIT,
            span: Span::DUMMY,
            var_debug_info: vec![],
        };
        assert!(body_uses_any_param(&body, &ctx));
    }

    #[test]
    fn check_unresolved_virtual_methods_reports_diagnostic() {
        let m = TyCtxMut::new(Interner::new());
        let method = m.resolver().intern("poll");
        let ctx = m.freeze();
        let mut locals = glyim_core::arena::IndexVec::new();
        locals.push(LocalDecl {
            ty: Ty::UNIT,
            mutability: Mutability::Mut,
            source_info: SourceInfo::new(Span::DUMMY),
        });
        let mut blocks = glyim_core::arena::IndexVec::new();
        blocks.push(BasicBlockData {
            statements: vec![],
            terminator: Terminator {
                kind: TerminatorKind::Call {
                    func: Operand::Constant(MirConst {
                        kind: MirConstKind::VirtualMethod {
                            trait_def_id: glyim_core::def_id::TraitDefId::from_usize(1),
                            method_name: method,
                            self_ty: None,
                        },
                        ty: Ty::UNIT,
                        span: Span::DUMMY,
                    }),
                    args: vec![],
                    destination: Place::new(LocalIdx::from_usize(0)),
                    target: Some(glyim_mir::BasicBlockIdx::from_usize(1)),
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
        let body = Body {
            owner: glyim_core::def_id::DefId::new(
                glyim_core::def_id::CrateId::from_usize(0),
                glyim_core::def_id::LocalDefId::from_usize(0),
            ),
            basic_blocks: blocks,
            locals,
            arg_count: 0,
            return_ty: Ty::UNIT,
            span: Span::DUMMY,
            var_debug_info: vec![],
        };
        let substs = ctx.intern_substitution(vec![]);
        let item = MonoItemData {
            item: MonoItem::Fn {
                def_id: FnDefId::from_usize(1),
                substs,
            },
            body: std::sync::Arc::new(body),
            symbol: glyim_type::Symbol::fn_symbol(FnDefId::from_usize(1), substs),
            source_module: 0,
        };
        let diags = check_unresolved_virtual_methods(&[item], &ctx);
        assert_eq!(diags.len(), 1);
    }
}
