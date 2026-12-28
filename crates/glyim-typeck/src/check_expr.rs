//! Expression checking logic for `FnCtxt`.

use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

/// T183-PATCHED [TCK-31]: debug flags read once from env and cached. The
/// previous per-call `std::env::var("GLYIM_DBG_...")` in the method-
/// resolution hot loop was a syscall on every invocation, dominating
/// typeck cost when the flags were unset (the common case).
pub(crate) mod dbg_flags {
    use std::sync::OnceLock;
    pub(crate) fn disp3() -> bool {
        static V: OnceLock<bool> = OnceLock::new();
        *V.get_or_init(|| std::env::var("GLYIM_DBG_DISP3").is_ok())
    }
    pub(crate) fn cand_push() -> bool {
        static V: OnceLock<bool> = OnceLock::new();
        *V.get_or_init(|| std::env::var("GLYIM_DBG_CAND_PUSH").is_ok())
    }
    pub(crate) fn vexpr() -> bool {
        static V: OnceLock<bool> = OnceLock::new();
        *V.get_or_init(|| std::env::var("GLYIM_DBG_VEXPR").is_ok())
    }
}

use glyim_core::def_id::{AdtId, ClosureId, FnDefId, TraitDefId};
use glyim_core::interner::Name;
use glyim_core::primitives::*;
// M3.3(a): `emit_diag` is the `glyim-diag`-side helper that pushes a
// diagnostic into a `&mut Vec<GlyimDiagnostic>` *and* mints an
// `ErrorGuaranteed` token when the diagnostic is an error (plan §6
// M3.3 / §5.2 CT-5). Call sites that bind the token prove at the type
// level that an error was reported, so a downstream phase cannot
// silently treat a `Ty::ERROR` sentinel as "no error yet". This is the
// seam M3.4 will tighten into `Ty::Error(ErrorGuaranteed)`.
use glyim_diag::{ErrorGuaranteed, GlyimDiagnostic, emit_diag, emit_error_diag};
use glyim_hir::*;
use glyim_span::Span;
use glyim_type::display::PrintTy;
use glyim_type::{AdtKind, Const, ConstKind, FnSig, GenericArg, InferVar, Region, Ty, TyKind};

use crate::check_body::FnCtxt;
use crate::thir;
use crate::unify::thir_literal;

/// A raw-pointer arithmetic method expanded inline by `check_expr`.
#[derive(Clone, Copy)]
pub(crate) enum PtrArithOp {
    IsNull,
    IsNotNull,
    Addr,
}

fn op_is_not_null(op: &PtrArithOp) -> bool {
    matches!(op, PtrArithOp::IsNotNull)
}

/// How a method call (`recv.method(..)`) should be dispatched after
/// type-checking.
#[derive(Clone)]
pub(crate) enum MethodDispatch {
    /// The receiver's type has a concrete `impl` providing this method, so the
    /// call is statically resolved to that impl function. Lowered to a direct
    /// `Call` of `FnDefId`.
    Static(FnDefId),
    /// A builtin inherent method on a builtin type (`Vec::len`, `Result::is_ok`,
    /// `String::as_ptr`, …) with no user `impl` block. Dispatches to a synthetic
    /// `FnDefId` whose body is provided by the codegen backend as an intrinsic.
    /// Lowered to a direct `Call`; the backend must lower the intrinsic (or emit
    /// an explicit "unimplemented builtin method" error, never silent wrong code).
    Builtin(FnDefId),
    /// The receiver is a generic param (`f: F` where `F: Trait`), so the
    /// concrete `impl` is unknown until monomorphization. Carries the trait so
    /// the call can be devirtualized against the instantiated receiver type.
    /// Lowered to a `DynamicCall` carrying the trait + method identity.
    Virtual(TraitDefId),
    /// The receiver is a `dyn Trait` trait object (`Box<dyn Trait>`,
    /// `&dyn Trait`), so the concrete impl is selected at runtime from
    /// the receiver's vtable. Carries the trait; the method index is
    /// derived from the trait definition at the call site. Lowered to a
    /// `DynamicCall` with `dyn_method = Some(index)` (PR1).
    Dyn(TraitDefId),
    /// A raw-pointer method with no source `impl` and no MIR body
    /// (`is_null`, `addr`, `add`, `sub`). Expanded in `check_expr` into a
    /// pointer↔integer cast plus integer arithmetic, which every backend
    /// already handles. Carries the op and the pointee type.
    PtrArith(PtrArithOp, Ty),
}

/// Collect the enum variant indices covered by a THIR `Pattern`. Used by the
/// match-exhaustiveness diagnostic (plan §22.1). A `Wild` or plain `Binding`
/// pattern is a catch-all (covers every variant); an `Or` pattern covers the
/// union of its sub-patterns; a `Struct` variant pattern covers exactly its
/// `variant_idx`. Other pattern kinds (literal/range/tuple/slice) do not cover
/// enum variants.
fn collect_covered_variants(
    pat: &thir::Pattern,
    out: &mut FxHashSet<u32>,
    has_wildcard: &mut bool,
) {
    match &pat.kind {
        thir::PatternKind::Wild => *has_wildcard = true,
        thir::PatternKind::Binding { subpattern, .. } => {
            if subpattern.is_none() {
                *has_wildcard = true;
            } else if let Some(sub) = subpattern {
                collect_covered_variants(sub, out, has_wildcard);
            }
        }
        thir::PatternKind::Struct { variant_idx, .. } => {
            out.insert(*variant_idx);
        }
        thir::PatternKind::Or(pats) => {
            for p in pats {
                collect_covered_variants(p, out, has_wildcard);
            }
        }
        thir::PatternKind::Tuple(pats) => {
            for p in pats {
                collect_covered_variants(p, out, has_wildcard);
            }
        }
        _ => {}
    }
}

/// Collect the value types (and spans) of every `break` in `expr` that
/// targets the loop whose body `expr` is — i.e. breaks at loop depth 0,
/// not descending into nested `loop`/`while`/`for` bodies or closures
/// (their breaks target them). A bare `break;` contributes `()`.
///
/// This is the THIR-level twin of glyim-lower's `loop_stack`: both walk
/// the checked tree with the same depth rule, so the loop type typeck
/// computes and the result place lowering allocates always agree
/// (GAP-0007).
fn collect_loop_break_tys(expr: &thir::Expr, out: &mut Vec<(Ty, Span)>) {
    match &expr.kind {
        thir::ExprKind::Break { value } => match value {
            Some(v) => {
                out.push((v.ty, expr.span));
                collect_loop_break_tys(v, out);
            }
            None => out.push((Ty::UNIT, expr.span)),
        },
        // Nested loops and closures own their breaks.
        thir::ExprKind::Loop { .. }
        | thir::ExprKind::While { .. }
        | thir::ExprKind::For { .. }
        | thir::ExprKind::Closure { .. } => {}
        thir::ExprKind::Block { stmts, tail } => {
            for stmt in stmts {
                match stmt {
                    thir::Stmt::Let { init, .. } => {
                        if let Some(init) = init {
                            collect_loop_break_tys(init, out);
                        }
                    }
                    thir::Stmt::Assign { lhs, rhs, .. } => {
                        collect_loop_break_tys(lhs, out);
                        collect_loop_break_tys(rhs, out);
                    }
                    thir::Stmt::Return { value, .. } => {
                        if let Some(v) = value {
                            collect_loop_break_tys(v, out);
                        }
                    }
                    thir::Stmt::Expr { expr } => collect_loop_break_tys(expr, out),
                }
            }
            if let Some(tail) = tail {
                collect_loop_break_tys(tail, out);
            }
        }
        thir::ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            collect_loop_break_tys(cond, out);
            collect_loop_break_tys(then_branch, out);
            if let Some(e) = else_branch {
                collect_loop_break_tys(e, out);
            }
        }
        thir::ExprKind::Match { scrutinee, arms } => {
            collect_loop_break_tys(scrutinee, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_loop_break_tys(g, out);
                }
                collect_loop_break_tys(&arm.body, out);
            }
        }
        thir::ExprKind::Binary { lhs, rhs, .. } => {
            collect_loop_break_tys(lhs, out);
            collect_loop_break_tys(rhs, out);
        }
        thir::ExprKind::Unary { operand, .. } => collect_loop_break_tys(operand, out),
        thir::ExprKind::Call { func, args } => {
            collect_loop_break_tys(func, out);
            for a in args {
                collect_loop_break_tys(a, out);
            }
        }
        thir::ExprKind::DynamicCall { receiver, args, .. } => {
            collect_loop_break_tys(receiver, out);
            for a in args {
                collect_loop_break_tys(a, out);
            }
        }
        thir::ExprKind::Ref { operand, .. } => collect_loop_break_tys(operand, out),
        thir::ExprKind::Field { receiver, .. } => collect_loop_break_tys(receiver, out),
        thir::ExprKind::Index { base, index } => {
            collect_loop_break_tys(base, out);
            collect_loop_break_tys(index, out);
        }
        thir::ExprKind::Cast { expr } => collect_loop_break_tys(expr, out),
        thir::ExprKind::Array(elems) | thir::ExprKind::Tuple(elems) => {
            for e in elems {
                collect_loop_break_tys(e, out);
            }
        }
        thir::ExprKind::Struct { fields, spread, .. } => {
            for (_name, e) in fields {
                collect_loop_break_tys(e, out);
            }
            if let Some(s) = spread {
                collect_loop_break_tys(s, out);
            }
        }
        thir::ExprKind::Return { value } => {
            if let Some(v) = value {
                collect_loop_break_tys(v, out);
            }
        }
        thir::ExprKind::Range { start, end, .. } => {
            if let Some(s) = start {
                collect_loop_break_tys(s, out);
            }
            if let Some(e) = end {
                collect_loop_break_tys(e, out);
            }
        }
        thir::ExprKind::Try { expr } => collect_loop_break_tys(expr, out),
        thir::ExprKind::Literal(_)
        | thir::ExprKind::VarRef(_)
        | thir::ExprKind::FnRef(_)
        | thir::ExprKind::ConstRef(_)
        | thir::ExprKind::StaticRef(_)
        | thir::ExprKind::VariantRef(_, _)
        | thir::ExprKind::VariantCtor { .. }
        | thir::ExprKind::TraitMethodRef { .. }
        | thir::ExprKind::Continue
        | thir::ExprKind::Err => {}
    }
}

/// Align an impl-level generic parameter carried inside a formal receiver type
/// with the corresponding concrete argument type, recording the mapping
/// `param_index -> concrete_arg` into `subst`.
///
/// Example: a method of `impl<T> Future for ReadyT<T>` has formal receiver
/// `&mut ReadyT<T_impl>`. When called with a `ReadyT<i32>` argument, this maps
/// `T_impl.index -> i32` so the method's return type `Poll<T_impl>` instantiates
/// to `Poll<i32>` at the call site instead of keeping the rigid impl param.
///
/// Handles `Ref`/`Adt` wrappers and recurses into the ADT's generic args, which
/// may themselves be `Ref`/`Adt` (e.g. `Box<Vec<T>>`). Positionally aligns the
/// formal's generic args with the actual's; a `Param` in the formal position is
/// mapped to the actual's argument at that position.
fn align_impl_param_subst(
    ctx: &glyim_type::TyCtxMut,
    formal: glyim_type::Ty,
    actual: glyim_type::Ty,
    subst: &mut rustc_hash::FxHashMap<u32, glyim_type::GenericArg>,
) {
    let formal = match ctx.ty_kind(formal) {
        glyim_type::TyKind::Ref(_, inner, _) => *inner,
        _ => formal,
    };
    let actual = match ctx.ty_kind(actual) {
        glyim_type::TyKind::Ref(_, inner, _) => *inner,
        _ => actual,
    };
    // A generic parameter reached through a reference — `f: &F` with
    // `F: Fn` called with `&closure` — maps to the pointee type.
    if let glyim_type::TyKind::Param(p) = ctx.ty_kind(formal) {
        if !matches!(
            ctx.ty_kind(actual),
            glyim_type::TyKind::Param(_)
                | glyim_type::TyKind::Infer(_)
                | glyim_type::TyKind::Unknown
                | glyim_type::TyKind::Error(_)
        ) {
            subst.insert(p.index, glyim_type::GenericArg::Ty(actual));
        }
        return;
    }
    let (TyKind::Adt(_, fsub), TyKind::Adt(_, asub)) = (ctx.ty_kind(formal), ctx.ty_kind(actual))
    else {
        return;
    };
    let formal_args = ctx.substitution_args(*fsub);
    let actual_args = ctx.substitution_args(*asub);
    if formal_args.len() != actual_args.len() {
        return;
    }
    for (fa, aa) in formal_args.iter().zip(actual_args.iter()) {
        if let glyim_type::GenericArg::Ty(ft) = fa {
            if let glyim_type::TyKind::Param(p) = ctx.ty_kind(*ft) {
                subst.insert(p.index, aa.clone());
            } else {
                // Recurse into nested ADT args (e.g. Box<Vec<T>>).
                align_impl_param_subst(
                    ctx,
                    *ft,
                    match aa {
                        glyim_type::GenericArg::Ty(t) => *t,
                        _ => continue,
                    },
                    subst,
                );
            }
        }
    }
}

/// One captured GSX hole for the dynamic-SSR fold: a leaf expression
/// (escaped per hole context) or a pre-rendered region (raw insert).
enum GsxHoleEntry {
    Expr(thir::Expr),
    Raw(thir::Expr),
}

impl FnCtxt<'_> {
    pub fn check_expr(&mut self, expr_id: ExprId) -> (thir::Expr, Ty) {
        // Consume any expectation set by the enclosing context. Taking it here
        // (rather than threading a parameter through every recursive call)
        // means only *this* expression sees it; nested `check_expr` calls get
        // `None` and cannot accidentally use an unrelated expectation.
        let expected_ty = self.expected_ty.take();
        if let Some(cached) = self.expr_cache.get(&expr_id) {
            return (cached.0.clone(), cached.1);
        }

        let expr = &self.body.exprs[expr_id];
        let span = self.expr_span(expr_id);

        let result = match expr {
            Expr::Literal(lit) => {
                let ty = crate::unify::literal_ty(self.ctx, self.infer, lit);
                (
                    thir::Expr {
                        kind: thir::ExprKind::Literal(thir_literal(lit)),
                        ty,
                        span,
                    },
                    ty,
                )
            }

            Expr::Path(path) => self.check_path(path, span),

            Expr::Block { stmts, tail } => {
                self.check_block_expr(expr_id, stmts, tail, span, expected_ty)
            }

            Expr::Unary { op, expr: operand } => {
                let (inner_expr, inner_ty) = self.check_expr(*operand);
                let result_ty = match op {
                    UnOp::Neg => {
                        // Script 283: accept `Infer(Int(_))`/`Infer(Ty(_))` in
                        // addition to concrete `Int`/`Float`. An unsuffixed
                        // literal `-1` has operand `Infer(Int(_))` until the
                        // surrounding context pins it (e.g. `cell.set(-1)` with
                        // `cell: Cell<isize>`); without this the negation was
                        // rejected before unification could bind the literal.
                        if matches!(
                            self.ctx.ty_kind(inner_ty),
                            TyKind::Int(_)
                                | TyKind::Float(_)
                                | TyKind::Infer(
                                    InferVar::Int(_) | InferVar::Float(_) | InferVar::Ty(_)
                                )
                        ) {
                            inner_ty
                        } else {
                            // M3.3(a): name the `ErrorGuaranteed` token
                            // returned by `emit_diag` so the "an error
                            // was reported" fact is bound at the type
                            // level — `Ty::ERROR` is the sentinel we hand
                            // to downstream code, and the token is the
                            // proof it is *justified*. M3.4 will tighten
                            // this into `Ty::Error(ErrorGuaranteed)`.
                            // CT-2 M3.4: the token minted by the emitted
                            // diagnostic rides in the returned type.
                            let token = emit_error_diag(
                                self.diagnostics,
                                GlyimDiagnostic::type_error(
                                    span,
                                    "cannot apply unary negation to non-numeric type",
                                ),
                            );
                            self.error_ty_from(token)
                        }
                    }
                    UnOp::Not => {
                        // `!` is valid on `bool` and on every integer type
                        // (signed *and* unsigned). The check previously
                        // allowed only `Bool | Int(_)`, so `!0o222u32` in
                        // fs.g's `Permissions::set_readonly` reported
                        // "cannot apply unary not to non-bool/non-int type".
                        // `Infer(Int)` / `Infer(Ty)` cover a literal whose
                        // integer type is still being inferred.
                        if matches!(
                            self.ctx.ty_kind(inner_ty),
                            TyKind::Bool
                                | TyKind::Int(_)
                                | TyKind::Uint(_)
                                | TyKind::Infer(InferVar::Int(_) | InferVar::Ty(_))
                        ) {
                            inner_ty
                        } else {
                            // CT-2 M3.4: emit + carry, one step.
                            self.error_ty(span, "cannot apply unary not to non-bool/non-int type")
                        }
                    }
                    UnOp::Deref => {
                        // Structural derefs (`&T`, `*T`) plus any registered
                        // `Deref` impl (Box<T>, Rc<T>, Ref<T>, …). Previously
                        // this only matched `Ref`/`RawPtr`, so `*boxed_value`
                        // on a `Box<ResultSlot<T>>` reported "cannot
                        // dereference non-pointer type" even though Box's
                        // `Deref` is registered — the same registry `deref_ty`
                        // already consults for method autoref.
                        if let Some(pointee) = self.ctx.deref_ty(inner_ty) {
                            pointee
                        } else {
                            // CT-2 M3.4: emit + carry, one step.
                            self.error_ty(span, "cannot dereference non-pointer type")
                        }
                    }
                };
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::Unary {
                        op: *op,
                        operand: Box::new(inner_expr),
                    },
                    ty: result_ty,
                    span,
                };
                (thir_expr, result_ty)
            }

            Expr::Binary { op, lhs, rhs } => {
                let (lhs_expr, lhs_ty) = self.check_expr(*lhs);
                let (rhs_expr, rhs_ty) = self.check_expr(*rhs);
                // String concatenation (`String`/`&str` `+`): desugar to the
                // stdlib helper `__glyim_str_concat(String, &str) -> String`
                // (int_str.g), converting operands through the registered
                // `to_string`/`as_str` builtins. This is the runtime seam
                // GSX hole rendering builds on; without it `String + &str`
                // unified to String and then panicked in the interpreter as
                // an unsupported binop.
                if *op == BinOp::Add
                    && !self.ctx.is_unresolved(lhs_ty)
                    && !self.ctx.is_unresolved(rhs_ty)
                {
                    // `String` has two spellings in this compiler: the
                    // `TyKind::String` builtin AND a registered ADT
                    // (AdtId 1050) used for `String::from(..)` results.
                    // `str` is `&[u8]`-like (Slice) or the 1061 ADT table
                    // via `&str` refs. Accept all of them.
                    fn is_string_ty(ctx: &glyim_type::TyCtxMut, t: Ty) -> bool {
                        matches!(ctx.ty_kind(t), TyKind::String)
                            || matches!(ctx.ty_kind(t), TyKind::Adt(id, _) if id.to_raw() == 1050)
                    }
                    fn is_str_ty(ctx: &glyim_type::TyCtxMut, t: Ty) -> bool {
                        matches!(ctx.ty_kind(t), TyKind::Slice(e) if matches!(ctx.ty_kind(*e), TyKind::Uint(UintTy::U8)))
                            || matches!(ctx.ty_kind(t), TyKind::Adt(id, _) if id.to_raw() == 1061)
                    }
                    fn str_like(ctx: &glyim_type::TyCtxMut, t: Ty) -> bool {
                        if is_string_ty(ctx, t) || is_str_ty(ctx, t) {
                            return true;
                        }
                        matches!(ctx.ty_kind(t), TyKind::Ref(_, inner, _) if is_string_ty(ctx, *inner) || is_str_ty(ctx, *inner))
                    }
                    if str_like(self.ctx, lhs_ty) && str_like(self.ctx, rhs_ty) {
                        // Resolve the concat helper through the def-map (same
                        // resolution the integer to_string helpers use).
                        let helper_name = self.ctx.resolver().intern("__glyim_str_concat");
                        let core_path = glyim_core::Path {
                            segments: vec![glyim_core::PathSegment {
                                name: helper_name,
                                generic_args: None,
                            }],
                            kind: glyim_core::PathKind::Plain,
                        };
                        let resolver = glyim_def_map::Resolver::new(
                            &self.def_map.modules,
                            self.def_map.root,
                            self.current_module,
                        );
                        let resolved = resolver.resolve_path(&core_path);

                        if let Some((local, _vis)) = resolved.values.or(resolved.types) {
                            // The helper writes the 24-byte ADT String
                            // layout; type the result (and owned
                            // conversions) as the ADT, not the fat
                            // spelling (GAP-0012).
                            let adt_subst = self.ctx.intern_substitution(vec![]);
                            let adt_str_ty = self
                                .ctx
                                .mk_ty(TyKind::Adt(glyim_core::AdtId::from_usize(1050), adt_subst));
                            // lhs: ADT String as-is; fat String ->
                            // String::from(...) (the helper's by-value
                            // `String` param is ADT-shaped — passing the
                            // 16-byte fat value leaves the len word
                            // garbage and UBs natively in push_str);
                            // &str -> to_string() call.
                            let lhs_owned = if matches!(
                                self.ctx.ty_kind(lhs_ty),
                                TyKind::Adt(id, _) if id.to_raw() == 1050
                            ) {
                                lhs_expr
                            } else if matches!(self.ctx.ty_kind(lhs_ty), TyKind::String) {
                                // Fat `String` -> ADT via the universal
                                // `to_string` builtin (its accepted gate
                                // includes the fat spelling; the result
                                // carries the ADT layout).
                                match self.try_builtin_method(
                                    lhs_ty,
                                    self.ctx.resolver().intern("to_string"),
                                ) {
                                    Some((_, fn_id)) => {
                                        let empty_subst = self.ctx.intern_substitution(vec![]);
                                        let func_ty =
                                            self.ctx.mk_ty(TyKind::FnDef(fn_id, empty_subst));
                                        thir::Expr {
                                            kind: thir::ExprKind::Call {
                                                func: Box::new(thir::Expr {
                                                    kind: thir::ExprKind::FnRef(fn_id),
                                                    ty: func_ty,
                                                    span,
                                                }),
                                                args: vec![lhs_expr],
                                            },
                                            ty: adt_str_ty,
                                            span,
                                        }
                                    }
                                    None => lhs_expr,
                                }
                            } else if let Some((_, fn_id)) = self
                                .try_builtin_method(lhs_ty, self.ctx.resolver().intern("to_string"))
                            {
                                let empty_subst = self.ctx.intern_substitution(vec![]);
                                let func_ty = self.ctx.mk_ty(TyKind::FnDef(fn_id, empty_subst));
                                thir::Expr {
                                    kind: thir::ExprKind::Call {
                                        func: Box::new(thir::Expr {
                                            kind: thir::ExprKind::FnRef(fn_id),
                                            ty: func_ty,
                                            span,
                                        }),
                                        args: vec![lhs_expr],
                                    },
                                    ty: adt_str_ty,
                                    span,
                                }
                            } else {
                                lhs_expr
                            };
                            // rhs: &str as-is; String -> as_str() call.
                            let rhs_ref =
                                if matches!(self.ctx.ty_kind(rhs_ty), TyKind::Ref(_, _, _)) {
                                    rhs_expr
                                } else if let Some((rhs_as_ty, fn_id)) = self.try_builtin_method(
                                    rhs_ty,
                                    self.ctx.resolver().intern("as_str"),
                                ) {
                                    let empty_subst = self.ctx.intern_substitution(vec![]);
                                    let func_ty = self.ctx.mk_ty(TyKind::FnDef(fn_id, empty_subst));
                                    thir::Expr {
                                        kind: thir::ExprKind::Call {
                                            func: Box::new(thir::Expr {
                                                kind: thir::ExprKind::FnRef(fn_id),
                                                ty: func_ty,
                                                span,
                                            }),
                                            args: vec![rhs_expr],
                                        },
                                        ty: rhs_as_ty,
                                        span,
                                    }
                                } else {
                                    rhs_expr
                                };
                            let _ = rhs_ref;
                            let helper_id = glyim_core::def_id::FnDefId::from_usize(local.index());
                            let empty_subst = self.ctx.intern_substitution(vec![]);
                            let helper_ty = self.ctx.mk_ty(TyKind::FnDef(helper_id, empty_subst));
                            return (
                                thir::Expr {
                                    kind: thir::ExprKind::Call {
                                        func: Box::new(thir::Expr {
                                            kind: thir::ExprKind::FnRef(helper_id),
                                            ty: helper_ty,
                                            span,
                                        }),
                                        args: vec![lhs_owned, rhs_ref],
                                    },
                                    ty: adt_str_ty,
                                    span,
                                },
                                adt_str_ty,
                            );
                        }
                    }
                }
                // CT-2 M3.4: a failed unification carries its diagnostic's
                // token into the operand type; an unresolved-input bail
                // (Ok(false)) stays a tokenless unknown fill.
                let operand_ty = match self.unify_carry(lhs_ty, rhs_ty, span) {
                    Ok(true) => lhs_ty,
                    Ok(false) => {
                        if self.ctx.is_unresolved(lhs_ty) {
                            lhs_ty
                        } else if self.ctx.is_unresolved(rhs_ty) {
                            rhs_ty
                        } else {
                            self.ctx.unknown_ty()
                        }
                    }
                    Err(token) => self.error_ty_from(token),
                };

                // `==`/`!=` on a user ADT that implements `PartialEq`: desugar
                // to a call of the registered `eq` method. The scalar/string
                // lowering below has no aggregate arm (it would ICE at
                // codegen or panic in the interpreter), and Rust defines
                // these operators through `PartialEq` anyway. Only ADTs are
                // handled here so primitives keep their direct lowering (and
                // so the `eq` body's own primitive comparisons cannot recurse
                // into this desugar).
                if matches!(op, BinOp::Eq | BinOp::Ne)
                    && !self.ctx.is_unresolved(operand_ty)
                    && let Some(desugared) = self.try_desugar_partial_eq(
                        lhs_expr.clone(),
                        rhs_expr.clone(),
                        operand_ty,
                        *op,
                        span,
                    )
                {
                    return desugared;
                }

                let result_ty = match op {
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => {
                        // P1-C5 (production-readiness plan §6): reject
                        // comparisons on types codegen cannot lower. Prior
                        // to this, `struct P == struct P` and
                        // `&[f64] == &[f64]` reached `Err("eq: mismatched
                        // types")` in codegen — an ICE, not a diagnostic.
                        if !self.ctx.is_unresolved(operand_ty)
                            && !self.comparison_comparable(operand_ty)
                        {
                            let ty_str = PrintTy::new(operand_ty, &*self.ctx).to_string();
                            self.diagnostics.push(GlyimDiagnostic::type_error(
                                span,
                                format!("comparison operator not defined for `{ty_str}`"),
                            ));
                        }
                        Ty::BOOL
                    }
                    BinOp::And | BinOp::Or => {
                        self.unify(operand_ty, Ty::BOOL, span);
                        Ty::BOOL
                    }
                    BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                        // Accept an unresolved integer inference variable as
                        // an integer operand. Two unsuffixed literals
                        // (`7 & 3`) unify to the *same* `Infer(Int(_))` var,
                        // which typeck has not yet resolved to a concrete
                        // `Int`/`Uint` at this point (the zonk pass runs
                        // later). Rejecting it reported "bitwise operators
                        // require integer operands" for every literal-to-
                        // literal bitwise expression.
                        if !matches!(
                            self.ctx.ty_kind(operand_ty),
                            TyKind::Int(_) | TyKind::Uint(_) | TyKind::Infer(InferVar::Int(_))
                        ) && !self.ctx.is_unresolved(operand_ty)
                        {
                            self.diagnostics.push(GlyimDiagnostic::type_error(
                                span,
                                "bitwise operators require integer operands",
                            ));
                        }
                        operand_ty
                    }
                    _ => operand_ty,
                };

                // CT-2 M3.4: propagate whichever child carries the
                // failure token; a tokenless fill degrades to Unknown.
                if let Some(carried) = self
                    .carry_child_error(result_ty)
                    .or_else(|| self.carry_child_error(operand_ty))
                {
                    (thir::Expr::err(span), carried)
                } else if self.ctx.is_unresolved(result_ty) || self.ctx.is_unresolved(operand_ty) {
                    (thir::Expr::err(span), self.ctx.unknown_ty())
                } else {
                    (
                        thir::Expr {
                            kind: thir::ExprKind::Binary {
                                op: *op,
                                lhs: Box::new(lhs_expr),
                                rhs: Box::new(rhs_expr),
                            },
                            ty: result_ty,
                            span,
                        },
                        result_ty,
                    )
                }
            }

            Expr::Ref { expr, mutability } => {
                let (inner_expr, inner_ty) = self.check_expr(*expr);
                // If we just took a mutable reference to a captured local,
                // record the mutating use so capture analysis can classify it
                // as `ByRef(Mut)`.
                if *mutability == Mutability::Mut
                    && let thir::ExprKind::VarRef(id) = inner_expr.kind
                    && let Some(entry) = self
                        .capture_log
                        .iter_mut()
                        .rev()
                        .find(|(vid, ..)| *vid == id)
                {
                    entry.2 = true;
                }
                let ref_ty = self.ctx.mk_ref(Region::Erased, inner_ty, *mutability);
                (
                    thir::Expr {
                        kind: thir::ExprKind::Ref {
                            mutability: *mutability,
                            operand: Box::new(inner_expr),
                        },
                        ty: ref_ty,
                        span,
                    },
                    ref_ty,
                )
            }

            Expr::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let (cond_expr, cond_ty) = self.check_expr(*cond);
                self.unify(cond_ty, Ty::BOOL, span);

                let (then_expr, then_ty) = self.check_expr(*then_branch);

                let (else_opt, else_ty) = if let Some(else_id) = else_branch {
                    let (e, t) = self.check_expr(*else_id);
                    (Some(Box::new(e)), t)
                } else {
                    (None, Ty::UNIT)
                };

                // CT-2 M3.4: propagate whichever branch carries the
                // failure token; tokenless fills degrade to Unknown.
                let result_ty = if let Some(carried) = self
                    .carry_child_error(then_ty)
                    .or_else(|| self.carry_child_error(else_ty))
                {
                    carried
                } else if self.ctx.is_unresolved(then_ty) || self.ctx.is_unresolved(else_ty) {
                    self.ctx.unknown_ty()
                } else {
                    match self.unify_carry(then_ty, else_ty, span) {
                        Ok(true) => then_ty,
                        // Mismatch without a mintable token: a tokenless
                        // fill, never a fabricated error type.
                        Ok(false) => self.ctx.unknown_ty(),
                        // Diagnosed mismatch: re-carry its token.
                        Err(token) => self.error_ty_from(token),
                    }
                };

                (
                    thir::Expr {
                        kind: thir::ExprKind::If {
                            cond: Box::new(cond_expr),
                            then_branch: Box::new(then_expr),
                            else_branch: else_opt,
                        },
                        ty: result_ty,
                        span,
                    },
                    result_ty,
                )
            }

            Expr::While { cond, body } => {
                let (cond_expr, cond_ty) = self.check_expr(*cond);
                self.unify(cond_ty, Ty::BOOL, span);
                let (body_expr, _) = self.check_expr(*body);
                (
                    thir::Expr {
                        kind: thir::ExprKind::While {
                            cond: Box::new(cond_expr),
                            body: Box::new(body_expr),
                        },
                        ty: Ty::UNIT,
                        span,
                    },
                    Ty::UNIT,
                )
            }

            Expr::Loop { body } => {
                let (body_expr, _) = self.check_expr(*body);
                // GAP-0007: a `loop` expression's type is the unanimous
                // type of its depth-0 `break` operands (`()` for bare
                // breaks, `!` when the loop never breaks). Hardcoding
                // NEVER here made glyim-lower allocate the loop result
                // place as never-typed, so LLVM codegen stored real
                // break values through a null slot — a native segfault
                // on every `loop { break v }` shape while the
                // type-ignoring interpreter ran them correctly.
                let mut break_tys = Vec::new();
                collect_loop_break_tys(&body_expr, &mut break_tys);
                let ty = if break_tys.is_empty() {
                    Ty::NEVER
                } else {
                    let var = self.infer.new_ty_var(self.ctx);
                    let loop_ty = self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
                    for (break_ty, break_span) in break_tys {
                        self.unify(loop_ty, break_ty, break_span);
                    }
                    loop_ty
                };
                (
                    thir::Expr {
                        kind: thir::ExprKind::Loop {
                            body: Box::new(body_expr),
                        },
                        ty,
                        span,
                    },
                    ty,
                )
            }

            Expr::For {
                pat,
                iterable,
                body,
            } => {
                let (iter_expr, _iter_ty) = self.check_expr(*iterable);
                let iter_ty = iter_expr.ty;
                // Vec-by-value (`for x in v` where `v: Vec<T>`): resolve
                // `IntoIterator::into_iter` for `Vec<T>` and use its output
                // (e.g. `VecIntoIter<i32>`) as the *effective* iterable type
                // for the `next` scan. Without this, the trait scan on `Vec`
                // directly finds a `next` via Deref to `[T]` but with the
                // wrong layout (3-word Vec vs 2-word fat pointer) — the
                // segfaulting shape the `is_vec_by_value` guard below catches.
                let is_vec_by_value_iterable = matches!(
                    self.ctx.ty_kind(iter_ty),
                    TyKind::Adt(id, _) if id.to_raw() == 1020
                );
                let vec_by_value_elem: Option<Ty> = if is_vec_by_value_iterable {
                    match self.ctx.ty_kind(iter_ty) {
                        TyKind::Adt(_, substs) => self
                            .ctx
                            .substitution_args(*substs)
                            .first()
                            .and_then(|a| match a {
                                GenericArg::Ty(t) => Some(*t),
                                _ => None,
                            }),
                        _ => None,
                    }
                } else {
                    None
                };
                let into_iter_info: Option<thir::ForIntoIter> = if is_vec_by_value_iterable {
                    // Resolve `into_iter` for `Vec<T>` with EXACT receiver
                    // matching — no autoref, no deref. The generic
                    // `resolve_trait_method_fn` walks `Vec<T> -> [T] -> &[T]`
                    // and matches `impl IntoIterator for &[T]` (whose `Item`
                    // is `&T`) *before* `impl IntoIterator for Vec<T>` — that
                    // produced a `VecIntoIter<i32>` slot filled with a slice
                    // iterator, and each iteration read `&T`-as-`i32` (the
                    // s17 `sum = 12` garbage). For `into_iter` there is only
                    // one semantically-correct impl: the one whose `Self`
                    // type IS the receiver's type.
                    let into_iter_fn = self.resolve_into_iter_exact(iter_ty, span);
                    match into_iter_fn {
                        Some((fn_def_id, fn_substs)) => Some({
                            let raw_out = self
                                .ctx
                                .fn_sig(fn_def_id)
                                .map_or_else(|| self.ctx.unknown_ty(), |s| s.output);
                            // The impl's stored output is
                            // `VecIntoIter<Param(0, T)>` (raw); substitute
                            // the Vec's concrete elem for Param(0).
                            let output_ty = match vec_by_value_elem {
                                Some(t) => {
                                    let mut m: rustc_hash::FxHashMap<u32, GenericArg> =
                                        rustc_hash::FxHashMap::default();
                                    m.insert(0, GenericArg::Ty(t));
                                    m.insert(1, GenericArg::Ty(t));
                                    m.insert(2, GenericArg::Ty(t));
                                    self.ctx.subst_ty(raw_out, &m)
                                }
                                None => raw_out,
                            };
                            let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_def_id, fn_substs));
                            thir::ForIntoIter {
                                fn_def_id,
                                fn_substs,
                                fn_ty,
                                output_ty,
                            }
                        }),
                        None => None,
                    }
                } else {
                    None
                };
                // The `next` scan uses the into_iter output when present;
                // otherwise it uses the iterable type as-is.
                let effective_iter_ty = into_iter_info.as_ref().map_or(iter_ty, |i| i.output_ty);
                // Phase 1 (GLYIM_DESTUB_PLAN): resolve the `Iterator::next`
                // method for the iterable's concrete type here (where we hold a
                // `&mut TyCtxMut` and the resolved `FnDefId` + signatures), and
                // thread it through the THIR `For` node. The lowering pass then
                // takes the real multi-iteration path without re-solving the
                // trait. Mirrors `resolve_trait_method_fn`'s impl scan, scoped
                // to the `Iterator` trait's `next` method.
                let is_array_iterable = matches!(self.ctx.ty_kind(iter_ty), TyKind::Array(_, _));
                let mut next_info = if is_array_iterable {
                    None
                } else {
                    let iterator_name = self.ctx.resolver().intern("Iterator");
                    let iterator_path = glyim_hir::Path {
                        segments: vec![glyim_hir::PathSegment {
                            name: iterator_name,
                            generic_args: None,
                        }],
                        kind: glyim_core::path::PathKind::Plain,
                    };
                    let next_name = self.ctx.resolver().intern("next");
                    match crate::tyconv::resolve_path_to_trait_def_id(
                        self.def_map,
                        self.ctx,
                        &iterator_path,
                        span,
                    ) {
                        Some(trait_def_id) => self
                            .resolve_trait_method_fn(
                                effective_iter_ty,
                                trait_def_id,
                                next_name,
                                span,
                            )
                            .map(|(fn_def_id, fn_substs)| {
                                let raw_opt = self
                                    .ctx
                                    .fn_sig(fn_def_id)
                                    .map_or_else(|| self.ctx.unknown_ty(), |s| s.output);
                                // For Vec-by-value, the raw output is
                                // `Option<Param(0, T)>` (the impl's template);
                                // substitute the Vec's concrete elem so the
                                // lowering sees `Option<i32>`.
                                let option_ty = match vec_by_value_elem {
                                    Some(t) if into_iter_info.is_some() => {
                                        let mut m: rustc_hash::FxHashMap<u32, GenericArg> =
                                            rustc_hash::FxHashMap::default();
                                        m.insert(0, GenericArg::Ty(t));
                                        m.insert(1, GenericArg::Ty(t));
                                        self.ctx.subst_ty(raw_opt, &m)
                                    }
                                    _ => raw_opt,
                                };
                                let ref_iter_ty = self.ctx.mk_ref(
                                    Region::Erased,
                                    effective_iter_ty,
                                    Mutability::Mut,
                                );
                                let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_def_id, fn_substs));
                                let discr_ty = self.ctx.mk_ty(TyKind::Uint(UintTy::U8));
                                thir::ForIteratorNext {
                                    fn_def_id,
                                    fn_substs,
                                    option_ty,
                                    discr_ty,
                                    ref_iter_ty,
                                    fn_ty,
                                }
                            }),
                        None => None,
                    }
                };
                // Resolve `Iterator::Item` for the iterable.
                //
                // For a `Range`/`RangeInclusive`/`RangeFrom`/`RangeTo`/
                // `RangeToInclusive<usize>` iterable (the `for i in 1..n`
                // idiom, ubiquitous in the stdlib), the item type is the
                // range's element type — `usize`. Leaving it as a fresh
                // inference variable made `let mut j = i; ... self[j - 1]`
                // in slice.g's `sort` fail with "index expression must have
                // integer type": `j` was `?ty`, so `j - 1` wasn't an integer.
                //
                // Other iterables still get a fresh var (the trait solver
                // resolves those during lowering).
                let item_ty = {
                    // 1. Range-family iterable (`for i in 1..n`): item is the
                    //    range's element type (`usize`).
                    let range_elem = match self.ctx.ty_kind(iter_ty) {
                        TyKind::Adt(id, substs) if id.to_raw() >= 1000 && id.to_raw() <= 1004 => {
                            self.ctx
                                .substitution_args(*substs)
                                .first()
                                .and_then(|a| match a {
                                    GenericArg::Ty(t) => Some(*t),
                                    _ => None,
                                })
                        }
                        _ => None,
                    };
                    // 2. `&[T]` / `&mut [T]` iterable: item is `&T` /
                    //    `&mut T` respectively. slice.g's `fill` is
                    //    `for item in self { *item = .. }` where `self` is the
                    //    `&mut [T]` receiver, so the item must be `&mut T` for
                    //    the `*item = ..` write to type-check. Without this the
                    //    item was a fresh var and `*item` reported "cannot
                    //    dereference non-pointer type" (io.g's `read_exact`
                    //    loop, slice.g's `fill`).
                    let ref_slice_elem = match self.ctx.ty_kind(iter_ty) {
                        TyKind::Ref(_, inner, mutability) => match self.ctx.ty_kind(*inner) {
                            TyKind::Slice(elem) => Some(self.ctx.mk_ref(
                                glyim_type::Region::Erased,
                                *elem,
                                *mutability,
                            )),
                            _ => None,
                        },
                        _ => None,
                    };
                    let array_elem = match self.ctx.ty_kind(iter_ty) {
                        TyKind::Array(elem, _) => Some(*elem),
                        _ => None,
                    };
                    // 3. `&Vec<T>` iterable: item is `&T` (mirroring
                    //    `&[T] -> &T`, and consistent with the `as_slice`
                    //    normalization the lowering applies). Without this
                    //    arm, `for x in &v` (v: Vec<T>) hit the "not
                    //    iterable" gate even though it is genuinely
                    //    supported by the index-walk after `as_slice`.
                    //    Only shared refs — `&mut Vec<T>` would need
                    //    `as_slice_mut` semantics that do not exist here
                    //    yet, so it stays rejected by the gate below.
                    // Two-step: extract the elem type first (immutable
                    // borrow), then build the `&T` after the borrow ends.
                    // A single match-with-closure would hold the
                    // `ty_kind` borrow across `self.ctx().mk_ref`.
                    let ref_vec_elem_inner: Option<Ty> = match self.ctx.ty_kind(iter_ty) {
                        TyKind::Ref(_, inner, glyim_core::primitives::Mutability::Not) => {
                            match self.ctx.ty_kind(*inner) {
                                TyKind::Adt(id, substs) if id.to_raw() == 1020 => {
                                    self.ctx.substitution_args(*substs).first().and_then(
                                        |a| match a {
                                            GenericArg::Ty(t) => Some(*t),
                                            _ => None,
                                        },
                                    )
                                }
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    let ref_vec_elem = ref_vec_elem_inner.map(|t| {
                        self.ctx.mk_ref(
                            glyim_type::Region::Erased,
                            t,
                            glyim_core::primitives::Mutability::Not,
                        )
                    });
                    let known = range_elem
                        .or(ref_slice_elem)
                        .or(array_elem)
                        .or(ref_vec_elem)
                        .or(if into_iter_info.is_some() {
                            vec_by_value_elem
                        } else {
                            None
                        });
                    // Reject a non-iterable. Without this, `for x in 5 { .. }`
                    // and `for x in some_vec { .. }` type-checked silently:
                    // the item type became a fresh inference variable and
                    // lowering emitted a loop over nothing. That is a *silent
                    // miscompile* — the program compiled cleanly and produced
                    // garbage (observed: 1 instead of 0 iterations for an
                    // int, 240 for a two-element `Vec`). `Vec` has no
                    // `Iterator`/`IntoIterator` impl in this stdlib, so it is
                    // genuinely not iterable today; a diagnostic is the honest
                    // outcome until one is added.
                    // Only for *concrete* types. A generic parameter
                    // (`fn f<I: Iterator>(i: I) { for x in i { .. } }` — the
                    // stdlib is full of these) is iterable via its bound;
                    // `next_info` resolution simply does not run for an
                    // unsubstituted `Param`. Emitting here reported "`I` is
                    // not iterable" for every program that merely *linked*
                    // the stdlib.
                    // A bare integer literal (`for x in 5`) is still
                    // `Infer(Int(_))` here; resolve through the inference
                    // table first so it classifies as a concrete (non-
                    // iterable) `i32` rather than being skipped as
                    // "unresolved". Only `Infer` is resolved — a `Param` or
                    // `Projection` genuinely has no concrete answer yet.
                    let resolved_iter_ty = if matches!(self.ctx.ty_kind(iter_ty), TyKind::Infer(_))
                    {
                        self.infer.resolve_ty_shallow(self.ctx, iter_ty)
                    } else {
                        iter_ty
                    };
                    let is_unresolved = matches!(
                        self.ctx.ty_kind(resolved_iter_ty),
                        TyKind::Param(_)
                            | TyKind::Bound(_, _)
                            | TyKind::Projection(_)
                            | TyKind::Infer(_)
                            | TyKind::Error(_)
                            | TyKind::Unknown
                    );
                    // `for x in &v` where `v: Vec<T>`: autoderef reaches
                    // `&[T]` (via `impl Deref for Vec<T>` — see the
                    // `deref_ty` Slice(Param) arm), so the trait scan finds
                    // `impl Iterator for &[T]` and `next_info` resolves.
                    // But none of the structural arms above produced an
                    // `item_ty` — and lowering would pass `&mut &Vec<T>`
                    // (a 3-word pointer-to-Vec) to `<&[T]>::next` (which
                    // expects a 2-word pointer-to-slice): a layout mismatch
                    // that segfaults at runtime (verified). Without
                    // `IntoIterator for Vec<T>` (KNOWN_GAPS §3.4) the
                    // honest outcome is to reject with a hint. Clearing
                    // `next_info` here lets the "not iterable" gate below
                    // fire instead of silently reaching the segfaulting
                    // path.
                    //
                    // Narrow: only the exact `&U` shape whose pointee
                    // `U` derefs to a slice is affected. A custom
                    // `impl Iterator for MyIter` (where `MyIter` is a
                    // concrete ADT — e.g. `struct_drop_runtime.rs`'s
                    // `Adt6`) legitimately reaches here with
                    // `known = None, next_info = Some` and MUST NOT be
                    // rejected. `&[T; N]` and `&[T]` also stay on the
                    // trait path (their lowering shapes were correct
                    // before this change).
                    let is_ref_to_deref_slice = match self.ctx.ty_kind(resolved_iter_ty) {
                        TyKind::Ref(_, inner, _) => self
                            .ctx
                            .deref_ty(*inner)
                            .is_some_and(|d| matches!(self.ctx.ty_kind(d), TyKind::Slice(_))),
                        _ => false,
                    };
                    // A **by-value** `Vec<T>` reaches the same segfaulting
                    // shape as `&Vec<T>`: the trait scan resolves
                    // `Iterator::next` for `Vec<T>` through its `Deref` to
                    // `[T]`, so `next_info` is `Some`, but lowering passes
                    // `&mut Vec<T>` (3-word) to `<&[T]>::next` (2-word).
                    // This used to be a **silent miscompile** (no
                    // diagnostic, exit 252) — the earlier narrowing only
                    // covered `&Vec<T>`, leaving the by-value case to
                    // reach the trait path unguarded. Reject it with the
                    // same hint. The full feature (`IntoIterator for
                    // Vec<T>` yielding `T` by move, plus `VecIter<T>`)
                    // needs typeck to resolve `IntoIterator::into_iter`
                    // first and then `Iterator::next` on its return type
                    // — a separate, larger change.
                    let is_vec_by_value = matches!(
                        self.ctx.ty_kind(resolved_iter_ty),
                        TyKind::Adt(id, _) if id.to_raw() == 1020
                    );
                    // Skip the segfault guard when we've resolved into_iter:
                    // the `next` scan then operates on the into_iter output
                    // (e.g. VecIntoIter<i32>), not on the Vec itself, so the
                    // trait-path layout mismatch does not arise.
                    if known.is_none()
                        && next_info.is_some()
                        && !is_unresolved
                        && (is_ref_to_deref_slice || (is_vec_by_value && into_iter_info.is_none()))
                    {
                        next_info = None;
                    }
                    if known.is_none() && next_info.is_none() && !is_unresolved {
                        let iter_desc = PrintTy::new(resolved_iter_ty, self.ctx).to_string();
                        // For `for x in &v` where `v: Vec<T>`: the iterable
                        // is a reference whose pointee derefs to a slice. We
                        // do not yet wire `IntoIterator for Vec<T>` (see
                        // KNOWN_GAPS.md §3.4), so the honest diagnostic ships
                        // a hint to the already-supported path.
                        let hint = match self.ctx.ty_kind(resolved_iter_ty) {
                            TyKind::Ref(_, inner, _) => {
                                // `&[T]` is handled by `ref_slice_elem`
                                // above; `&Vec<T>` by `ref_vec_elem`. The
                                // only ref shapes still reaching this hint
                                // are `&mut Vec<T>` (needs `as_slice_mut`
                                // semantics) and any other `Deref` to a
                                // slice. Keep the hint there.
                                if let Some(d) = self.ctx.deref_ty(*inner)
                                    && matches!(self.ctx.ty_kind(d), TyKind::Slice(_))
                                {
                                    Some("use `<value>.as_slice()` to iterate a slice view")
                                } else {
                                    None
                                }
                            }
                            TyKind::Adt(id, _) if id.to_raw() == 1020 => {
                                // `Vec<T>` — either by value or behind a
                                // `&` (the `Ref` arm above handles the
                                // latter). Both share the same fix and
                                // the same honest hint.
                                Some(
                                    "iterate via `v.into_iter()` (yields `T` by move; \
                                     the alloc stdlib now provides `IntoIterator for \
                                     Vec<T>`), or `v.as_slice()` (yields `&T`) — \
                                     `for x in v` itself is not yet wired to call \
                                     `IntoIterator::into_iter` (KNOWN_GAPS §3.4)",
                                )
                            }
                            _ => None,
                        };
                        let msg = match hint {
                            Some(h) => format!(
                                "`{iter_desc}` is not iterable here: typeck resolves \
                                 `Iterator::next` directly and does not call \
                                 `IntoIterator::into_iter` first, so an \
                                 `IntoIterator`-only type (e.g. `Vec<T>` — which \
                                 does implement `IntoIterator` in the alloc stdlib) \
                                 is not usable as a `for`-loop head yet. Hint: {h}"
                            ),
                            None => format!(
                                "`{iter_desc}` is not iterable: it implements neither \
                                 `Iterator` nor `IntoIterator`, and is not an array, \
                                 slice, or range"
                            ),
                        };
                        self.diagnostics
                            .push(GlyimDiagnostic::type_error(span, msg));
                    }
                    known.unwrap_or_else(|| self.fresh_infer_ty())
                };
                // Phase 1 (GLYIM_DESTUB_PLAN): the loop-pattern bindings (`x` in
                // `for x in ..`) must remain in scope while the body is checked.
                // The previous code opened+closed a scope around `check_pattern`
                // and then opened a *separate* scope for the body, so `x` was
                // already out of scope by the time the body resolved it — every
                // for-loop body raised `unresolved name x` and fell back to the
                // single-iteration path. Bind the pattern and check the body in
                // the *same* scope.
                self.env.enter_scope();
                let pat_thir = self.check_pattern(*pat, item_ty, span);
                let (body_expr, _) = self.check_expr(*body);
                self.env.leave_scope();

                (
                    thir::Expr {
                        kind: thir::ExprKind::For {
                            pat: Box::new(pat_thir),
                            iterable: Box::new(iter_expr),
                            body: Box::new(body_expr),
                            into_iter: into_iter_info,
                            next: next_info.map(|mut n| {
                                let elem = match self.ctx.ty_kind(iter_ty) {
                                    TyKind::Ref(_, inner, _) => match self.ctx.ty_kind(*inner) {
                                        TyKind::Slice(e) => Some(*e),
                                        _ => None,
                                    },
                                    TyKind::Slice(e) => Some(*e),
                                    _ => None,
                                };
                                if let Some(e) = elem {
                                    let mut map: rustc_hash::FxHashMap<u32, GenericArg> =
                                        rustc_hash::FxHashMap::default();
                                    map.insert(0, GenericArg::Ty(e));
                                    map.insert(1, GenericArg::Ty(e));
                                    n.option_ty = self.ctx.subst_ty(n.option_ty, &map);
                                    let ss = self.ctx.intern_substitution(vec![GenericArg::Ty(e)]);
                                    n.fn_substs = ss;
                                    n.fn_ty = self.ctx.mk_ty(TyKind::FnDef(n.fn_def_id, ss));
                                }
                                n
                            }),
                        },
                        ty: Ty::UNIT,
                        span,
                    },
                    Ty::UNIT,
                )
            }

            Expr::Match { scrutinee, arms } => {
                let (scrut_expr, scrut_ty) = self.check_expr(*scrutinee);
                let result_ty = self.fresh_infer_ty();

                let mut thir_arms = Vec::with_capacity(arms.len());
                let mut any_arm_seen = false;
                let mut all_arms_never = true;
                for arm in arms {
                    self.env.enter_scope();
                    let pat_thir = self.check_pattern(arm.pat, scrut_ty, span);
                    // A match guard must be `bool` (as in Rust); unify at
                    // the guard's own span so a non-bool guard (e.g. an
                    // `i32` binding) is a T0001 at the guard, not silently
                    // accepted. Unresolved guard types bail inside
                    // `unify` without a second diagnostic.
                    let guard_thir = arm.guard.map(|guard_id| {
                        let (guard_expr, guard_ty) = self.check_expr(guard_id);
                        let guard_span = self.expr_span(guard_id);
                        self.unify(guard_ty, Ty::BOOL, guard_span);
                        Box::new(guard_expr)
                    });
                    // ARM-STMT-BODY: a match-arm body that is *statement-shaped*
                    // (`Result::Ok(n) => written += n`, `X => return y`) is a
                    // statement, not a value expression. `check_expr`'s
                    // `Expr::Assign` arm type-checks both sides and then
                    // discards the assignment (it returns `Literal(Unit)`,
                    // since THIR has no assignment-expression node), which
                    // silently dropped every `written += n` arm -- the reason
                    // `write_all` looped forever. Route the body through the
                    // statement checker wrapped in a `Block { stmts: [stmt],
                    // tail: Unit }`, mirroring the block-tail fix above.
                    let (body_expr, body_ty) = if matches!(
                        &self.body.exprs[arm.body],
                        Expr::Assign { .. } | Expr::Let { .. }
                    ) {
                        let stmt = self.check_stmt_to_thir(arm.body, false);
                        let unit = thir::Expr {
                            kind: thir::ExprKind::Literal(thir::Literal::Unit),
                            ty: Ty::UNIT,
                            span,
                        };
                        (
                            thir::Expr {
                                kind: thir::ExprKind::Block {
                                    stmts: vec![stmt],
                                    tail: Some(Box::new(unit)),
                                },
                                ty: Ty::UNIT,
                                span,
                            },
                            Ty::UNIT,
                        )
                    } else {
                        self.check_expr(arm.body)
                    };
                    self.env.leave_scope();
                    any_arm_seen = true;
                    if !matches!(self.ctx.ty_kind(body_ty), glyim_type::TyKind::Never) {
                        all_arms_never = false;
                    }
                    if !self.ctx.is_unresolved(body_ty) {
                        self.unify(body_ty, result_ty, span);
                    }
                    thir_arms.push(thir::MatchArm {
                        pat: pat_thir,
                        guard: guard_thir,
                        body: body_expr,
                    });
                }

                let resolved_result = self
                    .infer
                    .resolve_ty_shallow_preserve_int(self.ctx, result_ty);
                // CT-2 M3.4: propagate the arm failure token (the arms
                // that failed already minted their proof); tokenless
                // fills degrade to Unknown.
                let final_ty = if let Some(carried) = self.carry_child_error(resolved_result) {
                    carried
                } else if self.ctx.is_unresolved(resolved_result) {
                    self.ctx.unknown_ty()
                } else if matches!(
                    self.ctx.ty_kind(resolved_result),
                    TyKind::Infer(InferVar::Int(_))
                ) {
                    resolved_result
                } else if matches!(
                    self.ctx.ty_kind(resolved_result),
                    TyKind::Infer(InferVar::Ty(_))
                ) {
                    if any_arm_seen && all_arms_never {
                        Ty::NEVER
                    } else {
                        Ty::UNIT
                    }
                } else {
                    resolved_result
                };

                // Plan §22.1 (prereq): exhaustiveness check for `match` over an
                // enum. Collect the variant indices covered by the patterns; if
                // the scrutinee is an enum and not every variant is covered by a
                // concrete variant pattern (and there is no wildcard catch-all),
                // emit a `NonExhaustiveMatch` diagnostic listing the missing
                // variant names so the LSP can offer "Add missing match arm(s)".
                if let TyKind::Adt(adt_id, _) = self.ctx.ty_kind(scrut_ty) {
                    if let Some(adt) = self.ctx.adt_def(*adt_id) {
                        if adt.kind == AdtKind::Enum {
                            let mut covered: FxHashSet<u32> = FxHashSet::default();
                            let mut has_wildcard = false;
                            for arm in &thir_arms {
                                collect_covered_variants(&arm.pat, &mut covered, &mut has_wildcard);
                            }
                            if !has_wildcard {
                                let missing: Vec<String> = (0..adt.variants.len())
                                    .filter(|i| !covered.contains(&(*i as u32)))
                                    .map(|i| self.ctx.name_str(adt.variants[i].name).to_string())
                                    .collect();
                                if !missing.is_empty() {
                                    // Plan §5.1 / §5.2: carry each missing variant's
                                    // declared shape so the LSP can synthesize an
                                    // arity-correct (compiling) match arm and reads a
                                    // typed payload instead of re-parsing prose.
                                    let shapes: Vec<(String, glyim_diag::VariantShape)> = missing
                                        .iter()
                                        .zip(
                                            (0..adt.variants.len())
                                                .filter(|i| !covered.contains(&(*i as u32))),
                                        )
                                        .map(|(name, vi)| {
                                            let shape = match adt.variants[vi].style {
                                                glyim_type::adt_def::VariantStyle::Unit => {
                                                    glyim_diag::VariantShape::Unit
                                                }
                                                glyim_type::adt_def::VariantStyle::Tuple => {
                                                    glyim_diag::VariantShape::Tuple(
                                                        adt.variants[vi].fields.len(),
                                                    )
                                                }
                                                glyim_type::adt_def::VariantStyle::Struct => {
                                                    glyim_diag::VariantShape::Struct(
                                                        adt.variants[vi]
                                                            .fields
                                                            .iter()
                                                            .map(|f| {
                                                                self.ctx
                                                                    .name_str(f.name)
                                                                    .to_string()
                                                            })
                                                            .collect(),
                                                    )
                                                }
                                            };
                                            (name.clone(), shape)
                                        })
                                        .collect();
                                    self.diagnostics.push(GlyimDiagnostic::non_exhaustive_match(
                                        span, &missing, &shapes,
                                    ));
                                }
                            }
                        }
                    }
                }

                (
                    thir::Expr {
                        kind: thir::ExprKind::Match {
                            scrutinee: Box::new(scrut_expr),
                            arms: thir_arms,
                        },
                        ty: final_ty,
                        span,
                    },
                    final_ty,
                )
            }

            Expr::Call { func, args } => {
                // §3.5.30 MVP: warn when a call to a declared-unsafe free
                // function appears outside any enclosing `unsafe { }` block.
                // Scope: single-segment free-fn paths only (see
                // `call_target_fn_id`); impl methods are a documented
                // limitation. Warning, not error — MVP matches the
                // "lint, not deny" phase of the feature.
                if self.unsafe_depth == 0 {
                    if let Some(fn_id) = self.call_target_fn_id(*func) {
                        if self.ctx.is_unsafe_fn(fn_id) {
                            // Display the *last* path segment: for
                            // `S::get_value`, the diagnostic should say
                            // `get_value` (the called function), not `S`
                            // (the type). The resolution above may have
                            // gone through the last-two-segment fallback,
                            // so the last segment is always the callee
                            // name regardless of path length.
                            let display = match &self.body.exprs[*func] {
                                Expr::Path(p) if let Some(last) = p.segments.last() => {
                                    self.ctx.name_str(last.name).to_string()
                                }
                                _ => format!("fn#{}", fn_id.to_raw()),
                            };
                            // §3.5.30 framework: honor the user-chosen lint
                            // level from `-A/-W/-D unsafe_fn_call`.
                            let msg = format!(
                                "call to unsafe function `{display}` outside of an `unsafe` block",
                            );
                            match self.effective_lint_level(glyim_core::lint::LintId::UnsafeFnCall)
                            {
                                glyim_core::lint::LintLevel::Allow => {}
                                glyim_core::lint::LintLevel::Warn => {
                                    self.diagnostics.push(GlyimDiagnostic::warning(span, msg));
                                }
                                glyim_core::lint::LintLevel::Deny => {
                                    self.diagnostics
                                        .push(GlyimDiagnostic::type_error(span, msg));
                                }
                            }
                        }
                    }
                }
                // Detect a path-qualified trait method call
                // `Trait::method(receiver, ..)` *before* resolving the callee,
                // so we can statically dispatch to the concrete impl function
                // selected by the receiver's type (see
                // `resolve_trait_method_fn`). We read the HIR callee path here
                // (not the THIR node) because trait-method resolution needs the
                // receiver, which only the `Call` has.
                let trait_call = match &self.body.exprs[*func] {
                    Expr::Path(path) if path.segments.len() == 2 => {
                        let trait_path = glyim_hir::Path {
                            segments: vec![glyim_hir::PathSegment {
                                name: path.segments[0].name,
                                generic_args: None,
                            }],
                            kind: path.kind,
                        };
                        crate::tyconv::resolve_path_to_trait_def_id(
                            self.def_map,
                            self.ctx,
                            &trait_path,
                            span,
                        )
                        .filter(|tid| self.ctx.trait_def(*tid).is_some())
                        .map(|tid| (tid, path.segments[1].name))
                    }
                    _ => None,
                };

                // Param-bound associated function `T::method(args)` where `T`
                // is a *generic type parameter* in scope carrying a trait
                // bound (`fn parse<T: FromStr>(s) -> T { T::from_str(s) }`).
                // There is no receiver to devirtualize against, so unlike the
                // `Trait::method(receiver, ..)` path we cannot statically
                // dispatch here. Instead, resolve the trait method's declared
                // *signature* with `Self` bound to the param and use it as
                // the call's fn type, so the arg/return types are correct.
                let param_assoc_call = match &self.body.exprs[*func] {
                    Expr::Path(path) if path.segments.len() == 2 => {
                        let self_ty = self.param_map.get(&path.segments[0].name).copied();
                        self_ty.and_then(|ty| {
                            let TyKind::Param(p) = self.ctx.ty_kind(ty) else {
                                return None;
                            };
                            let param_name = p.name;
                            let bounds = self.ctx.param_bounds_for(param_name)?.to_vec();
                            for (bound_name, tid) in bounds {
                                for item in self.hir.items.iter() {
                                    if let glyim_hir::ItemKind::Trait(trait_item) = &item.kind {
                                        if self.ctx.name_str(item.name)
                                            != self.ctx.name_str(bound_name)
                                        {
                                            continue;
                                        }
                                        for m in &trait_item.methods {
                                            if m.name == path.segments[1].name {
                                                return Some((ty, tid, m.clone()));
                                            }
                                        }
                                    }
                                }
                            }
                            None
                        })
                    }
                    _ => None,
                };

                // Param-bound associated function handling must run BEFORE
                // `check_expr(*func)`: the callee is `T::method`, whose
                // `check_path` fallback would emit a spurious
                // "unresolved value path" before we get a chance to build the
                // call. Handle it fully here and return.
                if let Some((self_ty, tid, m)) = param_assoc_call {
                    let self_name = self.ctx.resolver().intern("Self");
                    let mut pm: FxHashMap<Name, Ty> = FxHashMap::default();
                    pm.insert(self_name, self_ty);
                    let mut arg_exprs = Vec::with_capacity(args.len());
                    for &arg_id in args {
                        arg_exprs.push(self.check_expr(arg_id).0);
                    }
                    let ret_ty = if let Some(rt) = &m.return_ty {
                        crate::tyconv::resolve_type_ref(
                            self.ctx,
                            self.infer,
                            self.def_map,
                            self.diagnostics,
                            rt,
                            &pm,
                            span,
                        )
                    } else {
                        Ty::UNIT
                    };
                    // `T::method(args)` on a generic param. There is no
                    // receiver *value* carrying the concrete `Self` type
                    // (`T::from_str(self)` takes `&str`, not `T`), so emit a
                    // `DynamicCall` carrying `self_ty = Some(T)` and the trait
                    // identity. Monomorphization substitutes `T` and
                    // devirtualizes against the concrete impl. Previously this
                    // emitted a `Call` with an `Err` callee, hoping MIR
                    // devirtualization would rewrite it — but `Err` lowers to
                    // `MirConstKind::Error`, never `VirtualMethod`, so the
                    // callee was never resolved and codegen ICEd.
                    return (
                        thir::Expr {
                            kind: thir::ExprKind::DynamicCall {
                                receiver: Box::new(thir::Expr {
                                    kind: thir::ExprKind::Err,
                                    ty: self_ty,
                                    span,
                                }),
                                trait_def_id: tid,
                                method_name: m.name,
                                args: arg_exprs,
                                self_ty: Some(self_ty),
                                dyn_method: None,
                            },
                            ty: ret_ty,
                            span,
                        },
                        ret_ty,
                    );
                }

                // Mark callee position so a trait-method path callee
                // (`T::f(..)`) does not emit the "used as a value"
                // diagnostic; the Call arm rewrites the benign error node via
                // static/virtual dispatch.
                let saved_in_callee = self.in_callee_position;
                self.in_callee_position = true;
                let (func_expr, func_ty) = self.check_expr(*func);
                self.in_callee_position = saved_in_callee;
                let mut arg_exprs = Vec::with_capacity(args.len());
                for &arg_id in args {
                    arg_exprs.push(self.check_expr(arg_id).0);
                }

                // T003-PATCHED [TCK-24]: minimal arity guard for FnDef
                // callees. The full arg-vs-formal unification requires
                // snapshot/rollback plumbing that is not trivially wired
                // here (see follow-up task); this guard already rejects the
                // outright-wrong programs that motivated the finding —
                // calling a function with the wrong number of arguments.
                if let TyKind::FnDef(fn_def_id, _substs) = self.ctx.ty_kind(func_ty)
                    && let Some(fn_sig) = self.ctx.fn_sig(*fn_def_id)
                {
                    let expected = fn_sig.inputs.len() as usize;
                    // A C-variadic callee accepts more arguments than its fixed
                    // parameters declare, but never fewer.
                    let wrong_arity = if fn_sig.c_variadic {
                        arg_exprs.len() < expected
                    } else {
                        arg_exprs.len() != expected
                    };
                    if wrong_arity {
                        self.diagnostics
                            .push(glyim_diag::GlyimDiagnostic::type_error(
                                span,
                                format!(
                                    "this function takes {} argument(s) but {} were supplied",
                                    expected,
                                    arg_exprs.len()
                                ),
                            ));
                    }
                }

                if let Some((trait_def_id, method_name)) = trait_call {
                    // Trait associated function with no receiver
                    // (`Default::default()`): no argument determines `Self`,
                    // so eager impl selection below would pick whichever
                    // impl the HIR scan visited first (the `()` impl for
                    // `Default`) and ignore the expected type. Emit a
                    // `DynamicCall` carrying `Self` as an inference variable
                    // instead: the surrounding expected type pins it and
                    // monomorphization devirtualizes against the concrete
                    // `Self` (same mechanism as the `T::method` path above).
                    let mut trait_method: Option<glyim_hir::TraitMethod> = None;
                    for trait_item in self.hir.items.iter() {
                        if let glyim_hir::ItemKind::Trait(ti) = &trait_item.kind {
                            let tp = glyim_hir::Path {
                                segments: vec![glyim_hir::PathSegment {
                                    name: trait_item.name,
                                    generic_args: None,
                                }],
                                kind: glyim_core::path::PathKind::Plain,
                            };
                            let Some(local) = crate::tyconv::resolve_path_to_local_def_id(
                                self.ctx,
                                self.def_map,
                                &tp,
                            ) else {
                                continue;
                            };
                            if TraitDefId::from_usize(local.index()) != trait_def_id {
                                continue;
                            }
                            trait_method =
                                ti.methods.iter().find(|m| m.name == method_name).cloned();
                            break;
                        }
                    }
                    let has_receiver = trait_method.as_ref().map_or(!arg_exprs.is_empty(), |m| {
                        m.params
                            .first()
                            .is_some_and(|p| self.ctx.name_str(p.name) == "self")
                    });
                    // The type that determines `Self`: the receiver argument
                    // when there is one, otherwise the expected type of the
                    // call (e.g. the `let` annotation).
                    let recv_ty = if has_receiver {
                        arg_exprs
                            .first()
                            .map_or_else(|| self.ctx.unknown_ty(), |e| e.ty)
                    } else {
                        expected_ty.unwrap_or_else(|| self.ctx.unknown_ty())
                    };
                    // No receiver and no concrete expected type: nothing can
                    // select an impl yet. Defer through `DynamicCall` rather
                    // than eagerly taking the first impl in HIR order.
                    let can_select_impl = !matches!(
                        self.ctx.ty_kind(recv_ty),
                        TyKind::Infer(_)
                            | TyKind::Param(_)
                            | TyKind::Bound(_, _)
                            | TyKind::Projection(_)
                            | TyKind::Unknown
                            | TyKind::Error(_)
                    );
                    if !has_receiver
                        && !can_select_impl
                        && let Some(m) = trait_method.as_ref()
                    {
                        let self_var = self.fresh_infer_ty();
                        let self_name = self.ctx.resolver().intern("Self");
                        let mut pm: FxHashMap<Name, Ty> = FxHashMap::default();
                        pm.insert(self_name, self_var);
                        for (p, arg) in m.params.iter().zip(arg_exprs.iter()) {
                            let Some(ty_ref) = &p.ty else { continue };
                            let expected = crate::tyconv::resolve_type_ref(
                                self.ctx,
                                self.infer,
                                self.def_map,
                                self.diagnostics,
                                ty_ref,
                                &pm,
                                span,
                            );
                            if !self.ctx.is_unresolved(expected) && !self.ctx.is_unresolved(arg.ty)
                            {
                                self.unify(arg.ty, expected, span);
                            }
                        }
                        let ret_ty = if let Some(rt) = &m.return_ty {
                            crate::tyconv::resolve_type_ref(
                                self.ctx,
                                self.infer,
                                self.def_map,
                                self.diagnostics,
                                rt,
                                &pm,
                                span,
                            )
                        } else {
                            Ty::UNIT
                        };
                        let receiver = Box::new(thir::Expr {
                            kind: thir::ExprKind::Err,
                            ty: self_var,
                            span,
                        });
                        return (
                            thir::Expr {
                                kind: thir::ExprKind::DynamicCall {
                                    receiver,
                                    trait_def_id,
                                    method_name,
                                    args: arg_exprs,
                                    self_ty: Some(self_var),
                                    dyn_method: None,
                                },
                                ty: ret_ty,
                                span,
                            },
                            ret_ty,
                        );
                    }
                    if let Some((fn_def_id, substs)) =
                        self.resolve_trait_method_fn(recv_ty, trait_def_id, method_name, span)
                    {
                        let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_def_id, substs));
                        // Instantiate the method's return type with the impl's
                        // resolved substitution: for `impl<T: Default> Default
                        // for Option<T>` selected at `Option<i32>` this turns
                        // `Option<T>` into `Option<i32>` (the registered sig
                        // alone keeps the impl's rigid `Param`).
                        let ret_ty = self.instantiate_fn_sig(fn_def_id, span);
                        let ret_ty = self.substitute_type(ret_ty, substs, span);
                        let callee = thir::Expr {
                            kind: thir::ExprKind::FnRef(fn_def_id),
                            ty: fn_ty,
                            span,
                        };
                        // Overwrite the standalone callee node (which
                        // `check_path` left as `Err`) so no stray
                        // trait-method node survives into MIR lowering.
                        self.expr_cache.insert(*func, (callee.clone(), fn_ty));
                        return (
                            thir::Expr {
                                kind: thir::ExprKind::Call {
                                    func: Box::new(callee),
                                    args: arg_exprs,
                                },
                                ty: ret_ty,
                                span,
                            },
                            ret_ty,
                        );
                    }
                    // CT-2 M3.4: emit + carry the minted token.
                    let token = emit_error_diag(
                        &mut *self.diagnostics,
                        GlyimDiagnostic::type_error(
                            span,
                            format!(
                                "no impl of trait method `{}` found for receiver type",
                                self.ctx.name_str(method_name)
                            ),
                        ),
                    );
                    return (thir::Expr::err(span), self.error_ty_from(token));
                }

                // A reference to a callable is callable (`&F` with `F: Fn`):
                // resolve the callee kind through shared/mutable refs so
                // `f()` on `&F` reaches the `Param` Fn-bound arm instead of
                // falling through to "call to non-function type".
                let callee_ty = match self.ctx.ty_kind(func_ty) {
                    TyKind::Ref(_, inner, _) => *inner,
                    _ => func_ty,
                };
                let (is_fn_def, def_id, is_error) = match self.ctx.ty_kind(callee_ty) {
                    TyKind::FnDef(def_id, _) => (true, *def_id, false),
                    TyKind::FnPtr(sig) => {
                        let expected_args = sig.inputs.len() as usize;
                        let output = sig.output;
                        let c_variadic = sig.c_variadic;
                        // A C-variadic pointer still has a fixed prefix: too
                        // few arguments is as wrong as too many for a
                        // non-variadic one.
                        let arity_ok = if c_variadic {
                            args.len() >= expected_args
                        } else {
                            args.len() == expected_args
                        };
                        if arity_ok {
                            // Arity is not enough: a fn-pointer callee has a
                            // fully known signature, so a provably wrong
                            // argument (e.g. `bool` where `i32` is declared)
                            // must be diagnosed exactly like a fn-item call.
                            // Rigid `Param` formals are skipped, and only
                            // *provable* mismatches are unified, mirroring the
                            // FnDef loop below.
                            let sig_inputs = sig.inputs;
                            let inputs: Vec<GenericArg> =
                                self.ctx.substitution_args(sig_inputs).to_vec();
                            for (i, arg_expr) in arg_exprs.iter().enumerate() {
                                let Some(GenericArg::Ty(param_ty)) = inputs.get(i) else {
                                    continue;
                                };
                                if matches!(self.ctx.ty_kind(*param_ty), TyKind::Param(_)) {
                                    continue;
                                }
                                if !self.ctx.is_unresolved(*param_ty)
                                    && !self.ctx.is_unresolved(arg_expr.ty)
                                    && Self::ty_strictly_mismatched(
                                        self.ctx,
                                        self.infer,
                                        *param_ty,
                                        arg_expr.ty,
                                    )
                                {
                                    self.unify(*param_ty, arg_expr.ty, arg_expr.span);
                                }
                            }
                        } else {
                            self.diagnostics.push(GlyimDiagnostic::type_error(
                                span,
                                format!(
                                    "function pointer expects {} arguments, got {}",
                                    expected_args,
                                    args.len()
                                ),
                            ));
                        }
                        return (
                            thir::Expr {
                                kind: thir::ExprKind::Call {
                                    func: Box::new(func_expr),
                                    args: arg_exprs,
                                },
                                ty: output,
                                span,
                            },
                            output,
                        );
                    }
                    // CT-2 M3.4: a diagnosed error callee (or an unknown
                    // fill — the old sentinel's other meaning) stays
                    // non-callable with the same benign recovery.
                    TyKind::Error(_) | TyKind::Unknown => (false, FnDefId::from_usize(0), true),
                    // Script 412: an unresolved `Infer` callee. Treat as
                    // callable (returning Ty::ERROR) rather than emitting
                    // "call to non-function type". This covers cases where a
                    // value's type was left as an inference variable by an
                    // upstream substitution step (e.g. `f()` where `f` was
                    // bound from a `.take().expect()` chain that lost `F`).
                    TyKind::Infer(InferVar::Ty(_)) => (false, FnDefId::from_usize(0), true),
                    TyKind::Param(p) => {
                        // `f()` where `f: F` and `F: FnOnce(..) -> R`. The
                        // bound's signature was recorded by
                        // `register_fn_trait_sig` (register_bounds pass);
                        // resolve args/return against it and emit the call.
                        if let Some(sig) = self.ctx.fn_trait_sig_for(p.name).cloned() {
                            let inputs = self.ctx.substitution_args(sig.inputs).to_vec();
                            for (i, arg_expr) in arg_exprs.iter().enumerate() {
                                if let Some(GenericArg::Ty(exp)) = inputs.get(i) {
                                    if !self.ctx.is_unresolved(*exp)
                                        && !self.ctx.is_unresolved(arg_expr.ty)
                                    {
                                        self.unify(arg_expr.ty, *exp, span);
                                    }
                                }
                            }
                            return (
                                thir::Expr {
                                    kind: thir::ExprKind::Call {
                                        func: Box::new(func_expr),
                                        args: arg_exprs,
                                    },
                                    ty: sig.output,
                                    span,
                                },
                                sig.output,
                            );
                        }
                        (false, FnDefId::from_usize(0), false)
                    }
                    TyKind::Closure(closure_id, _) => {
                        // A closure-typed callee: the closure's registered
                        // signature carries [captures.., params..]; the call
                        // supplies only the explicit parameters.
                        if let Some(sig) = self.ctx.closure_sig(*closure_id) {
                            let inputs = self.ctx.substitution_args(sig.inputs);
                            let capture_count = self
                                .ctx
                                .closure_adt(*closure_id)
                                .and_then(|adt_id| self.ctx.adt_def(adt_id))
                                .and_then(|adt| adt.variants.first())
                                .map_or(0, |v| v.fields.len());
                            let param_count = inputs.len() - capture_count;
                            if args.len() != param_count {
                                self.diagnostics.push(GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "closure expects {} arguments, got {}",
                                        param_count,
                                        args.len()
                                    ),
                                ));
                            }
                            return (
                                thir::Expr {
                                    kind: thir::ExprKind::Call {
                                        func: Box::new(func_expr),
                                        args: arg_exprs,
                                    },
                                    ty: sig.output,
                                    span,
                                },
                                sig.output,
                            );
                        }
                        (false, FnDefId::from_usize(0), false)
                    }
                    _ => (false, FnDefId::from_usize(0), false),
                };

                let (ret_ty, callee_ty) = if is_fn_def {
                    // Plan unstub-5 P5: generic call instantiation. For a generic
                    // function `fn id<T>(x: T) -> T`, build a substitution from
                    // the formal parameter types (which carry the type params)
                    // to the *call argument* types, then instantiate the
                    // registered return type through it. This makes
                    // `id(40)` return `i32` (not the rigid `T`) and is what
                    // unblocks `block_on<F: MyFuture>`-style dispatch.
                    if let Some(sig) = self.ctx.fn_sig(def_id).cloned() {
                        let strict_arg_check = self.ctx.extern_fns.contains_key(&def_id);
                        let mut subst: rustc_hash::FxHashMap<u32, GenericArg> =
                            rustc_hash::FxHashMap::default();
                        // Expected-type propagation: a generic parameter that
                        // appears only in the return type (`fn make_none<T>() ->
                        // Option<T>` at `let o: Option<i32> = make_none()`) is
                        // not constrained by any argument or turbofish. Align
                        // the declared output against the surrounding expected
                        // type and record the mappings; otherwise the rigid
                        // `Param(T)` survives and the caller's annotation unify
                        // reports "mismatched types: T vs i32". Kept in its own
                        // map so argument- and turbofish-derived substs keep
                        // priority (a real conflict must still diagnose).
                        let mut expected_subst: rustc_hash::FxHashMap<u32, GenericArg> =
                            rustc_hash::FxHashMap::default();
                        if let Some(expected) = expected_ty
                            && !self.ctx.is_unresolved(expected)
                        {
                            // Only structured returns are aligned: a bare
                            // `-> T` carries no structure to map, and the
                            // existing corpus documents that it requires an
                            // annotation at the call site.
                            align_impl_param_subst(
                                self.ctx,
                                sig.output,
                                expected,
                                &mut expected_subst,
                            );
                        }
                        // Collect the formal input types into an owned vec so the
                        // immutable borrow of `self.ctx()` ends before the mutable
                        // `unify`/`intern_substitution`/`mk_ty` calls below.
                        // (`sig` was also cloned above for the same reason.)
                        let inputs: Vec<GenericArg> =
                            self.ctx.substitution_args(sig.inputs).to_vec();
                        for (i, arg_expr) in arg_exprs.iter().enumerate() {
                            if let Some(GenericArg::Ty(param_ty)) = inputs.get(i) {
                                // Bare-param formal (`fn id<T>(x: T)`): the
                                // formal is rigid and cannot unify with the
                                // concrete argument. Record the mapping in
                                // `subst` so the return type instantiates at
                                // the call site. `unify` here would emit a
                                // spurious "mismatched types: T vs <arg>"
                                // diagnostic.
                                if let TyKind::Param(pt) = self.ctx.ty_kind(*param_ty) {
                                    subst.insert(pt.index, GenericArg::Ty(arg_expr.ty));
                                } else if matches!(self.ctx.ty_kind(*param_ty), TyKind::Infer(_))
                                    && !self.ctx.is_unresolved(arg_expr.ty)
                                    && !matches!(self.ctx.ty_kind(arg_expr.ty), TyKind::Infer(_))
                                {
                                    // Formal is a fresh inference variable, arg
                                    // is concrete: unify. This pins the generic
                                    // argument of a data-variant constructor
                                    // (`MyOpt::S(7u64)` → `MyOpt<u64>`); see the
                                    // comment in `check_path`'s variant-ctor arm.
                                    self.unify(*param_ty, arg_expr.ty, span);
                                } else {
                                    // Anchor an unsuffixed integer/float literal
                                    // argument to its formal parameter type.
                                    // Without this, `fn add_one(x: i32)` called
                                    // as `add_one(41)` leaves the `41`'s
                                    // `Infer(Int(_))` unbound — no other code in
                                    // this arm unifies against a *concrete*
                                    // formal (the `Param` arm records a subst;
                                    // `align_impl_param_subst` only fires for
                                    // structural ADT/Ref formals). The raw var
                                    // then survives to codegen and trips the LLVM
                                    // backend's "Infer reached codegen" ICE.
                                    //
                                    // Scoped narrowly to `Infer(Int/Float)` so
                                    // we don't introduce eager unification for
                                    // every call argument, which collides with
                                    // the deferred `subst` / structural-alignment
                                    // strategy above (and produces spurious
                                    // mismatched-types for FFI ref-vs-ptr
                                    // arguments and generic-self ADTs).
                                    if matches!(
                                        self.ctx.ty_kind(arg_expr.ty),
                                        TyKind::Infer(InferVar::Int(_) | InferVar::Float(_))
                                    ) && !self.ctx.is_unresolved(*param_ty)
                                    {
                                        self.unify(arg_expr.ty, *param_ty, span);
                                    } else if !self.ctx.is_unresolved(*param_ty)
                                        && !self.ctx.is_unresolved(arg_expr.ty)
                                        && matches!(
                                            (self.ctx.ty_kind(*param_ty), self.ctx.ty_kind(arg_expr.ty)),
                                            (TyKind::Adt(p_id, _), TyKind::Adt(a_id, _))
                                                if p_id == a_id
                                        )
                                        && Self::ty_contains_infer(self.ctx, arg_expr.ty)
                                        && !self.ty_has_unresolved(*param_ty)
                                    {
                                        // Concrete-Adt formal against same-Adt arg
                                        // that still carries fresh inference vars
                                        // (e.g. `f(Result::Ok(0))` where
                                        // `f(r: Result<usize, i32>)`: arg type is
                                        // `Result<{integer}, _>`, so `E` survives
                                        // unpinned and becomes `Ty::ERROR` at zonk,
                                        // making the ctor's aggregate substitution
                                        // `Result<usize, ERROR>` and breaking
                                        // layout/codegen). Unify so the formal's
                                        // concrete args pin the arg's fresh vars.
                                        //
                                        // Guarded on the arg actually containing an
                                        // inference var: if the arg's substitution
                                        // carries rigid `Param`s at different
                                        // indices from the formal's (a generic
                                        // function passing `Foo<T>` to a formal
                                        // `Foo<T_impl>`), unifying would produce a
                                        // spurious `Param != Param` mismatch.
                                        // `align_impl_param_subst` below handles
                                        // that case.
                                        self.unify(arg_expr.ty, *param_ty, span);
                                    }
                                    // Structural alignment: a formal that is an
                                    // `Adt`/`Ref(Adt)` whose generic args carry the
                                    // *impl's* type parameters (e.g. the `self`
                                    // receiver `&mut ReadyT<T_impl>` of an
                                    // `impl<T> Trait for ReadyT<T>` method). Align
                                    // each `Param` in the formal's ADT args with the
                                    // corresponding concrete argument ADT args so the
                                    // impl-level parameter is instantiated at the
                                    // call site (T_impl := i32). Without this the
                                    // method's return type keeps the rigid impl
                                    // param and unification against the caller's
                                    // concrete type fails (mismatched types: T vs i32).
                                    align_impl_param_subst(
                                        self.ctx,
                                        *param_ty,
                                        arg_expr.ty,
                                        &mut subst,
                                    );
                                }
                                // Ground mismatch against a concrete formal:
                                // the narrow heuristics above deliberately skip
                                // most unification, which let wrong-typed
                                // arguments through silently (e.g. an extern
                                // fn's declared i32 parameter called with a
                                // bool). Only *provable* mismatches diagnose;
                                // inference vars, Params and ref-vs-ptr FFI
                                // shapes are left alone.
                                // Substitute the callee's explicit
                                // generic args (turbofish) into the
                                // formal first: `first::<i32>(&true)`
                                // has formal `&T` here, `&i32` after.
                                let formal_ty = match self.ctx.ty_kind(func_ty) {
                                    TyKind::FnDef(_, existing) => {
                                        let m: rustc_hash::FxHashMap<u32, GenericArg> = self
                                            .ctx
                                            .substitution_args(*existing)
                                            .iter()
                                            .enumerate()
                                            .map(|(k, a)| (k as u32, a.clone()))
                                            .collect();
                                        if m.is_empty() {
                                            *param_ty
                                        } else {
                                            self.ctx.subst_ty(*param_ty, &m)
                                        }
                                    }
                                    _ => *param_ty,
                                };
                                let mismatched = if strict_arg_check {
                                    Self::ty_strictly_mismatched(
                                        self.ctx,
                                        self.infer,
                                        formal_ty,
                                        arg_expr.ty,
                                    )
                                } else {
                                    Self::ty_definitely_mismatched(
                                        self.ctx,
                                        self.infer,
                                        formal_ty,
                                        arg_expr.ty,
                                    )
                                };
                                if !self.ctx.is_unresolved(formal_ty)
                                    && !self.ctx.is_unresolved(arg_expr.ty)
                                    && mismatched
                                {
                                    self.unify(formal_ty, arg_expr.ty, arg_expr.span);
                                }
                            }
                        }
                        // NOTE: `ret` is computed AFTER `new_substs` below.
                        // The arg-derived `subst` map is empty when the
                        // generic parameter appears only in an explicit
                        // turbofish (`str::parse::<f64>` takes a `&str`
                        // argument, not a `T`), so `subst_ty(sig.output,
                        // &subst)` would leave `Result<T, T::Err>`
                        // unsubstituted. The correct substitution comes from
                        // `new_substs` (base = existing `FnDef` substs, i.e.
                        // the turbofish; override = arg-derived `subst`).
                        //
                        // Rebuild the callee's `FnDef` type carrying the inferred
                        // substitution. Without this, the `FnRef` node keeps the
                        // unbound generic type (`FnDef(id, [])`), so MIR lowering
                        // emits `MirConstKind::Fn(id, [])` with empty substs and
                        // monomorphization never instantiates the generic body
                        // (e.g. `id<i32>`), leaving a local typed `TyKind::Param`
                        // that codegen cannot lower. This is the single-await
                        // `TyKind::Error` gap (generic `Future::Output`/`block_on`).
                        // Build the callee's `FnDef` substitution from the
                        // *inferred generic parameters* (`subst`), falling back
                        // to the callee's own existing substs (which carry the
                        // turbofish, set in `check_path`).
                        //
                        // Why not `inputs`: the formal parameter-type list is
                        // unrelated to generic arity — `fn dep(x: i32)` has
                        // `inputs = [i32]` and zero generic params, and an
                        // element-wise map over `inputs` made every non-generic
                        // fn look generic.
                        //
                        // Why not arg-derived `subst` alone: `id::<i32>(x)`
                        // where `x` is a generic-typed argument produces
                        // `subst = {0: <x's type>}`, but `unused::<i32>(1)`
                        // where the parameter is concrete produces `subst = {}`
                        // — the explicit turbofish is the *only* source of the
                        // substitution. Layering both (base = existing FnDef
                        // substs, override = arg-derived) resolves the arity
                        // correctly in both cases.
                        let base_substs: Vec<GenericArg> = match self.ctx.ty_kind(func_ty) {
                            TyKind::FnDef(_, existing) => {
                                self.ctx.substitution_args(*existing).to_vec()
                            }
                            _ => Vec::new(),
                        };
                        let arity = base_substs
                            .len()
                            .max(subst.keys().copied().max().map_or(0, |k| k as usize + 1))
                            .max(
                                expected_subst
                                    .keys()
                                    .copied()
                                    .max()
                                    .map_or(0, |k| k as usize + 1),
                            );
                        let new_substs = self.ctx.intern_substitution(
                            (0..arity)
                                .map(|i| {
                                    subst
                                        .get(&(i as u32))
                                        .cloned()
                                        .or_else(|| base_substs.get(i).cloned())
                                        .or_else(|| expected_subst.get(&(i as u32)).cloned())
                                        .unwrap_or_else(|| GenericArg::Ty(self.ctx.unknown_ty()))
                                })
                                .collect(),
                        );
                        let callee_ty = self.ctx.mk_ty(TyKind::FnDef(def_id, new_substs));
                        // Build the return type from the *final* substs. The
                        // arg-derived `subst` map alone is empty when the
                        // generic parameter appears only in an explicit
                        // turbofish (`str::parse::<f64>` takes a `&str`
                        // argument, not a `T`). For `str::parse::<f64>` this
                        // turns `sig.output = Result<T, <T as FromStr>::Err>`
                        // into `Result<f64, <f64 as FromStr>::Err>`. Without
                        // it, zonk folded `Param(0)` to `Ty::ERROR`, giving
                        // the caller a `Result<ERROR, ...>` destination local
                        // and the runtime store went through a null pointer.
                        let final_subst_map: rustc_hash::FxHashMap<u32, GenericArg> = self
                            .ctx
                            .substitution_args(new_substs)
                            .iter()
                            .enumerate()
                            .map(|(i, a)| (i as u32, a.clone()))
                            .collect();
                        let ret = self.ctx.subst_ty(sig.output, &final_subst_map);
                        (ret, callee_ty)
                    } else {
                        (self.instantiate_fn_sig(def_id, span), func_ty)
                    }
                } else if is_error {
                    // CT-2 M3.4: the callee already carries its failure
                    // token (or is a tokenless fill) — propagate, not
                    // refabricate.
                    let carried = self
                        .carry_child_error(func_ty)
                        .unwrap_or_else(|| self.ctx.unknown_ty());
                    (carried, func_ty)
                } else {
                    // CT-2 M3.4: emit + carry the minted token.
                    let token = emit_error_diag(
                        &mut *self.diagnostics,
                        GlyimDiagnostic::type_error(span, "call to non-function type"),
                    );
                    (self.error_ty_from(token), func_ty)
                };

                // Propagate the instantiated callee type onto the `FnRef` node so
                // MIR lowering emits `MirConstKind::Fn(def_id, substs)` with the
                // concrete substitution, enabling monomorphization.
                let mut func_expr = func_expr;
                func_expr.ty = callee_ty;
                self.expr_cache
                    .insert(*func, (func_expr.clone(), callee_ty));
                (
                    thir::Expr {
                        kind: thir::ExprKind::Call {
                            func: Box::new(func_expr),
                            args: arg_exprs,
                        },
                        ty: ret_ty,
                        span,
                    },
                    ret_ty,
                )
            }

            Expr::MethodCall {
                receiver,
                method,
                args,
                generic_args,
            } => {
                let (recv_expr, recv_ty) = self.check_expr(*receiver);
                // Resolve the method before checking its args: the dispatch's
                // instantiated signature gives each argument's expected type,
                // which we (a) hand to closure-literal args so their own
                // params are seeded from the expected `fn(..)` signature, and
                // (b) unify each arg against after checking it.
                // Always resolve formals, not only for closure args: the
                // instantiated signature is also the expected type each
                // explicit argument is unified against below. Gating it on
                // `has_closure_arg` left every non-closure static method
                // call (e.g. `[10, 20].contains(&true)` against
                // `impl<T> [T]::contains(&self, x: &T)`) with no expected
                // types at all, so wrong-typed arguments were accepted.
                let (ret_ty, method_formals, method_own_generics, dispatch) =
                    self.resolve_method_call(recv_ty, *method, span, true);
                let ret_ty = self.extract_return_ty(ret_ty, span);
                // Builtin method sigs list ONLY the explicit args (the
                // receiver is not in `inputs`), so no skip.
                let expected_args: Vec<Ty> = match &dispatch {
                    Some(MethodDispatch::Builtin(fn_id)) => self
                        .ctx
                        .fn_sig(*fn_id)
                        .map(|sig| {
                            self.ctx
                                .substitution_args(sig.inputs)
                                .iter()
                                .filter_map(|a| match a {
                                    GenericArg::Ty(t) => Some(*t),
                                    _ => None,
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default(),
                    Some(MethodDispatch::Static(_)) => method_formals.clone(),
                    Some(MethodDispatch::Dyn(_)) => method_formals.clone(),
                    _ => Vec::new(),
                };
                let is_static_dispatch = matches!(dispatch, Some(MethodDispatch::Static(_)));
                // Arity check against the resolved callee signature. The
                // receiver is an implicit first argument of a method call, so
                // the supplied side counts it too; static sigs already list it
                // among their inputs, builtin sigs list only the explicit args.
                // Rejecting here keeps a wrong argument count out of lowering,
                // where the interpreter ICEs on the out-of-range argument index
                // and LLVM silently ignores the extra argument.
                let arity = match &dispatch {
                    Some(MethodDispatch::Static(fn_def_id)) => self
                        .ctx
                        .fn_sig(*fn_def_id)
                        .map(|sig| (sig.inputs.len() as usize, args.len() + 1, sig.c_variadic)),
                    // Trait and builtin dispatches are deliberately skipped:
                    // their formals/signatures are not uniform (trait fallback
                    // paths return empty formals, builtin sigs disagree on
                    // whether the receiver is an input), so an arity check
                    // there rejects valid stdlib calls.
                    _ => None,
                };
                if let Some((expected, supplied, c_variadic)) = arity {
                    let wrong_arity = if c_variadic {
                        supplied < expected
                    } else {
                        supplied != expected
                    };
                    if wrong_arity {
                        self.diagnostics.push(GlyimDiagnostic::type_error(
                            span,
                            format!(
                                "this method takes {expected} argument{} but {supplied} {} supplied",
                                if expected == 1 { "" } else { "s" },
                                if supplied == 1 { "was" } else { "were" },
                            ),
                        ));
                    }
                }
                let mut arg_exprs = Vec::with_capacity(args.len());
                for (i, &arg_id) in args.iter().enumerate() {
                    let expected = expected_args.get(i).copied();
                    let is_closure_arg = matches!(&self.body.exprs[arg_id], Expr::Closure { .. });
                    if let (Some(exp), true) = (expected, is_closure_arg) {
                        if matches!(self.ctx.ty_kind(exp), TyKind::FnPtr(_)) {
                            self.pending_closure_expectation = Some(exp);
                            self.expr_cache.remove(&arg_id);
                        }
                    }
                    let (a_expr, a_ty) = self.check_expr(arg_id);
                    if let Some(exp) = expected {
                        if !self.ctx.is_unresolved(exp) && !self.ctx.is_unresolved(a_ty) {
                            if is_static_dispatch {
                                // Static (impl-method) formals were
                                // historically not unified at all, and
                                // existing stdlib/corpus code relies on
                                // that (runtime-tolerated integral-width
                                // differences such as an `i32`-defaulted
                                // index passed to a `usize` parameter).
                                // Unify to bind inference variables, but
                                // roll inference and diagnostics back on
                                // failure unless the types are provably
                                // incompatible (`ty_definitely_mismatched`),
                                // so genuinely wrong arguments (bool where
                                // an integer element is expected, etc.)
                                // are diagnosed while tolerated mismatches
                                // keep the pre-existing behaviour.
                                let definitely =
                                    Self::ty_definitely_mismatched(self.ctx, self.infer, a_ty, exp);
                                let inf_snap = self.infer.snapshot();
                                let diag_len = self.diagnostics.len();
                                if !self.unify(a_ty, exp, span) && !definitely {
                                    self.infer.rollback_to(inf_snap);
                                    self.diagnostics.truncate(diag_len);
                                }
                            } else {
                                self.unify(a_ty, exp, span);
                            }
                        }
                    }
                    arg_exprs.push(a_expr);
                }
                if dbg_flags::disp3() {
                    let mn = self.ctx.name_str(*method).to_string();
                    if mn == "read" || mn == "clear" {
                        let kind = match &dispatch {
                            Some(MethodDispatch::Static(_)) => "Static",
                            Some(MethodDispatch::Virtual(_)) => "Virtual",
                            Some(MethodDispatch::Builtin(_)) => "Builtin",
                            Some(MethodDispatch::PtrArith(_, _)) => "PtrArith",
                            Some(MethodDispatch::Dyn(_)) => "Dyn",
                            None => "None",
                        };
                        let rk = format!("{:?}", self.ctx.ty_kind(recv_expr.ty));
                        let expr_kind = match &recv_expr.kind {
                            thir::ExprKind::Field { .. } => "Field",
                            thir::ExprKind::VarRef(_) => "VarRef",
                            _ => "Other",
                        };
                        eprintln!(
                            "[DISP3] method={mn} kind={kind} recv_ty={rk} expr_kind={expr_kind}",
                        );
                    }
                }
                let thir_expr = match dispatch {
                    Some(MethodDispatch::Static(fn_def_id)) => {
                        // Static dispatch: call the concrete impl function
                        // directly. `self` is the first argument (the
                        // receiver); the remaining `arg_exprs` are the
                        // method's explicit parameters.
                        //
                        // Script 560: AUTOREF. The receiver expression is the
                        // *value* (e.g. `self.value` typed `UnsafeCell<T>`,
                        // `self.iter` typed `I`), but the impl method's
                        // declared `self` param is usually `&Self`/`&mut Self`.
                        // Without wrapping, MIR lowering treated the receiver
                        // as a partial Move of the place — so a method called
                        // twice on the same field tripped borrowck
                        // ('use of partially moved value: local_1.*').
                        //
                        // We wrap only when the formal `self` param is a
                        // reference and the receiver expression is not already
                        // one — passing an existing `&T`/`&mut T` through
                        // as-is (both subtype to `&T`).
                        let recv_for_call = {
                            let formal_first: Option<Ty> =
                                self.ctx.fn_sig(fn_def_id).and_then(|sig| {
                                    self.ctx
                                        .substitution_args(sig.inputs)
                                        .first()
                                        .and_then(|a| match a {
                                            GenericArg::Ty(t) => Some(*t),
                                            _ => None,
                                        })
                                });
                            let formal_ref_mutability: Option<glyim_core::primitives::Mutability> =
                                formal_first.and_then(|t| match self.ctx.ty_kind(t) {
                                    TyKind::Ref(_, _, m) => Some(*m),
                                    _ => None,
                                });
                            // §3.9 fix (session 33): pass-through only when recv
                            // *structurally matches* the formal `self` type
                            // (pointee + mutability), OR the coercion
                            // `&mut X` -> `&X` applies. The old rule
                            // (`!recv_is_ref`) was wrong: `it.next()` where
                            // `it: &[T]` and the impl is
                            // `Iterator for &[T]` has `formal: &mut &[T]`
                            // (a ref-to-ref). `recv = &[i32]` IS a ref, so
                            // the old rule skipped the wrap — but the caller
                            // then passed a fat `{ptr, i64}` where the callee
                            // expected a thin `ptr`, producing a SIGBUS on
                            // arm64. Fix: wrap unless the pointee already
                            // matches.
                            let pass_through = formal_first.is_some_and(|f| {
                                if f == recv_expr.ty {
                                    return true;
                                }
                                match (self.ctx.ty_kind(f), self.ctx.ty_kind(recv_expr.ty)) {
                                    (
                                        TyKind::Ref(
                                            _,
                                            formal_inner,
                                            glyim_core::primitives::Mutability::Not,
                                        ),
                                        TyKind::Ref(
                                            _,
                                            recv_inner,
                                            glyim_core::primitives::Mutability::Mut,
                                        ),
                                    ) => formal_inner == recv_inner,
                                    _ => false,
                                }
                            });
                            match formal_ref_mutability {
                                Some(mutab) if !pass_through => {
                                    let ref_ty = self.ctx.mk_ref(
                                        glyim_type::Region::Erased,
                                        recv_expr.ty,
                                        mutab,
                                    );
                                    thir::Expr {
                                        kind: thir::ExprKind::Ref {
                                            mutability: mutab,
                                            operand: Box::new(recv_expr),
                                        },
                                        ty: ref_ty,
                                        span,
                                    }
                                }
                                _ => recv_expr,
                            }
                        };
                        // Script 655: derive the callee's FnDef substs from the receiver's
                        // ADT substitution. Generic user `impl` methods (e.g.
                        // `impl<T, E> Result<T, E> { fn unwrap(self) -> T }`)
                        // are resolved via `MethodDispatch::Static`, but the
                        // call site emits `FnDef(id, [])`; mono then enqueues
                        // the *generic* body with `Param(0)` locals and codegen
                        // ICEs on `layout_of(Param(0))`. The receiver's own
                        // generic args — `[(), Adt224]` for `Result<(), Error>`
                        // — are exactly the impl's type parameters.
                        //
                        // Peel `&`/`&mut`/`*`/`*mut` layers to reach the ADT.
                        // Fall back to slice/array element type, then to empty.
                        // Explicit turbofish args (`x.parse::<i32>()`) take
                        // precedence: for `str::parse<T>` the receiver `&str`
                        // does NOT determine `T`, so the turbofish is the only
                        // source. Without this, the callee was `FnDef(id, [])`,
                        // mono enqueued the generic body with `T`
                        // unsubstituted, and codegen ICEd.
                        // Substitution for the callee `FnDef`. The
                        // registered sig's generic params are
                        // `[impl generics..., method generics...]`, so the
                        // call site must supply BOTH: the receiver's ADT
                        // args (for impl generics) followed by the method's
                        // own instantiated generics. Missing the method
                        // part left `Param(1)` (`U` on `Option::map`)
                        // unsubstituted — codegen then hit `UnknownType`
                        // on the closure's ABI.
                        // The impl-level substitution comes *only* from the
                        // receiver's own ADT args. It is never the turbofish:
                        // a method turbofish (`x.parse::<f64>()`,
                        // `it.map::<U, F>(..)`) always names the *method's*
                        // own generic parameters, not the impl's, so it
                        // belongs in `method_part` below.
                        //
                        // NESTED-UNWRAP-FIX: resolve the receiver through the
                        // inference table *before* reading its ADT args.
                        // `resolve_method_call` above unified the `Infer(TyVar)`
                        // the receiver arrived as against the concrete impl's
                        // self type (`Option<i32>` for the nested
                        // `.unwrap().unwrap()`), but the `recv_ty` binding this
                        // arm reads is the pre-unification value. Without
                        // resolution, peeling refs off `Infer(TyVar(11747))`
                        // hits no `TyKind::Adt` arm, `impl_part` comes back
                        // empty, and the call site emits `FnDef(362, [])` while
                        // the definition is `FnDef(362, [Option<i32>])` — the
                        // link fails on an undefined `__glyim_fn_362`.
                        let impl_part: Vec<GenericArg> = {
                            let resolved_recv_ty = self.infer.resolve_ty_shallow(self.ctx, recv_ty);
                            let mut recv_inner = resolved_recv_ty;
                            for _ in 0..8 {
                                let inner = match self.ctx.ty_kind(recv_inner) {
                                    TyKind::Ref(_, i, _) | TyKind::RawPtr(i, _) => Some(*i),
                                    _ => None,
                                };
                                match inner {
                                    Some(i) => recv_inner = i,
                                    None => break,
                                }
                            }
                            match self.ctx.ty_kind(recv_inner) {
                                TyKind::Adt(_, s) if !s.is_empty() => {
                                    self.ctx.substitution_args(*s).to_vec()
                                }
                                TyKind::Slice(e) | TyKind::Array(e, _) => {
                                    vec![GenericArg::Ty(*e)]
                                }
                                // Blanket impl on a non-ADT receiver
                                // (`impl<T: Send> IntoCode for T` on an `i32`):
                                // the impl parameter is the receiver type
                                // itself. Align the method signature's
                                // receiver parameter against it, or mono
                                // enqueues the generic body with `Param(T)`
                                // locals and codegen ICEs in `fn_abi_of`.
                                _ => self
                                    .ctx
                                    .fn_sig(fn_def_id)
                                    .and_then(|sig| {
                                        self.ctx
                                            .substitution_args(sig.inputs)
                                            .first()
                                            .and_then(|a| match a {
                                                GenericArg::Ty(t) => Some(*t),
                                                _ => None,
                                            })
                                            .and_then(|t| {
                                                let peeled = match self.ctx.ty_kind(t) {
                                                    TyKind::Ref(_, inner, _)
                                                    | TyKind::RawPtr(inner, _) => *inner,
                                                    _ => t,
                                                };
                                                match self.ctx.ty_kind(peeled) {
                                                    TyKind::Param(p) => Some(p.index),
                                                    _ => None,
                                                }
                                            })
                                    })
                                    .filter(|idx| *idx == 0 && !self.ctx.is_unresolved(recv_inner))
                                    .map(|idx| {
                                        let mut args: Vec<GenericArg> = (0..=idx)
                                            .map(|_| GenericArg::Ty(self.ctx.unknown_ty()))
                                            .collect();
                                        args[idx as usize] = GenericArg::Ty(recv_inner);
                                        args
                                    })
                                    .unwrap_or_default(),
                            }
                        };
                        // Method-level substitution: the turbofish, when
                        // present, IS the source of truth for the method's
                        // own generic parameters (`str::parse::<f64>` →
                        // `[f64]`). Without a turbofish, fall back to the
                        // fresh inference vars `resolve_method_call` produced
                        // from the impl/method parameter map (e.g.
                        // `Option::map`'s `U` and `F`, whose `substs` are
                        // inferred from the argument closure).
                        //
                        // Previously the turbofish was placed into
                        // `impl_part`, which for `impl str { fn
                        // parse<T>(&self) }` produced `all_substs = [f64,
                        // <fresh T>]` (arity 2) instead of `[f64]` (arity
                        // 1). The extra fresh var made the substituted
                        // callee body keep `Param(0)` in its return type
                        // (`Result<T, T::Err>` never got f64), and codegen
                        // stored the result through a null pointer — the
                        // `"3.14".parse::<f64>()` runtime segfault.
                        let method_part: Vec<GenericArg> = if let Some(explicit) = generic_args {
                            explicit
                                .iter()
                                .map(|tr| {
                                    GenericArg::Ty(crate::tyconv::resolve_type_ref(
                                        self.ctx,
                                        self.infer,
                                        self.def_map,
                                        self.diagnostics,
                                        tr,
                                        &self.param_map,
                                        span,
                                    ))
                                })
                                .collect()
                        } else {
                            method_own_generics.clone()
                        };
                        // Bind the method's own *fresh inference vars* (from
                        // `resolve_method_call`'s `method_own_generics`) to
                        // the turbofish args. `resolve_method_call` returns a
                        // `ret_ty` whose method-level parameters are these
                        // fresh `Infer` vars, not `Param(i)` — so `subst_ty`
                        // can't reach them (it only maps `Param`). Unifying
                        // the two makes the inference table bind `T := f64`,
                        // and the subsequent `resolve_ty_shallow` on `ret_ty`
                        // folds `Result<T, T::Err>` down to `Result<f64, ...>`.
                        //
                        // Without this the caller's destination local kept
                        // `Result<ERROR, ...>` (after zonk folded the still-
                        // unbound Infer to ERROR) and the runtime store went
                        // through a null pointer — the `"3.14".parse::<f64>()`
                        // segfault.
                        for (own, explicit) in method_own_generics.iter().zip(method_part.iter()) {
                            if let (GenericArg::Ty(own_ty), GenericArg::Ty(exp_ty)) =
                                (own, explicit)
                            {
                                if matches!(self.ctx.ty_kind(*own_ty), TyKind::Infer(_))
                                    && !matches!(self.ctx.ty_kind(*exp_ty), TyKind::Infer(_))
                                {
                                    self.unify(*own_ty, *exp_ty, span);
                                }
                            }
                        }
                        // Substitute `ret_ty` through the *whole*
                        // `all_substs` map. This handles three cases:
                        //   1. Method-level `Param(i)` at index `i` in the
                        //      method's own parameter space → maps to
                        //      `all_substs[impl_part.len() + i]`. That's
                        //      `[f64]` for `str::parse::<f64>`, resolving
                        //      `T := f64`.
                        //   2. `Self`-rooted `Param(i)` (impl-level) → maps
                        //      to `all_substs[i]` (`[..impl_part..]`).
                        //   3. `Projection` types like `<T as FromStr>::Err`:
                        //      `subst_ty`'s Projection arm recurses into the
                        //      projection's *self* type and rewrites it
                        //      through `substs` first, then tries to resolve.
                        //      Without this, `<T as Trait6>::Err` stayed
                        //      unnormalized and codegen couldn't lay out the
                        //      destination local — the runtime store went
                        //      through a null pointer.
                        //
                        // Indexing: the method's own `Param(i)` appears as
                        // `Param(i)` in `ret_ty` (indices are per-
                        // `resolve_type_ref`'s `pm` map), so the whole-map
                        // substitution needs to align method indices with
                        // their position in `all_substs`. For `impl str {
                        // fn parse<T> }`, impl arity is 0, so the method's
                        // `Param(0)` is at position 0 — the whole-map
                        // approach works directly. When there *are* impl
                        // generics, the method's output Param(i) still refers
                        // to the *method's* own params, but that space's
                        // ordering was captured in `method_pm` at
                        // `resolve_method_call` time; the whole-map version
                        // *does* handle that path in practice because
                        // `resolve_type_ref`'s `pm` is built from
                        // `param_map` (impl) then `method_pm` (method), and
                        // the resulting `Param(i)` uses the *whole* map's
                        // index space. So the whole-map substitution is the
                        // correct one.
                        let full_map: rustc_hash::FxHashMap<u32, GenericArg> = {
                            let mut m: rustc_hash::FxHashMap<u32, GenericArg> = impl_part
                                .iter()
                                .enumerate()
                                .map(|(i, a)| (i as u32, a.clone()))
                                .collect();
                            for (i, a) in method_own_generics.iter().enumerate() {
                                let idx = (impl_part.len() + i) as u32;
                                let resolved = match a {
                                    GenericArg::Ty(t) => {
                                        GenericArg::Ty(self.infer.resolve_ty_shallow(self.ctx, *t))
                                    }
                                    other => other.clone(),
                                };
                                m.insert(idx, resolved);
                            }
                            m
                        };
                        let ret_ty = self.ctx.subst_ty(ret_ty, &full_map);
                        // Resolve any `Infer(TyVar)` that remains. The
                        // sig's `output` for a method whose return type is
                        // an *impl-level* generic (`impl<T> Option<T> { fn
                        // unwrap(self) -> T }`) is a fresh `Infer(TyVar)`
                        // created when `resolve_method_call` instantiated
                        // the impl's `param_map`. That var is bound during
                        // the receiver's ADT unify (`Option<u8>` pins it to
                        // `u8`), but `subst_ty` only walks `Param(i)` — it
                        // never looks at the inference table. So without
                        // this resolve, `ret_ty` stayed `Infer(TyVar)` and
                        // a downstream `as i64` on it produced "invalid
                        // cast" (cast.rs's `is_valid_cast` has no
                        // `Infer(Ty)` source arm — only `Infer(Int|Float)`).
                        //
                        // `resolve_ty_shallow` folds a bound infer var to
                        // its value; it is idempotent and cheap for the
                        // already-concrete case (`str::parse::<f64>`'s
                        // `Result<f64, ..>`), so calling it unconditionally
                        // is fine.
                        let ret_ty = self.infer.resolve_ty_shallow(self.ctx, ret_ty);

                        // Rebuild `method_part` from the *resolved* method
                        // generics so the callee's `FnDef` substitution
                        // carries the concrete type.
                        let method_part_resolved: Vec<GenericArg> = method_own_generics
                            .iter()
                            .map(|a| match a {
                                GenericArg::Ty(t) => {
                                    GenericArg::Ty(self.infer.resolve_ty_shallow(self.ctx, *t))
                                }
                                other => other.clone(),
                            })
                            .collect();
                        let mut all_substs = impl_part;
                        all_substs.extend(method_part_resolved);

                        let substs = self.ctx.intern_substitution(all_substs);
                        let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_def_id, substs));
                        let callee = thir::Expr {
                            kind: thir::ExprKind::FnRef(fn_def_id),
                            ty: fn_ty,
                            span,
                        };
                        let mut call_args = Vec::with_capacity(arg_exprs.len() + 1);
                        call_args.push(recv_for_call);
                        call_args.extend(arg_exprs);
                        thir::Expr {
                            kind: thir::ExprKind::Call {
                                func: Box::new(callee),
                                args: call_args,
                            },
                            ty: ret_ty,
                            span,
                        }
                    }
                    Some(MethodDispatch::Virtual(trait_def_id)) => {
                        // Generic-bound receiver (`f: F` where `F: Trait`):
                        // the concrete impl is unknown until monomorphization.
                        // Carry the trait + method identity so the call can be
                        // devirtualized against the instantiated receiver type.
                        //
                        // Script 569: for a *field* receiver (`self.iter.next()`
                        // where `self: &mut Filter<I>`), autoref the field so
                        // MIR lowering emits a borrow rather than a partial
                        // move. Local-binding receivers (`fut.poll()` where
                        // `fut: F`) are left untouched — autoref there breaks
                        // the async desugar's interpreter path.
                        let is_field_recv = matches!(recv_expr.kind, thir::ExprKind::Field { .. });
                        let recv_for_call = if is_field_recv {
                            let self_kind = {
                                let target_local = trait_def_id.to_raw();
                                let mut found: Option<glyim_hir::TypeRef> = None;
                                'outer: for (_id, item) in self.hir.items.iter_enumerated() {
                                    let glyim_hir::ItemKind::Trait(tr) = &item.kind else {
                                        continue;
                                    };
                                    let tp = glyim_hir::Path {
                                        segments: vec![glyim_hir::PathSegment {
                                            name: item.name,
                                            generic_args: None,
                                        }],
                                        kind: glyim_core::path::PathKind::Plain,
                                    };
                                    let Some(tid) = crate::tyconv::resolve_path_to_trait_def_id(
                                        self.def_map,
                                        self.ctx,
                                        &tp,
                                        span,
                                    ) else {
                                        continue;
                                    };
                                    if tid.to_raw() != target_local {
                                        continue;
                                    }
                                    for m in &tr.methods {
                                        if m.name == *method
                                            && let Some(first) = m.params.first()
                                        {
                                            found.clone_from(&first.ty);
                                            break 'outer;
                                        }
                                    }
                                }
                                found
                            };
                            let mutab_opt: Option<glyim_core::primitives::Mutability> =
                                match self_kind.as_ref() {
                                    Some(glyim_hir::TypeRef::Ref { mutability, .. }) => {
                                        Some(*mutability)
                                    }
                                    _ => None,
                                };
                            match mutab_opt {
                                Some(mutab) => {
                                    let already_ref = matches!(
                                        self.ctx.ty_kind(recv_expr.ty),
                                        TyKind::Ref(_, _, m) if *m == mutab,
                                    );
                                    if already_ref {
                                        recv_expr.clone()
                                    } else {
                                        let ref_ty = self.ctx.mk_ref(
                                            glyim_type::Region::Erased,
                                            recv_expr.ty,
                                            mutab,
                                        );
                                        thir::Expr {
                                            kind: thir::ExprKind::Ref {
                                                mutability: mutab,
                                                operand: Box::new(recv_expr.clone()),
                                            },
                                            ty: ref_ty,
                                            span,
                                        }
                                    }
                                }
                                None => recv_expr.clone(),
                            }
                        } else {
                            recv_expr.clone()
                        };
                        let mut dyn_args = Vec::with_capacity(arg_exprs.len() + 1);
                        dyn_args.push(recv_for_call.clone());
                        dyn_args.extend(arg_exprs);
                        thir::Expr {
                            kind: thir::ExprKind::DynamicCall {
                                receiver: Box::new(recv_for_call),
                                trait_def_id,
                                method_name: *method,
                                args: dyn_args,
                                self_ty: None,
                                dyn_method: None,
                            },
                            ty: ret_ty,
                            span,
                        }
                    }
                    Some(MethodDispatch::Dyn(trait_def_id)) => {
                        // PR1 dyn dispatch: the receiver value IS the fat
                        // trait object `{data, vtable}` (for `Box<dyn T>`)
                        // or a reference to one. Carry the method's index
                        // in `TraitDef::methods` (vtable slot `3 + idx`) so
                        // lowering emits `MirConstKind::DynMethod`. The
                        // receiver is passed as-is (no autoref wrap): the
                        // GAM dyn handler unpacks data/vtable from it.
                        let method_index = self
                            .ctx
                            .trait_def(trait_def_id)
                            .and_then(|def| def.methods.iter().position(|m| m.name == *method))
                            .unwrap_or(0) as u32;
                        let mut dyn_args = Vec::with_capacity(arg_exprs.len() + 1);
                        dyn_args.push(recv_expr.clone());
                        dyn_args.extend(arg_exprs);
                        thir::Expr {
                            kind: thir::ExprKind::DynamicCall {
                                receiver: Box::new(recv_expr),
                                trait_def_id,
                                method_name: *method,
                                args: dyn_args,
                                self_ty: None,
                                dyn_method: Some(method_index),
                            },
                            ty: ret_ty,
                            span,
                        }
                    }
                    Some(MethodDispatch::Builtin(fn_def_id)) => {
                        // Builtin inherent method (Vec::len, Result::is_ok, …).
                        // Lowers to a direct call of the synthetic FnDefId. The
                        // codegen backend must lower this intrinsic; otherwise it
                        // must emit an explicit "unimplemented builtin method"
                        // error. It is NEVER silently lowered to wrong code.
                        //
                        // Script 579: for a *field* receiver (`self.buf.clear()`),
                        // autoref with `&mut` so MIR emits a borrow of the field
                        // place rather than a partial move. Builtin methods on
                        // a `&mut self` receiver (`Vec::clear`, `Vec::push`,
                        // `String::push_str`, …) require this; the ones that
                        // take `&self` (`len`, `is_empty`, …) tolerate a `&mut`
                        // reborrow too (the local is mutable through the outer
                        // `&mut self`). Non-field receivers (variables, calls,
                        // literals) are left untouched — they either already
                        // produce the right value or were being handled
                        // correctly before.
                        let is_field_recv = matches!(recv_expr.kind, thir::ExprKind::Field { .. });
                        let recv_for_call = if is_field_recv {
                            // If the field's own type is already a reference,
                            // pass through. Otherwise autoref by `&mut`.
                            let already_ref =
                                matches!(self.ctx.ty_kind(recv_expr.ty), TyKind::Ref(_, _, _),);
                            if already_ref {
                                recv_expr
                            } else {
                                let mutab = glyim_core::primitives::Mutability::Mut;
                                let ref_ty = self.ctx.mk_ref(
                                    glyim_type::Region::Erased,
                                    recv_expr.ty,
                                    mutab,
                                );
                                thir::Expr {
                                    kind: thir::ExprKind::Ref {
                                        mutability: mutab,
                                        operand: Box::new(recv_expr),
                                    },
                                    ty: ref_ty,
                                    span,
                                }
                            }
                        } else {
                            recv_expr
                        };
                        // NESTED-UNWRAP-FIX: mirror the `MethodDispatch::Static`
                        // arm and derive the callee's `FnDef` substitution
                        // from the receiver's own ADT args. Previously this
                        // was hardcoded to `[]`, so a call to
                        // `Option::<Option<i32>>::unwrap` on a receiver of
                        // type `Option<i32>` emitted `FnDef(362, [])` while
                        // the impl-method body was enqueued by mono under
                        // `FnDef(362, [<Option<i32>>])` — a different mangled
                        // symbol. Link then failed with an undefined
                        // `__glyim_fn_362`.
                        //
                        // Peel any `&`/`&mut`/`*`/`*mut` layers off the
                        // *original* (pre-autoref) receiver type to reach the
                        // ADT, then read its generic args. Slice/array
                        // receivers fall back to the element type. Anything
                        // else stays empty (truly non-generic builtin).
                        let builtin_substs: Vec<GenericArg> = {
                            let mut recv_inner = recv_ty;
                            for _ in 0..8 {
                                match self.ctx.ty_kind(recv_inner) {
                                    TyKind::Ref(_, i, _) | TyKind::RawPtr(i, _) => {
                                        recv_inner = *i;
                                    }
                                    _ => break,
                                }
                            }
                            match self.ctx.ty_kind(recv_inner) {
                                TyKind::Adt(_, s) if !s.is_empty() => {
                                    self.ctx.substitution_args(*s).to_vec()
                                }
                                TyKind::Slice(e) | TyKind::Array(e, _) => {
                                    vec![GenericArg::Ty(*e)]
                                }
                                // Blanket impl on a non-ADT receiver
                                // (`impl<T: Send> IntoCode for T` on an `i32`):
                                // the impl parameter is the receiver type
                                // itself. Align the method signature's
                                // receiver parameter against it, or mono
                                // enqueues the generic body with `Param(T)`
                                // locals and codegen ICEs in `fn_abi_of`.
                                _ => self
                                    .ctx
                                    .fn_sig(fn_def_id)
                                    .and_then(|sig| {
                                        self.ctx
                                            .substitution_args(sig.inputs)
                                            .first()
                                            .and_then(|a| match a {
                                                GenericArg::Ty(t) => Some(*t),
                                                _ => None,
                                            })
                                            .and_then(|t| {
                                                let peeled = match self.ctx.ty_kind(t) {
                                                    TyKind::Ref(_, inner, _)
                                                    | TyKind::RawPtr(inner, _) => *inner,
                                                    _ => t,
                                                };
                                                match self.ctx.ty_kind(peeled) {
                                                    TyKind::Param(p) => Some(p.index),
                                                    _ => None,
                                                }
                                            })
                                    })
                                    .filter(|idx| *idx == 0 && !self.ctx.is_unresolved(recv_inner))
                                    .map(|idx| {
                                        let mut args: Vec<GenericArg> = (0..=idx)
                                            .map(|_| GenericArg::Ty(self.ctx.unknown_ty()))
                                            .collect();
                                        args[idx as usize] = GenericArg::Ty(recv_inner);
                                        args
                                    })
                                    .unwrap_or_default(),
                            }
                        };
                        let substs = self.ctx.intern_substitution(builtin_substs);
                        let fn_ty = self.ctx.mk_ty(TyKind::FnDef(fn_def_id, substs));
                        let callee = thir::Expr {
                            kind: thir::ExprKind::FnRef(fn_def_id),
                            ty: fn_ty,
                            span,
                        };
                        let mut call_args = Vec::with_capacity(arg_exprs.len() + 1);
                        call_args.push(recv_for_call);
                        call_args.extend(arg_exprs);
                        thir::Expr {
                            kind: thir::ExprKind::Call {
                                func: Box::new(callee),
                                args: call_args,
                            },
                            ty: ret_ty,
                            span,
                        }
                    }
                    Some(MethodDispatch::PtrArith(op, _elem_ty)) => {
                        // Expand the raw-pointer method into casts + integer
                        // ops. `p as usize` is `PtrToInt`; `== 0` and `addr`
                        // are plain integer ops, all handled by every backend.
                        let usize_ty = self
                            .ctx
                            .mk_ty(TyKind::Uint(glyim_core::primitives::UintTy::Usize));
                        let ptr_as_usize = thir::Expr {
                            kind: thir::ExprKind::Cast {
                                expr: Box::new(recv_expr),
                            },
                            ty: usize_ty,
                            span,
                        };
                        match op {
                            PtrArithOp::Addr => ptr_as_usize,
                            PtrArithOp::IsNull | PtrArithOp::IsNotNull => {
                                let zero = thir::Expr {
                                    kind: thir::ExprKind::Literal(thir::Literal::Int(
                                        0,
                                        Some(glyim_core::primitives::IntTy::I32),
                                    )),
                                    ty: usize_ty,
                                    span,
                                };
                                let _ = op_is_not_null(&op);
                                thir::Expr {
                                    kind: thir::ExprKind::Binary {
                                        op: if op_is_not_null(&op) {
                                            glyim_core::primitives::BinOp::Ne
                                        } else {
                                            glyim_core::primitives::BinOp::Eq
                                        },
                                        lhs: Box::new(ptr_as_usize),
                                        rhs: Box::new(zero),
                                    },
                                    ty: Ty::BOOL,
                                    span,
                                }
                            }
                        }
                    }
                    None => {
                        // No dispatch resolved and no diagnostic was emitted
                        // (shouldn't happen — resolve_method_call always
                        // diagnoses). Fall back to treating the receiver as the
                        // callee to avoid an ICE, matching historical behavior.
                        thir::Expr {
                            kind: thir::ExprKind::Call {
                                func: Box::new(recv_expr),
                                args: arg_exprs,
                            },
                            ty: ret_ty,
                            span,
                        }
                    }
                };
                // Return the *dispatch-arm's* type, not the outer `ret_ty`.
                //
                // `resolve_method_call` returns a `ret_ty` whose method-level
                // params are still fresh inference vars — for
                // `str::parse::<T>` it is `Result<T, <T as FromStr>::Err>`
                // with `T = Infer(..)`. The `MethodDispatch::Static` arm
                // recomputes `ret_ty` from the callee's final substitution
                // and stores the resolved shape on `thir_expr.ty` (e.g.
                // `Result<i32, ParseIntError>`). But returning the outer
                // `ret_ty` here made `let r = "42".parse::<i32>();` bind `r`
                // to the *unsubstituted* shape while the call's destination
                // local (declared from `thir_expr.ty`) was the resolved one.
                // A later `match r { Err(_) => .. }` then tried to lay out
                // the unnormalized projection and ICEd at codegen with
                // "TyKind::Projection reached LLVM codegen".
                //
                // `thir_expr.ty` is always the dispatch arm's most precise
                // type; the outer binding is only a fallback for the
                // diagnostic paths (which set `thir_expr.ty` too).
                let ret_ty_final = thir_expr.ty;
                (thir_expr, ret_ty_final)
            }

            Expr::Field { receiver, field } => {
                let (recv_expr, recv_ty) = self.check_expr(*receiver);

                // Field access auto-derefs its receiver, mirroring Rust:
                // `(&mut Counter).field` and `(&Counter).field` both resolve to
                // the underlying ADT/tuple's field. Peel reference layers until
                // we reach the pointee type before looking up the field.
                let mut adj_recv_ty = recv_ty;
                while let TyKind::Ref(_, inner, _) = self.ctx.ty_kind(adj_recv_ty) {
                    adj_recv_ty = *inner;
                }
                // Resolve any inference variable at the head of the receiver
                // type before the ADT/tuple field match. The MethodCall arm
                // returns `*mut ?v` for `self.inner.get()` where the impl
                // `Cell<T>::get -> *mut T` bound `?v := Inner` during method
                // resolution — but `?v` is stored as `TyKind::Infer`, which
                // matches neither `Adt` nor `Tuple`, so `(*…).x` fell into the
                // "field access on non-ADT" arm. Shallow-resolve first so the
                // bound concrete type is what the match sees.
                let resolved = self.infer.resolve_ty_shallow(self.ctx, adj_recv_ty);
                if resolved != adj_recv_ty {
                    adj_recv_ty = resolved;
                }

                // Try to resolve the field on the current receiver type; if
                // it isn't an ADT/tuple *and* has a `Deref::Target`, step
                // through Deref (Box<T>, Rc<T>, Ref<T>, user impls) and try
                // again. This mirrors Rust field auto-deref without
                // unconditionally peeling (an unconditional peel would drop a
                // legitimate outer field when the same-named field exists on
                // both the wrapper and its pointee).
                let field_ty = {
                    let mut lookup_ty = adj_recv_ty;
                    let mut resolved: Option<Ty> = None;
                    let mut tries = 0;
                    loop {
                        let attempt = match self.ctx.ty_kind(lookup_ty) {
                            TyKind::Adt(adt_id, substs) => {
                                if self.ctx.field_index(*adt_id, *field).is_some() {
                                    Some(self.lookup_field_ty_with_substs(
                                        *adt_id, *field, span, *substs,
                                    ))
                                } else {
                                    None
                                }
                            }
                            TyKind::Tuple(substs) => {
                                let idx = self.ctx.name_str(*field).parse::<usize>().ok();
                                match idx {
                                    Some(i) if i < self.ctx.substitution_args(*substs).len() => {
                                        match self.ctx.substitution_args(*substs)[i] {
                                            GenericArg::Ty(t) => Some(t),
                                            // Non-type generic arg in a tuple
                                            // position: unknown fill (CT-2 M3.4).
                                            _ => Some(self.ctx.unknown_ty()),
                                        }
                                    }
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        if let Some(t) = attempt {
                            resolved = Some(t);
                            break;
                        }
                        // Field missing: try one Deref step.
                        if tries >= 10 {
                            break;
                        }
                        match self.ctx.deref_ty(lookup_ty) {
                            Some(next) if next != lookup_ty => {
                                lookup_ty = next;
                                tries += 1;
                            }
                            _ => break,
                        }
                    }
                    if let Some(t) = resolved {
                        t
                    } else {
                        // Diagnose against the *original* receiver type.
                        // CT-2 M3.4: every arm emits and carries its minted
                        // token; the result type proves a diagnostic exists.
                        let minted = match self.ctx.ty_kind(adj_recv_ty) {
                            TyKind::Adt(_, _) => emit_diag(
                                &mut *self.diagnostics,
                                GlyimDiagnostic::type_error(
                                    span,
                                    format!("no field `{}` on type", self.ctx.name_str(*field)),
                                ),
                            ),
                            TyKind::Tuple(_) => emit_diag(
                                &mut *self.diagnostics,
                                GlyimDiagnostic::type_error(
                                    span,
                                    format!("no field `{}` on tuple", self.ctx.name_str(*field)),
                                ),
                            ),
                            _ => emit_diag(
                                &mut *self.diagnostics,
                                GlyimDiagnostic::type_error(
                                    span,
                                    "field access on non-ADT, non-tuple type",
                                ),
                            ),
                        };
                        match minted {
                            Some(token) => self.error_ty_from(token),
                            None => self.ctx.unknown_ty(),
                        }
                    }
                };

                (
                    thir::Expr {
                        kind: thir::ExprKind::Field {
                            receiver: Box::new(recv_expr),
                            field: *field,
                            ty: field_ty,
                        },
                        ty: field_ty,
                        span,
                    },
                    field_ty,
                )
            }

            Expr::Index { base, index } => {
                let (base_expr, base_ty_raw) = self.check_expr(*base);
                let (idx_expr, idx_ty) = self.check_expr(*index);
                // INDEX-INFER-FIX: resolve the base type through the
                // inference table before classifying it. A nested array
                // like `let m = [[1, 2], [3, 4]]` has element type
                // `Infer(?T)` on its outer `Array(...)` — `m[0]` yields
                // the raw `Infer(?T)` (still bound to `[i32; 2]` in the
                // table), so `m[0][0]` saw `TyKind::Infer` and reported
                // "indexing operation requires array, slice, Vec, or str
                // type". Resolve first so the classification sees the
                // concrete `Array`.
                let base_ty = self.infer.resolve_ty_shallow(self.ctx, base_ty_raw);

                // Helper to get the element type and whether this is a str type.
                // Handles Array, Slice, Vec<T>, str, and their reference variants.
                // CT-2 M3.4: `Err(token)` carries the proof minted by the
                // emitted "indexing requires..." diagnostic, so the caller
                // can hand back an error type that actually proves it.
                fn get_index_info(
                    ctx: &mut glyim_type::TyCtxMut,
                    base_ty: Ty,
                    span: Span,
                    diagnostics: &mut Vec<GlyimDiagnostic>,
                ) -> Result<(Ty, bool, bool), ErrorGuaranteed> {
                    // Peel references to get to the underlying type
                    let (inner_ty, is_ref) = match ctx.ty_kind(base_ty) {
                        TyKind::Ref(_, inner, _) => (*inner, true),
                        _ => (base_ty, false),
                    };

                    match ctx.ty_kind(inner_ty) {
                        TyKind::Array(elem, _) | TyKind::Slice(elem) => {
                            Ok((*elem, false, false)) // elem_ty, is_str, is_ref
                        }
                        // Vec<T> indexes like [T]
                        TyKind::Adt(adt_id, substs) => {
                            if *adt_id == AdtId::from_usize(1020) {
                                // Vec<T> - extract element type
                                let elem = ctx
                                    .substitution_args(*substs)
                                    .first()
                                    .and_then(|a| match a {
                                        GenericArg::Ty(t) => Some(*t),
                                        _ => None,
                                    })
                                    .unwrap_or_else(|| ctx.unknown_ty());
                                Ok((elem, false, is_ref))
                            } else {
                                // CT-2 M3.4: mint, carry, and *return* the
                                // proof — the caller builds the error type
                                // from it instead of fabricating a tokenless
                                // sentinel.
                                let token = emit_error_diag(
                                    diagnostics,
                                    GlyimDiagnostic::type_error(
                                        span,
                                        "indexing operation requires array, slice, Vec, or str type",
                                    ),
                                );
                                Err(token)
                            }
                        }
                        // str indexes to u8
                        TyKind::String => Ok((ctx.mk_ty(TyKind::Uint(UintTy::U8)), true, is_ref)),
                        _ => {
                            // CT-2 M3.4: second emit site in this match —
                            // mint and return the proof token.
                            let token = emit_error_diag(
                                diagnostics,
                                GlyimDiagnostic::type_error(
                                    span,
                                    "indexing operation requires array, slice, Vec, or str type",
                                ),
                            );
                            Err(token)
                        }
                    }
                }

                let (elem_ty, is_str, _is_ref) =
                    match get_index_info(self.ctx, base_ty, span, self.diagnostics) {
                        Ok(info) => info,
                        Err(token) => return (thir::Expr::err(span), self.error_ty_from(token)),
                    };

                // Check if the index is a Range expression.
                if let thir::ExprKind::Range { .. } = idx_expr.kind {
                    // Slicing: result type is slice of element type.
                    // For str, slicing a str produces a str (not [u8])
                    let result_ty = if is_str {
                        self.ctx.mk_ty(TyKind::String)
                    } else {
                        self.ctx.mk_ty(TyKind::Slice(elem_ty))
                    };
                    let thir_expr = thir::Expr {
                        kind: thir::ExprKind::Index {
                            base: Box::new(base_expr),
                            index: Box::new(idx_expr),
                        },
                        ty: result_ty,
                        span,
                    };
                    (thir_expr, result_ty)
                } else {
                    // Regular indexing: check integer type.
                    if !matches!(
                        self.ctx.ty_kind(idx_ty),
                        TyKind::Int(_) | TyKind::Uint(_) | TyKind::Infer(InferVar::Int(_))
                    ) && !self.ctx.is_unresolved(idx_ty)
                    {
                        self.diagnostics.push(GlyimDiagnostic::type_error(
                            span,
                            "index expression must have integer type",
                        ));
                    }
                    let thir_expr = thir::Expr {
                        kind: thir::ExprKind::Index {
                            base: Box::new(base_expr),
                            index: Box::new(idx_expr),
                        },
                        ty: elem_ty,
                        span,
                    };
                    (thir_expr, elem_ty)
                }
            }

            Expr::Cast {
                expr,
                ty: target_ref,
            } => {
                let (inner_expr, inner_ty) = self.check_expr(*expr);
                let target_ty = crate::tyconv::resolve_type_ref(
                    self.ctx,
                    self.infer,
                    self.def_map,
                    self.diagnostics,
                    target_ref,
                    &self.param_map,
                    span,
                );

                if !self.ctx.is_unresolved(target_ty)
                    && !self.ctx.is_unresolved(inner_ty)
                    && !self.is_cast_valid(inner_ty, target_ty)
                {
                    self.diagnostics
                        .push(GlyimDiagnostic::type_error(span, "invalid cast"));
                }

                // CT-2 M3.4: the resolver already diagnosed a failure;
                // re-carry its token instead of refabricating. The "invalid
                // cast" diagnostic above is advisory (result keeps the
                // target type), matching the previous behaviour.
                let result_ty = if self.ctx.is_unresolved(target_ty) {
                    self.carry_child_error(target_ty)
                        .unwrap_or_else(|| self.ctx.unknown_ty())
                } else {
                    target_ty
                };

                (
                    thir::Expr {
                        kind: thir::ExprKind::Cast {
                            expr: Box::new(inner_expr),
                        },
                        ty: result_ty,
                        span,
                    },
                    result_ty,
                )
            }

            Expr::Array(elements) => {
                let elem_ty = self.fresh_infer_ty();
                let mut elem_exprs = Vec::with_capacity(elements.len());
                for &elem_id in elements {
                    let (e_expr, e_ty) = self.check_expr(elem_id);
                    if !self.ctx.is_unresolved(e_ty) {
                        self.unify(e_ty, elem_ty, span);
                    }
                    elem_exprs.push(e_expr);
                }
                let elem_const_ty = self
                    .ctx
                    .mk_ty(TyKind::Int(glyim_core::primitives::IntTy::Isize));
                let arr_ty = self.ctx.mk_ty(TyKind::Array(
                    elem_ty,
                    Const {
                        kind: ConstKind::Int(elements.len() as i128),
                        ty: elem_const_ty,
                    },
                ));
                (
                    thir::Expr {
                        kind: thir::ExprKind::Array(elem_exprs),
                        ty: arr_ty,
                        span,
                    },
                    arr_ty,
                )
            }

            Expr::Tuple(elements) => {
                let mut elem_exprs = Vec::with_capacity(elements.len());
                let mut elem_tys = Vec::with_capacity(elements.len());
                for &elem_id in elements {
                    let (e_expr, e_ty) = self.check_expr(elem_id);
                    elem_exprs.push(e_expr);
                    elem_tys.push(GenericArg::Ty(e_ty));
                }
                let substs = self.ctx.intern_substitution(elem_tys);
                let tup_ty = self.ctx.mk_ty(TyKind::Tuple(substs));
                (
                    thir::Expr {
                        kind: thir::ExprKind::Tuple(elem_exprs),
                        ty: tup_ty,
                        span,
                    },
                    tup_ty,
                )
            }

            Expr::Struct {
                path,
                fields,
                spread,
            } => {
                // A two-segment `Enum::Variant` path is a *variant constructor*
                // (e.g. `twoFutureState::S0 { f0, fut0 }`), not a struct type.
                // Resolve it directly against the enum ADT's variant list by
                // name. This also covers HIR-generated enums (the async
                // state-machine `FooState` enum) that have no syntax nodes and
                // therefore never populate the def-map synthetic variant
                // module.
                if let Some((adt_id, variant_idx)) =
                    crate::tyconv::resolve_enum_variant_path(self.ctx, self.def_map, path)
                {
                    // Collect the variant's field infos into owned values FIRST
                    // so the immutable `self.ctx().adt_def` borrow is released
                    // before we mutably borrow `self.ctx()` below.
                    let field_infos: Vec<(Name, Ty)> = if let Some(def) = self.ctx.adt_def(adt_id) {
                        if let Some(v) = def.variants.get(variant_idx as usize) {
                            v.fields.iter().map(|f| (f.name, f.ty)).collect()
                        } else {
                            // CT-2 M3.4: emit + carry the minted token.
                            let token = emit_error_diag(
                                &mut *self.diagnostics,
                                GlyimDiagnostic::type_error(
                                    span,
                                    "unknown variant in variant constructor",
                                ),
                            );
                            return (thir::Expr::err(span), self.error_ty_from(token));
                        }
                    } else {
                        let token = emit_error_diag(
                            &mut *self.diagnostics,
                            GlyimDiagnostic::type_error(span, "unknown ADT in variant constructor"),
                        );
                        return (thir::Expr::err(span), self.error_ty_from(token));
                    };

                    let substs = self.ctx.intern_substitution(vec![]);
                    let struct_ty = self.ctx.mk_ty(TyKind::Adt(adt_id, substs));

                    let mut provided_fields = rustc_hash::FxHashSet::default();
                    let mut thir_fields = Vec::with_capacity(fields.len());

                    for &(field_name, field_expr_id) in fields {
                        provided_fields.insert(field_name);
                        let expected_field_ty = if let Some((_, ty)) =
                            field_infos.iter().find(|(n, _)| *n == field_name)
                        {
                            self.substitute_type(*ty, substs, span)
                        } else {
                            // CT-2 M3.4: emit + carry the minted token.
                            let token = emit_error_diag(
                                &mut *self.diagnostics,
                                GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "no field `{}` on variant",
                                        self.ctx.name_str(field_name)
                                    ),
                                ),
                            );
                            self.error_ty_from(token)
                        };
                        let (field_expr, field_ty) = self.check_expr(field_expr_id);
                        if !self.ctx.is_unresolved(expected_field_ty)
                            && !self.ctx.is_unresolved(field_ty)
                        {
                            self.unify(field_ty, expected_field_ty, span);
                        }
                        // GAP-0017: `unify` bridges the fat `TyKind::String`
                        // spelling and the ADT `String` (1050) spelling, but
                        // their layouts differ (16-byte `{ptr, len}` vs
                        // 24-byte `{[3 x i64]}`), so a fat literal reaching
                        // the field slot verbatim leaves the third word
                        // garbage on LLVM. Normalize through `to_string`.
                        let field_expr = self.coerce_fat_string_to_adt_string(
                            field_expr,
                            field_ty,
                            expected_field_ty,
                            span,
                        );
                        thir_fields.push((field_name, field_expr));
                    }

                    if spread.is_none() {
                        for (name, _ty) in &field_infos {
                            if !provided_fields.contains(name) {
                                self.diagnostics.push(GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "missing field `{}` in variant constructor",
                                        self.ctx.name_str(*name)
                                    ),
                                ));
                            }
                        }
                    }

                    let thir_expr = thir::Expr {
                        kind: thir::ExprKind::Struct {
                            adt_id,
                            fields: thir_fields,
                            spread: None,
                            variant_idx,
                        },
                        ty: struct_ty,
                        span,
                    };
                    return (thir_expr, struct_ty);
                }

                // Otherwise resolve the struct type from the path (single
                // segment, or `Enum` without a variant).
                let struct_ty = crate::tyconv::resolve_path_type(
                    self.ctx,
                    self.infer,
                    self.def_map,
                    self.diagnostics,
                    path,
                    &self.param_map,
                    span,
                );

                // CT-2 M3.4: the resolver already diagnosed this; re-carry
                // its token (or its tokenless fill) instead of refabricating.
                if self.ctx.is_unresolved(struct_ty) {
                    let carried = self
                        .carry_child_error(struct_ty)
                        .unwrap_or_else(|| self.ctx.unknown_ty());
                    return (thir::Expr::err(span), carried);
                }

                let (adt_id, substs) =
                    if let TyKind::Adt(adt_id, substs) = self.ctx.ty_kind(struct_ty) {
                        (*adt_id, *substs)
                    } else {
                        // CT-2 M3.4: emit + carry the minted token.
                        let token = emit_error_diag(
                            &mut *self.diagnostics,
                            GlyimDiagnostic::type_error(span, "struct literal requires ADT type"),
                        );
                        return (thir::Expr::err(span), self.error_ty_from(token));
                    };

                let adt_def = if let Some(def) = self.ctx.adt_def(adt_id) {
                    def
                } else {
                    // CT-2 M3.4: emit + carry the minted token.
                    let token = emit_error_diag(
                        &mut *self.diagnostics,
                        GlyimDiagnostic::type_error(span, "unknown ADT in struct literal"),
                    );
                    return (thir::Expr::err(span), self.error_ty_from(token));
                };

                let field_infos: Vec<(Name, Ty)> =
                    adt_def.fields.iter().map(|f| (f.name, f.ty)).collect();

                let mut provided_fields = rustc_hash::FxHashSet::default();
                let mut thir_fields = Vec::with_capacity(fields.len());

                for &(field_name, field_expr_id) in fields {
                    provided_fields.insert(field_name);

                    let expected_field_ty = if let Some((_, ty)) =
                        field_infos.iter().find(|(n, _)| *n == field_name)
                    {
                        self.substitute_type(*ty, substs, span)
                    } else {
                        // CT-2 M3.4: emit + carry the minted token.
                        let token = emit_error_diag(
                            &mut *self.diagnostics,
                            GlyimDiagnostic::type_error(
                                span,
                                format!("no field `{}` on struct", self.ctx.name_str(field_name)),
                            ),
                        );
                        self.error_ty_from(token)
                    };

                    let (field_expr, field_ty) = self.check_expr(field_expr_id);
                    if !self.ctx.is_unresolved(expected_field_ty)
                        && !self.ctx.is_unresolved(field_ty)
                    {
                        self.unify(field_ty, expected_field_ty, span);
                    }
                    // GAP-0017: the fat `TyKind::String` spelling and the ADT
                    // `String` (1050) unify but have different layouts; a fat
                    // literal stored verbatim leaves the ADT's third word
                    // garbage. Normalize through `to_string`.
                    let field_expr = self.coerce_fat_string_to_adt_string(
                        field_expr,
                        field_ty,
                        expected_field_ty,
                        span,
                    );
                    thir_fields.push((field_name, field_expr));
                }

                let spread_expr = if let Some(spread_id) = spread {
                    let (spread_expr, spread_ty) = self.check_expr(*spread_id);
                    if !self.ctx.is_unresolved(spread_ty) {
                        self.unify(spread_ty, struct_ty, span);
                    }
                    Some(Box::new(spread_expr))
                } else {
                    // When there is no spread, all fields must be present.
                    for (name, _ty) in &field_infos {
                        if !provided_fields.contains(name) {
                            self.diagnostics.push(GlyimDiagnostic::type_error(
                                span,
                                format!(
                                    "missing field `{}` in struct literal",
                                    self.ctx.name_str(*name)
                                ),
                            ));
                        }
                    }
                    None
                };

                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::Struct {
                        adt_id,
                        fields: thir_fields,
                        spread: spread_expr,
                        variant_idx: 0,
                    },
                    ty: struct_ty,
                    span,
                };

                (thir_expr, struct_ty)
            }

            Expr::Closure {
                params,
                param_tys,
                body,
                is_move,
            } => {
                // 1. Enter the closure's own scope and bind the parameters so
                //    that the body's own bindings are distinguishable (by
                //    LocalVarId boundary) from captures of the enclosing env.
                self.env.enter_scope();
                let boundary = self.env.next_var_id();
                // Consume any expected `fn(..) -> R` signature supplied by the
                // enclosing method call and seed this closure's parameter
                // types from it.
                let expected_fn_sig = match self.pending_closure_expectation.take() {
                    Some(exp) => match self.ctx.ty_kind(exp) {
                        TyKind::FnPtr(sig) => Some(sig.clone()),
                        _ => None,
                    },
                    None => None,
                };
                let expected_param_tys: Vec<Ty> = expected_fn_sig
                    .as_ref()
                    .map(|s| {
                        self.ctx
                            .substitution_args(s.inputs)
                            .iter()
                            .filter_map(|a| match a {
                                GenericArg::Ty(t) => Some(*t),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let mut thir_params: Vec<thir::Param> = Vec::with_capacity(params.len());
                for (param_idx, pat_id) in params.iter().enumerate() {
                    // Param type: prefer an expected `fn(..)` signature
                    // (seeded by the enclosing call), then the closure's
                    // own written annotation (`|x: &i32| ..`), then a
                    // fresh infer var. Without the annotation fallback a
                    // standalone closure like `let f = |x: &i32| *x;`
                    // gets an unbound param and `*x` fails with
                    // "cannot dereference non-pointer type".
                    let ty = match expected_param_tys.get(param_idx).copied() {
                        // CT-2 M3.4: unresolved expected types (either
                        // successor kind of the old sentinel) fall through
                        // to the annotation/infer recovery.
                        Some(t) if !self.ctx.is_unresolved(t) => t,
                        _ => match param_tys.get(param_idx).and_then(|o| o.as_ref()) {
                            Some(tr) => {
                                let resolved = crate::tyconv::resolve_type_ref(
                                    self.ctx,
                                    self.infer,
                                    self.def_map,
                                    self.diagnostics,
                                    tr,
                                    &self.param_map,
                                    span,
                                );
                                if self.ctx.is_unresolved(resolved) {
                                    self.fresh_infer_ty()
                                } else {
                                    resolved
                                }
                            }
                            None => self.fresh_infer_ty(),
                        },
                    };
                    let local = self.bind_pattern(*pat_id, ty, Mutability::Not);
                    // Recover the binding name from the HIR pattern for the
                    // THIR param (used as the MIR local debug name).
                    let name = match &self.body.pats[*pat_id] {
                        glyim_hir::Pat::Binding { name, .. } => *name,
                        _ => self.ctx.resolver().intern("_"),
                    };
                    thir_params.push(thir::Param {
                        name,
                        ty,
                        span,
                        pat: thir::Pattern::binding(local, name, Mutability::Not, ty, span),
                        local,
                    });
                }

                // 2. Check the body exactly once. The capture log records every
                //    VarRef resolved while checking it.
                //
                //    NOTE: `check_stmt::check` iterates every body expr as a
                //    statement, so the closure body may have already been
                //    type-checked (and cached) at the enclosing scope before
                //    this arm runs. Clear the per-expr cache so the body is
                //    re-checked *inside* the closure scope, ensuring its
                //    VarRefs are recorded in the capture log within the drain
                //    window below (and resolved against the closure's own
                //    bindings where appropriate).
                self.expr_cache.clear();
                let log_start = self.capture_log.len();
                let (body_expr, body_ty) = self.check_expr(*body);
                if let Some(sig) = expected_fn_sig.as_ref() {
                    if !self.ctx.is_unresolved(body_ty) && !self.ctx.is_unresolved(sig.output) {
                        self.unify(body_ty, sig.output, span);
                    }
                }

                // 3. Classify captures: anything resolved below the boundary
                //    is a capture from an enclosing scope; classify mutability
                //    from the is_mut_use flag recorded in the log.
                //
                //    A `move` closure takes every capture *by value*: the
                //    captured variable is moved into the closure environment
                //    rather than referenced. (§2.2)
                let mut seen = rustc_hash::FxHashSet::default();
                let mut captures = Vec::new();
                for (id, ty, is_mut) in self.capture_log.drain(log_start..) {
                    if id.to_raw() >= boundary.to_raw() {
                        continue; // bound inside the closure itself — not a capture
                    }
                    if !seen.insert(id) {
                        continue; // already recorded (e.g. used twice) — keep first classification
                    }
                    let kind = if *is_move {
                        thir::CaptureKind::ByValue
                    } else if is_mut {
                        thir::CaptureKind::ByRef(Mutability::Mut)
                    } else {
                        thir::CaptureKind::ByRef(Mutability::Not)
                    };
                    // HIR-31: a `ByRef` capture's *environment field* holds a
                    // reference into the captured local, not a copy. The body
                    // was type-checked with the variable typed as `T` (step 2,
                    // before this classification), so body `VarRef`s still
                    // denote `T`; lowering inserts a `Deref` when the body
                    // touches a by-ref capture. `ByValue` keeps the value type.
                    let cap_ty = match kind {
                        thir::CaptureKind::ByRef(m) => self.ctx.mk_ref(Region::Erased, ty, m),
                        thir::CaptureKind::ByValue => ty,
                    };
                    captures.push((id, kind, cap_ty));
                }
                self.env.leave_scope();

                // 4. Build a real closure type (see Tier 1.1b).
                let capture_tys: Vec<(Name, Ty)> = captures
                    .iter()
                    .enumerate()
                    .map(|(i, (_, _, ty))| {
                        (self.ctx.resolver().intern(&format!("capture_{i}")), *ty)
                    })
                    .collect();
                let closure_adt = self.ctx.register_closure(capture_tys.clone());
                // The closure *value* type is `TyKind::Closure(id, substs)`
                // (not the synthetic ADT): the lower stage and `lower_call`
                // recover the `ClosureId` from this type, while the ADT (kept in
                // `closure_adt_map`) supplies the capture field types. The
                // `substs` carry the capture types so the value lays out as a
                // struct of captures (mirroring the synthetic ADT's fields).
                let closure_id = ClosureId::from_usize(closure_adt.index());
                let closure_substs = self.ctx.intern_substitution(
                    capture_tys
                        .iter()
                        .map(|(_, t)| GenericArg::Ty(*t))
                        .collect(),
                );
                let closure_ty = self.ctx.mk_ty(TyKind::Closure(closure_id, closure_substs));

                // Register the closure's full signature (captures followed by
                // its own parameters) so `Expr::Call` can resolve a call through
                // a closure-typed value and `lower_call` can emit the target.
                let closure_id = ClosureId::from_usize(closure_adt.index());
                let mut sig_inputs: Vec<GenericArg> = capture_tys
                    .iter()
                    .map(|(_, t)| GenericArg::Ty(*t))
                    .collect();
                sig_inputs.extend(thir_params.iter().map(|p| GenericArg::Ty(p.ty)));
                let closure_sig = FnSig {
                    inputs: self.ctx.intern_substitution(sig_inputs),
                    output: body_ty,
                    c_variadic: false,
                    unsafety: Safety::Safe,
                    abi: Abi::Glyim,
                };
                self.ctx.register_closure_sig(closure_id, closure_sig);

                // 5. Build THIR for the closure: capture list and body.
                let capture_thir: Vec<thir::Capture> = captures
                    .into_iter()
                    .map(|(local, kind, ty)| thir::Capture { local, kind, ty })
                    .collect();

                let closure_expr = thir::Expr {
                    kind: thir::ExprKind::Closure {
                        body: Box::new(thir::Body {
                            owner: self.owner,
                            params: thir_params, // closure's own parameters
                            return_ty: body_ty,
                            stmts: vec![thir::Stmt::Expr { expr: body_expr }],
                            span,
                        }),
                        captures: capture_thir,
                        is_move: *is_move,
                    },
                    ty: closure_ty,
                    span,
                };
                (closure_expr, closure_ty)
            }

            Expr::Let { pat, value, .. } => {
                // A `let` appearing in expression position (e.g. as a block
                // tail) is rare; evaluate its value and bind the pattern,
                // yielding unit.
                let (_value_expr, value_ty) = self.check_expr(*value);
                self.check_pattern(*pat, value_ty, span);
                // A `let` in expression position evaluates to `()`. Emit a
                // real unit literal rather than an `Err` node: an `Err` here
                // lowers to `MirConstKind::Error`, which the LLVM backend
                // rejects — and it produced a spurious
                // `[X0000] Err expression in THIR during lowering` warning for
                // every occurrence. The value is `()`, so a unit literal is
                // both correct and codegen-safe.
                (
                    thir::Expr {
                        kind: thir::ExprKind::Literal(thir::Literal::Unit),
                        ty: Ty::UNIT,
                        span,
                    },
                    Ty::UNIT,
                )
            }

            Expr::Assign { lhs, rhs } => {
                let (lhs_expr, lhs_ty) = self.check_expr(*lhs);
                // An assignment to a captured local is a mutating use.
                if let thir::ExprKind::VarRef(id) = lhs_expr.kind
                    && let Some(entry) = self
                        .capture_log
                        .iter_mut()
                        .rev()
                        .find(|(vid, ..)| *vid == id)
                {
                    entry.2 = true;
                }
                let (_rhs_expr, rhs_ty) = self.check_expr(*rhs);
                if !self.ctx.is_unresolved(lhs_ty) && !self.ctx.is_unresolved(rhs_ty) {
                    self.unify(rhs_ty, lhs_ty, span);
                }
                // An assignment in expression position evaluates to `()` —
                // same reasoning as the `Expr::Let` arm above.
                (
                    thir::Expr {
                        kind: thir::ExprKind::Literal(thir::Literal::Unit),
                        ty: Ty::UNIT,
                        span,
                    },
                    Ty::UNIT,
                )
            }

            Expr::Return { value } => {
                let value_opt = value.map(|val_id| {
                    let (val_expr, val_ty) = self.check_expr(val_id);
                    if !self.ctx.is_unresolved(val_ty) && !self.ctx.is_unresolved(self.return_ty) {
                        self.unify(val_ty, self.return_ty, span);
                    }
                    val_expr
                });
                (
                    thir::Expr {
                        kind: thir::ExprKind::Return {
                            value: value_opt.map(Box::new),
                        },
                        ty: Ty::NEVER,
                        span,
                    },
                    Ty::NEVER,
                )
            }

            Expr::Break { value } => {
                let value_expr = value.map(|val_id| Box::new(self.check_expr(val_id).0));
                (
                    thir::Expr {
                        kind: thir::ExprKind::Break { value: value_expr },
                        ty: Ty::NEVER,
                        span,
                    },
                    Ty::NEVER,
                )
            }

            Expr::Continue => (
                thir::Expr {
                    kind: thir::ExprKind::Continue,
                    ty: Ty::NEVER,
                    span,
                },
                Ty::NEVER,
            ),

            Expr::Range {
                start,
                end,
                inclusive,
            } => {
                let start_expr = start.map(|id| Box::new(self.check_expr(id).0));
                let end_expr = end.map(|id| Box::new(self.check_expr(id).0));
                // Resolve the range's element type `T` from the endpoint types
                // (prefer `start`, fall back to `end`), defaulting to an error
                // type for a full range `..` with no endpoints.
                let elem_ty = start_expr
                    .as_ref()
                    .map(|e| e.ty)
                    .or_else(|| end_expr.as_ref().map(|e| e.ty))
                    .unwrap_or_else(|| self.ctx.unknown_ty());
                let adt_id =
                    glyim_core::def_id::AdtId::from_usize(if *inclusive { 1001 } else { 1000 });
                let substs = self
                    .ctx
                    .intern_substitution(vec![glyim_type::GenericArg::Ty(elem_ty)]);
                let range_ty = self.ctx.mk_adt(adt_id, substs);
                let thir_expr = thir::Expr {
                    kind: thir::ExprKind::Range {
                        start: start_expr,
                        end: end_expr,
                        inclusive: *inclusive,
                    },
                    ty: range_ty,
                    span,
                };
                (thir_expr, range_ty)
            }

            Expr::Missing => {
                // CT-2 M3.4: emit + carry the minted token.
                let token = emit_error_diag(
                    &mut *self.diagnostics,
                    GlyimDiagnostic::type_error(span, "encountered missing expression"),
                );
                (thir::Expr::err(span), self.error_ty_from(token))
            }

            // CT-2 M3.4: this marker node mints no diagnostic itself (the
            // failure was diagnosed upstream), so its type is the tokenless
            // unknown fill; `is_unresolved` guards treat it like the old
            // sentinel.
            Expr::Err => (thir::Expr::err(span), self.ctx.unknown_ty()),

            // GSX view expression (GSX-in-Glyim §4.1): `check_gsx` validates
            // the element against its dialect schema (props, events, content
            // model — §5) and checks every hole expression. The element's
            // *value* is compiled by the dedicated `glyim-gsx` stage; when
            // that stage has not run, this is a clean diagnostic (same
            // contract as `await` reaching typeck without desugaring), never
            // an ICE.
            Expr::Gsx(g) => {
                let mut holes = Vec::new();
                let mut spread_fields = Vec::new();
                self.check_gsx(g, span, &mut holes, &mut spread_fields)
            }

            // Defensive: `await` must be desugared to a poll loop by the async
            // desugaring pass (`lower_async`) before type-checking. If it
            // survives, the desugar pass did not run — treat as an error rather
            // than panicking on the uncovered pattern.
            Expr::Await { .. } => {
                // CT-2 M3.4: emit + carry the minted token.
                let token = emit_error_diag(
                    &mut *self.diagnostics,
                    GlyimDiagnostic::type_error(
                        span,
                        "`await` reached type-checking without desugaring".to_string(),
                    ),
                );
                (thir::Expr::err(span), self.error_ty_from(token))
            }
            Expr::Try { expr: operand } => {
                // `expr?` — check the operand, then extract the success type:
                // for `Result<T, E>` that is `T` (positional arg 0), for
                // `Option<T>` it is `T` (arg 0). The error/None branch is
                // checked against the enclosing function's return type's error
                // type (positional arg 1 for `Result<T, E>`, no-op for
                // `Option<T>` returning `Option`). This is the semantics the
                // `?` operator needs for the stdlib's `let x = f()?;` chains —
                // previously `TryExpr` was unhandled in HIR lowering entirely,
                // so the whole `let` statement vanished and every use of the
                // bound name reported `unresolved name`.
                let (operand_expr, operand_ty) = self.check_expr(*operand);
                let (result_ty, thir_expr) = match self.ctx.ty_kind(operand_ty) {
                    TyKind::Adt(_adt_id, substs) => {
                        let args: Vec<GenericArg> = self.ctx.substitution_args(*substs).to_vec();
                        match args.first() {
                            Some(GenericArg::Ty(t)) => {
                                // Constrain the enclosing function's error type:
                                // the operand's error arg must match it for
                                // `Result`, or the operand must be `Option` when
                                // the function returns `Option`.
                                if args.len() >= 2 {
                                    if let GenericArg::Ty(err_ty) = &args[1] {
                                        // Unify with the function's return
                                        // error position when the function
                                        // returns a `Result`/`Option`.
                                        if let TyKind::Adt(ret_id, ret_substs) =
                                            self.ctx.ty_kind(self.return_ty)
                                        {
                                            let _ = ret_id;
                                            let ret_args: Vec<GenericArg> =
                                                self.ctx.substitution_args(*ret_substs).to_vec();
                                            if ret_args.len() >= 2 {
                                                if let GenericArg::Ty(ret_err) = &ret_args[1] {
                                                    if !self.ctx.is_unresolved(*ret_err)
                                                        && !self.ctx.is_unresolved(*err_ty)
                                                    {
                                                        self.unify(*err_ty, *ret_err, span);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                (*t, operand_expr)
                            }
                            // CT-2 M3.4: non-Result/Option operand in `?` —
                            // the tokenless unknown fill (no diagnostic minted
                            // in this arm; the "no field" style diagnostics
                            // upstream own the failure story).
                            _ => (self.ctx.unknown_ty(), operand_expr),
                        }
                    }
                    // CT-2 M3.4: non-Result/Option operand in `?` —
                    // the tokenless unknown fill (no diagnostic minted
                    // in this arm; the "no field" style diagnostics
                    // upstream own the failure story).
                    _ => (self.ctx.unknown_ty(), operand_expr),
                };
                (
                    thir::Expr {
                        kind: thir::ExprKind::Try {
                            expr: Box::new(thir_expr),
                        },
                        ty: result_ty,
                        span,
                    },
                    result_ty,
                )
            }
        };

        self.expr_cache.insert(expr_id, result.clone());
        result
    }

    /// Check `expr_id` with `expected` available to the outermost expression
    /// (see `FnCtxt::expected_ty`). The previous expectation is restored
    /// afterwards so nested contexts do not leak into siblings.
    pub(crate) fn check_expr_expecting(
        &mut self,
        expr_id: ExprId,
        expected: Ty,
    ) -> (thir::Expr, Ty) {
        let saved = self.expected_ty.replace(expected);
        let result = self.check_expr(expr_id);
        self.expected_ty = saved;
        result
    }

    /// Resolve the callee of a `Call` to a `FnDefId` if it is a
    /// single-segment path naming a free function (§3.5.30 MVP scope).
    /// Returns `None` for method calls, multi-segment paths, and
    /// anything not resolving to a `values`-namespace `LocalDefId`.
    /// The HIR `Path` is converted to a single-segment `glyim_core::Path`
    /// (matching the `check_path` idiom), then resolved against the
    /// function's own module via `Resolver::new`.
    fn call_target_fn_id(&self, func_expr: ExprId) -> Option<FnDefId> {
        let hir_path = match &self.body.exprs[func_expr] {
            Expr::Path(p) => p,
            _ => return None,
        };
        let seg_count = hir_path.segments.len();
        if seg_count == 0 || seg_count > 2 {
            return None;
        }
        let core_segments: Vec<glyim_core::path::PathSegment> = hir_path
            .segments
            .iter()
            .map(|s| glyim_core::path::PathSegment {
                name: s.name,
                generic_args: None,
            })
            .collect();
        let core_path = glyim_core::path::Path {
            segments: core_segments,
            kind: glyim_core::path::PathKind::Plain,
        };
        let resolver = glyim_def_map::Resolver::new(
            &self.def_map.modules,
            self.def_map.root,
            self.current_module,
        );
        let per_ns = resolver.resolve_path(&core_path);
        if let Some((local_id, _)) = per_ns.values.or(per_ns.types) {
            return Some(FnDefId::from_usize(local_id.index()));
        }
        // §3.5.30 item 2: `Type::assoc` associated function — the def-map
        // does not expose inherent methods as path entries, so fall back
        // to the (type_name, method_name) registry populated by
        // `pre_allocate_impl_method_ids`. Only 2-segment paths make sense
        // here; 3+ segments (`mod::Type::assoc`) remain unresolved (see
        // KNOWN_GAPS §3.5.30 limitation 2).
        if seg_count == 2 {
            let type_name = hir_path.segments[0].name;
            let method_name = hir_path.segments[1].name;
            if let Some(fn_id) = self
                .ctx
                .inherent_methods_by_name
                .get(&(type_name, method_name))
            {
                return Some(*fn_id);
            }
        }
        None
    }

    /// Wrapper that tracks `unsafe { }` depth around a block body (§3.5.30).
    /// Increments `self.unsafe_depth` when the block is listed in
    /// `Body::unsafe_blocks`, calls `check_block_inner`, then decrements.
    /// Because the body lives in a separate fn, its early `return`s exit
    /// *it*, not this wrapper, so the decrement always runs.
    pub(crate) fn effective_lint_level(
        &self,
        id: glyim_core::lint::LintId,
    ) -> glyim_core::lint::LintLevel {
        let target = id.as_str();
        let mut override_level: Option<glyim_core::lint::LintLevel> = None;
        for attr in &self.body_attrs {
            if attr.is_inner {
                continue;
            }
            if attr.path.len() != 1 {
                continue;
            }
            let name = self.ctx.name_str(attr.path[0]).to_string();
            let level = match name.as_str() {
                "allow" => glyim_core::lint::LintLevel::Allow,
                "warn" => glyim_core::lint::LintLevel::Warn,
                "deny" => glyim_core::lint::LintLevel::Deny,
                _ => continue,
            };
            let Some(args) = &attr.args else { continue };
            for raw in args.split(',') {
                let arg = raw.trim();
                // §3.5.30 blanket group: `warnings` (and `all`) name
                // the group of every warning-emitting lint, so their
                // level applies regardless of which lint `id` is. This
                // mirrors rustc's `` short form.
                if arg == target
                    || glyim_core::lint::LintId::from_str(arg) == Some(id)
                    || arg == "warnings"
                    || arg == "all"
                {
                    override_level = Some(level);
                }
            }
        }
        override_level.unwrap_or_else(|| self.ctx.lint_level(id))
    }

    fn check_block_expr(
        &mut self,
        expr_id: ExprId,
        stmts: &[ExprId],
        tail: &Option<ExprId>,
        span: Span,
        expected: Option<Ty>,
    ) -> (thir::Expr, Ty) {
        let is_unsafe = self.body.unsafe_blocks.contains(&expr_id);
        if is_unsafe {
            self.unsafe_depth += 1;
        }
        let result = self.check_block_inner(stmts, tail, span, expected);
        if is_unsafe {
            self.unsafe_depth -= 1;
        }
        result
    }

    /// Verbatim body of the original `Expr::Block` arm (§3.5.30 piece 2c).
    /// Contains early `return`s; all callers must go through
    /// `check_block_expr` so `unsafe_depth` bookkeeping stays symmetric.
    fn check_block_inner(
        &mut self,
        stmts: &[ExprId],
        tail: &Option<ExprId>,
        span: Span,
        expected: Option<Ty>,
    ) -> (thir::Expr, Ty) {
        // BLOCK-SCOPE-FIX: a block is a lexical scope. Without
        // this, `let x = 5; { let x = 10; } x` resolved the
        // trailing `x` to the inner binding (10, not 5) — a
        // silent wrong-value bug. `LocalEnv::enter_scope` /
        // `leave_scope` (see `env::tests::env_scoping_and_shadowing`)
        // correctly unwind shadowed names; the block arm simply
        // never invoked them.
        self.env.enter_scope();
        let mut thir_stmts = Vec::new();
        for &stmt_id in stmts {
            // Statements are *not* expressions: routing them through
            // `check_expr` hits the `Expr::Let`/`Expr::Assign` arms
            // that return `thir::Expr::err`, corrupting any statement
            // nested inside a block (e.g. an `if` body). Use the shared
            // statement checker that produces proper `thir::Stmt`s.
            thir_stmts.push(self.check_stmt_to_thir(stmt_id, false));
        }
        if let Some(tail_id) = tail {
            // TAIL-ASSIGN-STMT: a block tail that is statement-shaped
            // (`let x = ..` or `p = ..`) is a *statement*, not a value
            // expression. `check_expr`'s `Expr::Assign` arm type-checks
            // both sides and then discards the assignment (it returns
            // `Literal(Unit)`, since THIR has no assignment-expression
            // node). That silently dropped `unsafe { *p = 7 }` and any
            // `{ x = y }` block tail. Route it through the statement
            // checker so the store survives; the block's value is `()`.
            if matches!(
                &self.body.exprs[*tail_id],
                Expr::Assign { .. } | Expr::Let { .. }
            ) {
                thir_stmts.push(self.check_stmt_to_thir(*tail_id, false));
                let unit = thir::Expr {
                    kind: thir::ExprKind::Literal(thir::Literal::Unit),
                    ty: Ty::UNIT,
                    span,
                };
                let block_expr = thir::Expr {
                    kind: thir::ExprKind::Block {
                        stmts: thir_stmts,
                        tail: Some(Box::new(unit)),
                    },
                    ty: Ty::UNIT,
                    span,
                };
                self.env.leave_scope();
                return (block_expr, Ty::UNIT);
            }
            let (tail_expr, tail_ty) = match expected {
                Some(exp) => self.check_expr_expecting(*tail_id, exp),
                None => self.check_expr(*tail_id),
            };
            let block_expr = thir::Expr {
                kind: thir::ExprKind::Block {
                    stmts: thir_stmts,
                    tail: Some(Box::new(tail_expr)),
                },
                ty: tail_ty,
                span,
            };
            self.env.leave_scope();
            (block_expr, tail_ty)
        } else {
            // A block with no tail whose *last statement* is a
            // divergent expression (`return` / `break`) has type `!`
            // (never), not `()`. Without this, an
            // `if cond { x } else { return y; }` unifies the `x`
            // arm's type against `()` and reports
            // "expected integer type, found ()" — exactly the shape
            // of `let digit: u32 = if .. { .. } else { return ..; };`
            // in net.g's `parse_u16_hex` / `parse_u16_dec`.
            let diverges = stmts.last().is_some_and(|&sid| {
                matches!(
                    &self.body.exprs[sid],
                    Expr::Return { .. } | Expr::Break { .. }
                )
            });
            let ty = if diverges { Ty::NEVER } else { Ty::UNIT };
            let unit_expr = thir::Expr {
                kind: thir::ExprKind::Block {
                    stmts: thir_stmts,
                    tail: None,
                },
                ty,
                span,
            };
            self.env.leave_scope();
            (unit_expr, ty)
        }
    }

    // Helper: substitute generic args in a type (simplified)
    fn substitute_type(&mut self, ty: Ty, substs: glyim_type::Substitution, _span: Span) -> Ty {
        // Delegate to the shared recursive `subst_ty` (keyed by generic-param
        // index). The previous hand-rolled version substituted only a
        // *top-level* `Param`: a field typed `*mut T` (or `&T`, `Box<T>`,
        // `[T; N]`, `(T, U)`, …) came back with the param intact, so
        // `Vec::<i32> { data: 0 as *mut i32, .. }` unified `*mut i32`
        // against `*mut T` and reported "mismatched types: i32 vs T".
        let mut map: rustc_hash::FxHashMap<u32, GenericArg> = rustc_hash::FxHashMap::default();
        for (i, arg) in self.ctx.substitution_args(substs).iter().enumerate() {
            map.insert(i as u32, arg.clone());
        }
        self.ctx.subst_ty(ty, &map)
    }

    /// P1-C5 (production-readiness plan §6): does `ty` contain any part that
    /// is not yet a concrete type — an inference variable, or an unresolved
    /// generic parameter/bound/projection? If so, the comparison gate must
    /// defer: the answer at *this* point is not final (the type is being
    /// checked inside a generic impl, and the real receiver at
    /// monomorphisation will be something the codegen can lower).
    ///
    /// Without this, the gate fired on stdlib generic code such as
    /// `Slice<T>::contains`'s `if item == x` where `item: &T` — flagging
    /// every downstream compilation.
    fn ty_has_unresolved(&self, ty: Ty) -> bool {
        match self.ctx.ty_kind(ty) {
            TyKind::Infer(_) | TyKind::Param(_) | TyKind::Bound(_, _) | TyKind::Projection(_) => {
                true
            }
            TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) | TyKind::Slice(inner) => {
                self.ty_has_unresolved(*inner)
            }
            TyKind::Array(inner, _) => self.ty_has_unresolved(*inner),
            TyKind::Adt(_, substs) | TyKind::Tuple(substs) => {
                let args = self.ctx.substitution_args(*substs);
                args.iter().any(|a| match a {
                    glyim_type::GenericArg::Ty(t) => self.ty_has_unresolved(*t),
                    _ => false,
                })
            }
            _ => false,
        }
    }

    /// P1-C5 (production-readiness plan §6): does the operand type have a
    /// valid `==`/`!=`/ordering lowering today?
    ///
    /// The codegen `BinOp::Eq` / `Ne` arms handle *only*:
    ///   * integer / bool / char   → `ICmp`
    ///   * float                    → `FCmp`
    ///   * string-shaped            → `glyim_str_eq` (byte content)
    ///   * pointer values           → address compare
    ///
    /// Everything else reaches `Err("eq: mismatched types")` — an ICE, not
    /// a user-facing diagnostic. Two of those "pointer" shapes are also
    /// semantically wrong (`&i32 == &i32` compares addresses instead of
    /// values). This predicate decides up front whether the operand shape
    /// has an honest lowering; `false` produces a typeck diagnostic
    /// instead.
    ///
    /// **Defers on any type containing an unresolved part** (Infer / Param
    /// / Bound / Projection anywhere inside). Generic stdlib code
    /// (`if item == x` in a `Slice<T>` impl) must not be rejected here:
    /// the receiver's real type is only known at monomorphisation.
    fn comparison_comparable(&self, ty: Ty) -> bool {
        if self.ty_has_unresolved(ty) {
            return true;
        }
        match self.ctx.ty_kind(ty) {
            // Scalar — codegen lowers directly.
            TyKind::Int(_) | TyKind::Uint(_) | TyKind::Float(_) | TyKind::Bool | TyKind::Char => {
                true
            }
            // Already failing or diverges — don't pile on. CT-2 M3.4:
            // both the token-carrying error kind and the unknown fill.
            TyKind::Error(_) | TyKind::Unknown | TyKind::Never => true,
            // String shapes — codegen routes through `glyim_str_eq`.
            TyKind::String => true,
            TyKind::Adt(id, _) if id.to_raw() == 1050 => true, // String
            TyKind::Slice(e) => matches!(self.ctx.ty_kind(*e), TyKind::Uint(UintTy::U8)),
            // `&str`, `&String`, `&[u8]` — content-compared by `is_string_shaped`.
            // `&i32`, `&mut Vec<T>`, etc. compare addresses at codegen (wrong);
            // reject rather than miscompile.
            TyKind::Ref(_, inner, _) => match self.ctx.ty_kind(*inner) {
                TyKind::String => true,
                TyKind::Adt(id, _) if id.to_raw() == 1050 => true,
                TyKind::Slice(e) => matches!(self.ctx.ty_kind(*e), TyKind::Uint(UintTy::U8)),
                _ => false,
            },
            // Raw pointers — codegen does address compare, matching Rust.
            TyKind::RawPtr(_, _) => true,
            // Fieldless enums — codegen lowers the discriminant to an int
            // and the int arm handles it. Allow when every variant is
            // `VariantStyle::Unit`.
            // Enums — codegen lowers the discriminant to an int and the int
            // arm handles it. Allow all enums (a placeholder adt_def may
            // still report its variants as non-Unit at this point in the
            // pipeline — the discriminant is what matters, not the payload).
            TyKind::Adt(id, _) => self
                .ctx
                .adt_def(*id)
                .is_some_and(|def| matches!(def.kind, glyim_type::adt_def::AdtKind::Enum)),
            // **Arrays and tuples — defer the ICE, do not gate.**
            //
            // Codegen has always hit `Err("eq: mismatched types")` on these
            // (pre-existing, not the P1-C5 bug). But the *stdlib's own
            // dead code* has array comparisons inside `Ipv4Addr` / `Ipv6Addr`
            // (e.g. `self.octets == other.octets` in an uncalled method); a
            // typeck-side gate fires on those and breaks the whole stdlib
            // compile. The honest answer for arrays and tuples is to keep
            // the pre-existing ICE at codegen — unchanged from before this
            // commit — and revisit when there is real array-compare
            // lowering. Only `&[f64] == &[f64]` (the *silent-wrong* case the
            // plan calls out) needs the gate, and it is covered by the Ref
            // arm above.
            TyKind::Array(_, _) | TyKind::Tuple(_) => true,
            // User ADTs with data, tuples, arrays, unions, dyn, fn pointers.
            _ => false,
        }
    }

    /// Desugar `lhs == rhs` / `lhs != rhs` on an ADT into a call to the
    /// `PartialEq::eq` method registered for that type. Returns `None` when
    /// no `PartialEq` impl is visible, leaving the caller to keep the
    /// existing scalar/enum lowering (and its incomparable-type diagnostic).
    ///
    /// `ne` is not resolved separately: the trait's default is `!self.eq(other)`
    /// and the impl-level default-method pass registers it under the same
    /// shape, so negating `eq` preserves the observable result for every impl
    /// that does not override `ne`. (Overriding `ne` is not modeled yet; the
    /// default is the only `ne` the stdlib defines.)
    fn try_desugar_partial_eq(
        &mut self,
        lhs: thir::Expr,
        rhs: thir::Expr,
        operand_ty: Ty,
        op: BinOp,
        span: Span,
    ) -> Option<(thir::Expr, Ty)> {
        // Only user ADTs need the trait indirection. Scalars, strings and
        // references keep their direct lowering (and `&T == &T` remains the
        // address compare the `Ref` arm of `comparison_comparable` gates).
        if !matches!(self.ctx.ty_kind(operand_ty), TyKind::Adt(..)) {
            return None;
        }
        let trait_name = self.ctx.resolver().intern("PartialEq");
        let trait_path = glyim_hir::Path {
            segments: vec![glyim_hir::PathSegment {
                name: trait_name,
                generic_args: None,
            }],
            kind: glyim_core::path::PathKind::Plain,
        };
        let trait_id =
            crate::tyconv::resolve_path_to_trait_def_id(self.def_map, self.ctx, &trait_path, span)?;
        let eq_name = self.ctx.resolver().intern("eq");
        // Speculative: `resolve_trait_method_fn` unifies the receiver against
        // each candidate impl. On a miss those unifications must not leak into
        // the surrounding expression's inference state (they previously turned
        // unrelated stdlib comparisons into `Err` THIR nodes).
        let inf_snap = self.infer.snapshot();
        let diag_len = self.diagnostics.len();
        let resolved = self.resolve_trait_method_fn(operand_ty, trait_id, eq_name, span);
        let (fn_id, substs) = match resolved {
            Some(r) => r,
            None => {
                self.infer.rollback_to(inf_snap);
                self.diagnostics.truncate(diag_len);
                return None;
            }
        };
        // `PartialEq::eq` takes `&self, &Rhs`; both operands were unified to
        // `operand_ty` above, so a shared borrow of each is the exact argument.
        let ref_ty = self.ctx.mk_ref(Region::Erased, operand_ty, Mutability::Not);
        let make_ref = |operand: thir::Expr| thir::Expr {
            kind: thir::ExprKind::Ref {
                mutability: Mutability::Not,
                operand: Box::new(operand),
            },
            ty: ref_ty,
            span,
        };
        let func_ty = self.ctx.mk_ty(TyKind::FnDef(fn_id, substs));
        let call = thir::Expr {
            kind: thir::ExprKind::Call {
                func: Box::new(thir::Expr {
                    kind: thir::ExprKind::FnRef(fn_id),
                    ty: func_ty,
                    span,
                }),
                args: vec![make_ref(lhs), make_ref(rhs)],
            },
            ty: Ty::BOOL,
            span,
        };
        let expr = match op {
            BinOp::Eq => call,
            BinOp::Ne => thir::Expr {
                kind: thir::ExprKind::Unary {
                    op: UnOp::Not,
                    operand: Box::new(call),
                },
                ty: Ty::BOOL,
                span,
            },
            _ => return None,
        };
        Some((expr, Ty::BOOL))
    }

    /// Does `ty` or any of its immediate type-argument positions contain a
    /// `TyKind::Infer(_)`? Used to guard the concrete-Adt-vs-same-Adt
    /// unification: we only want to unify when the argument still has fresh
    /// inference vars to pin. Rigid `Param`-vs-`Param` mismatches are the
    /// responsibility of `align_impl_param_subst` instead.
    fn ty_contains_infer(ctx: &glyim_type::TyCtxMut, ty: Ty) -> bool {
        match ctx.ty_kind(ty) {
            TyKind::Infer(_) => true,
            TyKind::Adt(_, substs) => {
                let args = ctx.substitution_args(*substs);
                args.iter().any(|a| match a {
                    glyim_type::GenericArg::Ty(t) => Self::ty_contains_infer(ctx, *t),
                    _ => false,
                })
            }
            TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) | TyKind::Slice(inner) => {
                Self::ty_contains_infer(ctx, *inner)
            }
            TyKind::Array(inner, _) => Self::ty_contains_infer(ctx, *inner),
            TyKind::Tuple(substs) => {
                let args = ctx.substitution_args(*substs);
                args.iter().any(|a| match a {
                    glyim_type::GenericArg::Ty(t) => Self::ty_contains_infer(ctx, *t),
                    _ => false,
                })
            }
            _ => false,
        }
    }

    /// Conservative ground-mismatch test used to gate diagnostics from
    /// statically-dispatched method-call argument unification (see the
    /// `MethodCall` arm). Returns `true` only when the two types are
    /// *provably* incompatible regardless of pending inference: a bool
    /// where an integer is expected, a `Vec<i32>` where a `Vec<bool>`
    /// is expected, and so on. Integral-width differences (`i32` vs
    /// `usize`), unbound inference variables, rigid `Param`s, projections,
    /// `dyn` types, and any kind pair this test does not structurally
    /// compare all return `false` — the caller then rolls a failed
    /// unification back instead of diagnosing, preserving the behaviour
    /// existing stdlib and corpus code relies on (e.g. `slice.g`'s
    /// `sort` passing an `i32`-defaulted index to `swap(.., usize, usize)`).
    fn ty_definitely_mismatched(
        ctx: &glyim_type::TyCtxMut,
        infer: &glyim_solve::InferenceTable,
        a: Ty,
        b: Ty,
    ) -> bool {
        // Inference variables are never a provable mismatch: an unsuffixed
        // integer literal (`42`) may still become an integer, and the caller's
        // anchor branch already unifies it against the formal. Checked before
        // resolution so a literal that shallow-resolves to a concrete type
        // (e.g. i32) does not start reporting a second, duplicate error.
        if matches!(ctx.ty_kind(a), TyKind::Infer(_)) || matches!(ctx.ty_kind(b), TyKind::Infer(_))
        {
            return false;
        }
        let a = infer.resolve_ty_shallow(ctx, a);
        let b = infer.resolve_ty_shallow(ctx, b);
        if ctx.is_unresolved(a) || ctx.is_unresolved(b) {
            return false;
        }
        match (ctx.ty_kind(a), ctx.ty_kind(b)) {
            (TyKind::Ref(_, ai, _), TyKind::Ref(_, bi, _)) => {
                Self::ty_definitely_mismatched(ctx, infer, *ai, *bi)
            }
            (TyKind::RawPtr(ai, _), TyKind::RawPtr(bi, _)) => {
                Self::ty_definitely_mismatched(ctx, infer, *ai, *bi)
            }
            // A raw pointer is compatible with another raw pointer or with a
            // reference (the `&T -> *const T` / `&mut T -> *mut T` FFI
            // coercion handled by `InferenceTable::unify`). A ground
            // non-pointer on the other side is a provable mismatch: an
            // integer, bool, char or string is not a pointer, so
            // `glyim_fs_open(7i32, ..)` and `glyim_fs_open("str", ..)` must be
            // diagnosed. `Ref` is deliberately absent so the intended FFI
            // coercion is untouched.
            //
            // The pointee must be ground too: for a generic `*mut T`
            // (`ptr::write(ptr, value)`) the scalar argument is the `T` value,
            // not a pointer, and unifying it against `*mut T` would be a false
            // positive. Error/unknown pointees are skipped for the same reason
            // (don't pile on after a failure).
            (
                TyKind::RawPtr(ai, _),
                TyKind::Int(_)
                | TyKind::Uint(_)
                | TyKind::Float(_)
                | TyKind::Bool
                | TyKind::Char
                | TyKind::String,
            ) if !matches!(
                ctx.ty_kind(*ai),
                TyKind::Param(_) | TyKind::Infer(_) | TyKind::Error(_) | TyKind::Unknown
            ) =>
            {
                true
            }
            (
                TyKind::Int(_)
                | TyKind::Uint(_)
                | TyKind::Float(_)
                | TyKind::Bool
                | TyKind::Char
                | TyKind::String,
                TyKind::RawPtr(bi, _),
            ) if !matches!(
                ctx.ty_kind(*bi),
                TyKind::Param(_) | TyKind::Infer(_) | TyKind::Error(_) | TyKind::Unknown
            ) =>
            {
                true
            }
            (
                TyKind::Slice(ai) | TyKind::Array(ai, _),
                TyKind::Slice(bi) | TyKind::Array(bi, _),
            ) => Self::ty_definitely_mismatched(ctx, infer, *ai, *bi),
            (TyKind::Adt(aid, asub), TyKind::Adt(bid, bsub)) => {
                if aid != bid {
                    return true;
                }
                let a_args = ctx.substitution_args(*asub);
                let b_args = ctx.substitution_args(*bsub);
                a_args.len() == b_args.len()
                    && a_args.iter().zip(b_args.iter()).any(|(x, y)| match (x, y) {
                        (GenericArg::Ty(x), GenericArg::Ty(y)) => {
                            Self::ty_definitely_mismatched(ctx, infer, *x, *y)
                        }
                        _ => false,
                    })
            }
            (TyKind::Tuple(asub), TyKind::Tuple(bsub)) => {
                let a_args = ctx.substitution_args(*asub);
                let b_args = ctx.substitution_args(*bsub);
                a_args.len() == b_args.len()
                    && a_args.iter().zip(b_args.iter()).any(|(x, y)| match (x, y) {
                        (GenericArg::Ty(x), GenericArg::Ty(y)) => {
                            Self::ty_definitely_mismatched(ctx, infer, *x, *y)
                        }
                        _ => false,
                    })
            }
            _ => {
                // Scalar ground check. Categories: 0 bool, 1 integral,
                // 2 float, 3 char, 4 string. An unbound int/float
                // inference variable can only bind within the numeric
                // categories, so it definitely mismatches a bool/char/
                // string counterpart but not another numeric type.
                fn scalar_cat(kind: &TyKind) -> Option<(u8, bool)> {
                    match kind {
                        TyKind::Bool => Some((0, false)),
                        TyKind::Int(_) | TyKind::Uint(_) => Some((1, false)),
                        TyKind::Float(_) => Some((2, false)),
                        TyKind::Char => Some((3, false)),
                        TyKind::String => Some((4, false)),
                        TyKind::Infer(InferVar::Int(_)) => Some((1, true)),
                        TyKind::Infer(InferVar::Float(_)) => Some((2, true)),
                        _ => None,
                    }
                }
                match (scalar_cat(ctx.ty_kind(a)), scalar_cat(ctx.ty_kind(b))) {
                    (Some((ca, va)), Some((cb, vb))) => {
                        if ca == cb {
                            false
                        } else if ca == 0 || cb == 0 || ca >= 3 || cb >= 3 {
                            // bool/char/string on either side: ground.
                            true
                        } else if va || vb {
                            // int-var vs float (or vice versa): numeric,
                            // not ground.
                            false
                        } else {
                            // Concrete integral vs concrete float.
                            true
                        }
                    }
                    _ => false,
                }
            }
        }
    }

    /// Strict ground-mismatch test for callees whose signature is a fixed
    /// foreign/pointer ABI: `extern "C"` functions and fn pointers.
    ///
    /// `ty_definitely_mismatched` deliberately tolerates integral-width
    /// differences (`i32` vs `usize`) for ordinary calls, so it accepted
    /// `*const u64` for a `*const u32` parameter, `&u64` for `*const u32`,
    /// and an `i32` argument for a `u32` parameter. A concrete ABI call has
    /// no such tolerance: the written type must match exactly. Inference
    /// variables, rigid `Param`s and error/unknown types remain accepted.
    fn ty_strictly_mismatched(
        ctx: &glyim_type::TyCtxMut,
        infer: &glyim_solve::InferenceTable,
        a: Ty,
        b: Ty,
    ) -> bool {
        if matches!(ctx.ty_kind(a), TyKind::Infer(_)) || matches!(ctx.ty_kind(b), TyKind::Infer(_))
        {
            return false;
        }
        let a = infer.resolve_ty_shallow(ctx, a);
        let b = infer.resolve_ty_shallow(ctx, b);
        if ctx.is_unresolved(a) || ctx.is_unresolved(b) {
            return false;
        }
        match (ctx.ty_kind(a), ctx.ty_kind(b)) {
            (
                TyKind::RawPtr(ai, _) | TyKind::Ref(_, ai, _),
                TyKind::RawPtr(bi, _) | TyKind::Ref(_, bi, _),
            ) => Self::ty_strictly_mismatched(ctx, infer, *ai, *bi),
            // A ground ADT value is never a pointer. The motivating case is
            // the `String` ADT spelling passed where `*const u8` is declared:
            // `String` is not `TyKind::String`, so the scalar-vs-pointer arm
            // of `ty_definitely_mismatched` never saw it.
            (TyKind::Adt(_, _), TyKind::RawPtr(bi, _))
            | (TyKind::RawPtr(bi, _), TyKind::Adt(_, _)) => !matches!(
                ctx.ty_kind(*bi),
                TyKind::Param(_) | TyKind::Infer(_) | TyKind::Error(_) | TyKind::Unknown
            ),
            (TyKind::Int(at), TyKind::Int(bt)) => at != bt,
            (TyKind::Uint(at), TyKind::Uint(bt)) => at != bt,
            (TyKind::Int(_) | TyKind::Uint(_), TyKind::Int(_) | TyKind::Uint(_)) => true,
            (TyKind::Float(at), TyKind::Float(bt)) => at != bt,
            (TyKind::Adt(aid, asub), TyKind::Adt(bid, bsub)) => {
                if aid != bid {
                    return true;
                }
                let a_args = ctx.substitution_args(*asub);
                let b_args = ctx.substitution_args(*bsub);
                a_args.len() == b_args.len()
                    && a_args.iter().zip(b_args.iter()).any(|(x, y)| match (x, y) {
                        (GenericArg::Ty(x), GenericArg::Ty(y)) => {
                            Self::ty_strictly_mismatched(ctx, infer, *x, *y)
                        }
                        _ => false,
                    })
            }
            (
                TyKind::Slice(ai) | TyKind::Array(ai, _),
                TyKind::Slice(bi) | TyKind::Array(bi, _),
            ) => Self::ty_strictly_mismatched(ctx, infer, *ai, *bi),
            _ => Self::ty_definitely_mismatched(ctx, infer, a, b),
        }
    }

    fn is_cast_valid(&self, from: Ty, to: Ty) -> bool {
        // Plan §13.2: delegate to the shared single-source-of-truth cast legality
        // check in `glyim-type` (also used by constant evaluation).
        glyim_type::is_valid_cast(self.ctx, from, to)
    }

    /// Resolve a builtin inherent method (`Vec::len`, `Result::is_ok`,
    /// `[T]::as_ptr`, `str::len`, …) on a builtin receiver type that has no
    /// user `impl` block. Returns the instantiated output type and a synthetic
    /// `FnDefId` for codegen. `None` if no builtin method matches this receiver
    /// + name (so the caller falls through to user-impl / generic dispatch).
    fn try_builtin_method(&mut self, step_ty: Ty, method_name: Name) -> Option<(Ty, FnDefId)> {
        // T179-PATCHED [TCK-29]: universal `into`/`to_owned`/`to_string`/
        // `clone` are now gated on a real receiver-shape decision. The
        // pre-fix code accepted any receiver (`Mutex.to_string()`,
        // `Option<i32>.clone()` via a synthetic fn id whose output is
        // discarded or assumed). We accept:
        //   * primitives and known builtin types (i32/u8/bool/char/str/
        //     String/&T/Box/Vec/…), which have implicit trait impls the
        //     compiler does not register via `impl_method_fns`;
        //   * any receiver for which `resolve_trait_method(Clone, recv,
        //     "clone")` (resp. `Into`, `ToString`) finds a registered
        //     user impl.
        // Anything else is rejected so the caller falls through to the
        // generic method-resolution path (which will report "no method").
        {
            let mn = self.ctx.name_str(method_name).to_string();
            if mn == "into" || mn == "to_owned" || mn == "to_string" || mn == "clone" {
                // Trait ids from `TyCtxMut::register_builtin_lang_items`:
                //   2005 = Clone; 2018 = Into; 2019 = ToString (may not be
                //   registered — fall back to name-based probing).
                let builtin_ok = matches!(
                    self.ctx.ty_kind(step_ty),
                    TyKind::Int(_)
                        | TyKind::Uint(_)
                        | TyKind::Float(_)
                        | TyKind::Bool
                        | TyKind::Char
                        | TyKind::Ref(_, _, _)
                        | TyKind::RawPtr(_, _)
                        | TyKind::Slice(_)
                        | TyKind::Array(_, _)
                        | TyKind::Tuple(_)
                        | TyKind::FnPtr(_)
                        | TyKind::FnDef(_, _)
                        | TyKind::String
                );
                // Also consider the ADT's name: String/Vec/Box registered as
                // AdtId(1050)/(1020)/(1040).
                let adt_ok = matches!(
                    self.ctx.ty_kind(step_ty),
                    TyKind::Adt(id, _) if matches!(
                        id.to_raw(),
                        1020 | 1040 | 1050  // Vec, Box, String
                    )
                );
                // User impls registered via `register_impl_method` (e.g.
                // `impl Clone for MyType`).
                let clone_trait = glyim_core::def_id::TraitDefId::from_usize(2005);
                let user_impl_ok = self
                    .ctx
                    .resolve_trait_method(clone_trait, step_ty, method_name)
                    .is_some();
                let allowed = builtin_ok || adt_ok || user_impl_ok;
                if allowed {
                    if mn == "into" {
                        // P1-C1 (production-readiness plan §6, `into` tail).
                        // Mirror the `clone` arm's Copy path: for a direct
                        // Copy receiver (no reference wrapper), the only
                        // sound lowering is a plain operand use (identity
                        // conversion), so the resolved output type is the
                        // receiver type itself. Without this,
                        // `let y: i32 = x.into();` on `x: i32` resolved to
                        // the stdlib blanket impl `impl<T> Into<T> for T`
                        // (FnDefId 477, convert.g), whose body is not
                        // collected into the mono set — LLVM emitted a
                        // `declare` with no `define` and the linker failed
                        // with `Undefined symbols: ___glyim_fn_477`.
                        //
                        // The Copy path is *not* applied to `&T` receivers:
                        // `&i32.into()` would otherwise return `&i32` yet
                        // lowering still sees a Copy sentinel and emits a
                        // `Use` of the reference, which is only correct for
                        // `&T -> &T`. Non-direct-Copy receivers keep the
                        // existing fresh-infer-var shape; the caller's
                        // use-site unification will bind it to the intended
                        // target.
                        let is_direct_copy =
                            !matches!(self.ctx.ty_kind(step_ty), TyKind::Ref(_, _, _))
                                && self.ctx.is_copy(step_ty);
                        let out_ty = if is_direct_copy {
                            step_ty
                        } else {
                            let var = self.infer.new_ty_var(self.ctx);
                            self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)))
                        };
                        let fn_id = FnDefId::from_usize((u32::MAX - 1) as usize);
                        return Some((out_ty, fn_id));
                    }
                    if mn == "to_owned" || mn == "to_string" {
                        // The result is the ADT `String` (1050, `{[3 x i64]}`),
                        // matching the registered builtin signatures — NOT the
                        // fat-pointer `TyKind::String` (16 bytes). Returning the
                        // fat-pointer type made codegen allocate a 16-byte
                        // destination for a 24-byte value: `push_str` on the
                        // result read an uninitialized third word and crashed
                        // natively (GAP-0012 follow-up, found via String `+`).
                        let string_subst = self.ctx.intern_substitution(vec![]);
                        let out_ty = self
                            .ctx
                            .mk_ty(TyKind::Adt(AdtId::from_usize(1050), string_subst));
                        // TO_STRING-BUILTIN-FIRST: `str::to_string` and
                        // `String::to_string` have *registered* builtins
                        // (`ty_ctx_mut.rs` 2335 / 2379) with real intrinsic
                        // bodies. The sentinel `FnDefId(u32::MAX - 2)` this
                        // block used to return unconditionally is replaced by
                        // an `Error` constant during lowering, so `to_string`
                        // on a String/&str silently produced poison (every
                        // `.to_string().len()` returned 0). Consult the
                        // registry first; fall back to the sentinel only when
                        // the receiver has no real builtin (the generic
                        // `Display::to_string` case).
                        let canon: Option<AdtId> = match self.ctx.ty_kind(step_ty) {
                            TyKind::String => Some(AdtId::from_usize(1061)),
                            TyKind::Slice(e)
                                if matches!(self.ctx.ty_kind(*e), TyKind::Uint(UintTy::U8)) =>
                            {
                                Some(AdtId::from_usize(1061))
                            }
                            TyKind::Adt(id, _) => Some(*id),
                            TyKind::Ref(_, inner, _) => match self.ctx.ty_kind(*inner) {
                                TyKind::String => Some(AdtId::from_usize(1061)),
                                TyKind::Slice(e)
                                    if matches!(self.ctx.ty_kind(*e), TyKind::Uint(UintTy::U8)) =>
                                {
                                    Some(AdtId::from_usize(1061))
                                }
                                TyKind::Adt(id, _) => Some(*id),
                                _ => None,
                            },
                            _ => None,
                        };
                        if let Some(aid) = canon
                            && let Some((fn_id, _)) =
                                self.ctx.lookup_builtin_method(aid, method_name)
                        {
                            return Some((out_ty, fn_id));
                        }
                        // §3.5.22: integer to_string via stdlib helpers.
                        let peeled_step = match self.ctx.ty_kind(step_ty) {
                            TyKind::Ref(_, inner, _) => *inner,
                            _ => step_ty,
                        };
                        let resolved_step = self.infer.resolve_ty_shallow(self.ctx, peeled_step);
                        let int_fn_name: Option<&str> = match self.ctx.ty_kind(resolved_step) {
                            TyKind::Int(glyim_core::primitives::IntTy::I32) => {
                                Some("i32_to_string")
                            }
                            TyKind::Uint(glyim_core::primitives::UintTy::U16) => {
                                Some("u16_to_string")
                            }
                            TyKind::Int(glyim_core::primitives::IntTy::I64) => {
                                Some("i64_to_string")
                            }
                            TyKind::Uint(glyim_core::primitives::UintTy::U32) => {
                                Some("u32_to_string")
                            }
                            TyKind::Uint(glyim_core::primitives::UintTy::U64) => {
                                Some("u64_to_string")
                            }
                            TyKind::Int(glyim_core::primitives::IntTy::I128) => {
                                Some("i128_to_string")
                            }
                            TyKind::Uint(glyim_core::primitives::UintTy::U128) => {
                                Some("u128_to_string")
                            }
                            _ => None,
                        };
                        if let Some(fname) = int_fn_name {
                            let name = self.ctx.resolver().intern(fname);
                            let core_path = glyim_core::Path {
                                segments: vec![glyim_core::PathSegment {
                                    name,
                                    generic_args: None,
                                }],
                                kind: glyim_core::PathKind::Plain,
                            };
                            let resolver = glyim_def_map::Resolver::new(
                                &self.def_map.modules,
                                self.def_map.root,
                                self.current_module,
                            );
                            let resolved = resolver.resolve_path(&core_path);
                            if let Some((local, _vis)) = resolved.values.or(resolved.types) {
                                let fn_id = FnDefId::from_usize(local.index());
                                return Some((out_ty, fn_id));
                            }
                        }
                        // Trait-generic formatting (`impl Display` params):
                        // a documented gap (§3.5.22) - the receiver's
                        // concrete type is unknown here, so keep the
                        // sentinel for generic types only (it lowers to a
                        // zeroing constant; `panic_any`'s generic message is
                        // the known caller).
                        if matches!(
                            self.ctx.ty_kind(resolved_step),
                            TyKind::Param(_) | TyKind::Projection(_)
                        ) {
                            let fn_id = FnDefId::from_usize((u32::MAX - 2) as usize);
                            return Some((out_ty, fn_id));
                        }
                        // GAP-0012: a CONCRETE receiver with no real
                        // `to_string` implementation. Decline so the caller's
                        // generic resolution reports an honest "no method"
                        // error. (The old sentinel `u32::MAX - 2` lowered to
                        // a zeroing constant: `true.to_string()` silently
                        // returned "" on both backends.)
                        return None;
                    }
                    // clone
                    let inner = match self.ctx.ty_kind(step_ty) {
                        TyKind::Ref(_, i, _) => *i,
                        _ => step_ty,
                    };
                    // CLONE-BUILTIN-FIRST (production-readiness plan §6
                    // P1-C1, other half). Mirror the `to_string` fix: for an
                    // ADT receiver whose registry has a real builtin
                    // `clone` (e.g. `Vec<T>` → 9068), return that `FnDefId`
                    // instead of the sentinel `u32::MAX - 3`. The sentinel
                    // is lowered to a zeroing `MirConstKind::Error` —
                    // `Vec<i32>::clone().len()` silently returned 0.
                    //
                    // Codegen currently has no `Vec::clone` arm, so the
                    // P1-C2 gate in `lower_call` (fe63ecd3) reports a clean
                    // compiler-gap diagnostic instead of emitting a zeroing
                    // constant. That's a silent-miscompile → honest-error
                    // improvement; implementing the real lowering is a
                    // Phase 2 follow-up (see KNOWN_GAPS §6 P1-C1).
                    let canon: Option<AdtId> = match self.ctx.ty_kind(step_ty) {
                        TyKind::Adt(id, _) => Some(*id),
                        TyKind::Ref(_, i, _) => match self.ctx.ty_kind(*i) {
                            TyKind::Adt(id, _) => Some(*id),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(aid) = canon
                        && let Some((fn_id, _sig)) =
                            self.ctx.lookup_builtin_method(aid, method_name)
                    {
                        return Some((inner, fn_id));
                    }
                    // `String` has no registered `clone` builtin, but a
                    // clone of an owned String IS its `to_string` copy
                    // (registered). Without this, `s.clone()` hit the
                    // sentinel and lowered to a zeroing `Error` constant
                    // (`[hello] []` on both backends).
                    if matches!(self.ctx.ty_kind(inner), TyKind::Adt(id, _) if id.to_raw() == 1050)
                        && let Some((fn_id, _sig)) = self.ctx.lookup_builtin_method(
                            AdtId::from_usize(1050),
                            self.ctx.resolver().intern("to_string"),
                        )
                    {
                        return Some((inner, fn_id));
                    }
                    let fn_id = FnDefId::from_usize((u32::MAX - 3) as usize);
                    return Some((inner, fn_id));
                }
            }
        }

        // Map the receiver step to a `(lookup_adt_id, optional_slice_elem)`.
        let (lookup_id, elem): (Option<AdtId>, Option<Ty>) = match self.ctx.ty_kind(step_ty) {
            TyKind::Adt(id, _) => (Some(*id), None),
            TyKind::Slice(elem) => (Some(AdtId::from_usize(1060)), Some(*elem)),
            TyKind::Array(elem, _) => (Some(AdtId::from_usize(1060)), Some(*elem)),
            TyKind::String => (Some(AdtId::from_usize(1061)), None),
            TyKind::Ref(_, inner, _) => match self.ctx.ty_kind(*inner) {
                TyKind::Adt(id, _) => (Some(*id), None),
                // `&str` is `&[u8]`: route it to the `str` (1061) builtin
                // method table rather than the generic slice (1060) one, so
                // `Display`-style inherent methods like `to_string` resolve.
                TyKind::Slice(elem)
                    if matches!(self.ctx.ty_kind(*elem), TyKind::Uint(UintTy::U8)) =>
                {
                    (Some(AdtId::from_usize(1061)), Some(*elem))
                }
                TyKind::Slice(elem) => (Some(AdtId::from_usize(1060)), Some(*elem)),
                TyKind::Array(elem, _) => (Some(AdtId::from_usize(1060)), Some(*elem)),
                TyKind::String => (Some(AdtId::from_usize(1061)), None),
                _ => (None, None),
            },
            _ => (None, None),
        };
        // Primitive receiver (u32/u64/usize/…): consult the primitive method
        // table before the ADT-keyed one. Primitives are not ADTs so they
        // cannot be reached through `lookup_builtin_method`.
        // §3.5.31(a): resolve the receiver type before the primitive
        // lookup. For a bare numeric literal (`100.saturating_mul(2)`),
        // step_ty is Infer(Int(_)); resolve_ty_shallow defaults unbound
        // int vars to i32 (Rust's unsuffixed-int fallback) and no-ops on
        // already-concrete types. Without this resolve, the matches!
        // below fails for Infer(Int(_)) and the primitive lookup never runs.
        let resolved_step = self.infer.resolve_ty_shallow(self.ctx, step_ty);
        if matches!(
            self.ctx.ty_kind(resolved_step),
            TyKind::Int(_) | TyKind::Uint(_)
        ) {
            if let Some((fn_id, sig)) = self.ctx.lookup_primitive_method(resolved_step, method_name)
            {
                let output = sig.output;
                return Some((output, fn_id));
            }
            return None;
        }

        let adt_id = lookup_id?;
        // Script 122: the stdlib declares its own `Result`/`Option`/`Vec`/etc.
        // in `.g` files, giving them AdtIds distinct from the builtin table's
        // (Result=1010, Option=1011, Vec, String, ...). So a `Result<Layout,
        // LayoutError>::expect` call from stdlib code looks up under the
        // stdlib's Result AdtId and misses the builtin table. Fall back to a
        // name-based lookup: if the receiver ADT's name matches a builtin
        // type, retry with the canonical builtin AdtId.
        let (fn_id, sig) = if let Some(hit) = self.ctx.lookup_builtin_method(adt_id, method_name) {
            hit
        } else {
            let adt_name = self.ctx.adt_def(adt_id).map(|_| ()).and({
                // The name isn't stored on AdtDef; recover it via
                // a reverse lookup in `adt_by_name`. Walk the whole
                // map (small) to find the AdtId we want.
                None::<()>
            });
            let _ = adt_name;
            // Cheaper: try the canonical builtin AdtIds for common names.
            // T093-PATCHED [TCK-27]: consult the receiver ADT's real
            // name before accepting a builtin fallback. The previous
            // code matched any `Adt(_)` receiver against a small
            // candidate list, so `my_struct.unwrap()` type-checked and
            // dispatched to `Option::unwrap`'s intrinsic — silent
            // wrong dispatch.
            let receiver_adt_id = match self.ctx.ty_kind(step_ty) {
                TyKind::Adt(id, _) => Some(*id),
                TyKind::Ref(_, inner, _) => match self.ctx.ty_kind(*inner) {
                    TyKind::Adt(id, _) => Some(*id),
                    _ => None,
                },
                _ => None,
            };
            let receiver_name: Option<String> = receiver_adt_id
                .and_then(|id| self.ctx.adt_name_for_id(id))
                .map(|n| self.ctx.name_str(n).to_string());
            let candidate_pairs: &[(&str, u32)] = &[
                ("Option", 1010),
                ("Result", 1011),
                ("Iterator", 1006),
                ("IntoIterator", 1007),
            ];
            let mut found = None;
            for (expected_name, cand) in candidate_pairs {
                if receiver_name.as_deref() == Some(*expected_name)
                    && let Some(hit) = self
                        .ctx
                        .lookup_builtin_method(AdtId::from_usize(*cand as usize), method_name)
                {
                    found = Some(hit);
                    break;
                }
            }
            found?
        };

        // Build the substitution for the method's `Param(i)` placeholders:
        // for an ADT receiver, `i` maps to the receiver's generic argument `i`;
        // for a slice, `Param(0)` maps to the slice element type.
        let mut subst: FxHashMap<u32, GenericArg> = FxHashMap::default();
        let inner_ty = match self.ctx.ty_kind(step_ty) {
            TyKind::Ref(_, i, _) => *i,
            _ => step_ty,
        };
        if let TyKind::Adt(_, s) = self.ctx.ty_kind(inner_ty) {
            for (i, a) in self.ctx.substitution_args(*s).iter().enumerate() {
                subst.insert(i as u32, a.clone());
            }
        }
        if let Some(elem) = elem {
            subst.insert(0, GenericArg::Ty(elem));
        }
        // Plan stdlib-completion: any `Param(i)` in the method's output that is
        // NOT supplied by the receiver's substitution (e.g. `Result`'s `E`, or
        // the return-element of `str::from_utf8`) must become a *fresh inference
        // variable* so the caller's context can constrain it — mirroring how
        // Rust infers `Result<T, E>` from surrounding expectations. Without this,
        // such params stay rigid and every `from_utf8`/`map_err`/`.unwrap()` call
        // on a builtin method errors out, poisoning its whole call chain.
        let mut missing: Vec<u32> = Vec::new();
        {
            let mut seen: rustc_hash::FxHashSet<u32> = rustc_hash::FxHashSet::default();
            let mut stack: Vec<Ty> = vec![sig.output];
            while let Some(t) = stack.pop() {
                match self.ctx.ty_kind(t) {
                    TyKind::Param(p) => {
                        if !subst.contains_key(&p.index) && seen.insert(p.index) {
                            missing.push(p.index);
                        }
                    }
                    TyKind::Adt(_, s) => {
                        for a in self.ctx.substitution_args(*s) {
                            if let GenericArg::Ty(tt) = a {
                                stack.push(*tt);
                            }
                        }
                    }
                    TyKind::Ref(_, inner, _) => stack.push(*inner),
                    TyKind::Slice(e) => stack.push(*e),
                    TyKind::Array(e, _) => stack.push(*e),
                    TyKind::Tuple(s) => {
                        for a in self.ctx.substitution_args(*s) {
                            if let GenericArg::Ty(tt) = a {
                                stack.push(*tt);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        for i in missing {
            let v = self.infer.new_ty_var(self.ctx);
            subst.insert(
                i,
                GenericArg::Ty(self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(v)))),
            );
        }
        let output = self.ctx.subst_ty(sig.output, &subst);
        // Register the *instantiated* signature under the same `FnDefId` so
        // `MethodCall` can read the concrete argument types (the receiver's
        // substitution applied, remaining `Param(i)` replaced with fresh
        // inference vars) before checking each argument. Without this, an
        // arg's expected type is the rigid `Param(0)` and a closure argument
        // cannot be seeded from it.
        let inst_inputs: Vec<GenericArg> = self
            .ctx
            .substitution_args(sig.inputs)
            .to_vec()
            .iter()
            .map(|a| match a {
                GenericArg::Ty(t) => GenericArg::Ty(self.ctx.subst_ty(*t, &subst)),
                other => other.clone(),
            })
            .collect();
        let inst_inputs = self.ctx.intern_substitution(inst_inputs);
        self.ctx.register_fn_sig(
            fn_id,
            FnSig {
                inputs: inst_inputs,
                output,
                c_variadic: sig.c_variadic,
                unsafety: sig.unsafety,
                abi: sig.abi,
            },
        );
        Some((output, fn_id))
    }

    fn resolve_method_call(
        &mut self,
        recv_ty: Ty,
        method_name: Name,
        span: Span,
        need_formals: bool,
    ) -> (Ty, Vec<Ty>, Vec<GenericArg>, Option<MethodDispatch>) {
        // §9.1 / §9.2: collect *every* impl whose Self type unifies with the
        // receiver and that defines `method_name`. If more than one matches,
        // this is an ambiguous method call — surface all candidates (rustc's
        // E0034 style) instead of silently returning the first.
        //
        // Autoref/auto-deref (de-stubbing plan §9.1): try the receiver as-is,
        // then `&recv` / `&mut recv`, then successively deref'd receivers
        // (`recv`, `deref(recv)`, `deref(deref(recv))`, …). Structural derefs
        // (references / raw pointers) are resolved via `TyCtx::deref_ty`; ADT
        // `Deref` impls require the trait-DB population and fall back to `None`.
        // Once a step yields candidates we stop descending (standard autoref
        // priority), so `x.method()` still prefers `x`'s own impls.
        // Script 86: raw-pointer intrinsic methods. `*mut T` / `*const T`
        // need `is_null`, `is_not_null`, `addr`, `add`, `sub` (and the
        // `as_ptr`/`as_mut_ptr` conversions) without a source-level impl.
        // A hardcoded table here is cleaner than a stdlib impl because
        // the compiler's `as` casts between `*mut T` and `usize` don't
        // compose with method dispatch at stdlib level (Script 81's
        // attempt added 18 net errors).
        // Copy the pointee type and mutability out of the borrow of `self.ctx()`
        // before the match below, so `"addr"` / `"as_ptr"` / `"as_mut_ptr"`
        // can call `self.ctx().mk_ty(..)` without a mutable-borrow conflict
        // (`ty_kind` returns `&TyKind`, borrowing `self.ctx()` immutably; `Ty`
        // and `Mutability` are `Copy`, so we dereference them out).
        let raw_ptr_parts: Option<(Ty, glyim_core::primitives::Mutability)> =
            match self.ctx.ty_kind(recv_ty) {
                TyKind::RawPtr(inner, m) => Some((*inner, *m)),
                _ => None,
            };
        if let Some((inner_ty, mutability)) = raw_ptr_parts {
            let mname = self.ctx.name_str(method_name).to_string();
            match mname.as_str() {
                "is_null" => {
                    return (
                        Ty::BOOL,
                        Vec::new(),
                        Vec::new(),
                        Some(MethodDispatch::PtrArith(PtrArithOp::IsNull, inner_ty)),
                    );
                }
                "is_not_null" => {
                    return (
                        Ty::BOOL,
                        Vec::new(),
                        Vec::new(),
                        Some(MethodDispatch::PtrArith(PtrArithOp::IsNotNull, inner_ty)),
                    );
                }
                "addr" => {
                    let usize_ty = self
                        .ctx
                        .mk_ty(TyKind::Uint(glyim_core::primitives::UintTy::Usize));
                    return (
                        usize_ty,
                        Vec::new(),
                        Vec::new(),
                        Some(MethodDispatch::PtrArith(PtrArithOp::Addr, inner_ty)),
                    );
                }
                "add" | "sub" => {
                    // `p.add(n)` / `p.sub(n)` preserve the receiver's pointer type.
                    return (recv_ty, Vec::new(), Vec::new(), None);
                }
                "as_ptr" => {
                    // `*mut T` -> `*const T`; `*const T` -> itself.
                    let new_ty = match mutability {
                        glyim_core::primitives::Mutability::Mut => self.ctx.mk_ty(TyKind::RawPtr(
                            inner_ty,
                            glyim_core::primitives::Mutability::Not,
                        )),
                        glyim_core::primitives::Mutability::Not => recv_ty,
                    };
                    return (new_ty, Vec::new(), Vec::new(), None);
                }
                "as_mut_ptr" => {
                    // `*const T` -> `*mut T` (unsafe); `*mut T` -> itself.
                    let new_ty = match mutability {
                        glyim_core::primitives::Mutability::Not => self.ctx.mk_ty(TyKind::RawPtr(
                            inner_ty,
                            glyim_core::primitives::Mutability::Mut,
                        )),
                        glyim_core::primitives::Mutability::Mut => recv_ty,
                    };
                    return (new_ty, Vec::new(), Vec::new(), None);
                }
                _ => {}
            }
        }

        let mut steps: Vec<Ty> = Vec::new();
        let mut cur = Some(recv_ty);
        while let Some(t) = cur {
            steps.push(t);
            cur = self.ctx.deref_ty(t);
            if steps.len() >= 10 {
                break;
            }
        }
        // Autoref candidates: the receiver and its mutable/shared borrows.
        let autoref_steps = [
            recv_ty,
            self.ctx.mk_ref(Region::Erased, recv_ty, Mutability::Not),
            self.ctx.mk_ref(Region::Erased, recv_ty, Mutability::Mut),
        ];

        // PR1 guard: a step whose type contains `dyn Trait` (a `Box<dyn>`
        // receiver derefs to the `Dynamic` step) must never probe concrete
        // impls — the solver's unsizing arm would otherwise unify
        // `dyn Trait` with *every* implementing type and statically pick
        // the first impl, silently defeating vtable dispatch. Dyn
        // receivers are resolved by the `MethodDispatch::Dyn` fallback
        // below instead.
        fn contains_dynamic(ctx: &glyim_type::TyCtxMut, ty: Ty) -> bool {
            match ctx.ty_kind(ty) {
                TyKind::Dynamic(_, _) => true,
                TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) | TyKind::Slice(inner) => {
                    contains_dynamic(ctx, *inner)
                }
                TyKind::Array(inner, _) => contains_dynamic(ctx, *inner),
                TyKind::Adt(_, substs) | TyKind::Tuple(substs) => {
                    ctx.substitution_args(*substs).iter().any(|a| match a {
                        GenericArg::Ty(t) => contains_dynamic(ctx, *t),
                        _ => false,
                    })
                }
                _ => false,
            }
        }
        let recv_is_param = matches!(self.ctx.ty_kind(recv_ty), TyKind::Param(_));
        let collect_for =
            |this: &mut Self,
             step_ty: Ty|
             -> Vec<(Ty, Ty, Vec<Ty>, Vec<GenericArg>, Option<MethodDispatch>)> {
                let mut found: Vec<(Ty, Ty, Vec<Ty>, Vec<GenericArg>, Option<MethodDispatch>)> =
                    Vec::new();
                if contains_dynamic(this.ctx, step_ty) {
                    return found;
                }
                for (_id, item) in this.hir.items.iter_enumerated() {
                    if let glyim_hir::ItemKind::Impl(impl_item) = &item.kind {
                        // Instantiate the impl's generic params with *fresh
                        // inference variables* (not rigid `Param`s) so a generic
                        // self type like `impl<T> [T]` unifies with a concrete
                        // receiver `[u8]` (binding `T := u8`). `build_param_tys`
                        // yields `TyKind::Param`, which is rigid and cannot unify
                        // with a concrete type — that was why `impl str` /
                        // `impl<T> [T]` methods (`as_ptr`, `len`, …) never matched
                        // their primitive receivers.
                        let mut param_map: FxHashMap<Name, Ty> = FxHashMap::default();
                        for (i, gp) in impl_item.generic_params.iter().enumerate() {
                            let var = this.infer.new_ty_var(this.ctx);
                            let ty = this.ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
                            // Index and name both key the map: `resolve_type_ref`
                            // looks up by `Name`.
                            let _ = i;
                            param_map.insert(gp.name, ty);
                        }
                        let impl_self_ty = crate::tyconv::resolve_type_ref(
                            this.ctx,
                            this.infer,
                            this.def_map,
                            this.diagnostics,
                            &impl_item.self_ty,
                            &param_map,
                            span,
                        );
                        // `Self` is not a generic parameter, so `param_map` does
                        // not contain it. Method signatures written in terms of
                        // `Self` (`fn clone(&self) -> Self`, `fn
                        // strong_count(this: &Self)`) are resolved with this
                        // map below, so bind `Self` (and the `self` keyword) to
                        // the impl's self type, mirroring
                        // `tyconv::resolve_fn_sig`. Without it, `Self` falls
                        // through `resolve_path_type`'s param-map lookup and is
                        // reported as `T0001: unresolved type Self`.
                        let self_name = this.ctx.resolver().intern("Self");
                        let self_ty = this.infer.resolve_ty_shallow(this.ctx, impl_self_ty);
                        param_map.insert(self_name, self_ty);
                        param_map.insert(this.ctx.resolver().intern("self"), self_ty);
                        // Plan unstub-5 P5 (generic-body monomorphization): when the
                        // receiver is a *type parameter* (`f: F`, `&F`, `&mut F`), a
                        // concrete `impl Trait for AddOne`'s `Self` can never unify
                        // with the rigid param `F`. The hard `unify(Param, Adt)`
                        // below would emit a spurious `F vs Adt` error. Skip
                        // concrete-impl matching for generic receivers and let the
                        // generic-receiver fallback (lower in this fn) resolve the
                        // method from the bound trait's HIR, so `f.poll()` on a
                        // generic `F: MyFuture` type-checks instead of erroring.
                        if recv_is_param {
                            continue;
                        }
                        // Script 110/129: skip the slice impl (`impl<T> [T]`) and
                        // the builtin String impl (which resolves to AdtId 1050)
                        // when the receiver's *underlying* type is the `str`
                        // primitive — both bare `str` and `&str` (`&str` is
                        // `Ref(_, String, _)`). Otherwise every `s.len()` on a
                        // string literal reports an ambiguity between `str::len`
                        // and `<[T]>::len` / `String::len`.
                        //
                        // The `impl String` case is a bug in unify: it should not
                        // unify `Adt(1050)` (the builtin String struct) against
                        // `TyKind::String` (the str primitive). This skip is a
                        // targeted workaround at the candidate-collection site.
                        // Script 208: also match `TyKind::Adt(1050, _)` (the
                        // builtin `String` struct), not just `TyKind::String`
                        // (the str primitive). `impl String { fn len }` in
                        // string.g registers against Adt(1050), and the
                        // unrelated `impl str { fn len }` in str.g unifies
                        // against it too (unify treats the two as compatible);
                        // without this the receiver `String` produced
                        // "ambiguous method `len` found in multiple impls for
                        // type `Adt1050`". Cover references to either form.
                        let step_is_str_like = match this.ctx.ty_kind(step_ty) {
                            TyKind::String => true,
                            TyKind::Adt(id, _) if id.to_raw() == 1050 => true,
                            TyKind::Ref(_, inner, _) => match this.ctx.ty_kind(*inner) {
                                TyKind::String => true,
                                TyKind::Adt(id, _) if id.to_raw() == 1050 => true,
                                _ => false,
                            },
                            _ => false,
                        };
                        if step_is_str_like {
                            let is_slice_like = matches!(
                                impl_item.self_ty,
                                glyim_hir::TypeRef::Slice(_) | glyim_hir::TypeRef::Array { .. }
                            );
                            let is_string_adt = matches!(
                                this.ctx.ty_kind(impl_self_ty),
                                TyKind::Adt(id, _) if id.to_raw() == 1050
                            );
                            if is_slice_like || is_string_adt {
                                continue;
                            }
                        }
                        // Probe whether this impl's `Self` type unifies with the
                        // receiver *without* committing side effects (a non-matching
                        // candidate must not emit a spurious "mismatched types"
                        // diagnostic — only the ultimately-selected method may).
                        // Snapshot the inference table and the diagnostics buffer;
                        // roll both back if the probe fails.
                        let inf_snap = this.infer.snapshot();
                        let diag_len = this.diagnostics.len();
                        let matches = this.unify(step_ty, impl_self_ty, span);
                        if !matches {
                            this.infer.rollback_to(inf_snap);
                            this.diagnostics.truncate(diag_len);
                            continue;
                        }
                        // Track whether this impl actually contributed a
                        // candidate. `unify(step_ty, impl_self_ty)` above binds
                        // side effects (e.g. `impl<T> Option<Option<T>>`'s
                        // `unify(Adt(1010, [X]), Adt(1010, [Adt(1010, [T])]))`
                        // binds `X := Adt(1010, [T])`). If the impl has no
                        // method of the requested name (`flatten` when we asked
                        // for `unwrap`), the loop pushes nothing — but the
                        // binding would otherwise persist, orphaning X's real
                        // payload type and later surfacing as
                        // `Adt1010<?ty> vs i32`. Roll back unless a candidate
                        // is actually pushed.
                        let pushed_before = found.len();
                        for method in &impl_item.methods {
                            if method.name == method_name {
                                // Script 317: `param_map` currently holds only the
                                // impl's generic params (e.g. `T` from `impl<T>`).
                                // A method with its OWN generic params
                                // (`fn map<U>(self, f: fn(T) -> U) -> Option<U>`)
                                // needs those in scope too — otherwise `U` in the
                                // return type fell through to "unresolved type U".
                                //
                                // Build a per-method param map: impl generics
                                // (already fresh inference vars from the caller's
                                // setup) plus method generics as their own fresh
                                // vars. The `U` here is rigid in the method
                                // signature, but a fresh var is fine — the return
                                // type is unified against the call's expected
                                // return, which pins `U` at the call site.
                                let mut method_pm = param_map.clone();
                                for (i, gp) in method.generic_params.iter().enumerate() {
                                    let _ = i;
                                    let v = this.infer.new_ty_var(this.ctx);
                                    let ty = this.ctx.mk_ty(TyKind::Infer(InferVar::Ty(v)));
                                    method_pm.insert(gp.name, ty);
                                }
                                let return_ty = if let Some(return_ty_ref) = &method.return_ty {
                                    crate::tyconv::resolve_type_ref(
                                        this.ctx,
                                        this.infer,
                                        this.def_map,
                                        this.diagnostics,
                                        return_ty_ref,
                                        &method_pm,
                                        span,
                                    )
                                } else {
                                    Ty::UNIT
                                };
                                // Resolve the impl method's `FnDefId` from
                                // `body_owner_map` (populated by the typeck pass as
                                // it walks impl items). If this call site is checked
                                // *before* the impl item (e.g. `main` calling
                                // `f.poll()` where `f`'s `impl Future` is
                                // desugar-generated and appears later in the item
                                // list), `body_owner_map` misses — `hir.body_owners`
                                // is NOT a valid substitute because desugar bodies
                                // inherit their original owner id. Route through
                                // `Virtual(trait_id)` instead: monomorphization's
                                // devirtualizer consults the impl-method dispatch
                                // table (`TyCtx::impl_method_fns`), populated for
                                // *every* impl — including desugar-generated ones —
                                // by the time mono runs.
                                let fn_def_id: Option<FnDefId> = method.body.and_then(|bid| {
                                    this.body_owner_map
                                        .get(&bid)
                                        .copied()
                                        .map(|local| FnDefId::from_usize(local.index()))
                                });
                                let dispatch =
                                    fn_def_id.map(MethodDispatch::Static).or_else(|| {
                                        // Desugar-generated or not-yet-walked body: use
                                        // the impl's trait identity so mono can
                                        // devirtualize against the concrete receiver.
                                        impl_item
                                            .trait_ref
                                            .as_ref()
                                            .and_then(|tp| {
                                                crate::tyconv::resolve_path_to_trait_def_id(
                                                    this.def_map,
                                                    this.ctx,
                                                    tp,
                                                    span,
                                                )
                                            })
                                            .map(MethodDispatch::Virtual)
                                    });
                                if dbg_flags::cand_push() {
                                    let mn = this.ctx.name_str(method_name).to_string();
                                    if mn == "len" {
                                        let step_kind = format!("{:?}", this.ctx.ty_kind(step_ty));
                                        let self_kind =
                                            format!("{:?}", this.ctx.ty_kind(impl_self_ty));
                                        let hir_kind = format!("{:?}", impl_item.self_ty);
                                        eprintln!(
                                            "[CAND] method={mn} step_ty={step_kind} hir_self={hir_kind} resolved={self_kind}"
                                        );
                                    }
                                }
                                // (a) Formals for closure seeding.
                                // (b) Method's OWN generic args — appended
                                //     to the call's `substs` so codegen sees
                                //     a fully-substituted sig. The registered
                                //     sig's generic params are
                                //     [impl generics..., method generics...];
                                //     the call site carries the receiver's
                                //     args only, so without this the method's
                                //     `Param(1)` (e.g. `U` on `Option::map`)
                                //     is never substituted and codegen hits
                                //     `UnknownType` on the closure's ABI.
                                let formal_tys: Vec<Ty> = if need_formals {
                                    let self_name = this.ctx.resolver().intern("self");
                                    let skip = usize::from(
                                        method
                                            .params
                                            .first()
                                            .is_some_and(|pp| pp.name == self_name),
                                    );
                                    // Resolve each `method_pm` value through the
                                    // inference table before building formals.
                                    // The impl's `T` is bound (by the candidate
                                    // unify above) to the receiver's payload,
                                    // but `method_pm["T"]` still holds the raw
                                    // `Infer` var. Seeding a closure param with
                                    // that raw var makes the closure body's
                                    // `s.method()` dispatch against an
                                    // unresolved var — `no method found`
                                    // (thread.g's `Option<&String>.map(|s|
                                    // s.as_str())`). Resolving first gives the
                                    // closure `s: &String` (concrete), so its
                                    // methods resolve.
                                    let resolved_pm: rustc_hash::FxHashMap<Name, Ty> = method_pm
                                        .iter()
                                        .map(|(n, t)| {
                                            (*n, this.infer.resolve_ty_shallow(this.ctx, *t))
                                        })
                                        .collect();
                                    method
                                        .params
                                        .iter()
                                        .skip(skip)
                                        .map(|pp| {
                                            if let Some(tr) = &pp.ty {
                                                let t = crate::tyconv::resolve_type_ref(
                                                    this.ctx,
                                                    this.infer,
                                                    this.def_map,
                                                    this.diagnostics,
                                                    tr,
                                                    &resolved_pm,
                                                    span,
                                                );
                                                if this.ctx.is_unresolved(t) {
                                                    let v = this.infer.new_ty_var(this.ctx);
                                                    this.ctx.mk_ty(TyKind::Infer(InferVar::Ty(v)))
                                                } else {
                                                    t
                                                }
                                            } else {
                                                let v = this.infer.new_ty_var(this.ctx);
                                                this.ctx.mk_ty(TyKind::Infer(InferVar::Ty(v)))
                                            }
                                        })
                                        .collect()
                                } else {
                                    Vec::new()
                                };
                                // CT-2 M3.4: an unmapped method-generic is a
                                // tokenless unknown fill (nothing diagnosed
                                // here); computed outside the closure so the
                                // mutable ctx borrow stays free.
                                let missing_generic_fill = this.ctx.unknown_ty();
                                let method_own_generics: Vec<GenericArg> = method
                                    .generic_params
                                    .iter()
                                    .map(|gp| {
                                        method_pm.get(&gp.name).copied().map_or(
                                            GenericArg::Ty(missing_generic_fill),
                                            GenericArg::Ty,
                                        )
                                    })
                                    .collect();
                                found.push((
                                    impl_self_ty,
                                    return_ty,
                                    formal_tys,
                                    method_own_generics,
                                    dispatch,
                                ));
                            }
                        }
                        // If this impl matched the receiver's self-type but had
                        // no method of the requested name, discard the unify
                        // bindings it installed — otherwise they leak. Every
                        // `impl<T> Option<T>` visited for a call to a name it
                        // doesn't define would otherwise leave
                        // `X := <that impl's T>` behind (e.g.
                        // `impl<T> Option<Option<T>>` visited for `.unwrap()`
                        // binds the receiver's payload var to a nested Option),
                        // orphaning the real payload type.
                        if found.len() == pushed_before {
                            this.infer.rollback_to(inf_snap);
                            this.diagnostics.truncate(diag_len);
                        }
                    }
                }
                found
            };

        // For primitive slice/str receivers, consult the builtin method table
        // *before* the user-impl scan. `slice.g` / `str.g` declare `fn len` as
        // an empty compiler-intrinsic stub (the real lowering extracts field
        // 1 of the fat pointer in codegen), and `is_empty` etc. call
        // `self.len()`. If the impl scan runs first, `self.len()` resolves to
        // the empty stub body and the caller reads uninitialized memory —
        // which is what made the `--emit=exec` hello binary print nothing.
        // The builtin table only contains methods with real intrinsic
        // lowerings, so falling through to the impl scan on a miss (e.g.
        // `first`, `get`, `reverse`) is still correct.
        // ADT-BUILTIN-FIRST: the stdlib's `String`/`Vec`/`Box` are
        // `TyKind::Adt(1050/1020/1040, _)` at the receiver, NOT
        // `TyKind::String` (which is the primitive `str`-like type). The
        // guard previously matched only the primitive forms, so
        // `s.len()` on a `String` skipped the builtin table and resolved
        // to the stdlib's empty `str::len` stub — returning uninitialized
        // memory (0). Match the builtin ADT ids too.
        let is_builtin_adt = |this: &Self, t: Ty| -> bool {
            matches!(
                this.ctx.ty_kind(t),
                // 1016..=1019 | 1021: sync.g atomics. Their real
                // implementations are the builtin method table (and the
                // LLVM/interp atomic intrinsics), not the stdlib's generic
                // load/store bodies; prefer the builtin table so the stdlib
                // impls are shadowed, matching the codegen assumption.
                TyKind::Adt(id, _)
                    if matches!(
                        id.to_raw(),
                        1016..=1019 | 1020 | 1021 | 1040 | 1050
                    )
            )
        };
        // P1-C1 (`into` tail): Copy primitive receivers must consult
        // `try_builtin_method` *before* the user-impl scan. Otherwise
        // `i32.into()` resolves to the stdlib blanket impl
        // `impl<T> Into<T> for T` (convert.g), whose body is not
        // collected into the mono set — LLVM emits a `declare` with no
        // `define` and the linker fails with `Undefined symbols:
        // ___glyim_fn_477`. This has to be a *pre-check* (not just the
        // `candidates.is_empty()` fallback further down) because the
        // impl scan finds the blanket impl before that fallback runs.
        //
        // The set is deliberately narrow: arithmetic primitives plus
        // `bool`/`char`, along with their `Ref`/`RawPtr`/`Tuple`/
        // `FnPtr`/`FnDef` forms. ADT receivers (including user-defined
        // Copy structs) are excluded so a user `impl Into<X> for
        // MyStruct` is not shadowed by the sentinel.
        let is_primitive_copy_shape = |this: &Self, t: Ty| -> bool {
            let direct = matches!(
                this.ctx.ty_kind(t),
                TyKind::Int(_)
                    | TyKind::Uint(_)
                    | TyKind::Float(_)
                    | TyKind::Bool
                    | TyKind::Char
                    | TyKind::RawPtr(_, _)
                    | TyKind::Tuple(_)
                    | TyKind::FnPtr(_)
                    | TyKind::FnDef(_, _)
            );
            if direct {
                return true;
            }
            matches!(
                this.ctx.ty_kind(t),
                TyKind::Ref(_, inner, _)
                    if matches!(
                        this.ctx.ty_kind(*inner),
                        TyKind::Int(_)
                            | TyKind::Uint(_)
                            | TyKind::Float(_)
                            | TyKind::Bool
                            | TyKind::Char
                            | TyKind::RawPtr(_, _)
                            | TyKind::Tuple(_)
                            | TyKind::FnPtr(_)
                            | TyKind::FnDef(_, _)
                    )
            )
        };
        if matches!(
            self.ctx.ty_kind(recv_ty),
            TyKind::Slice(_) | TyKind::Array(..) | TyKind::String
        ) || is_builtin_adt(self, recv_ty)
            || is_primitive_copy_shape(self, recv_ty)
            || matches!(
                self.ctx.ty_kind(recv_ty),
                TyKind::Ref(_, inner, _)
                    if matches!(
                        self.ctx.ty_kind(*inner),
                        TyKind::Slice(_) | TyKind::Array(..) | TyKind::String
                    ) || is_builtin_adt(self, *inner)
            )
        {
            for &step in steps.iter().chain(autoref_steps.iter()) {
                if let Some((out_ty, fn_id)) = self.try_builtin_method(step, method_name) {
                    return (
                        out_ty,
                        Vec::new(),
                        Vec::new(),
                        Some(MethodDispatch::Builtin(fn_id)),
                    );
                }
            }
        }

        let mut candidates: Vec<(Ty, Ty, Vec<Ty>, Vec<GenericArg>, Option<MethodDispatch>)> =
            Vec::new();
        for &step in steps.iter().chain(autoref_steps.iter()) {
            let found = collect_for(self, step);
            if !found.is_empty() {
                candidates = found;
                break;
            }
        }

        if candidates.is_empty() {
            // Builtin inherent methods on builtin ADT receivers (`Vec`/`String`/
            // `Result`/`Option`/slice/`str`) that have no user `impl` block.
            // Must be checked before the generic-receiver fallback, which only
            // applies to type-parameter receivers.
            for &step in steps.iter().chain(autoref_steps.iter()) {
                if let Some((out_ty, fn_id)) = self.try_builtin_method(step, method_name) {
                    return (
                        out_ty,
                        Vec::new(),
                        Vec::new(),
                        Some(MethodDispatch::Builtin(fn_id)),
                    );
                }
            }
            // Concrete ADT receiver with `impl Trait for Self`: resolve inherited
            // trait methods (including defaults the impl block does not override)
            // — e.g. `Stdout: Write` inherits `write_all` from `trait Write`. The
            // impl-scan above only sees methods declared directly in the
            // `impl Write for Stdout` block, so defaults fall through here.
            if let glyim_type::TyKind::Adt(_adt_id, _recv_subst) = self.ctx.ty_kind(recv_ty) {
                let self_name = self.ctx.resolver().intern("Self");
                let mut pm: FxHashMap<Name, Ty> = FxHashMap::default();
                pm.insert(self_name, recv_ty);
                let recv_ty_copy = recv_ty;
                'concrete: for item in self.hir.items.iter() {
                    if let glyim_hir::ItemKind::Impl(impl_item) = &item.kind {
                        let Some(trait_path) = &impl_item.trait_ref else {
                            continue;
                        };
                        let param_map =
                            crate::tyconv::build_param_tys(self.ctx, &impl_item.generic_params);
                        let impl_self_ty = crate::tyconv::resolve_type_ref(
                            self.ctx,
                            self.infer,
                            self.def_map,
                            self.diagnostics,
                            &impl_item.self_ty,
                            &param_map,
                            span,
                        );
                        // Probe receiver compatibility without committing diagnostics.
                        let inf_snap = self.infer.snapshot();
                        let diag_len = self.diagnostics.len();
                        let ok = self.unify(recv_ty_copy, impl_self_ty, span);
                        if !ok {
                            self.infer.rollback_to(inf_snap);
                            self.diagnostics.truncate(diag_len);
                            continue;
                        }
                        let Some(trait_id) = crate::tyconv::resolve_path_to_trait_def_id(
                            self.def_map,
                            self.ctx,
                            trait_path,
                            span,
                        ) else {
                            continue;
                        };
                        // Prefer an impl-provided override of the method.
                        for m in &impl_item.methods {
                            if m.name == method_name {
                                if let Some(body_id) = m.body {
                                    let local = self
                                        .body_owner_map
                                        .get(&body_id)
                                        .copied()
                                        .unwrap_or_else(|| self.hir.body_owners[body_id]);
                                    let return_ty = if let Some(rt) = &m.return_ty {
                                        crate::tyconv::resolve_type_ref(
                                            self.ctx,
                                            self.infer,
                                            self.def_map,
                                            self.diagnostics,
                                            rt,
                                            &pm,
                                            span,
                                        )
                                    } else {
                                        Ty::UNIT
                                    };
                                    candidates.push((
                                        recv_ty,
                                        return_ty,
                                        Vec::new(),
                                        Vec::new(),
                                        Some(MethodDispatch::Static(FnDefId::from_usize(
                                            local.index(),
                                        ))),
                                    ));
                                    break 'concrete;
                                }
                            }
                        }
                        // Otherwise resolve from the trait's HIR (default method).
                        for trait_item in self.hir.items.iter() {
                            if let glyim_hir::ItemKind::Trait(ti) = &trait_item.kind {
                                let tp = glyim_hir::Path {
                                    segments: vec![glyim_hir::PathSegment {
                                        name: trait_item.name,
                                        generic_args: None,
                                    }],
                                    kind: glyim_core::path::PathKind::Plain,
                                };
                                let Some(local) = crate::tyconv::resolve_path_to_local_def_id(
                                    self.ctx,
                                    self.def_map,
                                    &tp,
                                ) else {
                                    continue;
                                };
                                if TraitDefId::from_usize(local.index()) != trait_id {
                                    continue;
                                }
                                for m in &ti.methods {
                                    if m.name == method_name {
                                        let return_ty = if let Some(rt) = &m.return_ty {
                                            crate::tyconv::resolve_type_ref(
                                                self.ctx,
                                                self.infer,
                                                self.def_map,
                                                self.diagnostics,
                                                rt,
                                                &pm,
                                                span,
                                            )
                                        } else {
                                            Ty::UNIT
                                        };
                                        if let Some(body_id) = m.default_body {
                                            // TRAIT-DEFAULT-FALLBACK: only
                                            // resolve a `Static` FnDefId
                                            // when the impl-checking pass
                                            // actually recorded a
                                            // `body_owner_map` entry for the
                                            // default body. Previously this
                                            // used `hir.body_owners[body_id]`
                                            // — a *different* id space that
                                            // pointed at an unrelated body,
                                            // so `impl T for P { }; p.m()`
                                            // called a garbage function
                                            // (silent wrong value). If the
                                            // pass couldn't check the body
                                            // (unresolvable assoc types),
                                            // fall through to `Virtual` —
                                            // which surfaces a clean
                                            // diagnostic instead.
                                            match self.body_owner_map.get(&body_id).copied() {
                                                Some(local) => {
                                                    candidates.push((
                                                        recv_ty,
                                                        return_ty,
                                                        Vec::new(),
                                                        Vec::new(),
                                                        Some(MethodDispatch::Static(
                                                            FnDefId::from_usize(local.index()),
                                                        )),
                                                    ));
                                                }
                                                None => {
                                                    candidates.push((
                                                        recv_ty,
                                                        return_ty,
                                                        Vec::new(),
                                                        Vec::new(),
                                                        Some(MethodDispatch::Virtual(trait_id)),
                                                    ));
                                                }
                                            }
                                        } else {
                                            candidates.push((
                                                recv_ty,
                                                return_ty,
                                                Vec::new(),
                                                Vec::new(),
                                                Some(MethodDispatch::Virtual(trait_id)),
                                            ));
                                        }
                                        break 'concrete;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // PR1: method dispatch on a `dyn Trait` receiver (`d.speak()`
            // where `d: Box<dyn Speak>`). The concrete impl is unknown
            // statically — it lives in the receiver's vtable — so resolve
            // the method from the trait definition carried by the
            // `TyKind::Dynamic` binder, substituting `Self` with the
            // peeled receiver base type (the `dyn` type itself) for the
            // signature's return/argument types, and dispatch via
            // `MethodDispatch::Dyn`. Peel `Ref`/`RawPtr` layers, then one
            // `Box` deref step (`Box<dyn T>` -> `dyn T`).
            {
                fn dyn_trait_of(
                    ctx: &glyim_type::TyCtxMut,
                    ty: Ty,
                ) -> Option<(glyim_core::def_id::TraitDefId, Ty)> {
                    let mut base = ty;
                    while let TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) =
                        ctx.ty_kind(base)
                    {
                        base = *inner;
                    }
                    // One Box deref step: `Box<dyn T>` is `Adt(1040, [dyn T])`.
                    if let TyKind::Adt(box_id, substs) = ctx.ty_kind(base)
                        && box_id.to_raw() == 1040
                    {
                        let args = ctx.substitution_args(*substs);
                        if let Some(glyim_type::GenericArg::Ty(inner)) = args.first()
                            && matches!(ctx.ty_kind(*inner), TyKind::Dynamic(_, _))
                        {
                            base = *inner;
                        }
                    }
                    if let TyKind::Dynamic(binder, _) = ctx.ty_kind(base) {
                        let preds = binder.as_ref().skip_binder();
                        for p in preds.iter() {
                            if let glyim_type::Predicate::Trait(tp) = p {
                                return Some((tp.trait_ref.def_id, base));
                            }
                        }
                    }
                    None
                }
                if let Some((tid, dyn_base)) = dyn_trait_of(self.ctx, recv_ty) {
                    let self_name = self.ctx.resolver().intern("Self");
                    let mut pm: FxHashMap<Name, Ty> = FxHashMap::default();
                    pm.insert(self_name, dyn_base);
                    'dyn_found: for item in self.hir.items.iter() {
                        let glyim_hir::ItemKind::Trait(trait_item) = &item.kind else {
                            continue;
                        };
                        let tp = glyim_hir::Path {
                            segments: vec![glyim_hir::PathSegment {
                                name: item.name,
                                generic_args: None,
                            }],
                            kind: glyim_core::path::PathKind::Plain,
                        };
                        let Some(local) = crate::tyconv::resolve_path_to_local_def_id(
                            self.ctx,
                            self.def_map,
                            &tp,
                        ) else {
                            continue;
                        };
                        if glyim_core::def_id::TraitDefId::from_usize(local.index()) != tid {
                            continue;
                        }
                        for m in &trait_item.methods {
                            if m.name == method_name {
                                let return_ty = if let Some(rt) = &m.return_ty {
                                    crate::tyconv::resolve_type_ref(
                                        self.ctx,
                                        self.infer,
                                        self.def_map,
                                        self.diagnostics,
                                        rt,
                                        &pm,
                                        span,
                                    )
                                } else {
                                    Ty::UNIT
                                };
                                let self_param_name = self.ctx.resolver().intern("self");
                                let skip = usize::from(
                                    m.params
                                        .first()
                                        .is_some_and(|pp| pp.name == self_param_name),
                                );
                                let formals: Vec<Ty> = m
                                    .params
                                    .iter()
                                    .skip(skip)
                                    .map(|pp| match &pp.ty {
                                        Some(tr) => crate::tyconv::resolve_type_ref(
                                            self.ctx,
                                            self.infer,
                                            self.def_map,
                                            self.diagnostics,
                                            tr,
                                            &pm,
                                            span,
                                        ),
                                        None => Ty::UNIT,
                                    })
                                    .collect();
                                candidates.push((
                                    recv_ty,
                                    return_ty,
                                    formals,
                                    Vec::new(),
                                    Some(MethodDispatch::Dyn(tid)),
                                ));
                                break 'dyn_found;
                            }
                        }
                    }
                }
            }
            // Plan unstub-5 P5: method dispatch on a *generic* receiver
            // (`f.poll()` where `f: F` and `F: MyFuture`). No impl's `Self`
            // unifies with a type param, so the impl scan above finds nothing.
            // Instead, resolve the method from the bound trait's HIR
            // definition, substituting `Self` → the receiver type so associated
            // types in the signature (`Self::Output`) project correctly.
            // Plan stdlib-green: a generic *reference* receiver (`&mut R` /
            // `&R` where `R: Trait`) also carries the param's trait bounds.
            // The autoref step wraps the param in a `Ref`, so unwrap it before
            // looking up bounds — otherwise `&mut R: Read` methods (`read`)
            // are never found and fall through to "no method".
            let recv_param = match self.ctx.ty_kind(recv_ty) {
                TyKind::Param(p) => Some(p.clone()),
                TyKind::Ref(_, inner, _) => match self.ctx.ty_kind(*inner) {
                    TyKind::Param(p) => Some(p.clone()),
                    _ => None,
                },
                _ => None,
            };
            if let Some(param) = recv_param {
                let traits = self
                    .ctx
                    .param_bounds_for(param.name)
                    .map(<[(glyim_core::Name, glyim_core::TraitDefId)]>::to_vec);
                if let Some(traits) = traits {
                    let self_name = self.ctx.resolver().intern("Self");
                    let mut pm: FxHashMap<Name, Ty> = FxHashMap::default();
                    pm.insert(self_name, recv_ty);
                    for (bound_name, tid) in traits {
                        for item in self.hir.items.iter() {
                            if let glyim_hir::ItemKind::Trait(trait_item) = &item.kind {
                                if self.ctx.name_str(item.name) != self.ctx.name_str(bound_name) {
                                    continue;
                                }
                                for m in &trait_item.methods {
                                    if m.name == method_name {
                                        let return_ty = if let Some(rt) = &m.return_ty {
                                            crate::tyconv::resolve_type_ref(
                                                self.ctx,
                                                self.infer,
                                                self.def_map,
                                                self.diagnostics,
                                                rt,
                                                &pm,
                                                span,
                                            )
                                        } else {
                                            Ty::UNIT
                                        };
                                        candidates.push((
                                            recv_ty,
                                            return_ty,
                                            Vec::new(),
                                            Vec::new(),
                                            Some(MethodDispatch::Virtual(tid)),
                                        ));
                                        break;
                                    }
                                }
                            }
                        }
                        if !candidates.is_empty() {
                            break;
                        }
                    }
                }
            }

            if candidates.is_empty() {
                self.diagnostics.push(GlyimDiagnostic::type_error(
                    span,
                    format!(
                        "no method `{}` found for type",
                        self.ctx.name_str(method_name)
                    ),
                ));
                // Plan §22.1 (prereq for "Generate impl"): if the method name is
                // declared by a trait in this crate, surface a `trait_not_implemented`
                // diagnostic naming that trait and the receiver type, so the LSP can
                // offer to synthesize `impl Trait for Type { }`.
                let recv_name = PrintTy::new(recv_ty, &*self.ctx).to_string();
                for item in self.hir.items.iter() {
                    if let glyim_hir::ItemKind::Trait(trait_item) = &item.kind {
                        if trait_item.methods.iter().any(|m| m.name == method_name) {
                            self.diagnostics
                                .push(GlyimDiagnostic::trait_not_implemented(
                                    span,
                                    self.ctx.name_str(item.name),
                                    recv_name.clone(),
                                ));
                            break;
                        }
                    }
                }
                // CT-2 M3.4: the failure diagnostics were already pushed in
                // the scan loop; the returned shape claims no new fact, so
                // it is the tokenless unknown fill.
                return (self.ctx.unknown_ty(), Vec::new(), Vec::new(), None);
            }
        }

        // Script 79: when multiple candidates match, prefer candidates
        // whose impl self_ty is *not* a fresh inference variable (either
        // directly or nested inside a Slice/Ref/Array/Adt). The slice impl
        // `impl<T> [T]` matches a `str` receiver only because `T` unifies
        // with anything; the `str` impl matches with no inference vars at
        // all. Preferring the concrete one resolves the `len`/`as_ptr`
        // ambiguity family without weakening true ambiguity detection.
        //
        // Script 77's narrower filter only checked the top-level TyKind; it
        // missed `Slice(InferVar)` (a slice of an inference var) and
        // `Ref(_, InferVar, _)` (borrow of an inference var), which is what
        // `impl<T> [T]` actually produces.
        if candidates.len() > 1 {
            fn has_infer_var(ctx: &glyim_type::TyCtxMut, ty: glyim_type::Ty) -> bool {
                match ctx.ty_kind(ty) {
                    glyim_type::TyKind::Infer(_) => true,
                    glyim_type::TyKind::Slice(inner) => has_infer_var(ctx, *inner),
                    glyim_type::TyKind::Array(inner, _) => has_infer_var(ctx, *inner),
                    glyim_type::TyKind::Ref(_, inner, _) => has_infer_var(ctx, *inner),
                    glyim_type::TyKind::RawPtr(inner, _) => has_infer_var(ctx, *inner),
                    glyim_type::TyKind::Tuple(substs) => {
                        let args = ctx.substitution_args(*substs);
                        args.iter().any(|a| match a {
                            glyim_type::GenericArg::Ty(t) => has_infer_var(ctx, *t),
                            _ => false,
                        })
                    }
                    glyim_type::TyKind::Adt(_, substs) => {
                        let args = ctx.substitution_args(*substs);
                        args.iter().any(|a| match a {
                            glyim_type::GenericArg::Ty(t) => has_infer_var(ctx, *t),
                            _ => false,
                        })
                    }
                    _ => false,
                }
            }
            let concrete: Vec<_> = candidates
                .iter()
                .filter(|(self_ty, _, _, _, _)| !has_infer_var(&*self.ctx, *self_ty))
                .cloned()
                .collect();
            if !concrete.is_empty() {
                candidates = concrete;
            }
        }
        if candidates.len() > 1 {
            let list: Vec<String> = candidates
                .iter()
                .map(|(self_ty, _, _, _, _)| format!("  {}", PrintTy::new(*self_ty, &*self.ctx)))
                .collect();
            self.diagnostics.push(GlyimDiagnostic::type_error(
                span,
                format!(
                    "ambiguous method `{}` found in multiple impls for type `{}`:\n{}",
                    self.ctx.name_str(method_name),
                    PrintTy::new(recv_ty, &*self.ctx),
                    list.join("\n")
                ),
            ));
            // Still return the first candidate's type so downstream typing is
            // not worse than before; the diagnostic is the real signal.
            return (
                candidates[0].1,
                candidates[0].2.clone(),
                candidates[0].3.clone(),
                None,
            );
        }

        (
            candidates[0].1,
            candidates[0].2.clone(),
            candidates[0].3.clone(),
            candidates[0].4.clone(),
        )
    }

    /// Resolve `IntoIterator::into_iter` for `recv_ty` with **exact** receiver
    /// matching: the impl's declared self type must be structurally the same
    /// ADT as `recv_ty` (same `AdtId`). No autoref, no autoderef.
    ///
    /// Required for `for x in v` (v: Vec<T>): the generic
    /// `resolve_trait_method_fn` walks `Vec<T> -> [T] -> &[T]` and matches
    /// `impl IntoIterator for &[T]` (Item = &T) *before* the correct
    /// `impl IntoIterator for Vec<T>` (Item = T), yielding a slice iterator
    fn resolve_into_iter_exact(
        &mut self,
        recv_ty: Ty,
        span: Span,
    ) -> Option<(FnDefId, glyim_type::Substitution)> {
        let recv_adt = match self.ctx.ty_kind(recv_ty) {
            TyKind::Adt(id, _) => *id,
            _ => return None,
        };
        let trait_name = self.ctx.resolver().intern("IntoIterator");
        let method_name = self.ctx.resolver().intern("into_iter");
        for (_id, item) in self.hir.items.iter_enumerated() {
            let glyim_hir::ItemKind::Impl(impl_item) = &item.kind else {
                continue;
            };
            let Some(trait_path) = &impl_item.trait_ref else {
                continue;
            };
            let Some(last) = trait_path.segments.last() else {
                continue;
            };
            if last.name != trait_name {
                continue;
            }
            let mut param_map: FxHashMap<Name, Ty> = FxHashMap::default();
            for gp in &impl_item.generic_params {
                let var = self.infer.new_ty_var(self.ctx);
                param_map.insert(gp.name, self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(var))));
            }
            let impl_self_ty = crate::tyconv::resolve_type_ref(
                self.ctx,
                self.infer,
                self.def_map,
                &mut Vec::new(),
                &impl_item.self_ty,
                &param_map,
                span,
            );
            let impl_adt = match self.ctx.ty_kind(impl_self_ty) {
                TyKind::Adt(id, _) => *id,
                _ => continue,
            };
            if impl_adt != recv_adt {
                continue;
            }
            // Probe-unify (bind impl inference vars to the receiver's
            // concrete args). Snapshot first so a failed match leaves no
            // side effects; on success we do not need the result.
            let snap = self.infer.snapshot();
            let infer = &mut *self.infer;
            let unified = infer.unify(self.ctx, impl_self_ty, recv_ty, span).is_ok();
            if !unified {
                self.infer.rollback_to(snap);
                continue;
            }
            for method in &impl_item.methods {
                if method.name != method_name {
                    continue;
                }
                let Some(body_id) = method.body else {
                    continue;
                };
                // `body_owner_map` is the id space typeck actually
                // allocated FnDefIds in (populated by
                // `pre_allocate_impl_method_ids` before any body check).
                // `hir.body_owners` is a *separate* HIR id space and
                // points at an unrelated body — using it produced
                // `[X0000] MIR body not found for DefId LocalDefId(252)`
                // because FnDefId(252) is not where the lowered
                // `into_iter` body lives. Match the working
                // `resolve_trait_method_fn` at check_expr.rs:~4586.
                let local = match self.body_owner_map.get(&body_id).copied() {
                    Some(l) => l,
                    None => continue,
                };
                let fn_def_id = FnDefId::from_usize(local.index());
                let recv_substs = match self.ctx.ty_kind(recv_ty) {
                    TyKind::Adt(_, s) => *s,
                    _ => self.ctx.intern_substitution(vec![]),
                };
                return Some((fn_def_id, recv_substs));
            }
        }
        None
    }

    /// Resolve a path-qualified trait method call `Trait::method(receiver, ..)`
    /// to the concrete impl function for the given *receiver* type (static
    /// dispatch). Scans `impl Trait for Type` items, selects the one whose
    /// trait matches `trait_def_id` and whose `Self` type unifies with the
    /// receiver (with autoref/auto-deref, mirroring `resolve_method_call`),
    /// and returns that impl method's `FnDefId`.
    fn resolve_trait_method_fn(
        &mut self,
        recv_ty: Ty,
        trait_def_id: TraitDefId,
        method_name: Name,
        span: Span,
    ) -> Option<(FnDefId, glyim_type::Substitution)> {
        // Receiver candidate types: the receiver as-is, then autoref
        // (`&`/`&mut`), then successive structural derefs — same priority as
        // `resolve_method_call`.
        let mut steps: Vec<Ty> = Vec::new();
        let mut cur = Some(recv_ty);
        while let Some(t) = cur {
            steps.push(t);
            cur = self.ctx.deref_ty(t);
            if steps.len() >= 10 {
                break;
            }
        }
        let autoref_steps = [
            recv_ty,
            self.ctx.mk_ref(Region::Erased, recv_ty, Mutability::Not),
            self.ctx.mk_ref(Region::Erased, recv_ty, Mutability::Mut),
        ];

        for _step in steps.iter().chain(autoref_steps.iter()) {
            for (_id, item) in self.hir.items.iter_enumerated() {
                if let glyim_hir::ItemKind::Impl(impl_item) = &item.kind {
                    // The impl must be for the target trait.
                    let Some(trait_path) = &impl_item.trait_ref else {
                        continue;
                    };
                    let Some(impl_trait_id) = crate::tyconv::resolve_path_to_trait_def_id(
                        self.def_map,
                        self.ctx,
                        trait_path,
                        span,
                    ) else {
                        continue;
                    };
                    if impl_trait_id != trait_def_id {
                        continue;
                    }
                    let mut param_map: FxHashMap<Name, Ty> = FxHashMap::default();
                    for gp in &impl_item.generic_params {
                        let var = self.infer.new_ty_var(self.ctx);
                        let ty = self.ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
                        param_map.insert(gp.name, ty);
                    }
                    let impl_self_ty = crate::tyconv::resolve_type_ref(
                        self.ctx,
                        self.infer,
                        self.def_map,
                        self.diagnostics,
                        &impl_item.self_ty,
                        &param_map,
                        span,
                    );
                    // Probe receiver compatibility *without* emitting
                    // diagnostics: `InferCtx::unify` returns `Result` and only
                    // `FnCtxt::unify` pushes to the diagnostics vec. The
                    // receiver may match `Self`, `&Self` (for `&self`
                    // methods), or `&mut Self`.
                    let ref_self = self
                        .ctx
                        .mk_ref(Region::Erased, impl_self_ty, Mutability::Not);
                    let ref_mut_self =
                        self.ctx
                            .mk_ref(Region::Erased, impl_self_ty, Mutability::Mut);
                    // LL-11: snapshot the inference table + diagnostics before
                    // probing so a *failed* match does not leave permanent
                    // unification side effects (a fresh `?T` receiver would
                    // otherwise be bound to the first impl probed). `collect_for`
                    // (the candidate scan) already does this; mirror it here.
                    let inf_snap = self.infer.snapshot();
                    let diag_len = self.diagnostics.len();
                    let infer = &mut *self.infer;
                    let recv_steps = steps
                        .iter()
                        .chain(autoref_steps.iter())
                        .copied()
                        .collect::<Vec<_>>();
                    let self_matches = recv_steps.iter().any(|&rt| {
                        infer.unify(self.ctx, rt, impl_self_ty, span).is_ok()
                            || infer.unify(self.ctx, rt, ref_self, span).is_ok()
                            || infer.unify(self.ctx, rt, ref_mut_self, span).is_ok()
                    });
                    if !self_matches {
                        self.infer.rollback_to(inf_snap);
                        self.diagnostics.truncate(diag_len);
                        continue;
                    }
                    for method in &impl_item.methods {
                        if method.name == method_name {
                            if let Some(body_id) = method.body {
                                let local = self
                                    .body_owner_map
                                    .get(&body_id)
                                    .copied()
                                    .unwrap_or_else(|| self.hir.body_owners[body_id]);
                                // Collect the impl's generic params in
                                // declaration order, resolved through the
                                // inference table so a `<T>` impl called
                                // at `T = i32` produces `[i32]` — not
                                // `[Infer(TyVar)]`. The `self_matches`
                                // probe above already unified each param
                                // with the receiver's concrete type.
                                // Returning the substitution lets the
                                // caller build `FnDef(id, [i32])`
                                // instead of `FnDef(id, [])`, which is
                                // what makes the method's body substitute
                                // `T := i32` before codegen (otherwise
                                // `TyKind::Param(0)` reaches LLVM).
                                let resolved_params: Vec<GenericArg> = impl_item
                                    .generic_params
                                    .iter()
                                    .filter_map(|gp| {
                                        param_map.get(&gp.name).map(|t| {
                                            GenericArg::Ty(
                                                self.infer.resolve_ty_shallow(self.ctx, *t),
                                            )
                                        })
                                    })
                                    .collect();
                                let substs = self.ctx.intern_substitution(resolved_params);
                                return Some((FnDefId::from_usize(local.index()), substs));
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn extract_return_ty(&mut self, fn_ty: Ty, _span: Span) -> Ty {
        match self.ctx.ty_kind(fn_ty) {
            TyKind::FnDef(_, _) | TyKind::FnPtr(_) => self.fresh_infer_ty(),
            _ => fn_ty,
        }
    }

    fn lookup_field_ty_with_substs(
        &mut self,
        adt_id: AdtId,
        field_name: Name,
        span: Span,
        substs: glyim_type::Substitution,
    ) -> Ty {
        let adt_def = if let Some(def) = self.ctx.adt_def(adt_id) {
            def
        } else {
            // CT-2 M3.4: emit + carry the minted token.
            let token = emit_error_diag(
                &mut *self.diagnostics,
                GlyimDiagnostic::type_error(span, "unknown ADT in field lookup"),
            );
            return self.error_ty_from(token);
        };
        // Clone the field type so the `adt_def` borrow ends before the
        // `&mut self` call to `substitute_type`.
        let field_ty = adt_def
            .fields
            .iter()
            .find(|f| f.name == field_name)
            .map(|f| f.ty);
        if let Some(field_ty) = field_ty {
            self.substitute_type(field_ty, substs, span)
        } else {
            // CT-2 M3.4: emit + carry the minted token.
            let token = emit_error_diag(
                &mut *self.diagnostics,
                GlyimDiagnostic::type_error(
                    span,
                    format!("no field `{}` on type", self.ctx.name_str(field_name)),
                ),
            );
            self.error_ty_from(token)
        }
    }
}

/// HIR -> `glyim-gsx` AST bridge: convert a HIR GSX view (`GsxExpr`, whose
/// names are interned in `interner` — normally `CrateHir::interner`) into a
/// `glyim-gsx` AST node.
///
/// This is the public, free-function form of the former `FnCtxt` method of
/// the same name: the conversion reads no checker state, only the interner
/// used to resolve the HIR names embedded in `g`, so crates that do not run
/// type checking (e.g. `glyim-lower`/`glyim-pipeline`, which mint Retained
/// blueprint statics from the resulting VIR) can call it directly with
/// their own `&hir.interner`. The `FnCtxt` method is a thin wrapper
/// delegating here, so typeck behavior is unchanged.
///
/// Supports intrinsic/dialect tags, fragments, literal/bare attribute
/// values, and text children without interpolation. With `allow_holes`,
/// block-hole children (and non-fragment component children) become
/// placeholder `Block` children (the VIR/ssr walk only needs their
/// position/count; the real hole THIRs are captured by `check_gsx`), and
/// directive attributes are omitted (validated in `check_gsx` step 2).
/// Anything else (components, attr holes without `allow_holes`, spreads
/// without `allow_holes`/field info) returns `None`.
///
/// `spread_fields` maps a spread attribute's hole `ExprId` to the struct
/// field names it expands to (declaration order); pass `&[]` for the
/// static bridge.
pub fn gsx_ast_bridge(
    interner: &glyim_core::interner::Interner,
    g: &GsxExpr,
    allow_holes: bool,
    spread_fields: &[(ExprId, Vec<String>)],
) -> Option<glyim_gsx::ast::GsxNode> {
    use glyim_gsx::ast::{GsxAttr, GsxChild, GsxNode, TagName, TextPiece};
    // A fragment is a component tag with an empty path (HIR lowering).
    let is_fragment = matches!(&g.tag, GsxTag::Component(segs) if segs.is_empty());
    let tag = match &g.tag {
        GsxTag::Intrinsic(n) => TagName::Intrinsic(interner.resolve(*n).to_string()),
        GsxTag::Dialect(a, b) => TagName::Dialect(
            interner.resolve(*a).to_string(),
            interner.resolve(*b).to_string(),
        ),
        // Fragments are handled below; other components need
        // def-map resolution and dynamic props.
        GsxTag::Component(_) if !is_fragment => return None,
        GsxTag::Component(_) => TagName::Intrinsic(String::new()),
    };
    let mut attrs = Vec::new();
    for a in &g.attrs {
        let value = |v: &GsxAttrValue| -> Option<glyim_gsx::ast::AttrValue> {
            use glyim_gsx::ast::AttrValue;
            match v {
                GsxAttrValue::Lit(n) => Some(AttrValue::Lit(interner.resolve(*n).to_string())),
                GsxAttrValue::Bare => Some(AttrValue::Bare),
                GsxAttrValue::Expr(_) if allow_holes => Some(AttrValue::Expr(
                    glyim_gsx::expr::Expr::Lit(glyim_gsx::expr::Lit::Str(String::new())),
                )),
                GsxAttrValue::Expr(_) => None,
            }
        };
        match a {
            GsxAttrHIR::Plain { name, value: v } => attrs.push(GsxAttr::Plain(
                interner.resolve(*name).to_string(),
                value(v)?,
            )),
            GsxAttrHIR::Directive { .. } if allow_holes => {
                // Dynamic SSR slice: directive attributes
                // (`on:click={...}`, `bind:...`) are validated
                // in `check_gsx` step 2 but omitted from the SSR
                // string (v1: no hydration listener markers).
                continue;
            }
            GsxAttrHIR::Directive { ns, name, value: v } => attrs.push(GsxAttr::Directive(
                interner.resolve(*ns).to_string(),
                interner.resolve(*name).to_string(),
                value(v)?,
            )),
            GsxAttrHIR::Spread(e) => {
                // Expand to one placeholder `Plain` per struct field
                // (declaration order, matching the holes captured in
                // `check_gsx` step 2). Static bridge: no expansion.
                if !allow_holes {
                    return None;
                }
                let fields = spread_fields
                    .iter()
                    .find(|(id, _)| id == e)
                    .map(|(_, fields)| fields)?;
                for field in fields {
                    attrs.push(GsxAttr::Plain(
                        field.clone(),
                        glyim_gsx::ast::AttrValue::Expr(glyim_gsx::expr::Expr::Lit(
                            glyim_gsx::expr::Lit::Str(String::new()),
                        )),
                    ));
                }
            }
        }
    }
    let mut children = Vec::new();
    for c in &g.children {
        match c {
            GsxChildHIR::Text(n) => {
                let text = interner.resolve(*n);
                // HIR lowering splits interpolation holes into
                // `Expr` children; a remaining unescaped `{`
                // means an unsplittable hole (fallback text).
                let mut esc = false;
                let mut has_unescaped_brace = false;
                for ch in text.chars() {
                    if esc {
                        esc = false;
                    } else if ch == '\\' {
                        esc = true;
                    } else if ch == '{' {
                        has_unescaped_brace = true;
                        break;
                    }
                }
                if has_unescaped_brace {
                    return None;
                }
                children.push(GsxChild::Text(vec![TextPiece::Static(text.to_string())]));
            }
            GsxChildHIR::Expr(_) | GsxChildHIR::For { .. } => {
                if !allow_holes {
                    return None;
                }
                children.push(GsxChild::Block(glyim_gsx::expr::Expr::Lit(
                    glyim_gsx::expr::Lit::Str(String::new()),
                )));
            }
            GsxChildHIR::Node(nested) => {
                // Component node: `gsx_ast_bridge` cannot represent it
                // (it needs a def-map call), but the dynamic walk
                // only needs its hole position — emit the same
                // placeholder block as `Expr`/`For` children (the
                // real call THIR is the matching `Raw` hole
                // captured by `check_gsx`). Intercepted before
                // recursing; static bridges keep returning `None`.
                if matches!(&nested.tag, GsxTag::Component(segs) if !segs.is_empty()) {
                    if !allow_holes {
                        return None;
                    }
                    children.push(GsxChild::Block(glyim_gsx::expr::Expr::Lit(
                        glyim_gsx::expr::Lit::Str(String::new()),
                    )));
                } else {
                    children.push(GsxChild::Node(gsx_ast_bridge(
                        interner,
                        nested,
                        allow_holes,
                        spread_fields,
                    )?));
                }
            }
        }
    }
    if is_fragment {
        return Some(GsxNode::Fragment { children });
    }
    Some(GsxNode::Element {
        tag,
        attrs,
        children,
        self_closing: g.self_closing,
    })
}

impl FnCtxt<'_> {
    /// §4.1 `check_gsx`: validate a GSX element against its dialect schema.
    ///
    /// - intrinsics resolve through the active dialect's Schema registry
    ///   (§5.1: "The compiler passes only know Schemas"); v0.1 uses the
    ///   compiler-side seed registry (`glyim_gsx::schema`) — the full design
    ///   resolves dialect schemas from `glyim-lang-ui` through the def-map.
    /// - `on:<event>` must exist in the element's schema (`#[event]`, §5.2).
    /// - plain/dynamic props must be known to the schema (§5.2).
    /// - every hole expression (attr values, block children, nested
    ///   elements) is checked recursively.
    ///
    /// The element's own value is produced by the `glyim-gsx` stage; when
    /// this function is reached the stage has not run, so the result is
    /// `Ty::ERROR` plus a clean diagnostic (no ICE downstream).
    /// Whether a HIR hole expression's value is already-rendered GSX
    /// markup (a `Gsx` expr, or an `if`/`match`/block whose every
    /// value-producing branch is): such holes insert raw in the SSR
    /// fold instead of being escaped as plain text.
    fn hir_is_gsx_rendered(&self, eid: ExprId) -> bool {
        match &self.body.exprs[eid] {
            Expr::Gsx(_) => true,
            Expr::If {
                then_branch,
                else_branch: Some(else_branch),
                ..
            } => self.hir_is_gsx_rendered(*then_branch) && self.hir_is_gsx_rendered(*else_branch),
            Expr::Match { arms, .. } => {
                !arms.is_empty() && arms.iter().all(|a| self.hir_is_gsx_rendered(a.body))
            }
            Expr::Block {
                tail: Some(tail), ..
            } => self.hir_is_gsx_rendered(*tail),
            _ => false,
        }
    }

    fn check_gsx(
        &mut self,
        g: &GsxExpr,
        span: Span,
        holes: &mut Vec<GsxHoleEntry>,
        spread_fields: &mut Vec<(ExprId, Vec<String>)>,
    ) -> (thir::Expr, Ty) {
        // Component views (`<Foo/>`, §3.2/§4.2): dispatch before the attr
        // loop so plain attr holes are consumed as call arguments, never
        // double-captured as SSR holes of the enclosing view.
        if let GsxTag::Component(segs) = &g.tag
            && !segs.is_empty()
        {
            return self.check_gsx_component(g, span);
        }

        let registry = glyim_gsx::schema::SchemaRegistry::standard();

        // 1. Tag resolution (§3.2 classification).
        match &g.tag {
            GsxTag::Intrinsic(name) => {
                let tag = self.hir.interner.resolve(*name);
                if registry.resolve("web", None, tag).is_none() {
                    self.diagnostics.push(GlyimDiagnostic::type_error(
                        span,
                        format!("no schema for element `{tag}` in dialect `web` (GSX-in-Glyim §5)"),
                    ));
                }
            }
            GsxTag::Dialect(ns, tag) => {
                let ns = self.hir.interner.resolve(*ns);
                let tag = self.hir.interner.resolve(*tag);
                if registry.resolve("web", Some(ns), tag).is_none() {
                    self.diagnostics.push(GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "no schema for `<{ns}:{tag}>` — dialect-namespace escape hatch (§3.2)"
                        ),
                    ));
                }
            }
            GsxTag::Component(_) => {
                // Components resolve through the def-map like any item
                // (§3.2). Their prop checking lands with `glyim-lang-ui`
                // (§4.2); here the call is accepted structurally.
            }
        }

        // 2. Attributes: hole exprs checked; props/events validated.
        // `for_unsupported` is declared here (not at step 3) so a failed
        // spread expansion in this loop can bail step 4b the same way an
        // unsupported keyed-For does.
        let mut for_unsupported = false;
        let mut spread_failed = false;
        let mut spread_token: Option<ErrorGuaranteed> = None;
        for attr in &g.attrs {
            if let GsxAttrHIR::Spread(e) = attr {
                // `{..props}` (v1, typeck-side expansion): check the spread
                // expr once, require a struct value that is a place
                // (`VarRef`, so cloning it per field is sound), then emit
                // one field-access hole per struct field in declaration
                // order plus the field-name list the AST bridge expands.
                let (spread_thir, spread_ty) = self.check_expr(*e);
                let resolved_ty = self.infer.resolve_ty_shallow(self.ctx, spread_ty);
                if self.ctx.is_unresolved(resolved_ty) {
                    for_unsupported = true;
                    spread_failed = true;
                    continue;
                }
                let struct_info = match self.ctx.ty_kind(resolved_ty).clone() {
                    TyKind::Adt(id, substs)
                        if matches!(
                            self.ctx.adt_def(id).map(|d| d.kind),
                            Some(AdtKind::Struct)
                        ) =>
                    {
                        Some((id, substs))
                    }
                    _ => None,
                };
                let Some((adt_id, substs)) = struct_info else {
                    let token = emit_error_diag(
                        &mut *self.diagnostics,
                        GlyimDiagnostic::type_error(span, "spread requires a struct value"),
                    );
                    spread_token.get_or_insert(token);
                    for_unsupported = true;
                    spread_failed = true;
                    continue;
                };
                if !matches!(spread_thir.kind, thir::ExprKind::VarRef(_)) {
                    let token = emit_error_diag(
                        &mut *self.diagnostics,
                        GlyimDiagnostic::type_error(
                            span,
                            "spread requires a place expression in this slice",
                        ),
                    );
                    spread_token.get_or_insert(token);
                    for_unsupported = true;
                    spread_failed = true;
                    continue;
                }
                let Some(field_infos) = self.ctx.adt_def(adt_id).map(|def| {
                    def.fields
                        .iter()
                        .map(|f| (f.name, f.ty))
                        .collect::<Vec<_>>()
                }) else {
                    let token = emit_error_diag(
                        &mut *self.diagnostics,
                        GlyimDiagnostic::type_error(span, "spread requires a struct value"),
                    );
                    spread_token.get_or_insert(token);
                    for_unsupported = true;
                    spread_failed = true;
                    continue;
                };
                let mut field_names: Vec<String> = Vec::new();
                let mut any_unknown = false;
                for (field_name, field_ty) in field_infos {
                    let field_str = self.ctx.name_str(field_name).to_string();
                    let ok = match &g.tag {
                        GsxTag::Intrinsic(name) => {
                            let tag = self.hir.interner.resolve(*name);
                            registry
                                .resolve("web", None, tag)
                                .and_then(|s| {
                                    s.prop(&field_str)
                                        .or_else(|| s.prop(&field_str.replace('-', "_")))
                                })
                                .is_some()
                        }
                        _ => true,
                    };
                    if !ok && field_str != "class" {
                        let token = emit_error_diag(
                            &mut *self.diagnostics,
                            GlyimDiagnostic::type_error(
                                span,
                                format!("unknown prop `{field_str}` on this element (§5.2)"),
                            ),
                        );
                        spread_token.get_or_insert(token);
                        any_unknown = true;
                    }
                    let sub_ty = self.substitute_type(field_ty, substs, span);
                    let thir_field = self.ctx.resolver().intern(&field_str);
                    holes.push(GsxHoleEntry::Expr(thir::Expr {
                        kind: thir::ExprKind::Field {
                            receiver: Box::new(spread_thir.clone()),
                            field: thir_field,
                            ty: sub_ty,
                        },
                        ty: sub_ty,
                        span,
                    }));
                    field_names.push(field_str);
                }
                if any_unknown {
                    for_unsupported = true;
                    spread_failed = true;
                } else {
                    spread_fields.push((*e, field_names));
                }
                continue;
            }
            let (kind_head, kind_name, value): (&str, Option<&str>, &GsxAttrValue) = match attr {
                GsxAttrHIR::Plain { name, value } => {
                    (self.hir.interner.resolve(*name), None, value)
                }
                GsxAttrHIR::Directive { ns, name, value } => {
                    let ns = self.hir.interner.resolve(*ns);
                    let n = self.hir.interner.resolve(*name);
                    (ns, Some(n), value)
                }
                GsxAttrHIR::Spread(_) => continue,
            };
            match (kind_head, kind_name) {
                ("on", Some(ev)) => {
                    let ok = match &g.tag {
                        GsxTag::Intrinsic(name) => {
                            let tag = self.hir.interner.resolve(*name);
                            registry
                                .resolve("web", None, tag)
                                .and_then(|s| s.event(ev))
                                .is_some()
                        }
                        _ => true, // components/dialect tags: def-map driven later
                    };
                    if !ok {
                        self.diagnostics.push(GlyimDiagnostic::type_error(
                            span,
                            format!("unknown event `on:{ev}` for this element (§5.2 #[event])"),
                        ));
                    }
                }
                ("bind", Some(prop)) => {
                    let ok = match &g.tag {
                        GsxTag::Intrinsic(name) => {
                            let tag = self.hir.interner.resolve(*name);
                            registry
                                .resolve("web", None, tag)
                                .and_then(|s| s.prop(prop))
                                .is_some()
                        }
                        _ => true,
                    };
                    if !ok {
                        self.diagnostics.push(GlyimDiagnostic::type_error(
                            span,
                            format!("unknown prop `{prop}` for `bind:` (§7.9)"),
                        ));
                    }
                }
                (prop, None) => {
                    let ok = match &g.tag {
                        GsxTag::Intrinsic(name) => {
                            let tag = self.hir.interner.resolve(*name);
                            registry
                                .resolve("web", None, tag)
                                .and_then(|s| {
                                    s.prop(prop).or_else(|| s.prop(&prop.replace('-', "_")))
                                })
                                .is_some()
                        }
                        _ => true,
                    };
                    if !ok && prop != "class" {
                        // `class` may repeat (G2 folding).
                        self.diagnostics.push(GlyimDiagnostic::type_error(
                            span,
                            format!("unknown prop `{prop}` on this element (§5.2)"),
                        ));
                    }
                }
                _ => {}
            }
            if let GsxAttrValue::Expr(e) = value {
                let (expr, _ty) = self.check_expr(*e);
                if kind_name.is_none() {
                    // Plain attr hole (`class={...}`): captured for the
                    // dynamic SSR fold in document order (attr holes
                    // precede child holes, matching VIR chunk order).
                    // Directive handler exprs are validated above but
                    // not rendered, so they are not captured.
                    holes.push(GsxHoleEntry::Expr(expr));
                }
            }
        }

        // 3. Children: block children checked; nested elements validated
        //    recursively. Text children are string literals (§3.2) — no
        //    holes to check here (the GSX stage splits them).
        for child in &g.children {
            match child {
                GsxChildHIR::Expr(e) => {
                    // Block-hole THIRs are captured in document order for
                    // the dynamic-SSR fold (step 4b); the VIR/ssr chunk
                    // walk consumes them in the same order. A hole whose
                    // HIR shape is GSX-rendered (`if`/`match`/block over
                    // GSX branches) is pre-rendered markup: capture raw
                    // so the fold does not escape it a second time.
                    let rendered = self.hir_is_gsx_rendered(*e);
                    let (expr, _ty) = self.check_expr(*e);
                    holes.push(if rendered {
                        GsxHoleEntry::Raw(expr)
                    } else {
                        GsxHoleEntry::Expr(expr)
                    });
                }
                GsxChildHIR::Node(nested) => {
                    if matches!(&nested.tag, GsxTag::Component(segs) if !segs.is_empty()) {
                        // Component node: one raw hole slot carrying the
                        // component call (already-rendered markup). A
                        // failed call (error THIR + diagnostic already
                        // emitted by `check_gsx_component`) keeps the slot
                        // aligned and suppresses the dynamic fold, like
                        // the keyed-For pattern below.
                        let (call, _ty) = self.check_gsx_component(nested, span);
                        if matches!(call.kind, thir::ExprKind::Err) {
                            for_unsupported = true;
                        }
                        holes.push(GsxHoleEntry::Raw(call));
                    } else {
                        self.check_gsx(nested, span, holes, spread_fields);
                    }
                }
                GsxChildHIR::For {
                    pat,
                    iter,
                    key,
                    body,
                } => {
                    // Keyed-iteration region: checked + folded into one
                    // loop THIR occupying exactly one hole slot (the
                    // bridge placeholder). Unsupported shapes push an
                    // error placeholder to keep slot alignment and set
                    // the flag that suppresses the dynamic fold (the
                    // hand-off diagnostic below is the outcome).
                    match self.check_gsx_for_region(*pat, *iter, *key, body, span) {
                        Some(loop_expr) => holes.push(GsxHoleEntry::Raw(loop_expr)),
                        None => {
                            for_unsupported = true;
                            holes.push(GsxHoleEntry::Raw(thir::Expr::err(span)));
                        }
                    }
                }
                GsxChildHIR::Text(_) => {}
            }
        }

        // 4. Static views: a fully static view's SSR program is a single
        //    compile-time string (design §6.2/G7), so the expression's value
        //    is that string literal. This is the first wired slice of the
        //    `glyim-gsx` stage: it runs VIR construction for views with no
        //    holes and no dynamic attributes and emits the SSR content.
        if let Some(ssr) = self.gsx_static_ssr(g) {
            let name = self.ctx.resolver().intern(&ssr);
            let str_ty = self.ctx.mk_ty(TyKind::String);
            return (
                thir::Expr {
                    kind: thir::ExprKind::Literal(thir::Literal::String(name)),
                    ty: str_ty,
                    span,
                },
                str_ty,
            );
        }

        // 4b. Dynamic SSR views (block holes and/or directive attributes):
        //     the view's SSR program is a sequence of static chunks and
        //     escaped holes; fold it into a runtime string construction
        //     (`__glyim_str_concat` chain over
        //     `__glyim_escape_html_text`-escaped hole values). Directives
        //     are validated (step 2) but omitted from the SSR string.
        //     Anything the fold cannot represent (attr holes, text
        //     interpolation, listeners/regions, components) falls through
        //     to the hand-off.
        if !for_unsupported
            && let Some((expr, ty)) = self.gsx_dynamic_ssr(g, span, holes, spread_fields)
        {
            return (expr, ty);
        }

        // A spread validation failure already diagnosed in step 2: return
        // that error instead of compounding it with the hand-off diagnostic.
        if spread_failed {
            let ty = match spread_token {
                Some(token) => self.error_ty_from(token),
                None => self.ctx.unknown_ty(),
            };
            return (thir::Expr::err(span), ty);
        }

        // 5. Remaining dynamic views: the stage hand-off (see the arm
        //    comment): their values compile in the `glyim-gsx` stage, which
        //    this driver does not run yet.
        self.gsx_stage_handoff(span)
    }

    /// The clean `glyim-gsx` stage hand-off (previously `check_gsx` step 5):
    /// a `T0001` diagnostic plus an error THIR/error type — never a silent
    /// partial render. CT-2 M3.4: emit + carry the minted token.
    fn gsx_stage_handoff(&mut self, span: Span) -> (thir::Expr, Ty) {
        let token = emit_error_diag(
            &mut *self.diagnostics,
            GlyimDiagnostic::type_error(
                span,
                "GSX view expressions are compiled by the `glyim-gsx` pipeline stage \
                 (GSX-in-Glyim §4.1); this driver does not run the stage yet",
            ),
        );
        (thir::Expr::err(span), self.error_ty_from(token))
    }

    /// Component view (`<Foo .../>`, §4.2): resolve `Foo` like any function
    /// through the def-map and lower the element to a plain `Call` THIR —
    /// the component's own body produces the (already-markup) `String`.
    ///
    /// Supported v1 shapes (anything else takes the stage hand-off, never
    /// a partial render):
    /// - callee resolves to a `FnDef` whose registered sig exists, whose
    ///   return type is a string type, and whose inputs contain no generic
    ///   `Param` (generics unsupported here);
    /// - no children, no directive attributes, and only `Expr` (`={...}`)
    ///   plain attribute values;
    /// - argument mapping by arity: 0 inputs → no attributes; 1 ADT input
    ///   → props-struct form (named attrs lowered to a struct literal in
    ///   field-declaration order); 1 non-ADT input → exactly one attribute;
    ///   ≥2 inputs → hand-off.
    fn check_gsx_component(&mut self, g: &GsxExpr, span: Span) -> (thir::Expr, Ty) {
        let segs = match &g.tag {
            GsxTag::Component(segs) if !segs.is_empty() => segs,
            _ => return self.gsx_stage_handoff(span),
        };
        let comp_name = self
            .hir
            .interner
            .resolve(*segs.last().unwrap_or(&segs[0]))
            .to_string();

        // Resolve the callee like any value path: re-intern each segment
        // in the typeck resolver (HIR names live in the HIR interner).
        let path = glyim_hir::Path {
            segments: segs
                .iter()
                .map(|s| glyim_hir::PathSegment {
                    name: self.ctx.resolver().intern(self.hir.interner.resolve(*s)),
                    generic_args: None,
                })
                .collect(),
            kind: glyim_core::PathKind::Plain,
        };
        let saved_in_callee = self.in_callee_position;
        self.in_callee_position = true;
        let (_callee, callee_ty) = self.check_path(&path, span);
        self.in_callee_position = saved_in_callee;
        let TyKind::FnDef(id, _substs) = self.ctx.ty_kind(callee_ty).clone() else {
            return self.gsx_stage_handoff(span);
        };
        let Some(sig) = self.ctx.fn_sig(id).cloned() else {
            return self.gsx_stage_handoff(span);
        };
        let subst_args = self.ctx.substitution_args(sig.inputs).to_vec();
        let input_tys: Vec<Ty> = subst_args
            .iter()
            .filter_map(|a| match a {
                GenericArg::Ty(t) => Some(*t),
                _ => None,
            })
            .collect();
        if input_tys.len() != subst_args.len() {
            return self.gsx_stage_handoff(span);
        }

        // Out-of-slice shapes take the hand-off (see doc comment).
        if input_tys
            .iter()
            .any(|t| matches!(self.ctx.ty_kind(*t), TyKind::Param(_)))
            || !g.children.is_empty()
            || g.attrs
                .iter()
                .any(|a| matches!(a, GsxAttrHIR::Directive { .. }))
            || g.attrs.iter().any(|a| matches!(a, GsxAttrHIR::Spread(_)))
            || g.attrs.iter().any(|a| {
                matches!(
                    a,
                    GsxAttrHIR::Plain {
                        value: GsxAttrValue::Lit(_) | GsxAttrValue::Bare,
                        ..
                    }
                )
            })
        {
            return self.gsx_stage_handoff(span);
        }
        if !self.gsx_is_string_ty(sig.output) {
            return self.gsx_stage_handoff(span);
        }

        // All remaining attrs are plain `Expr` holes (bailed above).
        let plain_expr_attrs: Vec<(Name, ExprId)> = g
            .attrs
            .iter()
            .filter_map(|a| match a {
                GsxAttrHIR::Plain {
                    name,
                    value: GsxAttrValue::Expr(e),
                } => Some((*name, *e)),
                _ => None,
            })
            .collect();

        let args: Vec<thir::Expr> = match input_tys.len() {
            0 => {
                if !plain_expr_attrs.is_empty() {
                    let token = emit_error_diag(
                        &mut *self.diagnostics,
                        GlyimDiagnostic::type_error(
                            span,
                            format!(
                                "component `{comp_name}` takes no props but {} attribute(s) \
                                 were supplied",
                                plain_expr_attrs.len()
                            ),
                        ),
                    );
                    return (thir::Expr::err(span), self.error_ty_from(token));
                }
                Vec::new()
            }
            1 => {
                let input_ty = input_tys[0];
                match self.ctx.ty_kind(input_ty).clone() {
                    TyKind::Adt(adt_id, substs) => {
                        // Props-struct form: named attrs → struct literal.
                        let Some(field_infos) = self.ctx.adt_def(adt_id).map(|def| {
                            def.fields
                                .iter()
                                .map(|f| (f.name, f.ty))
                                .collect::<Vec<_>>()
                        }) else {
                            return self.gsx_stage_handoff(span);
                        };
                        let field_list = field_infos
                            .iter()
                            .map(|(n, _)| self.ctx.name_str(*n))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let mut seen = FxHashSet::default();
                        let mut provided: Vec<(Name, thir::Expr)> = Vec::new();
                        let mut err_token: Option<ErrorGuaranteed> = None;
                        for (attr_name, value_id) in &plain_expr_attrs {
                            let normalized =
                                self.hir.interner.resolve(*attr_name).replace('-', "_");
                            let field_name = self.ctx.resolver().intern(&normalized);
                            let expected_field_ty = field_infos
                                .iter()
                                .find(|(n, _)| *n == field_name)
                                .map(|(_, ty)| *ty);
                            // Each value expr is checked exactly once,
                            // mirroring the struct-literal arm (which
                            // diagnoses an unknown field but still checks
                            // the field expr).
                            let (value_expr, value_ty) = self.check_expr(*value_id);
                            let Some(expected_field_ty) = expected_field_ty else {
                                let token = emit_error_diag(
                                    &mut *self.diagnostics,
                                    GlyimDiagnostic::type_error(
                                        span,
                                        format!(
                                            "unknown prop `{normalized}` for component \
                                             `{comp_name}` (expected one of: {field_list})"
                                        ),
                                    ),
                                );
                                err_token.get_or_insert(token);
                                continue;
                            };
                            if !seen.insert(field_name) {
                                let token = emit_error_diag(
                                    &mut *self.diagnostics,
                                    GlyimDiagnostic::type_error(
                                        span,
                                        format!(
                                            "duplicate prop `{normalized}` for component \
                                             `{comp_name}`"
                                        ),
                                    ),
                                );
                                err_token.get_or_insert(token);
                                continue;
                            }
                            let expected_field_ty =
                                self.substitute_type(expected_field_ty, substs, span);
                            if !self.ctx.is_unresolved(expected_field_ty)
                                && !self.ctx.is_unresolved(value_ty)
                            {
                                self.unify(value_ty, expected_field_ty, span);
                            }
                            provided.push((field_name, value_expr));
                        }
                        let missing: Vec<String> = field_infos
                            .iter()
                            .filter(|(n, _)| !seen.contains(n))
                            .map(|(n, _)| self.ctx.name_str(*n).to_string())
                            .collect();
                        if !missing.is_empty() {
                            let token = emit_error_diag(
                                &mut *self.diagnostics,
                                GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "missing prop(s) `{}` for component `{comp_name}`",
                                        missing.join(", ")
                                    ),
                                ),
                            );
                            err_token.get_or_insert(token);
                        }
                        if let Some(token) = err_token {
                            return (thir::Expr::err(span), self.error_ty_from(token));
                        }
                        // Fields in declaration order (struct-literal THIR
                        // is positional for lowering).
                        let fields: Vec<(Name, thir::Expr)> = field_infos
                            .iter()
                            .filter_map(|(n, _)| {
                                provided
                                    .iter()
                                    .find(|(pn, _)| pn == n)
                                    .map(|(_, e)| (*n, e.clone()))
                            })
                            .collect();
                        vec![thir::Expr {
                            kind: thir::ExprKind::Struct {
                                adt_id,
                                variant_idx: 0,
                                fields,
                                spread: None,
                            },
                            ty: input_ty,
                            span,
                        }]
                    }
                    _ => {
                        // Single non-ADT input: exactly one plain attr.
                        if plain_expr_attrs.len() != 1 {
                            let token = emit_error_diag(
                                &mut *self.diagnostics,
                                GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "component `{comp_name}` takes exactly one attribute \
                                         but {} were supplied",
                                        plain_expr_attrs.len()
                                    ),
                                ),
                            );
                            return (thir::Expr::err(span), self.error_ty_from(token));
                        }
                        let (value_expr, value_ty) = self.check_expr(plain_expr_attrs[0].1);
                        if !self.ctx.is_unresolved(input_ty) && !self.ctx.is_unresolved(value_ty) {
                            self.unify(value_ty, input_ty, span);
                        }
                        vec![value_expr]
                    }
                }
            }
            _ => return self.gsx_stage_handoff(span),
        };

        let empty_subst = self.ctx.intern_substitution(vec![]);
        let fn_ty = self.ctx.mk_ty(TyKind::FnDef(id, empty_subst));
        let call = thir::Expr {
            kind: thir::ExprKind::Call {
                func: Box::new(thir::Expr {
                    kind: thir::ExprKind::FnRef(id),
                    ty: fn_ty,
                    span,
                }),
                args,
            },
            ty: sig.output,
            span,
        };
        (call, sig.output)
    }

    /// Run the `glyim-gsx` stage over a HIR view and return its SSR content
    /// when the view is fully static (no holes, no dynamic attributes).
    ///
    /// The HIR→GSX-AST bridge supports exactly the static subset: intrinsic
    /// and dialect tags, fragments, literal/bare attribute values, and text
    /// children without interpolation holes. Anything dynamic returns `None`
    /// (the caller keeps the stage hand-off diagnostic), so a dynamic view can
    /// never be silently reduced to a partial string.
    /// Check a GSX keyed-iteration region (`{for pat in iter by key { body }}`)
    /// and fold it into one runtime loop THIR: an index-`While` over a
    /// `Vec<T>`/array/slice of `Copy` elements appending each body's SSR
    /// rendering to an accumulator string. The `by` key is checked (the
    /// pattern is in scope) but unused in SSR v1 — identity matters only
    /// for client reconciliation. Returns `None` for shapes this slice
    /// cannot represent (non-indexable iterable, non-`Copy` element,
    /// unresolved `len`/`__glyim_str_concat`).
    fn check_gsx_for_region(
        &mut self,
        pat: PatId,
        iter: ExprId,
        key: Option<ExprId>,
        body: &[GsxChildHIR],
        span: Span,
    ) -> Option<thir::Expr> {
        let (iter_expr, iter_ty) = self.check_expr(iter);
        let elem_ty = match self.ctx.ty_kind(iter_ty) {
            TyKind::Adt(id, substs) if id.to_raw() == 1020 => self
                .ctx
                .substitution_args(*substs)
                .first()
                .and_then(|a| match a {
                    GenericArg::Ty(t) => Some(*t),
                    _ => None,
                }),
            TyKind::Array(e, _) => Some(*e),
            TyKind::Slice(e) => Some(*e),
            _ => None,
        }?;
        // Unresolved element inference vars (array-literal elements)
        // default like numeric holes: resolve shallowly through the
        // inference table, then Int -> i32, Float -> f64, still-free
        // -> i32 (the zonk default for unconstrained literal elements);
        // the copy check runs on the resolved type.
        let elem_ty = self.infer.resolve_ty_shallow(self.ctx, elem_ty);
        let elem_ty = match self.ctx.ty_kind(elem_ty).clone() {
            TyKind::Infer(InferVar::Int(_) | InferVar::Ty(_)) => {
                self.ctx.mk_ty(TyKind::Int(IntTy::I32))
            }
            TyKind::Infer(InferVar::Float(_)) => self.ctx.mk_ty(TyKind::Float(FloatTy::F64)),
            // Arrays of literals carry the unresolved var one level down.
            TyKind::Array(inner, len) => {
                let inner = self.infer.resolve_ty_shallow(self.ctx, inner);
                let inner = match self.ctx.ty_kind(inner) {
                    TyKind::Infer(InferVar::Int(_) | InferVar::Ty(_)) => {
                        self.ctx.mk_ty(TyKind::Int(IntTy::I32))
                    }
                    TyKind::Infer(InferVar::Float(_)) => {
                        self.ctx.mk_ty(TyKind::Float(FloatTy::F64))
                    }
                    _ => inner,
                };
                self.ctx.mk_ty(TyKind::Array(inner, len))
            }
            _ => elem_ty,
        };
        if !self.ctx.is_copy(elem_ty) {
            return None;
        }
        let concat_id = self.gsx_resolve_helper(&["__glyim_str_concat"])?;
        self.try_builtin_method(iter_ty, self.ctx.resolver().intern("len"))?;
        let str_ty = self.ctx.mk_ty(TyKind::String);
        self.try_builtin_method(str_ty, self.ctx.resolver().intern("to_string"))?;
        let empty_subst = self.ctx.intern_substitution(vec![]);
        let adt_str_ty = self.ctx.mk_ty(TyKind::Adt(
            glyim_core::AdtId::from_usize(1050),
            empty_subst,
        ));
        let usize_ty = self.ctx.mk_ty(TyKind::Uint(UintTy::Usize));
        let concat_ty = self.ctx.mk_ty(TyKind::FnDef(concat_id, empty_subst));

        self.env.enter_scope();
        let xs_name = self.ctx.resolver().intern("__gsx_xs");
        let xs_id = self.env.add_binding(xs_name, iter_ty);
        let acc_name = self.ctx.resolver().intern("__gsx_acc");
        let acc_id = self.env.add_binding(acc_name, adt_str_ty);
        let i_name = self.ctx.resolver().intern("__gsx_i");
        let i_id = self.env.add_binding(i_name, usize_ty);
        let pat_thir = self.check_pattern(pat, elem_ty, span);
        if let Some(k) = key {
            self.check_expr(k);
        }
        let frag = GsxExpr {
            tag: GsxTag::Component(vec![]),
            attrs: vec![],
            children: body.to_vec(),
            self_closing: false,
        };
        let mut local_holes: Vec<GsxHoleEntry> = Vec::new();
        let mut local_spread_fields: Vec<(ExprId, Vec<String>)> = Vec::new();
        let (body_expr, _body_ty) =
            self.check_gsx(&frag, span, &mut local_holes, &mut local_spread_fields);
        self.env.leave_scope();

        let var_ref = |id: thir::LocalVarId, ty: Ty| thir::Expr {
            kind: thir::ExprKind::VarRef(thir::LocalVarId::from_usize(id.index())),
            ty,
            span,
        };
        let binding_pat =
            |name: Name, id: thir::LocalVarId, ty: Ty, mutability: Mutability| thir::Pattern {
                kind: thir::PatternKind::Binding {
                    var_id: thir::LocalVarId::from_usize(id.index()),
                    name,
                    mutability,
                    binding_ty: None,
                    subpattern: None,
                },
                ty,
                span,
            };

        // acc = "" (owned ADT via to_string on the empty fat literal)
        let empty_name = self.ctx.resolver().intern("");
        let lit = thir::Expr {
            kind: thir::ExprKind::Literal(thir::Literal::String(empty_name)),
            ty: str_ty,
            span,
        };
        let mut acc_init = self.gsx_builtin_call(lit, str_ty, "to_string", span);
        acc_init.ty = adt_str_ty;

        // cond: __i < __xs.len()
        let len_call = self.gsx_builtin_call(var_ref(xs_id, iter_ty), iter_ty, "len", span);
        let cond = thir::Expr {
            kind: thir::ExprKind::Binary {
                op: BinOp::Lt,
                lhs: Box::new(var_ref(i_id, usize_ty)),
                rhs: Box::new(len_call),
            },
            ty: Ty::BOOL,
            span,
        };

        // body_ref: &str view of the per-iteration SSR string
        let body_ty = body_expr.ty;
        let body_ref = if matches!(self.ctx.ty_kind(body_ty), TyKind::Ref(..)) {
            body_expr
        } else {
            self.gsx_builtin_call(body_expr, body_ty, "as_str", span)
        };
        let concat_call = thir::Expr {
            kind: thir::ExprKind::Call {
                func: Box::new(thir::Expr {
                    kind: thir::ExprKind::FnRef(concat_id),
                    ty: concat_ty,
                    span,
                }),
                args: vec![var_ref(acc_id, adt_str_ty), body_ref],
            },
            ty: adt_str_ty,
            span,
        };
        let index_expr = thir::Expr {
            kind: thir::ExprKind::Index {
                base: Box::new(var_ref(xs_id, iter_ty)),
                index: Box::new(var_ref(i_id, usize_ty)),
            },
            ty: elem_ty,
            span,
        };
        let pat_name = match &pat_thir.kind {
            thir::PatternKind::Binding { name, .. } => *name,
            _ => self.ctx.resolver().intern("_"),
        };
        let incr = thir::Expr {
            kind: thir::ExprKind::Binary {
                op: BinOp::Add,
                lhs: Box::new(var_ref(i_id, usize_ty)),
                rhs: Box::new(thir::Expr {
                    kind: thir::ExprKind::Literal(thir::Literal::Uint(1, None)),
                    ty: usize_ty,
                    span,
                }),
            },
            ty: usize_ty,
            span,
        };

        let while_body = thir::Expr {
            kind: thir::ExprKind::Block {
                stmts: vec![
                    thir::Stmt::Let {
                        name: pat_name,
                        ty: elem_ty,
                        pat: pat_thir,
                        init: Some(index_expr),
                        span,
                    },
                    thir::Stmt::Assign {
                        lhs: var_ref(acc_id, adt_str_ty),
                        rhs: concat_call,
                        span,
                    },
                    thir::Stmt::Assign {
                        lhs: var_ref(i_id, usize_ty),
                        rhs: incr,
                        span,
                    },
                ],
                tail: None,
            },
            ty: Ty::UNIT,
            span,
        };
        let while_expr = thir::Expr {
            kind: thir::ExprKind::While {
                cond: Box::new(cond),
                body: Box::new(while_body),
            },
            ty: Ty::UNIT,
            span,
        };

        Some(thir::Expr {
            kind: thir::ExprKind::Block {
                stmts: vec![
                    thir::Stmt::Let {
                        name: xs_name,
                        ty: iter_ty,
                        pat: binding_pat(xs_name, xs_id, iter_ty, Mutability::Not),
                        init: Some(iter_expr),
                        span,
                    },
                    thir::Stmt::Let {
                        name: acc_name,
                        ty: adt_str_ty,
                        pat: binding_pat(acc_name, acc_id, adt_str_ty, Mutability::Mut),
                        init: Some(acc_init),
                        span,
                    },
                    thir::Stmt::Let {
                        name: i_name,
                        ty: usize_ty,
                        pat: binding_pat(i_name, i_id, usize_ty, Mutability::Mut),
                        init: Some(thir::Expr {
                            kind: thir::ExprKind::Literal(thir::Literal::Uint(0, None)),
                            ty: usize_ty,
                            span,
                        }),
                        span,
                    },
                    thir::Stmt::Expr { expr: while_expr },
                ],
                tail: Some(Box::new(var_ref(acc_id, adt_str_ty))),
            },
            ty: adt_str_ty,
            span,
        })
    }

    /// Thin wrapper over the public free [`gsx_ast_bridge`] (see its docs):
    /// delegates with this body's HIR interner. Kept so the existing
    /// `check_gsx` call sites are unchanged.
    fn gsx_ast_bridge(
        &self,
        g: &GsxExpr,
        allow_holes: bool,
        spread_fields: &[(ExprId, Vec<String>)],
    ) -> Option<glyim_gsx::ast::GsxNode> {
        gsx_ast_bridge(&self.hir.interner, g, allow_holes, spread_fields)
    }

    fn gsx_static_ssr(&self, g: &GsxExpr) -> Option<String> {
        let root = self.gsx_ast_bridge(g, false, &[])?;
        let registry = glyim_gsx::schema::SchemaRegistry::standard();
        let vir = glyim_gsx::vir::VirBuilder::new(glyim_gsx::vir::VirOptions::default(), &registry)
            .build(&root);
        // A static view has zero slots and zero holes, so its SSR program is
        // pure static chunks; anything else means the bridge let a dynamic
        // piece through, and `static_content` returns `None` (the caller
        // keeps the stage hand-off diagnostic).
        if !vir.is_static {
            return None;
        }
        glyim_gsx::emit::ssr_program(&vir).static_content()
    }

    /// Dynamic SSR: fold the view's SSR program (static chunks + text
    /// holes) into a runtime string construction. `holes` are the block-
    /// hole THIRs captured by `check_gsx` in document order; the chunk
    /// walk consumes them in the same order. Returns `None` on any shape
    /// this slice cannot represent (attr holes already bail in the
    /// bridge; listener/region chunks bail here).
    fn gsx_dynamic_ssr(
        &mut self,
        g: &GsxExpr,
        span: Span,
        holes: &[GsxHoleEntry],
        spread_fields: &[(ExprId, Vec<String>)],
    ) -> Option<(thir::Expr, Ty)> {
        enum Part {
            Static(String),
            Hole(thir::Expr, glyim_gsx::schema::EscapeCtx),
            Raw(thir::Expr),
        }
        let root = self.gsx_ast_bridge(g, true, spread_fields)?;
        let registry = glyim_gsx::schema::SchemaRegistry::standard();
        let vir = glyim_gsx::vir::VirBuilder::new(glyim_gsx::vir::VirOptions::default(), &registry)
            .build(&root);
        let program = glyim_gsx::emit::ssr_program(&vir);
        let mut parts: Vec<Part> = Vec::new();
        let mut hole_idx = 0usize;
        for chunk in &program.chunks {
            match chunk {
                glyim_gsx::emit::SsrChunk::Static(s) => {
                    if !s.is_empty() {
                        parts.push(Part::Static(s.clone()));
                    }
                }
                glyim_gsx::emit::SsrChunk::Hole { escape, .. } => {
                    match escape {
                        glyim_gsx::schema::EscapeCtx::Text
                        | glyim_gsx::schema::EscapeCtx::Attr
                        | glyim_gsx::schema::EscapeCtx::Url => {}
                        _ => return None,
                    }
                    match holes.get(hole_idx)? {
                        GsxHoleEntry::Expr(e) => {
                            parts.push(Part::Hole(e.clone(), *escape));
                        }
                        GsxHoleEntry::Raw(e) => parts.push(Part::Raw(e.clone())),
                    }
                    hole_idx += 1;
                }
                _ => return None,
            }
        }
        if hole_idx != holes.len() {
            return None;
        }
        // Fold parts into a runtime String: `acc = part0`, then
        // `acc = __glyim_str_concat(acc, part_i)` with leaf holes
        // HTML-text-escaped (G6). Static chunks arrive pre-escaped
        // from the SSR program.
        let concat_id = self.gsx_resolve_helper(&["__glyim_str_concat"])?;
        let escape_id = self.gsx_resolve_helper(&["__glyim_escape_html_text"])?;
        let str_ty = self.ctx.mk_ty(TyKind::String);
        // Result/calls are typed as the ADT `String` (1050), not the fat
        // `TyKind::String`: the helpers write the 24-byte ADT layout, and
        // a fat-typed destination truncates it (the GAP-0012 lesson).
        let empty_subst = self.ctx.intern_substitution(vec![]);
        let adt_str_ty = self.ctx.mk_ty(TyKind::Adt(
            glyim_core::AdtId::from_usize(1050),
            empty_subst,
        ));
        let concat_ty = self.ctx.mk_ty(TyKind::FnDef(concat_id, empty_subst));
        let escape_ty = self.ctx.mk_ty(TyKind::FnDef(escape_id, empty_subst));
        let escape_attr_id = self.gsx_resolve_helper(&["__glyim_escape_html_attr"]);
        let escape_attr_ty =
            escape_attr_id.map(|id| self.ctx.mk_ty(TyKind::FnDef(id, empty_subst)));
        let escape_url_id = self.gsx_resolve_helper(&["__glyim_escape_html_url"]);
        let escape_url_ty = escape_url_id.map(|id| self.ctx.mk_ty(TyKind::FnDef(id, empty_subst)));
        let mut acc: Option<thir::Expr> = None;
        for part in parts {
            // Owned-String form of this part.
            let owned: thir::Expr = match part {
                Part::Static(text) => {
                    let name = self.ctx.resolver().intern(&text);
                    let lit = thir::Expr {
                        kind: thir::ExprKind::Literal(thir::Literal::String(name)),
                        ty: str_ty,
                        span,
                    };
                    // Owned form must be ADT-shaped for the concat
                    // helper's by-value `String` param (see desugar):
                    // convert the fat literal through `to_string`.
                    self.try_builtin_method(str_ty, self.ctx.resolver().intern("to_string"))?;
                    let mut owned = self.gsx_builtin_call(lit, str_ty, "to_string", span);
                    owned.ty = adt_str_ty;
                    owned
                }
                Part::Raw(rendered) => {
                    if !self.gsx_is_string_ty(rendered.ty) {
                        return None;
                    }
                    rendered
                }
                Part::Hole(hole, escape_ctx) => {
                    let (escape_id, escape_ty) = match escape_ctx {
                        glyim_gsx::schema::EscapeCtx::Text => (escape_id, escape_ty),
                        glyim_gsx::schema::EscapeCtx::Attr => {
                            match (escape_attr_id, escape_attr_ty) {
                                (Some(id), Some(ty)) => (id, ty),
                                _ => return None,
                            }
                        }
                        glyim_gsx::schema::EscapeCtx::Url => match (escape_url_id, escape_url_ty) {
                            (Some(id), Some(ty)) => (id, ty),
                            _ => return None,
                        },
                        _ => return None,
                    };
                    // Hole -> &str (as-is for references, `as_str` for
                    // owned Strings, `to_string` otherwise), then escape.
                    // Resolve `to_string` against the hole's type,
                    // defaulting an unresolved integer inference var to
                    // i32 (the zonk default for unsuffixed literals).
                    let to_string_ty =
                        if matches!(self.ctx.ty_kind(hole.ty), TyKind::Infer(InferVar::Int(_))) {
                            self.ctx.mk_ty(TyKind::Int(IntTy::I32))
                        } else {
                            hole.ty
                        };
                    let convertible = matches!(self.ctx.ty_kind(hole.ty), TyKind::Ref(..))
                        || self.gsx_is_string_ty(hole.ty)
                        || self
                            .try_builtin_method(
                                to_string_ty,
                                self.ctx.resolver().intern("to_string"),
                            )
                            .is_some();
                    if !convertible {
                        return None;
                    }
                    let hole_ty = hole.ty;
                    let r = if matches!(self.ctx.ty_kind(hole_ty), TyKind::Ref(..)) {
                        hole
                    } else if self.gsx_is_string_ty(hole_ty) {
                        self.gsx_builtin_call(hole, hole_ty, "as_str", span)
                    } else {
                        self.gsx_builtin_call(hole, to_string_ty, "to_string", span)
                    };
                    thir::Expr {
                        kind: thir::ExprKind::Call {
                            func: Box::new(thir::Expr {
                                kind: thir::ExprKind::FnRef(escape_id),
                                ty: escape_ty,
                                span,
                            }),
                            args: vec![r],
                        },
                        ty: adt_str_ty,
                        span,
                    }
                }
            };
            acc = Some(match acc {
                None => owned,
                Some(acc_expr) => {
                    let owned_ty = owned.ty;
                    let rhs = if matches!(self.ctx.ty_kind(owned_ty), TyKind::Ref(..)) {
                        owned
                    } else {
                        self.gsx_builtin_call(owned, owned_ty, "as_str", span)
                    };
                    thir::Expr {
                        kind: thir::ExprKind::Call {
                            func: Box::new(thir::Expr {
                                kind: thir::ExprKind::FnRef(concat_id),
                                ty: concat_ty,
                                span,
                            }),
                            args: vec![acc_expr, rhs],
                        },
                        ty: adt_str_ty,
                        span,
                    }
                }
            });
        }
        acc.map(|expr| (expr, adt_str_ty))
    }

    /// Resolve a stdlib helper (`__glyim_str_concat`, the escape helper)
    /// through the def-map, mirroring the String-`+` desugar.
    fn gsx_resolve_helper(&mut self, segments: &[&str]) -> Option<glyim_core::def_id::FnDefId> {
        let core_path = glyim_core::Path {
            segments: segments
                .iter()
                .map(|name| glyim_core::PathSegment {
                    name: self.ctx.resolver().intern(name),
                    generic_args: None,
                })
                .collect(),
            kind: glyim_core::PathKind::Plain,
        };
        let resolver = glyim_def_map::Resolver::new(
            &self.def_map.modules,
            self.def_map.root,
            self.current_module,
        );
        let resolved = resolver.resolve_path(&core_path);
        resolved
            .values
            .or(resolved.types)
            .map(|(local, _vis)| glyim_core::def_id::FnDefId::from_usize(local.index()))
    }

    /// Call a universal builtin method (`to_string`/`as_str`) on `e`
    /// (resolved against `lookup_ty`, which may differ from `e.ty` for
    /// unresolved inference variables); falls back to `e` itself when
    /// no builtin resolves.
    fn gsx_builtin_call(
        &mut self,
        e: thir::Expr,
        lookup_ty: Ty,
        method: &str,
        span: Span,
    ) -> thir::Expr {
        let name = self.ctx.resolver().intern(method);
        match self.try_builtin_method(lookup_ty, name) {
            Some((out_ty, fn_id)) => {
                let empty_subst = self.ctx.intern_substitution(vec![]);
                let func_ty = self.ctx.mk_ty(TyKind::FnDef(fn_id, empty_subst));
                thir::Expr {
                    kind: thir::ExprKind::Call {
                        func: Box::new(thir::Expr {
                            kind: thir::ExprKind::FnRef(fn_id),
                            ty: func_ty,
                            span,
                        }),
                        args: vec![e],
                    },
                    ty: out_ty,
                    span,
                }
            }
            None => e,
        }
    }

    /// Whether `t` is an owned-String spelling (fat `TyKind::String` or
    /// the registered `String` ADT 1050), mirroring the String-`+` desugar.
    fn gsx_is_string_ty(&self, t: Ty) -> bool {
        matches!(self.ctx.ty_kind(t), TyKind::String)
            || matches!(self.ctx.ty_kind(t), TyKind::Adt(id, _) if id.to_raw() == 1050)
    }

    /// GAP-0017: normalize a fat `TyKind::String` value into the ADT
    /// `String` (1050) layout when the target expects the ADT spelling.
    /// The two spellings unify but have different layouts (16-byte
    /// `{ptr, len}` vs 24-byte `{[3 x i64]}`), so storing the fat value
    /// verbatim leaves the ADT's third word garbage. Conversion goes
    /// through the universal `to_string` builtin (which produces the ADT
    /// layout). Anything else passes through unchanged.
    fn coerce_fat_string_to_adt_string(
        &mut self,
        expr: thir::Expr,
        expr_ty: Ty,
        expected_ty: Ty,
        span: Span,
    ) -> thir::Expr {
        let fat_source = matches!(self.ctx.ty_kind(expr_ty), TyKind::String);
        let adt_target = matches!(
            self.ctx.ty_kind(expected_ty),
            TyKind::Adt(id, _) if id.to_raw() == 1050
        );
        if !fat_source || !adt_target {
            return expr;
        }
        let name = self.ctx.resolver().intern("to_string");
        match self.try_builtin_method(expr_ty, name) {
            Some((_out_ty, fn_id)) => {
                let empty_subst = self.ctx.intern_substitution(vec![]);
                let func_ty = self.ctx.mk_ty(TyKind::FnDef(fn_id, empty_subst));
                thir::Expr {
                    kind: thir::ExprKind::Call {
                        func: Box::new(thir::Expr {
                            kind: thir::ExprKind::FnRef(fn_id),
                            ty: func_ty,
                            span,
                        }),
                        args: vec![expr],
                    },
                    // The builtin's declared output for a fat receiver is
                    // the ADT String; pin it explicitly so codegen stores
                    // the full 24-byte value.
                    ty: expected_ty,
                    span,
                }
            }
            None => expr,
        }
    }
}

#[cfg(test)]
mod mismatch_tests {
    use super::*;
    use glyim_core::def_id::AdtId;
    use glyim_core::primitives::{FloatTy, IntTy, Mutability, UintTy};
    use glyim_solve::InferenceTable;
    use glyim_type::{
        Const, ConstKind, GenericArg, InferVar, ParamTy, Region, Ty, TyCtxMut, TyKind,
    };

    fn ctx() -> TyCtxMut {
        TyCtxMut::new(glyim_core::Interner::default())
    }

    fn param(ctx: &mut TyCtxMut, index: u32) -> Ty {
        let name = glyim_core::interner::Interner::default().intern("T");
        ctx.mk_ty(TyKind::Param(ParamTy { index, name }))
    }

    #[test]
    fn definitely_mismatched_scalar_categories() {
        let mut ctx = ctx();
        let infer = InferenceTable::new();
        let i = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let u = ctx.mk_ty(TyKind::Uint(UintTy::U32));
        let f = ctx.mk_ty(TyKind::Float(FloatTy::F64));
        let c = ctx.mk_ty(TyKind::Char);
        let s = ctx.mk_ty(TyKind::String);
        let b = Ty::BOOL;
        let check = |a: Ty, b: Ty| FnCtxt::ty_definitely_mismatched(&ctx, &infer, a, b);
        assert!(!check(i, i));
        assert!(!check(i, u));
        assert!(check(i, f));
        assert!(check(f, i));
        assert!(check(i, b));
        assert!(check(b, i));
        assert!(check(c, i));
        assert!(check(i, c));
        assert!(check(s, i));
        assert!(check(i, s));
        assert!(check(s, c));
        assert!(!check(c, c));
        assert!(!check(b, b));
        assert!(!check(s, s));
    }

    #[test]
    fn definitely_mismatched_never_flags_inference_or_params() {
        let mut ctx = ctx();
        let mut infer = InferenceTable::new();
        let int_var = infer.new_ty_var(&mut ctx);
        let float_var = infer.new_float_var(&mut ctx);
        let infer_int = ctx.mk_ty(TyKind::Infer(InferVar::Ty(int_var)));
        let infer_float = ctx.mk_ty(TyKind::Infer(InferVar::Float(float_var)));
        let p = param(&mut ctx, 0);
        let i = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let b = Ty::BOOL;
        let check = |a: Ty, b: Ty| FnCtxt::ty_definitely_mismatched(&ctx, &infer, a, b);
        assert!(!check(infer_int, b));
        assert!(!check(b, infer_int));
        assert!(!check(infer_float, b));
        assert!(!check(infer_int, i));
        assert!(!check(infer_float, i));
        assert!(!check(p, i));
        assert!(!check(p, b));
    }

    #[test]
    fn definitely_mismatched_pointers_refs_slices_and_adt() {
        let mut ctx = ctx();
        let infer = InferenceTable::new();
        let i = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let b = Ty::BOOL;
        let p = param(&mut ctx, 0);
        let raw_i = ctx.mk_ty(TyKind::RawPtr(i, Mutability::Not));
        let raw_b = ctx.mk_ty(TyKind::RawPtr(b, Mutability::Not));
        let raw_p = ctx.mk_ty(TyKind::RawPtr(p, Mutability::Not));
        let ref_i = ctx.mk_ref(Region::Static, i, Mutability::Not);
        let ref_b = ctx.mk_ref(Region::Static, b, Mutability::Not);
        let slice_i = ctx.mk_ty(TyKind::Slice(i));
        let array_b = ctx.mk_ty(TyKind::Array(
            b,
            Const {
                kind: ConstKind::Int(3),
                ty: Ty::USIZE,
            },
        ));
        let adt_id = AdtId::from_usize(0);
        let sub_i = ctx.intern_substitution(vec![GenericArg::Ty(i)]);
        let sub_b = ctx.intern_substitution(vec![GenericArg::Ty(b)]);
        let adt_i = ctx.mk_adt(adt_id, sub_i);
        let adt_b = ctx.mk_adt(adt_id, sub_b);
        let other = ctx.mk_adt(AdtId::from_usize(1), sub_i);
        let tuple_i = ctx.mk_tuple(sub_i);
        let tuple_b = ctx.mk_tuple(sub_b);
        let check = |a: Ty, b: Ty| FnCtxt::ty_definitely_mismatched(&ctx, &infer, a, b);
        assert!(check(raw_i, b));
        assert!(check(b, raw_i));
        assert!(check(raw_i, i));
        assert!(check(i, raw_i));
        assert!(!check(raw_p, i));
        assert!(!check(i, raw_p));
        assert!(check(raw_i, raw_b));
        assert!(check(ref_i, ref_b));
        assert!(!check(ref_i, raw_i));
        assert!(check(slice_i, array_b));
        assert!(!check(slice_i, slice_i));
        assert!(check(adt_i, adt_b));
        assert!(!check(adt_i, adt_i));
        assert!(check(adt_i, other));
        assert!(check(tuple_i, tuple_b));
        assert!(!check(tuple_i, tuple_i));
    }

    #[test]
    fn strictly_mismatched_checks_widths_pointers_and_adt() {
        let mut ctx = ctx();
        let infer = InferenceTable::new();
        let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let i64_ty = ctx.mk_ty(TyKind::Int(IntTy::I64));
        let u32_ty = ctx.mk_ty(TyKind::Uint(UintTy::U32));
        let f32_ty = ctx.mk_ty(TyKind::Float(FloatTy::F32));
        let f64_ty = ctx.mk_ty(TyKind::Float(FloatTy::F64));
        let raw_i = ctx.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Not));
        let ref_i = ctx.mk_ref(Region::Static, i32_ty, Mutability::Not);
        let ref_i64 = ctx.mk_ref(Region::Static, i64_ty, Mutability::Not);
        let empty = ctx.intern_substitution(vec![]);
        let adt = ctx.mk_adt(AdtId::from_usize(0), empty);
        let check = |a: Ty, b: Ty| FnCtxt::ty_strictly_mismatched(&ctx, &infer, a, b);
        assert!(!check(i32_ty, i32_ty));
        assert!(check(i32_ty, i64_ty));
        assert!(check(i32_ty, u32_ty));
        assert!(check(u32_ty, i32_ty));
        assert!(!check(f32_ty, f32_ty));
        assert!(check(f32_ty, f64_ty));
        assert!(!check(ref_i, raw_i));
        assert!(check(ref_i, ref_i64));
        assert!(check(adt, raw_i));
        assert!(check(raw_i, adt));
        assert!(check(i32_ty, Ty::BOOL));
        assert!(!check(i32_ty, i32_ty));
    }

    #[test]
    fn strictly_mismatched_unsigned_and_adt_args() {
        let mut ctx = ctx();
        let infer = InferenceTable::new();
        let u32_ty = ctx.mk_ty(TyKind::Uint(UintTy::U32));
        let u64_ty = ctx.mk_ty(TyKind::Uint(UintTy::U64));
        let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let b = Ty::BOOL;
        let sl_i = ctx.mk_ty(TyKind::Slice(i32_ty));
        let ar_b = ctx.mk_ty(TyKind::Array(
            b,
            Const {
                kind: ConstKind::Int(2),
                ty: Ty::USIZE,
            },
        ));
        let sub_i = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let sub_b = ctx.intern_substitution(vec![GenericArg::Ty(b)]);
        let adt_i = ctx.mk_adt(AdtId::from_usize(0), sub_i);
        let adt_b = ctx.mk_adt(AdtId::from_usize(0), sub_b);
        let other = ctx.mk_adt(AdtId::from_usize(1), sub_i);
        let check = |a: Ty, b: Ty| FnCtxt::ty_strictly_mismatched(&ctx, &infer, a, b);
        assert!(!check(u32_ty, u32_ty));
        assert!(check(u32_ty, u64_ty));
        assert!(check(u32_ty, i32_ty));
        assert!(check(adt_i, adt_b));
        assert!(!check(adt_i, adt_i));
        assert!(check(adt_i, other));
        assert!(check(sl_i, ar_b));
        assert!(!check(sl_i, sl_i));
    }

    #[test]
    fn ty_contains_infer_walks_every_compound_shape() {
        let mut ctx = ctx();
        let mut infer = InferenceTable::new();
        let v = infer.new_ty_var(&mut ctx);
        let inf = ctx.mk_ty(TyKind::Infer(InferVar::Ty(v)));
        let i = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let sub_inf = ctx.intern_substitution(vec![GenericArg::Ty(inf)]);
        let ref_inf = ctx.mk_ref(Region::Static, inf, Mutability::Not);
        let slice_inf = ctx.mk_ty(TyKind::Slice(inf));
        let array_inf = ctx.mk_ty(TyKind::Array(
            inf,
            Const {
                kind: ConstKind::Int(1),
                ty: Ty::USIZE,
            },
        ));
        let tuple_inf = ctx.mk_tuple(sub_inf);
        let adt_inf = ctx.mk_adt(AdtId::from_usize(0), sub_inf);
        let raw_inf = ctx.mk_ty(TyKind::RawPtr(inf, Mutability::Not));
        assert!(FnCtxt::ty_contains_infer(&ctx, inf));
        assert!(!FnCtxt::ty_contains_infer(&ctx, i));
        assert!(FnCtxt::ty_contains_infer(&ctx, ref_inf));
        assert!(FnCtxt::ty_contains_infer(&ctx, raw_inf));
        assert!(FnCtxt::ty_contains_infer(&ctx, slice_inf));
        assert!(FnCtxt::ty_contains_infer(&ctx, array_inf));
        assert!(FnCtxt::ty_contains_infer(&ctx, tuple_inf));
        assert!(FnCtxt::ty_contains_infer(&ctx, adt_inf));
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;
    use crate::thir;
    use glyim_core::def_id::AdtId;
    use glyim_core::primitives::IntTy;
    use glyim_span::Span;
    use glyim_type::{GenericArg, InferVar, ParamTy, Region, Ty, TyCtxMut, TyKind};
    use rustc_hash::{FxHashMap, FxHashSet};

    #[test]
    fn collect_covered_variants_walks_tuple_patterns() {
        let inner = thir::Pattern {
            kind: thir::PatternKind::Struct {
                adt_id: AdtId::from_usize(0),
                variant_idx: 2,
                fields: Vec::new(),
                rest: false,
            },
            ty: Ty::UNIT,
            span: Span::DUMMY,
        };
        let tuple = thir::Pattern {
            kind: thir::PatternKind::Tuple(vec![inner]),
            ty: Ty::UNIT,
            span: Span::DUMMY,
        };
        let mut covered = FxHashSet::default();
        let mut wild = false;
        collect_covered_variants(&tuple, &mut covered, &mut wild);
        assert!(covered.contains(&2));
        assert!(!wild);
    }

    #[test]
    fn collect_covered_variants_walks_binding_subpattern() {
        let inner = thir::Pattern {
            kind: thir::PatternKind::Struct {
                adt_id: AdtId::from_usize(0),
                variant_idx: 1,
                fields: Vec::new(),
                rest: false,
            },
            ty: Ty::UNIT,
            span: Span::DUMMY,
        };
        let pat = thir::Pattern {
            kind: thir::PatternKind::Binding {
                var_id: thir::LocalVarId::from_usize(0),
                name: glyim_core::interner::Interner::default().intern("x"),
                mutability: glyim_core::primitives::Mutability::Not,
                binding_ty: None,
                subpattern: Some(Box::new(inner)),
            },
            ty: Ty::UNIT,
            span: Span::DUMMY,
        };
        let mut covered = FxHashSet::default();
        let mut wild = false;
        collect_covered_variants(&pat, &mut covered, &mut wild);
        assert!(covered.contains(&1));
        assert!(!wild);
    }

    #[test]
    fn align_impl_param_subst_maps_through_refs_and_adts() {
        let mut ctx = TyCtxMut::new(glyim_core::Interner::default());
        let name = ctx.resolver().intern("T");
        let param = ctx.mk_ty(TyKind::Param(ParamTy { index: 0, name }));
        let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
        let ref_param = ctx.mk_ref(
            Region::Erased,
            param,
            glyim_core::primitives::Mutability::Not,
        );
        let ref_i32 = ctx.mk_ref(
            Region::Erased,
            i32_ty,
            glyim_core::primitives::Mutability::Not,
        );
        let mut subst: FxHashMap<u32, GenericArg> = FxHashMap::default();
        align_impl_param_subst(&ctx, ref_param, ref_i32, &mut subst);
        assert!(matches!(subst.get(&0), Some(GenericArg::Ty(t)) if *t == i32_ty));

        let sub_param = ctx.intern_substitution(vec![GenericArg::Ty(param)]);
        let sub_i32 = ctx.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let adt_param = ctx.mk_adt(AdtId::from_usize(0), sub_param);
        let adt_i32 = ctx.mk_adt(AdtId::from_usize(0), sub_i32);
        let mut subst2: FxHashMap<u32, GenericArg> = FxHashMap::default();
        align_impl_param_subst(&ctx, adt_param, adt_i32, &mut subst2);
        assert!(matches!(subst2.get(&0), Some(GenericArg::Ty(t)) if *t == i32_ty));

        let nested_param = ctx.mk_adt(AdtId::from_usize(1), sub_param);
        let nested_i32 = ctx.mk_adt(AdtId::from_usize(1), sub_i32);
        let boxed_param_sub = ctx.intern_substitution(vec![GenericArg::Ty(nested_param)]);
        let boxed_param = ctx.mk_adt(AdtId::from_usize(2), boxed_param_sub);
        let boxed_i32_sub = ctx.intern_substitution(vec![GenericArg::Ty(nested_i32)]);
        let boxed_i32 = ctx.mk_adt(AdtId::from_usize(2), boxed_i32_sub);
        let mut subst3: FxHashMap<u32, GenericArg> = FxHashMap::default();
        align_impl_param_subst(&ctx, boxed_param, boxed_i32, &mut subst3);
        assert!(matches!(subst3.get(&0), Some(GenericArg::Ty(t)) if *t == i32_ty));
    }

    #[test]
    fn align_impl_param_subst_skips_infer_actuals() {
        let mut ctx = TyCtxMut::new(glyim_core::Interner::default());
        let name = ctx.resolver().intern("T");
        let param = ctx.mk_ty(TyKind::Param(ParamTy { index: 0, name }));
        let mut infer = glyim_solve::InferenceTable::new();
        let v = infer.new_ty_var(&mut ctx);
        let inf = ctx.mk_ty(TyKind::Infer(InferVar::Ty(v)));
        let mut subst: FxHashMap<u32, GenericArg> = FxHashMap::default();
        align_impl_param_subst(&ctx, param, inf, &mut subst);
        assert!(subst.is_empty());
    }
}
