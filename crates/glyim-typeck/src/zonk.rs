//! Post-inference zonking of THIR bodies.
//!
//! ## Why this exists
//!
//! THIR `Expr.ty` (and `Stmt::Let.ty`, `Pattern.ty`, `Capture.ty`, the
//! `ForIteratorNext` fields, `Body.return_ty`, …) are written at
//! *construction* time — before unification runs. By the time type-checking
//! finishes, every literal's `Infer(Int(_))` has been unified against its
//! context (e.g. `add_one(41)` constrains `41 : i32`, and `x + 1` constrains
//! `1 : i32`), but the THIR body still holds the *pre-unification* snapshot.
//!
//! Downstream phases (MIR lowering, `glyim-codegen-llvm`, the bytecode VM)
//! read those slots directly. Without zonking, a literal's `Infer(Int(_))`
//! either silently miscompiles or, more typically, hits the LLVM backend's
//! deliberate ICE:
//!
//! ```text
//! internal compiler error: TyKind::Infer(Int(IntVar(0))) reached LLVM codegen
//! ```
//!
//! This is exactly the gap rustc closes with
//! `rustc_hir_typeck::resolve_type_vars_in_body` (its `TypeFolder`): after
//! inference and obligation fulfillment, walk the typed body once and fold
//! every inference variable to its resolved form. We do the same.
//!
//! ## Contract
//!
//! After [`zonk_bodies`] runs, no `Ty` reachable from any THIR body carries
//! `InferVar::Int` / `InferVar::Float` in either its bound or unbound form:
//!
//! * a **bound** variable resolves through the inference table to its value
//!   (which may itself be another variable, or a concrete type like `i32`);
//! * an **unbound** `Int` variable defaults to `i32` (Rust fallback
//!   semantics, matching `InferenceTable::resolve_ty_shallow`);
//! * an **unbound** `Float` variable is left as-is (matching today's
//!   behaviour — the compiler has no float default yet);
//! * an **unbound** `InferVar::Ty` is left as-is; those signal a genuine
//!   "type annotations needed" gap that should already have been diagnosed,
//!   and the LLVM backend's existing ICE for them is the correct signal if
//!   they survive to codegen.
//!
//! The invariant is enforced by a `debug_assert!` in `typeck_crate`; any
//! future addition of a `Ty` slot to THIR that the walker does not cover
//! will fail that assert in debug builds *at the source*, before any
//! downstream phase has a chance to misinterpret the raw type.

use glyim_core::def_id::AdtId;
use glyim_solve::InferenceTable;
use glyim_type::{GenericArg, Substitution, Ty, TyCtx, TyKind};

use crate::thir;

/// Zonk every THIR body in `bodies` in place, folding inference variables
/// in every `Ty` slot through `infer`. See module docs for the contract.
///
/// Plan M5.2 (`zonk -> Result`): the fold is followed by a checked walk, and
/// the bodies that are *not* fully resolved are reported as an
/// owner → spans map instead of being silently handed downstream:
///
/// - signature slots (parameters, return type) carrying a leftover
///   `Infer(_)` or the folded `Ty::ERROR` sentinel (deep walk, same
///   traversal as `crate::typed_body::TypedBody::try_from_body`);
/// - value-construction sites with an unbound type variable — the
///   variant-constructor shapes `collect_unresolved_ty_var_spans` pins
///   (rustc E0282, "type annotations needed").
///
/// Callers keep the reported map: the pipeline stores it as
/// `TypeckResult::unresolved_ty_var_spans` and diagnoses only the owners
/// mono discovery proves reachable (unused stdlib templates stay silent).
/// Only bodies *absent* from the map are eligible for the
/// `TypedBody` boundary (and therefore for lowering).
pub fn zonk_bodies(
    infer: &InferenceTable,
    ctx: &TyCtx,
    bodies: &mut [(glyim_core::def_id::LocalDefId, thir::Body)],
) -> Result<(), std::collections::BTreeMap<glyim_core::def_id::LocalDefId, Vec<glyim_span::Span>>> {
    let mut unresolved: std::collections::BTreeMap<
        glyim_core::def_id::LocalDefId,
        Vec<glyim_span::Span>,
    > = std::collections::BTreeMap::new();
    for (owner, body) in bodies.iter_mut() {
        // Pre-fold: record the value-construction shapes (variant-ctor calls)
        // whose spans the E0282 diagnostic must point at. Post-fold the
        // distinction between "no annotation possible" and "explicit error
        // sentinel" is lost, so this runs before `zonk_body`.
        let ctor_spans = collect_unresolved_ty_var_spans(infer, ctx, body);
        zonk_body(infer, ctx, body);
        let mut spans = ctor_spans;
        // Post-fold: the signature slots must be fully resolved — an
        // `Infer(_)` or `Ty::ERROR` here is either an unbound type variable
        // (folded to the sentinel) or a `zonk::walk_*` gap for a new `Ty`
        // slot shape. Reported in all profiles (plan M5.2), not just
        // debug builds.
        for param in &body.params {
            if crate::typed_body::find_first_unresolved(ctx, param.ty).is_some() {
                spans.push(param.span);
            }
        }
        if crate::typed_body::find_first_unresolved(ctx, body.return_ty).is_some() {
            spans.push(body.span);
        }
        if !spans.is_empty() {
            spans.sort_by_key(|s| (s.lo().to_raw(), s.hi().to_raw()));
            spans.dedup_by_key(|s| (s.lo().to_raw(), s.hi().to_raw()));
            unresolved.insert(*owner, spans);
        }
    }
    if unresolved.is_empty() {
        Ok(())
    } else {
        Err(unresolved)
    }
}

/// Whether any `Ty` reachable from `body` still carries an integer or float
/// inference variable. Used by the debug-only invariant check in
/// `typeck_crate` (see module docs).
#[must_use]
pub fn body_has_infer_ints_or_floats(ctx: &TyCtx, body: &thir::Body) -> bool {
    let mut found = false;
    if has_infer_int_or_float(ctx, body.return_ty) {
        found = true;
    }
    for param in &body.params {
        if has_infer_int_or_float(ctx, param.ty) {
            found = true;
        }
    }
    for stmt in &body.stmts {
        let mut stmt_found = false;
        walk_stmt(ctx, stmt, &mut |ty| {
            if has_infer_int_or_float(ctx, ty) {
                stmt_found = true;
            }
        });
        if stmt_found {
            found = true;
        }
    }
    found
}

// ---------------------------------------------------------------------------
// Walker: apply `f` to every `Ty` slot reachable from a THIR construct.
// ---------------------------------------------------------------------------

fn walk_expr(ctx: &TyCtx, expr: &thir::Expr, f: &mut impl FnMut(Ty)) {
    f(expr.ty);
    match &expr.kind {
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

        thir::ExprKind::Binary { lhs, rhs, .. } => {
            walk_expr(ctx, lhs, f);
            walk_expr(ctx, rhs, f);
        }
        thir::ExprKind::Unary { operand, .. } => walk_expr(ctx, operand, f),
        thir::ExprKind::Call { func, args } => {
            walk_expr(ctx, func, f);
            for a in args {
                walk_expr(ctx, a, f);
            }
        }
        thir::ExprKind::DynamicCall {
            receiver,
            args,
            self_ty,
            ..
        } => {
            walk_expr(ctx, receiver, f);
            for a in args {
                walk_expr(ctx, a, f);
            }
            // `self_ty` is a separate `Ty` slot (not reachable through the
            // receiver for associated calls, whose receiver is an `Err`
            // placeholder), so the walker must visit it explicitly.
            if let Some(st) = self_ty {
                f(*st);
            }
        }
        thir::ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            walk_expr(ctx, cond, f);
            walk_expr(ctx, then_branch, f);
            if let Some(e) = else_branch {
                walk_expr(ctx, e, f);
            }
        }
        thir::ExprKind::Match { scrutinee, arms } => {
            walk_expr(ctx, scrutinee, f);
            for arm in arms {
                walk_pattern(ctx, &arm.pat, f);
                if let Some(g) = &arm.guard {
                    walk_expr(ctx, g, f);
                }
                walk_expr(ctx, &arm.body, f);
            }
        }
        thir::ExprKind::Block { stmts, tail } => {
            for s in stmts {
                walk_stmt(ctx, s, f);
            }
            if let Some(t) = tail {
                walk_expr(ctx, t, f);
            }
        }
        thir::ExprKind::Ref { operand, .. } => walk_expr(ctx, operand, f),
        thir::ExprKind::Field { receiver, ty, .. } => {
            walk_expr(ctx, receiver, f);
            f(*ty);
        }
        thir::ExprKind::Index { base, index } => {
            walk_expr(ctx, base, f);
            walk_expr(ctx, index, f);
        }
        thir::ExprKind::Cast { expr } => walk_expr(ctx, expr, f),
        thir::ExprKind::While { cond, body } => {
            walk_expr(ctx, cond, f);
            walk_expr(ctx, body, f);
        }
        thir::ExprKind::Loop { body } => walk_expr(ctx, body, f),
        thir::ExprKind::For {
            pat,
            iterable,
            body,
            next,
            into_iter,
        } => {
            walk_pattern(ctx, pat, f);
            walk_expr(ctx, iterable, f);
            walk_expr(ctx, body, f);
            if let Some(n) = next {
                f(n.option_ty);
                f(n.discr_ty);
                f(n.ref_iter_ty);
                f(n.fn_ty);
            }
            if let Some(i) = into_iter {
                f(i.fn_ty);
                f(i.output_ty);
            }
        }
        thir::ExprKind::Array(elems) | thir::ExprKind::Tuple(elems) => {
            for e in elems {
                walk_expr(ctx, e, f);
            }
        }
        thir::ExprKind::Struct { fields, spread, .. } => {
            for (_name, e) in fields {
                walk_expr(ctx, e, f);
            }
            if let Some(s) = spread {
                walk_expr(ctx, s, f);
            }
        }
        thir::ExprKind::Break { value } | thir::ExprKind::Return { value } => {
            if let Some(v) = value {
                walk_expr(ctx, v, f);
            }
        }
        thir::ExprKind::Closure { body, captures, .. } => {
            for c in captures {
                f(c.ty);
            }
            // Recurse into the closure's own THIR body: its types were
            // resolved by the *same* outer inference table (see
            // `check_expr::Expr::Closure`), so a single zonk covers them.
            walk_body(ctx, body, f);
        }
        thir::ExprKind::Range { start, end, .. } => {
            if let Some(s) = start {
                walk_expr(ctx, s, f);
            }
            if let Some(e) = end {
                walk_expr(ctx, e, f);
            }
        }
        thir::ExprKind::Try { expr } => walk_expr(ctx, expr, f),
    }
}

fn walk_stmt(ctx: &TyCtx, stmt: &thir::Stmt, f: &mut impl FnMut(Ty)) {
    match stmt {
        thir::Stmt::Let { ty, pat, init, .. } => {
            f(*ty);
            walk_pattern(ctx, pat, f);
            if let Some(i) = init {
                walk_expr(ctx, i, f);
            }
        }
        thir::Stmt::Assign { lhs, rhs, .. } => {
            walk_expr(ctx, lhs, f);
            walk_expr(ctx, rhs, f);
        }
        thir::Stmt::Return { value, .. } => {
            if let Some(v) = value {
                walk_expr(ctx, v, f);
            }
        }
        thir::Stmt::Expr { expr } => walk_expr(ctx, expr, f),
    }
}

fn walk_pattern(ctx: &TyCtx, pat: &thir::Pattern, f: &mut impl FnMut(Ty)) {
    f(pat.ty);
    match &pat.kind {
        thir::PatternKind::Wild
        | thir::PatternKind::Literal(_)
        | thir::PatternKind::Range { .. }
        | thir::PatternKind::ConstBlock(_)
        | thir::PatternKind::Error => {}
        thir::PatternKind::Binding {
            binding_ty,
            subpattern,
            ..
        } => {
            if let Some(bt) = binding_ty {
                f(*bt);
            }
            if let Some(sub) = subpattern {
                walk_pattern(ctx, sub, f);
            }
        }
        thir::PatternKind::Struct { fields, .. } => {
            for fp in fields {
                walk_pattern(ctx, &fp.pattern, f);
            }
        }
        thir::PatternKind::Tuple(pats) | thir::PatternKind::Or(pats) => {
            for p in pats {
                walk_pattern(ctx, p, f);
            }
        }
        thir::PatternKind::Slice {
            prefix,
            slice,
            suffix,
        } => {
            for p in prefix {
                walk_pattern(ctx, p, f);
            }
            for p in suffix {
                walk_pattern(ctx, p, f);
            }
            if let Some(s) = slice {
                walk_pattern(ctx, s, f);
            }
        }
    }
}

fn walk_body(ctx: &TyCtx, body: &thir::Body, f: &mut impl FnMut(Ty)) {
    f(body.return_ty);
    for param in &body.params {
        f(param.ty);
        walk_pattern(ctx, &param.pat, f);
    }
    for stmt in &body.stmts {
        walk_stmt(ctx, stmt, f);
    }
}

// ---------------------------------------------------------------------------
// Rewriter: same traversal shape, but replaces each `Ty` in place.
// ---------------------------------------------------------------------------

/// Resolve a `Ty` through the inference table and rebuild it recursively.
///
/// A single call to `resolve_ty_shallow` only peels *one* layer of
/// inference variables; a type like `Vec<?T>` where `?T := i32` still needs
/// the substitution walked. We do both: shallow-resolve the head (which
/// handles a top-level `Infer(_)`), then structurally rebuild the kind's
/// child types. `resolve_ty_shallow` is idempotent, so calling it here and
/// again on children is cheap.
fn zonk_ty(infer: &InferenceTable, ctx: &TyCtx, ty: Ty) -> Ty {
    // Resolve the *head* of the type first: a top-level `Infer(_)` must be
    // folded to its bound value (or its fallback) before we inspect its
    // `TyKind` for children. Without this, the `TyKind::Infer(_)` arm of the
    // match below would short-circuit and return the raw var unchanged, and
    // no child walk would ever happen — which is exactly how a
    // `Infer(Int(_))` survived zonking to reach codegen.
    let ty = infer.resolve_ty_shallow(ctx, ty);
    // Script 632: an *unbound* `Infer(Ty(_))` reaching zonk means no pass
    // will ever bind it. Downstream phases (codegen ABI classification,
    // `layout_of`) have no representation for it and ICE. Fall back to
    // `Ty::ERROR`, the compiler's explicit "type unknown" sentinel that
    // every consumer already handles.
    //
    // `Infer(Int)`/`Infer(Float)` never reach this arm — `resolve_ty_shallow`
    // already defaults them to `Ty::I32`/`Ty::F64` (Scripts 442/452).
    let ty = match ctx.ty_kind(ty) {
        // CT-2 M3.4: an unresolved infer var is not a diagnosed failure —
        // the tokenless unknown fill.
        TyKind::Infer(glyim_type::InferVar::Ty(_)) => return Ty::UNKNOWN,
        _ => ty,
    };
    match ctx.ty_kind(ty).clone() {
        // Primitive scalars / never / unit / bool / char / string / error
        // have no children to walk.
        TyKind::Never
        | TyKind::Unit
        | TyKind::Bool
        | TyKind::Int(_)
        | TyKind::Uint(_)
        | TyKind::Float(_)
        | TyKind::Char
        | TyKind::String
        | TyKind::Error(_)
        | TyKind::Unknown
        | TyKind::Infer(_)
        | TyKind::Param(_)
        | TyKind::Bound(_, _)
        | TyKind::Dynamic(_, _) => ty,

        // Projection normalization. `zonk_bodies` runs *after* the
        // inference table has been fully populated, so this is the last
        // chance to turn a `<T as FromStr>::Err` into its concrete defining
        // type before codegen. `zonk_ty` recurses the projection's *self*
        // type through the inference table first (so `Param(0)` that has
        // since become `i32` is folded), then asks the impl-associated-type
        // table to resolve by `(self_adt, item_name)` — the same lookup
        // codegen uses, but done here so the type never reaches codegen as
        // a raw `Projection`. Without this, `match "42".parse::<i32>() {
        // Result::Ok(v) => v, Result::Err(e) => -1 }` ICEd the LLVM backend
        // with "TyKind::Projection reached LLVM codegen".
        TyKind::Projection(proj) => {
            // Resolve the projection's self type through the inference table.
            // `proj.trait_ref.substs` is `[Self, ...]`; the first arg is the
            // receiver.
            let args = ctx.substitution_args(proj.trait_ref.substs).to_vec();
            let self_ty = args.first().and_then(|a| match a {
                GenericArg::Ty(t) => Some(*t),
                _ => None,
            });
            let resolved_self = match self_ty {
                Some(st) => zonk_ty(infer, ctx, st),
                None => return ty,
            };
            // Lookup by self-ADT + name (the same fallback codegen uses).
            // `resolve_associated_type_by_self_ty_name` is name-string-based
            // and therefore robust against cross-arena `Name` handle
            // mismatches.
            let item_name_str = ctx.name_str(proj.item_name).to_string();
            if let Some(resolved) =
                ctx.resolve_associated_type_by_self_ty_name(resolved_self, &item_name_str)
            {
                // The impl's associated type may itself reference impl-level
                // parameters (`impl<T> Future for Ready<T> { type Output = T }`
                // registers `Output = T`). Substitute them through the
                // receiver's own substitution — the same pattern
                // `subst_ty`'s Projection arm uses.
                let impl_subst_args: Vec<GenericArg> = match ctx.ty_kind(resolved_self) {
                    TyKind::Adt(_, s) => ctx.substitution_args(*s).to_vec(),
                    _ => Vec::new(),
                };
                let impl_map: rustc_hash::FxHashMap<u32, GenericArg> = impl_subst_args
                    .iter()
                    .enumerate()
                    .map(|(i, a)| (i as u32, a.clone()))
                    .collect();
                if !impl_map.is_empty() && matches!(ctx.ty_kind(resolved), TyKind::Param(_)) {
                    if let TyKind::Param(p) = ctx.ty_kind(resolved) {
                        if let Some(GenericArg::Ty(t)) = impl_map.get(&p.index) {
                            return *t;
                        }
                    }
                }
                resolved
            } else {
                ty
            }
        }

        TyKind::Ref(region, inner, mutability) => {
            let inner = zonk_ty(infer, ctx, inner);
            ctx.mk_ty(TyKind::Ref(region, inner, mutability))
        }
        TyKind::RawPtr(inner, mutability) => {
            let inner = zonk_ty(infer, ctx, inner);
            ctx.mk_ty(TyKind::RawPtr(inner, mutability))
        }
        TyKind::Slice(inner) => {
            let inner = zonk_ty(infer, ctx, inner);
            ctx.mk_ty(TyKind::Slice(inner))
        }
        TyKind::Array(inner, cst) => {
            let inner = zonk_ty(infer, ctx, inner);
            ctx.mk_ty(TyKind::Array(inner, cst))
        }
        TyKind::Adt(adt, substs) => {
            let new_substs = zonk_substitution(infer, ctx, substs);
            ctx.mk_ty(TyKind::Adt(adt, new_substs))
        }
        TyKind::FnDef(id, substs) => {
            let new_substs = zonk_substitution(infer, ctx, substs);
            ctx.mk_ty(TyKind::FnDef(id, new_substs))
        }
        TyKind::Closure(id, substs) => {
            let new_substs = zonk_substitution(infer, ctx, substs);
            ctx.mk_ty(TyKind::Closure(id, new_substs))
        }
        TyKind::Opaque(id, substs) => {
            let new_substs = zonk_substitution(infer, ctx, substs);
            ctx.mk_ty(TyKind::Opaque(id, new_substs))
        }
        TyKind::Tuple(substs) => {
            let new_substs = zonk_substitution(infer, ctx, substs);
            ctx.mk_ty(TyKind::Tuple(new_substs))
        }
        TyKind::FnPtr(sig) => {
            // `FnSig` carries its own substitution of inputs; zonk them so a
            // closure's inferred parameter types don't survive.
            let args = ctx.substitution_args(sig.inputs);
            let mut new_args: Vec<GenericArg> = Vec::with_capacity(args.len());
            for a in args {
                match a {
                    GenericArg::Ty(t) => new_args.push(GenericArg::Ty(zonk_ty(infer, ctx, *t))),
                    other => new_args.push(other.clone()),
                }
            }
            let new_inputs = ctx.intern_substitution(new_args);
            let new_output = zonk_ty(infer, ctx, sig.output);
            ctx.mk_ty(TyKind::FnPtr(glyim_type::FnSig {
                inputs: new_inputs,
                output: new_output,
                c_variadic: sig.c_variadic,
                unsafety: sig.unsafety,
                abi: sig.abi,
            }))
        }
    }
}

fn zonk_substitution(infer: &InferenceTable, ctx: &TyCtx, substs: Substitution) -> Substitution {
    if substs.is_empty() {
        return substs;
    }
    let args = ctx.substitution_args(substs);
    let mut new_args: Vec<GenericArg> = Vec::with_capacity(args.len());
    let mut changed = false;
    for a in args {
        match a {
            GenericArg::Ty(t) => {
                let zonked = zonk_ty(infer, ctx, *t);
                if zonked != *t {
                    changed = true;
                }
                new_args.push(GenericArg::Ty(zonked));
            }
            other => new_args.push(other.clone()),
        }
    }
    if changed {
        ctx.intern_substitution(new_args)
    } else {
        substs
    }
}

// ---------------------------------------------------------------------------
// In-place rewriting of THIR.
// ---------------------------------------------------------------------------

fn zonk_body(infer: &InferenceTable, ctx: &TyCtx, body: &mut thir::Body) {
    body.return_ty = zonk_ty(infer, ctx, body.return_ty);
    for param in &mut body.params {
        param.ty = zonk_ty(infer, ctx, param.ty);
        zonk_pattern(infer, ctx, &mut param.pat);
    }
    for stmt in &mut body.stmts {
        zonk_stmt(infer, ctx, stmt);
    }
}

fn zonk_stmt(infer: &InferenceTable, ctx: &TyCtx, stmt: &mut thir::Stmt) {
    match stmt {
        thir::Stmt::Let { ty, pat, init, .. } => {
            *ty = zonk_ty(infer, ctx, *ty);
            zonk_pattern(infer, ctx, pat);
            if let Some(i) = init {
                zonk_expr(infer, ctx, i);
            }
        }
        thir::Stmt::Assign { lhs, rhs, .. } => {
            zonk_expr(infer, ctx, lhs);
            zonk_expr(infer, ctx, rhs);
        }
        thir::Stmt::Return { value, .. } => {
            if let Some(v) = value {
                zonk_expr(infer, ctx, v);
            }
        }
        thir::Stmt::Expr { expr } => zonk_expr(infer, ctx, expr),
    }
}

fn zonk_pattern(infer: &InferenceTable, ctx: &TyCtx, pat: &mut thir::Pattern) {
    pat.ty = zonk_ty(infer, ctx, pat.ty);
    match &mut pat.kind {
        thir::PatternKind::Wild
        | thir::PatternKind::Literal(_)
        | thir::PatternKind::Range { .. }
        | thir::PatternKind::ConstBlock(_)
        | thir::PatternKind::Error => {}
        thir::PatternKind::Binding {
            binding_ty,
            subpattern,
            ..
        } => {
            if let Some(bt) = binding_ty {
                *bt = zonk_ty(infer, ctx, *bt);
            }
            if let Some(sub) = subpattern {
                zonk_pattern(infer, ctx, sub);
            }
        }
        thir::PatternKind::Struct { fields, .. } => {
            for fp in fields {
                zonk_pattern(infer, ctx, &mut fp.pattern);
            }
        }
        thir::PatternKind::Tuple(pats) | thir::PatternKind::Or(pats) => {
            for p in pats {
                zonk_pattern(infer, ctx, p);
            }
        }
        thir::PatternKind::Slice {
            prefix,
            slice,
            suffix,
        } => {
            for p in prefix {
                zonk_pattern(infer, ctx, p);
            }
            for p in suffix {
                zonk_pattern(infer, ctx, p);
            }
            if let Some(s) = slice {
                zonk_pattern(infer, ctx, s);
            }
        }
    }
}

fn zonk_expr(infer: &InferenceTable, ctx: &TyCtx, expr: &mut thir::Expr) {
    expr.ty = zonk_ty(infer, ctx, expr.ty);
    match &mut expr.kind {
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

        thir::ExprKind::Binary { lhs, rhs, .. } => {
            zonk_expr(infer, ctx, lhs);
            zonk_expr(infer, ctx, rhs);
        }
        thir::ExprKind::Unary { operand, .. } => zonk_expr(infer, ctx, operand),
        thir::ExprKind::Call { func, args } => {
            zonk_expr(infer, ctx, func);
            for a in args {
                zonk_expr(infer, ctx, a);
            }
        }
        thir::ExprKind::DynamicCall {
            receiver,
            args,
            self_ty,
            ..
        } => {
            zonk_expr(infer, ctx, receiver);
            for a in args {
                zonk_expr(infer, ctx, a);
            }
            // The `Self` type of an associated call lives only in this slot;
            // resolve it from the inference table so monomorphization sees the
            // concrete type (e.g. `i32`) instead of a raw `Infer` var.
            if let Some(st) = self_ty {
                *st = zonk_ty(infer, ctx, *st);
            }
        }
        thir::ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            zonk_expr(infer, ctx, cond);
            zonk_expr(infer, ctx, then_branch);
            if let Some(e) = else_branch {
                zonk_expr(infer, ctx, e);
            }
        }
        thir::ExprKind::Match { scrutinee, arms } => {
            zonk_expr(infer, ctx, scrutinee);
            for arm in arms {
                zonk_pattern(infer, ctx, &mut arm.pat);
                if let Some(g) = &mut arm.guard {
                    zonk_expr(infer, ctx, g);
                }
                zonk_expr(infer, ctx, &mut arm.body);
            }
        }
        thir::ExprKind::Block { stmts, tail } => {
            for s in stmts {
                zonk_stmt(infer, ctx, s);
            }
            if let Some(t) = tail {
                zonk_expr(infer, ctx, t);
            }
        }
        thir::ExprKind::Ref { operand, .. } => zonk_expr(infer, ctx, operand),
        thir::ExprKind::Field { receiver, ty, .. } => {
            zonk_expr(infer, ctx, receiver);
            *ty = zonk_ty(infer, ctx, *ty);
        }
        thir::ExprKind::Index { base, index } => {
            zonk_expr(infer, ctx, base);
            zonk_expr(infer, ctx, index);
        }
        thir::ExprKind::Cast { expr } => zonk_expr(infer, ctx, expr),
        thir::ExprKind::While { cond, body } => {
            zonk_expr(infer, ctx, cond);
            zonk_expr(infer, ctx, body);
        }
        thir::ExprKind::Loop { body } => zonk_expr(infer, ctx, body),
        thir::ExprKind::For {
            pat,
            iterable,
            body,
            next,
            into_iter,
        } => {
            zonk_pattern(infer, ctx, pat);
            zonk_expr(infer, ctx, iterable);
            zonk_expr(infer, ctx, body);
            if let Some(n) = next {
                n.option_ty = zonk_ty(infer, ctx, n.option_ty);
                n.discr_ty = zonk_ty(infer, ctx, n.discr_ty);
                n.ref_iter_ty = zonk_ty(infer, ctx, n.ref_iter_ty);
                n.fn_ty = zonk_ty(infer, ctx, n.fn_ty);
                n.fn_substs = zonk_substitution(infer, ctx, n.fn_substs);
            }
            if let Some(i) = into_iter {
                i.fn_ty = zonk_ty(infer, ctx, i.fn_ty);
                i.output_ty = zonk_ty(infer, ctx, i.output_ty);
                i.fn_substs = zonk_substitution(infer, ctx, i.fn_substs);
            }
        }
        thir::ExprKind::Array(elems) | thir::ExprKind::Tuple(elems) => {
            for e in elems {
                zonk_expr(infer, ctx, e);
            }
        }
        thir::ExprKind::Struct { fields, spread, .. } => {
            for (_name, e) in fields {
                zonk_expr(infer, ctx, e);
            }
            if let Some(s) = spread {
                zonk_expr(infer, ctx, s);
            }
        }
        thir::ExprKind::Break { value } | thir::ExprKind::Return { value } => {
            if let Some(v) = value {
                zonk_expr(infer, ctx, v);
            }
        }
        thir::ExprKind::Closure { body, captures, .. } => {
            for c in captures {
                c.ty = zonk_ty(infer, ctx, c.ty);
            }
            zonk_body(infer, ctx, body);
        }
        thir::ExprKind::Range { start, end, .. } => {
            if let Some(s) = start {
                zonk_expr(infer, ctx, s);
            }
            if let Some(e) = end {
                zonk_expr(infer, ctx, e);
            }
        }
        thir::ExprKind::Try { expr } => zonk_expr(infer, ctx, expr),
    }
}

// ---------------------------------------------------------------------------
// Invariant check
// ---------------------------------------------------------------------------

fn has_infer_int_or_float(ctx: &TyCtx, ty: Ty) -> bool {
    let mut found = false;
    walk_ty(ctx, ty, &mut |t| {
        if matches!(
            ctx.ty_kind(t),
            TyKind::Infer(glyim_type::InferVar::Int(_) | glyim_type::InferVar::Float(_))
        ) {
            found = true;
        }
    });
    found
}

/// Walk every child `Ty` of `ty` (recursively), calling `f` on `ty` itself
/// and all descendants.
fn walk_ty(ctx: &TyCtx, ty: Ty, f: &mut impl FnMut(Ty)) {
    f(ty);
    match ctx.ty_kind(ty) {
        TyKind::Ref(_, inner, _)
        | TyKind::RawPtr(inner, _)
        | TyKind::Slice(inner)
        | TyKind::Array(inner, _) => walk_ty(ctx, *inner, f),
        TyKind::Adt(_, s)
        | TyKind::FnDef(_, s)
        | TyKind::Closure(_, s)
        | TyKind::Opaque(_, s)
        | TyKind::Tuple(s) => {
            for arg in ctx.substitution_args(*s) {
                if let GenericArg::Ty(t) = arg {
                    walk_ty(ctx, *t, f);
                }
            }
        }
        TyKind::FnPtr(sig) => {
            for arg in ctx.substitution_args(sig.inputs) {
                if let GenericArg::Ty(t) = arg {
                    walk_ty(ctx, *t, f);
                }
            }
            walk_ty(ctx, sig.output, f);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// ADT definitions
// ---------------------------------------------------------------------------

/// Zonk every ADT definition registered in `ctx`: each struct/variant field
/// type is passed through `zonk_ty`, so a definition-time `TypeRef::Infer`
/// (e.g. the placeholder result slot of a synthetic async state-enum variant)
/// never survives to codegen. Without this, `glyim-codegen-llvm`'s layout
/// pass rejects the ADT with `fn_abi_of failed: UnknownType(Infer(Ty(_)))`.
///
/// Fold inference variables out of every registered `fn_sigs` entry.
///
/// `try_builtin_method` re-registers a builtin method's signature with the
/// receiver's substitution applied and any missing params replaced by fresh
/// inference vars (`Vec::push` on `Vec<?T>` registers `fn(?T) -> ()`). Those
/// vars are resolved during body checking, but the *signature* copy in
/// `fn_sigs` keeps the raw `Infer`, so codegen's `fn_abi_of` panics with
/// `UnknownType(Infer)`. `zonk_bodies` folds the THIR body but not this
/// separate registry. Re-zonk every entry here, mirroring
/// `zonk_closure_sigs`.
pub fn zonk_fn_sigs(infer: &InferenceTable, ctx: &mut glyim_type::TyCtxMut) {
    let view = ctx.freeze();
    let ids = ctx.fn_sig_ids();
    let mut updated: Vec<(glyim_core::def_id::FnDefId, glyim_type::FnSig)> =
        Vec::with_capacity(ids.len());
    for id in ids {
        let Some(sig) = view.fn_sig(id).cloned() else {
            continue;
        };
        let mut new_inputs: Vec<glyim_type::GenericArg> = Vec::new();
        for arg in view.substitution_args(sig.inputs) {
            match arg {
                glyim_type::GenericArg::Ty(t) => {
                    new_inputs.push(glyim_type::GenericArg::Ty(zonk_ty(infer, &view, *t)));
                }
                other => new_inputs.push(other.clone()),
            }
        }
        let inputs = view.intern_substitution(new_inputs);
        let output = zonk_ty(infer, &view, sig.output);
        updated.push((
            id,
            glyim_type::FnSig {
                inputs,
                output,
                c_variadic: sig.c_variadic,
                unsafety: sig.unsafety,
                abi: sig.abi,
            },
        ));
    }
    for (id, sig) in updated {
        ctx.register_fn_sig(id, sig);
    }
}

/// Like [`zonk_bodies`], this runs *after* obligation fulfillment — the
/// Fold inference variables out of every registered closure signature.
///
/// `check_expr`'s closure arm registers the closure's `FnSig` at a point
/// where the body's result type may still be a raw inference variable
/// (`|| 7` registers `output = Infer(Int(IntVar(_)))`). `zonk_bodies`
/// later folds the *THIR body*'s `return_ty` through the inference table
/// but leaves this separate registry untouched, so codegen's `lower_call`
/// sees a closure sig whose `output` is `Infer`, and `fn_abi_of` panics
/// with `UnknownType(Infer)`. Re-zonk every closure sig here, after the
/// inference table is complete but before the context is frozen for
/// codegen.
///
/// Uses the same `freeze` snapshot pattern as `zonk_adt_defs` so any
/// freshly interned substitution shares the canonical arena with `ctx`.
pub fn zonk_closure_sigs(infer: &InferenceTable, ctx: &mut glyim_type::TyCtxMut) {
    let view = ctx.freeze();
    let ids = ctx.closure_sig_ids();
    let mut updated: Vec<(glyim_core::def_id::ClosureId, glyim_type::FnSig)> =
        Vec::with_capacity(ids.len());
    for id in ids {
        let Some(sig) = view.closure_sig(id).cloned() else {
            continue;
        };
        let mut new_inputs: Vec<glyim_type::GenericArg> = Vec::new();
        for arg in view.substitution_args(sig.inputs) {
            match arg {
                glyim_type::GenericArg::Ty(t) => {
                    new_inputs.push(glyim_type::GenericArg::Ty(zonk_ty(infer, &view, *t)));
                }
                other => new_inputs.push(other.clone()),
            }
        }
        let inputs = view.intern_substitution(new_inputs);
        let output = zonk_ty(infer, &view, sig.output);
        updated.push((
            id,
            glyim_type::FnSig {
                inputs,
                output,
                c_variadic: sig.c_variadic,
                unsafety: sig.unsafety,
                abi: sig.abi,
            },
        ));
    }
    for (id, sig) in updated {
        ctx.register_closure_sig(id, sig);
    }
}

/// Like [`zonk_bodies`], this runs *after* obligation fulfillment — the
/// inference table passed in is the same one that produced the ADT field
/// types, so var bindings established during body type-checking are honoured
/// here as well.
pub fn zonk_adt_defs(infer: &InferenceTable, ctx: &mut glyim_type::TyCtxMut) {
    // Freeze *once* to obtain a `&TyCtx` for the read side of `zonk_ty`
    // (which expects `&TyCtx`). The frozen snapshot shares the same
    // `&'static` type arena with `ctx`, so any `Ty` interned via the frozen
    // view (e.g. a rebuilt `Adt` substitution) is valid in `ctx` — and,
    // because we take the snapshot before mutating, it also sees the current
    // (pre-zonk) `AdtDef`s for the field type lookups.
    let view = ctx.freeze();
    let ids = view.adt_def_ids();
    let mut updated: Vec<(AdtId, glyim_type::AdtDef)> = Vec::with_capacity(ids.len());
    for adt_id in ids {
        let Some(mut def) = view.adt_def(adt_id).cloned() else {
            continue;
        };
        for field in def.fields.iter_mut() {
            field.ty = zonk_ty(infer, &view, field.ty);
        }
        for variant in &mut def.variants {
            for field in variant.fields.iter_mut() {
                field.ty = zonk_ty(infer, &view, field.ty);
            }
        }
        updated.push((adt_id, def));
    }
    // `register_adt` re-inserts and recomputes variant-type metadata; using
    // it (rather than poking the map directly) keeps the variant_types /
    // interior-mutability caches consistent.
    for (adt_id, def) in updated {
        ctx.register_adt(adt_id, def);
    }
}

/// Whether any ADT field in `ctx` still carries an int/float inference
/// variable. Counterpart to [`body_has_infer_ints_or_floats`] for the
/// debug-only invariant.
#[must_use]
pub fn adt_defs_have_infer_ints_or_floats(ctx: &TyCtx) -> bool {
    for adt_id in ctx.adt_def_ids() {
        let Some(def) = ctx.adt_def(adt_id) else {
            continue;
        };
        for field in def.fields.iter() {
            if has_infer_int_or_float(ctx, field.ty) {
                return true;
            }
        }
        for variant in &def.variants {
            for field in variant.fields.iter() {
                if has_infer_int_or_float(ctx, field.ty) {
                    return true;
                }
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Post-fulfillment: type-annotation-needed diagnostics
// ---------------------------------------------------------------------------

/// Find every *variant-constructor call* whose result type still contains an
/// unbound `Infer(Ty(_))` after obligation fulfillment.
///
/// This is the concrete shape that ICEs the LLVM backend: `Result::Ok(5)`
/// leaves `E` unconstrained, the MIR aggregate gets a substitution like
/// `[i32, ERROR]`, and `layout_of` fails with `UnknownType(Ty(0))`. It is
/// rustc's E0282 ("type annotations needed").
///
/// ## Why this is narrower than a general "unbound var" walk
///
/// A general walk over every expression's type also matches benign cases
/// where Glyim's typeck can't fully resolve an associated type inside a
/// *called* function's return type — `"3.14".parse::<f64>()` returns
/// `Result<f64, <f64 as FromStr>::Err>`, and the projection's unbound var
/// survives as `Infer(Ty(_))` in the call expression's type without ever
/// reaching a value-construction site. Codegen does not ICE on those (the
/// user often discards the value), so flagging them would reject programs
/// the compiler can in fact build.
///
/// Restricting to `Call { func: <VariantCtor> }` expressions — the case
/// where a value of the enum type is actually *constructed* with an
/// unresolved generic field — targets exactly the unbound vars that will
/// reach an `Aggregate` in MIR and break layout.
pub fn collect_unresolved_ty_var_spans(
    infer: &InferenceTable,
    ctx: &TyCtx,
    body: &thir::Body,
) -> Vec<glyim_span::Span> {
    let mut out: Vec<glyim_span::Span> = Vec::new();
    walk_body_for_variant_ctor_calls(infer, ctx, body, &mut out);
    out.sort_by_key(|s| (s.lo().to_raw(), s.hi().to_raw()));
    out.dedup_by_key(|s| (s.lo().to_raw(), s.hi().to_raw()));
    out
}

fn walk_body_for_variant_ctor_calls(
    infer: &InferenceTable,
    ctx: &TyCtx,
    body: &thir::Body,
    out: &mut Vec<glyim_span::Span>,
) {
    for stmt in &body.stmts {
        walk_stmt_for_variant_ctor_calls(infer, ctx, stmt, out);
    }
}

fn walk_stmt_for_variant_ctor_calls(
    infer: &InferenceTable,
    ctx: &TyCtx,
    stmt: &thir::Stmt,
    out: &mut Vec<glyim_span::Span>,
) {
    match stmt {
        thir::Stmt::Let { init, .. } => {
            if let Some(init) = init {
                walk_expr_for_variant_ctor_calls(infer, ctx, init, out);
            }
        }
        thir::Stmt::Expr { expr } => walk_expr_for_variant_ctor_calls(infer, ctx, expr, out),
        thir::Stmt::Assign { lhs, rhs, .. } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, lhs, out);
            walk_expr_for_variant_ctor_calls(infer, ctx, rhs, out);
        }
        thir::Stmt::Return { value, .. } => {
            if let Some(v) = value {
                walk_expr_for_variant_ctor_calls(infer, ctx, v, out);
            }
        }
    }
}

fn walk_expr_for_variant_ctor_calls(
    infer: &InferenceTable,
    ctx: &TyCtx,
    expr: &thir::Expr,
    out: &mut Vec<glyim_span::Span>,
) {
    // Detect `Call { func: <VariantCtor>, .. }` whose result type contains an
    // unbound `Infer(Ty(_))`. The result type is `expr.ty` (the Call's
    // output type).
    if let thir::ExprKind::Call { func, args } = &expr.kind {
        // Only the `VariantCtor` func-kind signals an enum-value
        // construction. A `FnRef` whose type is `FnDef(..)` also matches
        // ordinary function calls (`str::parse`, trait methods, …) whose
        // return type may contain an unresolved associated type on the
        // `Err` position (`Result<f64, <f64 as FromStr>::Err>`) — the
        // resulting `Infer(Ty(_))` does not reach a value-construction
        // site and codegen does not ICE on it, so flagging it would reject
        // valid programs.
        if matches!(func.kind, thir::ExprKind::VariantCtor { .. })
            && has_unbound_ty_var(infer, ctx, expr.ty)
        {
            out.push(expr.span);
        }
        // Recurse into call arguments so nested ctor calls are visited.
        for a in args {
            walk_expr_for_variant_ctor_calls(infer, ctx, a, out);
        }
        walk_expr_for_variant_ctor_calls(infer, ctx, func, out);
        return;
    }
    // §3.5.24 Bug A: unit-variant value paths. `Option::None` is a
    // `VariantRef`, not a `VariantCtor` call — no arguments to infer the
    // type parameter from. If nothing in the surrounding context pins it,
    // `expr.ty` is `Adt(1010, [Infer(Ty)])` and zonk (below) will replace
    // the unbound var with `Ty::ERROR`, which LLVM then rejects with
    // `Attempted to lower TyKind::Error to LLVM`. Collect the span so
    // typeck's E0282 pipeline can reject it as "type annotations needed"
    // instead of surfacing an ICE.
    //
    // This is symmetric with the `VariantCtor` case above — data-carrying
    // variants can be pinned by their argument types, unit variants
    // cannot. Both reach the same downstream failure mode when neither
    // the context nor an argument binds the enum's parameter.
    if matches!(expr.kind, thir::ExprKind::VariantRef(_, _))
        && has_unbound_ty_var(infer, ctx, expr.ty)
    {
        out.push(expr.span);
    }
    // Trait associated calls with no receiver (`Default::default()`) carry
    // their `Self` type only in `self_ty`. If nothing pinned it, the caller is
    // missing an annotation it needs to select an impl; report E0282 instead of
    // letting the folded `Ty::ERROR` reach monomorphization.
    if let thir::ExprKind::DynamicCall {
        self_ty: Some(st), ..
    } = &expr.kind
        && has_unbound_ty_var(infer, ctx, *st)
    {
        out.push(expr.span);
    }
    // Recurse into all other expression kinds.
    match &expr.kind {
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
        thir::ExprKind::Binary { lhs, rhs, .. } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, lhs, out);
            walk_expr_for_variant_ctor_calls(infer, ctx, rhs, out);
        }
        thir::ExprKind::Unary { operand, .. } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, operand, out);
        }
        thir::ExprKind::Call { func, args } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, func, out);
            for a in args {
                walk_expr_for_variant_ctor_calls(infer, ctx, a, out);
            }
        }
        thir::ExprKind::DynamicCall { receiver, args, .. } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, receiver, out);
            for a in args {
                walk_expr_for_variant_ctor_calls(infer, ctx, a, out);
            }
        }
        thir::ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, cond, out);
            walk_expr_for_variant_ctor_calls(infer, ctx, then_branch, out);
            if let Some(e) = else_branch {
                walk_expr_for_variant_ctor_calls(infer, ctx, e, out);
            }
        }
        thir::ExprKind::Match { scrutinee, arms } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, scrutinee, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    walk_expr_for_variant_ctor_calls(infer, ctx, g, out);
                }
                walk_expr_for_variant_ctor_calls(infer, ctx, &arm.body, out);
            }
        }
        thir::ExprKind::Block { stmts, tail } => {
            for s in stmts {
                walk_stmt_for_variant_ctor_calls(infer, ctx, s, out);
            }
            if let Some(t) = tail {
                walk_expr_for_variant_ctor_calls(infer, ctx, t, out);
            }
        }
        thir::ExprKind::Ref { operand, .. } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, operand, out);
        }
        thir::ExprKind::Field { receiver, .. } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, receiver, out);
        }
        thir::ExprKind::Index { base, index } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, base, out);
            walk_expr_for_variant_ctor_calls(infer, ctx, index, out);
        }
        thir::ExprKind::Cast { expr: e } => walk_expr_for_variant_ctor_calls(infer, ctx, e, out),
        thir::ExprKind::While { cond, body } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, cond, out);
            walk_expr_for_variant_ctor_calls(infer, ctx, body, out);
        }
        thir::ExprKind::Loop { body } => walk_expr_for_variant_ctor_calls(infer, ctx, body, out),
        thir::ExprKind::For { iterable, body, .. } => {
            walk_expr_for_variant_ctor_calls(infer, ctx, iterable, out);
            walk_expr_for_variant_ctor_calls(infer, ctx, body, out);
        }
        thir::ExprKind::Array(elems) | thir::ExprKind::Tuple(elems) => {
            for e in elems {
                walk_expr_for_variant_ctor_calls(infer, ctx, e, out);
            }
        }
        thir::ExprKind::Struct { fields, spread, .. } => {
            for (_n, e) in fields {
                walk_expr_for_variant_ctor_calls(infer, ctx, e, out);
            }
            if let Some(s) = spread {
                walk_expr_for_variant_ctor_calls(infer, ctx, s, out);
            }
        }
        thir::ExprKind::Break { value } | thir::ExprKind::Return { value } => {
            if let Some(v) = value {
                walk_expr_for_variant_ctor_calls(infer, ctx, v, out);
            }
        }
        thir::ExprKind::Closure { .. } => {}
        thir::ExprKind::Range { start, end, .. } => {
            if let Some(s) = start {
                walk_expr_for_variant_ctor_calls(infer, ctx, s, out);
            }
            if let Some(e) = end {
                walk_expr_for_variant_ctor_calls(infer, ctx, e, out);
            }
        }
        thir::ExprKind::Try { expr: e } => walk_expr_for_variant_ctor_calls(infer, ctx, e, out),
    }
}

/// Whether `ty`, after a shallow resolve through `infer`, contains any
/// unbound `Infer(Ty(_))` at any depth.
fn has_unbound_ty_var(infer: &InferenceTable, ctx: &TyCtx, ty: Ty) -> bool {
    let mut found = false;
    walk_ty_resolved(infer, ctx, ty, &mut |t| {
        if let TyKind::Infer(glyim_type::InferVar::Ty(v)) = ctx.ty_kind(t)
            && infer.probe_ty_var(*v).is_none()
        {
            found = true;
        }
    });
    found
}

fn walk_ty_resolved(infer: &InferenceTable, ctx: &TyCtx, ty: Ty, f: &mut impl FnMut(Ty)) {
    let resolved = infer.resolve_ty_shallow(ctx, ty);
    f(resolved);
    match ctx.ty_kind(resolved) {
        TyKind::Ref(_, inner, _)
        | TyKind::RawPtr(inner, _)
        | TyKind::Slice(inner)
        | TyKind::Array(inner, _) => walk_ty_resolved(infer, ctx, *inner, f),
        TyKind::Adt(_, s)
        | TyKind::FnDef(_, s)
        | TyKind::Closure(_, s)
        | TyKind::Opaque(_, s)
        | TyKind::Tuple(s) => {
            for arg in ctx.substitution_args(*s) {
                if let GenericArg::Ty(t) = arg {
                    walk_ty_resolved(infer, ctx, *t, f);
                }
            }
        }
        TyKind::FnPtr(sig) => {
            for arg in ctx.substitution_args(sig.inputs) {
                if let GenericArg::Ty(t) = arg {
                    walk_ty_resolved(infer, ctx, *t, f);
                }
            }
            walk_ty_resolved(infer, ctx, sig.output, f);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// §3.5.18: integer literals whose value does not fit the type inference chose.
// ---------------------------------------------------------------------------

/// Reject integer literals whose value does not fit the type inference
/// assigned them.
///
/// `let a = 4294967296;` parses as `Int(4294967296, None)`. With no context
/// to constrain it, inference defaults the type to `i32` — but the value
/// exceeds `i32::MAX`. Rust reports `literal out of range`; glyim previously
/// truncated to 0 at codegen (the THIR literal carries the full `i128`; only
/// the i32 store narrowed it). This function turns that silent wrap into a
/// hard `[T0001]` error.
///
/// **When.** Called from `typeck_crate` immediately after `zonk_bodies`:
/// every `Expr.ty` is concrete and each literal's raw `i128` is intact.
///
/// **Coverage.** Recurses through the same `ExprKind` structure `zonk_expr`
/// does, so a literal anywhere in the expression tree — call argument,
/// binary operand, `if` condition, `return` value, match arm, nested block,
/// struct field, etc. — is checked.
///
/// **Negation.** `-2147483648` (`i32::MIN`) parses as `Unary { Neg,
/// Literal(2147483648) }`. The operand literal on its own exceeds `i32::MAX`,
/// but the negated value is exactly `i32::MIN` and valid. Handled as a single
/// case at the `Unary` node: negate the raw literal and compare against the
/// outer expression's range, then *do not* descend (which would flag the
/// operand). `-2147483649` for i32 is then correctly rejected.
///
/// **Still wraps:** nothing. This is the full §3.5.18 close.
#[must_use]
pub fn check_literal_ranges(
    ctx: &TyCtx,
    bodies: &[(glyim_core::def_id::LocalDefId, thir::Body)],
) -> Vec<glyim_diag::GlyimDiagnostic> {
    use glyim_core::primitives::{IntTy, UintTy, UnOp};
    use glyim_type::TyKind;

    /// `(min, max, name)` for an integer type, all in `i128` range
    /// (`u64::MAX` fits). `None` for non-integer types.
    fn int_bounds(ty: &TyKind) -> Option<(i128, i128, &'static str)> {
        match ty {
            TyKind::Int(int_ty) => {
                let (width, name): (u32, &'static str) = match *int_ty {
                    IntTy::I8 => (8, "i8"),
                    IntTy::I16 => (16, "i16"),
                    IntTy::I32 => (32, "i32"),
                    IntTy::I64 => (64, "i64"),
                    IntTy::I128 => (128, "i128"),
                    IntTy::Isize => (64, "isize"),
                };
                // Width 128: `(1i128 << 127) - 1` / negation overflow, so use
                // the full i128 bounds directly (every `i128` raw value fits).
                if width == 128 {
                    return Some((i128::MIN, i128::MAX, name));
                }
                let max = (1i128 << (width - 1)) - 1;
                let min = -(1i128 << (width - 1));
                Some((min, max, name))
            }
            TyKind::Uint(uint_ty) => {
                let (width, name): (u32, &'static str) = match *uint_ty {
                    UintTy::U8 => (8, "u8"),
                    UintTy::U16 => (16, "u16"),
                    UintTy::U32 => (32, "u32"),
                    UintTy::U64 => (64, "u64"),
                    UintTy::U128 => (128, "u128"),
                    UintTy::Usize => (64, "usize"),
                };
                // Width 128: `(1i128 << 128)` is a shift overflow and
                // `u128::MAX` exceeds the i128 bound this signature carries.
                // `literal_value` only yields values `<= i128::MAX` (a raw
                // `u128` literal is in range by construction), so capping at
                // `i128::MAX` is sound for the values that reach comparison.
                if width == 128 {
                    return Some((0, i128::MAX, name));
                }
                let max = (1i128 << width) - 1;
                Some((0, max, name))
            }
            _ => None,
        }
    }

    /// Extract the raw value of an integer literal, or `None` if this is
    /// not an integer literal / its value does not fit i128.
    fn literal_value(lit: &thir::Literal) -> Option<i128> {
        match lit {
            thir::Literal::Int(v, _) => Some(*v),
            thir::Literal::Uint(v, _) => {
                if *v > i128::MAX as u128 {
                    None
                } else {
                    Some(*v as i128)
                }
            }
            _ => None,
        }
    }

    fn check_expr(ctx: &TyCtx, expr: &thir::Expr, diags: &mut Vec<glyim_diag::GlyimDiagnostic>) {
        // Negation special case: `-<literal>` where the negated value fits.
        if let thir::ExprKind::Unary {
            op: UnOp::Neg,
            operand,
        } = &expr.kind
            && let thir::ExprKind::Literal(lit) = &operand.kind
            && let Some(raw) = literal_value(lit)
            && let Some((min, _max, name)) = int_bounds(ctx.ty_kind(expr.ty))
        {
            // HIR always parses the operand of `-` as non-negative, so
            // `raw >= 0` and `-raw` cannot overflow i128 here.
            let negated = -raw;
            if negated < min {
                diags.push(glyim_diag::GlyimDiagnostic::type_error(
                    expr.span,
                    format!(
                        "integer literal `-{raw}` does not fit `{name}` \
                         (minimum {min}); the negated value is below the \
                         type's minimum"
                    ),
                ));
            }
            // Either way, don't descend: the operand is a literal whose own
            // value may exceed the type's max (i32::MIN's magnitude is
            // MAX+1), and flagging it would be wrong when the negation
            // makes the whole expression valid.
            return;
        }

        // Plain literal — compare raw value against the resolved type.
        if let thir::ExprKind::Literal(lit) = &expr.kind
            && let Some(v) = literal_value(lit)
            && let Some((min, max, name)) = int_bounds(ctx.ty_kind(expr.ty))
            && (v < min || v > max)
        {
            diags.push(glyim_diag::GlyimDiagnostic::type_error(
                expr.span,
                format!(
                    "integer literal `{v}` does not fit `{name}` \
                     (range {min}..={max}); add an explicit suffix \
                     (e.g. `{v}u64`) or annotate the binding"
                ),
            ));
            // Leaf: nothing to descend into.
            return;
        }

        // Recurse. Mirrors `zonk_expr`'s match arm-for-arm.
        match &expr.kind {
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

            thir::ExprKind::Binary { lhs, rhs, .. } => {
                check_expr(ctx, lhs, diags);
                check_expr(ctx, rhs, diags);
            }
            thir::ExprKind::Unary { operand, .. } => check_expr(ctx, operand, diags),
            thir::ExprKind::Call { func, args } => {
                check_expr(ctx, func, diags);
                for a in args {
                    check_expr(ctx, a, diags);
                }
            }
            thir::ExprKind::DynamicCall { receiver, args, .. } => {
                check_expr(ctx, receiver, diags);
                for a in args {
                    check_expr(ctx, a, diags);
                }
            }
            thir::ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                check_expr(ctx, cond, diags);
                check_expr(ctx, then_branch, diags);
                if let Some(e) = else_branch {
                    check_expr(ctx, e, diags);
                }
            }
            thir::ExprKind::Match { scrutinee, arms } => {
                check_expr(ctx, scrutinee, diags);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        check_expr(ctx, g, diags);
                    }
                    check_expr(ctx, &arm.body, diags);
                }
            }
            thir::ExprKind::Block { stmts, tail } => {
                for s in stmts {
                    check_stmt(ctx, s, diags);
                }
                if let Some(t) = tail {
                    check_expr(ctx, t, diags);
                }
            }
            thir::ExprKind::Ref { operand, .. } => check_expr(ctx, operand, diags),
            thir::ExprKind::Field { receiver, .. } => check_expr(ctx, receiver, diags),
            thir::ExprKind::Index { base, index } => {
                check_expr(ctx, base, diags);
                check_expr(ctx, index, diags);
            }
            thir::ExprKind::Cast { expr: operand } => {
                // §3.5.18 Cast exemption: a literal that is the *direct*
                // operand of an `as` cast is the user's explicit "treat
                // this value as type X" statement. `0xFFFFFFFF as u32`
                // is a legitimate idiom — the cast's target drives the
                // meaning, and the literal's own default type (i32) is
                // not what's being relied on. Skip the range check here;
                // descend only into non-literal operands (which may
                // themselves contain literals in call args etc.).
                if !matches!(operand.kind, thir::ExprKind::Literal(_)) {
                    check_expr(ctx, operand, diags);
                }
            }
            thir::ExprKind::While { cond, body } => {
                check_expr(ctx, cond, diags);
                check_expr(ctx, body, diags);
            }
            thir::ExprKind::Loop { body } => check_expr(ctx, body, diags),
            thir::ExprKind::For { iterable, body, .. } => {
                check_expr(ctx, iterable, diags);
                check_expr(ctx, body, diags);
            }
            thir::ExprKind::Array(elems) | thir::ExprKind::Tuple(elems) => {
                for e in elems {
                    check_expr(ctx, e, diags);
                }
            }
            thir::ExprKind::Struct { fields, spread, .. } => {
                for (_name, e) in fields {
                    check_expr(ctx, e, diags);
                }
                if let Some(s) = spread {
                    check_expr(ctx, s, diags);
                }
            }
            thir::ExprKind::Break { value } | thir::ExprKind::Return { value } => {
                if let Some(v) = value {
                    check_expr(ctx, v, diags);
                }
            }
            thir::ExprKind::Closure { body, .. } => {
                for s in &body.stmts {
                    check_stmt(ctx, s, diags);
                }
            }
            thir::ExprKind::Range { start, end, .. } => {
                if let Some(s) = start {
                    check_expr(ctx, s, diags);
                }
                if let Some(e) = end {
                    check_expr(ctx, e, diags);
                }
            }
            thir::ExprKind::Try { expr } => check_expr(ctx, expr, diags),
        }
    }

    fn check_stmt(ctx: &TyCtx, stmt: &thir::Stmt, diags: &mut Vec<glyim_diag::GlyimDiagnostic>) {
        match stmt {
            thir::Stmt::Let {
                init: Some(expr), ..
            } => check_expr(ctx, expr, diags),
            thir::Stmt::Expr { expr } => check_expr(ctx, expr, diags),
            thir::Stmt::Assign { lhs, rhs, .. } => {
                check_expr(ctx, lhs, diags);
                check_expr(ctx, rhs, diags);
            }
            thir::Stmt::Return { value: Some(v), .. } => check_expr(ctx, v, diags),
            _ => {}
        }
    }

    let mut diags = Vec::new();
    for (_owner, body) in bodies {
        for stmt in &body.stmts {
            check_stmt(ctx, stmt, &mut diags);
        }
    }
    diags
}

#[cfg(test)]
mod literal_range_tests {
    use super::*;
    use glyim_core::def_id::{CrateId, DefId, LocalDefId};
    use glyim_core::primitives::{IntTy, UintTy, UnOp};
    use glyim_span::Span;
    use glyim_type::{Ty, TyCtxMut, TyKind};

    fn ctx() -> glyim_type::TyCtx {
        TyCtxMut::new(glyim_core::Interner::default()).freeze()
    }

    fn int_ty(t: IntTy) -> Ty {
        match t {
            IntTy::I8 => Ty::I8,
            IntTy::I16 => Ty::I16,
            IntTy::I32 => Ty::I32,
            IntTy::I64 => Ty::I64,
            IntTy::Isize => Ty::ISIZE,
            IntTy::I128 => Ty::I32,
        }
    }

    fn uint_ty(t: UintTy) -> Ty {
        match t {
            UintTy::U8 => Ty::U8,
            UintTy::U16 => Ty::U16,
            UintTy::U32 => Ty::U32,
            UintTy::U64 => Ty::U64,
            UintTy::Usize => Ty::USIZE,
            UintTy::U128 => Ty::U32,
        }
    }

    fn lit(kind: thir::Literal, ty: Ty) -> thir::Expr {
        thir::Expr {
            kind: thir::ExprKind::Literal(kind),
            ty,
            span: Span::DUMMY,
        }
    }

    fn int_lit(v: i128, ty: Ty) -> thir::Expr {
        lit(thir::Literal::Int(v, None), ty)
    }

    fn body(expr: thir::Expr) -> thir::Body {
        thir::Body {
            owner: DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0)),
            params: Vec::new(),
            return_ty: Ty::UNIT,
            stmts: vec![thir::Stmt::Expr { expr }],
            span: Span::DUMMY,
        }
    }

    fn count(expr: thir::Expr) -> usize {
        let c = ctx();
        check_literal_ranges(&c, &[(LocalDefId::from_usize(0), body(expr))]).len()
    }

    #[test]
    fn boundaries_for_every_signed_and_unsigned_type() {
        let cases = [
            (IntTy::I8, -128i128, 127i128, "i8"),
            (IntTy::I16, -32768, 32767, "i16"),
            (IntTy::I32, -2147483648, 2147483647, "i32"),
            (
                IntTy::I64,
                i128::from(i64::MIN),
                i128::from(i64::MAX),
                "i64",
            ),
            (
                IntTy::Isize,
                i128::from(i64::MIN),
                i128::from(i64::MAX),
                "isize",
            ),
        ];
        for (kind, min, max, name) in cases {
            let ty = int_ty(kind);
            assert_eq!(count(int_lit(min, ty)), 0, "{name} min fits");
            assert_eq!(count(int_lit(max, ty)), 0, "{name} max fits");
            assert_eq!(count(int_lit(min - 1, ty)), 1, "{name} below min");
            assert_eq!(count(int_lit(max + 1, ty)), 1, "{name} above max");
        }
        // i128 spans the whole literal_value range, so the extremes fit and
        // no i128 literal can be out of range.
        let mut m = TyCtxMut::new(glyim_core::Interner::default());
        let i128_ty = m.mk_ty(TyKind::Int(IntTy::I128));
        let u128_ty = m.mk_ty(TyKind::Uint(UintTy::U128));
        let c = m.freeze();
        let count_c =
            |e: thir::Expr| check_literal_ranges(&c, &[(LocalDefId::from_usize(0), body(e))]).len();
        assert_eq!(count_c(int_lit(i128::MIN, i128_ty)), 0);
        assert_eq!(count_c(int_lit(i128::MAX, i128_ty)), 0);
        assert_eq!(count_c(int_lit(0, u128_ty)), 0);
        assert_eq!(count_c(int_lit(i128::MAX, u128_ty)), 0);

        let ucases = [
            (UintTy::U8, 255u128, "u8"),
            (UintTy::U16, 65535, "u16"),
            (UintTy::U32, u128::from(u32::MAX), "u32"),
            (UintTy::U64, u128::from(u64::MAX), "u64"),
            (UintTy::Usize, u128::from(u64::MAX), "usize"),
        ];
        for (kind, max, name) in ucases {
            let ty = uint_ty(kind);
            assert_eq!(count(int_lit(0, ty)), 0, "{name} min fits");
            assert_eq!(count(int_lit(max as i128, ty)), 0, "{name} max fits");
            assert_eq!(count(int_lit(max as i128 + 1, ty)), 1, "{name} above max");
        }
        // Non-integer types are never range-checked.
        assert_eq!(count(int_lit(999_999, Ty::BOOL)), 0);
        assert_eq!(count(int_lit(999_999, Ty::F32)), 0);
    }

    #[test]
    fn unsigned_literals_are_range_checked() {
        let ty = uint_ty(UintTy::U8);
        let e = lit(thir::Literal::Uint(255, None), ty);
        assert_eq!(count(e), 0);
        let e = lit(thir::Literal::Uint(256, None), ty);
        assert_eq!(count(e), 1);
        // Non-integer literal kinds are skipped.
        let e = lit(thir::Literal::Bool(true), ty);
        assert_eq!(count(e), 0);
        let e = lit(thir::Literal::Unit, ty);
        assert_eq!(count(e), 0);
        // A u128 raw value above i128::MAX is never a valid bound.
        let e = lit(thir::Literal::Uint(u128::MAX, None), Ty::U64);
        assert_eq!(count(e), 0);
    }

    #[test]
    fn negated_literal_uses_negated_bound() {
        let ty = int_ty(IntTy::I8);
        let neg = |raw: i128| thir::Expr {
            kind: thir::ExprKind::Unary {
                op: UnOp::Neg,
                operand: Box::new(int_lit(raw, Ty::I32)),
            },
            ty,
            span: Span::DUMMY,
        };
        // -128 fits in i8 even though its operand literal 128 does not.
        assert_eq!(count(neg(128)), 0);
        // -129 is below i8::MIN.
        assert_eq!(count(neg(129)), 1);
        // u8 has min 0: `-1u8` negated is below 0.
        let ty = uint_ty(UintTy::U8);
        let e = thir::Expr {
            kind: thir::ExprKind::Unary {
                op: UnOp::Neg,
                operand: Box::new(int_lit(1, Ty::I32)),
            },
            ty,
            span: Span::DUMMY,
        };
        assert_eq!(count(e), 1);
        // A non-literal operand descends instead.
        let inner = int_lit(999, Ty::I8);
        let e = thir::Expr {
            kind: thir::ExprKind::Unary {
                op: UnOp::Neg,
                operand: Box::new(inner),
            },
            ty,
            span: Span::DUMMY,
        };
        assert_eq!(count(e), 1);
    }

    #[test]
    fn recursion_reaches_every_compound_expression() {
        let bad = || int_lit(999, Ty::I8);
        // The expression's own type is irrelevant to the range check of the
        // nested literal: only its own type matters.
        let ok_ty = Ty::UNIT;
        let arm = |body: thir::Expr| thir::MatchArm {
            pat: thir::Pattern::wild(Ty::I32, Span::DUMMY),
            guard: None,
            body,
        };
        let exprs: Vec<thir::Expr> = vec![
            thir::Expr {
                kind: thir::ExprKind::Binary {
                    op: glyim_core::primitives::BinOp::Add,
                    lhs: Box::new(bad()),
                    rhs: Box::new(bad()),
                },
                ty: Ty::I32,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Call {
                    func: Box::new(bad()),
                    args: vec![bad()],
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::If {
                    cond: Box::new(bad()),
                    then_branch: Box::new(bad()),
                    else_branch: Some(Box::new(bad())),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Match {
                    scrutinee: Box::new(bad()),
                    arms: vec![thir::MatchArm {
                        guard: Some(Box::new(bad())),
                        ..arm(bad())
                    }],
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Block {
                    stmts: vec![
                        thir::Stmt::Let {
                            name: glyim_core::interner::Interner::default().intern("x"),
                            ty: Ty::I32,
                            pat: thir::Pattern::wild(Ty::I32, Span::DUMMY),
                            init: Some(bad()),
                            span: Span::DUMMY,
                        },
                        thir::Stmt::Assign {
                            lhs: bad(),
                            rhs: bad(),
                            span: Span::DUMMY,
                        },
                        thir::Stmt::Return {
                            value: Some(bad()),
                            span: Span::DUMMY,
                        },
                        thir::Stmt::Expr { expr: bad() },
                    ],
                    tail: Some(Box::new(bad())),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Ref {
                    mutability: glyim_core::primitives::Mutability::Not,
                    operand: Box::new(bad()),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Field {
                    receiver: Box::new(bad()),
                    field: glyim_core::interner::Interner::default().intern("f"),
                    ty: Ty::I32,
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Index {
                    base: Box::new(bad()),
                    index: Box::new(bad()),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            // A compound operand is descended into; the direct-literal
            // cast exemption is asserted separately below.
            thir::Expr {
                kind: thir::ExprKind::Cast {
                    expr: Box::new(thir::Expr {
                        kind: thir::ExprKind::Tuple(vec![bad()]),
                        ty: ok_ty,
                        span: Span::DUMMY,
                    }),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::While {
                    cond: Box::new(bad()),
                    body: Box::new(bad()),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Loop {
                    body: Box::new(bad()),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::For {
                    pat: Box::new(thir::Pattern::wild(Ty::I32, Span::DUMMY)),
                    iterable: Box::new(bad()),
                    body: Box::new(bad()),
                    next: None,
                    into_iter: None,
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Array(vec![bad()]),
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Tuple(vec![bad()]),
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Struct {
                    adt_id: glyim_core::def_id::AdtId::from_usize(0),
                    variant_idx: 0,
                    fields: vec![(glyim_core::interner::Interner::default().intern("f"), bad())],
                    spread: Some(Box::new(bad())),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Break {
                    value: Some(Box::new(bad())),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Return {
                    value: Some(Box::new(bad())),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Range {
                    start: Some(Box::new(bad())),
                    end: Some(Box::new(bad())),
                    inclusive: false,
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Try {
                    expr: Box::new(bad()),
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Closure {
                    body: Box::new(thir::Body {
                        owner: DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(1)),
                        params: Vec::new(),
                        return_ty: Ty::UNIT,
                        stmts: vec![thir::Stmt::Expr { expr: bad() }],
                        span: Span::DUMMY,
                    }),
                    captures: Vec::new(),
                    is_move: false,
                },
                ty: ok_ty,
                span: Span::DUMMY,
            },
        ];
        for (i, e) in exprs.into_iter().enumerate() {
            assert!(
                count(e) > 0,
                "compound expression case {i} must reach the bad literal"
            );
        }
        // A direct literal operand of a cast is exempt.
        let direct = thir::Expr {
            kind: thir::ExprKind::Cast {
                expr: Box::new(int_lit(999, Ty::I8)),
            },
            ty: ok_ty,
            span: Span::DUMMY,
        };
        assert_eq!(count(direct), 0);
    }
}

#[cfg(test)]
mod registry_zonk_tests {
    use super::*;
    use glyim_core::def_id::{AdtId, ClosureId, FnDefId, OpaqueTyId};
    use glyim_core::primitives::{Abi, Mutability, Safety};
    use glyim_solve::InferenceTable;
    use glyim_type::{Const, ConstKind, FnSig, GenericArg, InferVar, Ty, TyCtxMut, TyKind};

    fn ctx_with_infer() -> (TyCtxMut, InferenceTable, Ty) {
        let mut ctx = TyCtxMut::new(glyim_core::Interner::default());
        let mut infer = InferenceTable::new();
        let v = infer.new_int_var(&mut ctx);
        let inf = ctx.mk_ty(TyKind::Infer(InferVar::Int(v)));
        (ctx, infer, inf)
    }

    #[test]
    fn zonk_fn_sigs_folds_infer_vars() {
        let mut ctx = TyCtxMut::new(glyim_core::Interner::default());
        let mut infer = InferenceTable::new();
        let v = infer.new_int_var(&mut ctx);
        let inf = ctx.mk_ty(TyKind::Infer(InferVar::Int(v)));
        let inputs = ctx.intern_substitution(vec![GenericArg::Ty(inf)]);
        let out_v = infer.new_int_var(&mut ctx);
        let out = ctx.mk_ty(TyKind::Infer(InferVar::Int(out_v)));
        ctx.register_fn_sig(
            FnDefId::from_usize(0),
            FnSig {
                inputs,
                output: out,
                c_variadic: false,
                unsafety: Safety::Safe,
                abi: Abi::Glyim,
            },
        );
        super::zonk_fn_sigs(&infer, &mut ctx);
        let view = ctx.freeze();
        let sig = view.fn_sig(FnDefId::from_usize(0)).unwrap();
        assert!(!has_infer_int_or_float(&view, sig.output));
        for arg in view.substitution_args(sig.inputs) {
            if let GenericArg::Ty(t) = arg {
                assert!(!has_infer_int_or_float(&view, *t));
            }
        }
    }

    #[test]
    fn zonk_closure_sigs_folds_infer_vars() {
        let mut ctx = TyCtxMut::new(glyim_core::Interner::default());
        let mut infer = InferenceTable::new();
        let v = infer.new_int_var(&mut ctx);
        let inf = ctx.mk_ty(TyKind::Infer(InferVar::Int(v)));
        let inputs = ctx.intern_substitution(vec![GenericArg::Ty(inf)]);
        let out_v = infer.new_int_var(&mut ctx);
        let out = ctx.mk_ty(TyKind::Infer(InferVar::Int(out_v)));
        ctx.register_closure_sig(
            ClosureId::from_usize(0),
            FnSig {
                inputs,
                output: out,
                c_variadic: false,
                unsafety: Safety::Safe,
                abi: Abi::Glyim,
            },
        );
        super::zonk_closure_sigs(&infer, &mut ctx);
        let view = ctx.freeze();
        let sig = view.closure_sig(ClosureId::from_usize(0)).unwrap();
        assert!(!has_infer_int_or_float(&view, sig.output));
        for arg in view.substitution_args(sig.inputs) {
            if let GenericArg::Ty(t) = arg {
                assert!(!has_infer_int_or_float(&view, *t));
            }
        }
    }

    #[test]
    fn walk_ty_visits_every_compound_shape() {
        let (mut ctx, _infer, inf) = ctx_with_infer();
        let i = ctx.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
        let sub = ctx.intern_substitution(vec![GenericArg::Ty(inf)]);
        let ref_ty = ctx.mk_ref(glyim_type::Region::Erased, inf, Mutability::Not);
        let raw_ty = ctx.mk_ty(TyKind::RawPtr(inf, Mutability::Not));
        let slice_ty = ctx.mk_ty(TyKind::Slice(inf));
        let array_ty = ctx.mk_ty(TyKind::Array(
            inf,
            Const {
                kind: ConstKind::Int(1),
                ty: Ty::USIZE,
            },
        ));
        let adt_ty = ctx.mk_adt(AdtId::from_usize(0), sub);
        let fn_def_ty = ctx.mk_ty(TyKind::FnDef(FnDefId::from_usize(0), sub));
        let closure_ty = ctx.mk_ty(TyKind::Closure(ClosureId::from_usize(0), sub));
        let opaque_ty = ctx.mk_ty(TyKind::Opaque(OpaqueTyId::from_usize(0), sub));
        let tuple_ty = ctx.mk_tuple(sub);
        let fn_ptr_sig = FnSig {
            inputs: sub,
            output: i,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let fn_ptr_ty = ctx.mk_ty(TyKind::FnPtr(fn_ptr_sig));
        let view = ctx.freeze();
        for ty in [
            inf, ref_ty, raw_ty, slice_ty, array_ty, adt_ty, fn_def_ty, closure_ty, opaque_ty,
            tuple_ty, fn_ptr_ty,
        ] {
            assert!(
                has_infer_int_or_float(&view, ty),
                "infer var should be found through {ty:?}"
            );
        }
        assert!(!has_infer_int_or_float(&view, i));
    }
}

#[cfg(test)]
mod walk_tests {
    use super::*;
    use glyim_core::def_id::{
        AdtId, ClosureId, CrateId, DefId, FnDefId, LocalDefId, OpaqueTyId, TraitDefId,
    };
    use glyim_core::primitives::{BinOp, Mutability, UnOp};
    use glyim_solve::InferenceTable;
    use glyim_span::Span;
    use glyim_type::{InferVar, Ty, TyCtxMut, TyKind};

    fn infer_ty() -> (TyCtxMut, InferenceTable, Ty) {
        let mut ctx = TyCtxMut::new(glyim_core::Interner::default());
        let mut infer = InferenceTable::new();
        let v = infer.new_int_var(&mut ctx);
        let inf = ctx.mk_ty(TyKind::Infer(InferVar::Int(v)));
        (ctx, infer, inf)
    }

    fn leaf(inf: Ty) -> thir::Expr {
        thir::Expr {
            kind: thir::ExprKind::Err,
            ty: inf,
            span: Span::DUMMY,
        }
    }

    fn pat_with(ty: Ty, kind: thir::PatternKind) -> thir::Pattern {
        thir::Pattern {
            kind,
            ty,
            span: Span::DUMMY,
        }
    }

    #[test]
    fn walk_expr_visits_every_child_slot() {
        let (mut ctx, _infer, inf) = infer_ty();
        let unit = thir::Expr {
            kind: thir::ExprKind::Err,
            ty: Ty::UNIT,
            span: Span::DUMMY,
        };
        let empty_subst = ctx.intern_substitution(vec![]);
        let named_pat = pat_with(inf, thir::PatternKind::Wild);
        let exprs = vec![
            thir::Expr {
                kind: thir::ExprKind::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(leaf(inf)),
                    rhs: Box::new(unit.clone()),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Unary {
                    op: UnOp::Neg,
                    operand: Box::new(leaf(inf)),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Call {
                    func: Box::new(leaf(inf)),
                    args: vec![unit.clone()],
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::DynamicCall {
                    receiver: Box::new(unit.clone()),
                    trait_def_id: TraitDefId::from_usize(0),
                    method_name: ctx.resolver().intern("m"),
                    args: vec![unit.clone()],
                    self_ty: Some(inf),
                    dyn_method: None,
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::If {
                    cond: Box::new(unit.clone()),
                    then_branch: Box::new(leaf(inf)),
                    else_branch: Some(Box::new(unit.clone())),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Match {
                    scrutinee: Box::new(unit.clone()),
                    arms: vec![thir::MatchArm {
                        pat: named_pat.clone(),
                        guard: Some(Box::new(leaf(inf))),
                        body: unit.clone(),
                    }],
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Block {
                    stmts: vec![thir::Stmt::Expr { expr: unit.clone() }],
                    tail: Some(Box::new(leaf(inf))),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Ref {
                    mutability: Mutability::Not,
                    operand: Box::new(leaf(inf)),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Field {
                    receiver: Box::new(unit.clone()),
                    field: ctx.resolver().intern("f"),
                    ty: inf,
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Index {
                    base: Box::new(unit.clone()),
                    index: Box::new(leaf(inf)),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Cast {
                    expr: Box::new(leaf(inf)),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::While {
                    cond: Box::new(leaf(inf)),
                    body: Box::new(unit.clone()),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Loop {
                    body: Box::new(leaf(inf)),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::For {
                    pat: Box::new(named_pat.clone()),
                    iterable: Box::new(unit.clone()),
                    body: Box::new(unit.clone()),
                    next: Some(thir::ForIteratorNext {
                        fn_def_id: FnDefId::from_usize(0),
                        fn_substs: empty_subst,
                        option_ty: inf,
                        discr_ty: Ty::UNIT,
                        ref_iter_ty: Ty::UNIT,
                        fn_ty: Ty::UNIT,
                    }),
                    into_iter: Some(thir::ForIntoIter {
                        fn_def_id: FnDefId::from_usize(0),
                        fn_substs: empty_subst,
                        fn_ty: Ty::UNIT,
                        output_ty: inf,
                    }),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Array(vec![leaf(inf)]),
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Tuple(vec![leaf(inf)]),
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Struct {
                    adt_id: AdtId::from_usize(0),
                    variant_idx: 0,
                    fields: vec![(ctx.resolver().intern("f"), unit.clone())],
                    spread: Some(Box::new(leaf(inf))),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Break {
                    value: Some(Box::new(leaf(inf))),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Return {
                    value: Some(Box::new(leaf(inf))),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Closure {
                    body: Box::new(thir::Body {
                        owner: DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0)),
                        params: Vec::new(),
                        return_ty: inf,
                        stmts: Vec::new(),
                        span: Span::DUMMY,
                    }),
                    captures: Vec::new(),
                    is_move: false,
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Range {
                    start: Some(Box::new(leaf(inf))),
                    end: None,
                    inclusive: false,
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Range {
                    start: None,
                    end: Some(Box::new(leaf(inf))),
                    inclusive: true,
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
            thir::Expr {
                kind: thir::ExprKind::Try {
                    expr: Box::new(leaf(inf)),
                },
                ty: Ty::UNIT,
                span: Span::DUMMY,
            },
        ];
        let view = ctx.freeze();
        for expr in &exprs {
            let mut seen = false;
            walk_expr(&view, expr, &mut |t| {
                if t == inf {
                    seen = true;
                }
            });
            assert!(seen, "infer var not visited through {expr:?}");
        }
    }

    #[test]
    fn walk_stmt_visits_every_child_slot() {
        let (ctx, _infer, inf) = infer_ty();
        let unit = leaf(Ty::UNIT);
        let stmts = vec![
            thir::Stmt::Let {
                name: ctx.resolver().intern("x"),
                ty: inf,
                pat: pat_with(Ty::UNIT, thir::PatternKind::Wild),
                init: Some(unit.clone()),
                span: Span::DUMMY,
            },
            thir::Stmt::Let {
                name: ctx.resolver().intern("x"),
                ty: Ty::UNIT,
                pat: pat_with(Ty::UNIT, thir::PatternKind::Wild),
                init: Some(leaf(inf)),
                span: Span::DUMMY,
            },
            thir::Stmt::Assign {
                lhs: leaf(inf),
                rhs: unit.clone(),
                span: Span::DUMMY,
            },
            thir::Stmt::Assign {
                lhs: unit.clone(),
                rhs: leaf(inf),
                span: Span::DUMMY,
            },
            thir::Stmt::Return {
                value: Some(leaf(inf)),
                span: Span::DUMMY,
            },
            thir::Stmt::Expr { expr: leaf(inf) },
        ];
        let view = ctx.freeze();
        for stmt in &stmts {
            let mut seen = false;
            walk_stmt(&view, stmt, &mut |t| {
                if t == inf {
                    seen = true;
                }
            });
            assert!(seen, "infer var not visited through {stmt:?}");
        }
    }

    #[test]
    fn walk_pattern_visits_every_child_slot() {
        let (ctx, _infer, inf) = infer_ty();
        let field = thir::FieldPat {
            field: ctx.resolver().intern("f"),
            pattern: leaf_pattern(inf),
            span: Span::DUMMY,
        };
        let ranges = vec![
            pat_with(inf, thir::PatternKind::Wild),
            pat_with(
                Ty::UNIT,
                thir::PatternKind::Binding {
                    var_id: thir::LocalVarId::from_usize(0),
                    name: ctx.resolver().intern("x"),
                    mutability: Mutability::Not,
                    binding_ty: Some(inf),
                    subpattern: None,
                },
            ),
            pat_with(
                Ty::UNIT,
                thir::PatternKind::Binding {
                    var_id: thir::LocalVarId::from_usize(0),
                    name: ctx.resolver().intern("x"),
                    mutability: Mutability::Not,
                    binding_ty: None,
                    subpattern: Some(Box::new(leaf_pattern(inf))),
                },
            ),
            pat_with(
                Ty::UNIT,
                thir::PatternKind::Struct {
                    adt_id: AdtId::from_usize(0),
                    variant_idx: 0,
                    fields: vec![field],
                    rest: false,
                },
            ),
            pat_with(Ty::UNIT, thir::PatternKind::Tuple(vec![leaf_pattern(inf)])),
            pat_with(Ty::UNIT, thir::PatternKind::Or(vec![leaf_pattern(inf)])),
            pat_with(
                Ty::UNIT,
                thir::PatternKind::Slice {
                    prefix: vec![leaf_pattern(inf)],
                    slice: None,
                    suffix: Vec::new(),
                },
            ),
            pat_with(
                Ty::UNIT,
                thir::PatternKind::Slice {
                    prefix: Vec::new(),
                    slice: Some(Box::new(leaf_pattern(inf))),
                    suffix: Vec::new(),
                },
            ),
            pat_with(
                Ty::UNIT,
                thir::PatternKind::Slice {
                    prefix: Vec::new(),
                    slice: None,
                    suffix: vec![leaf_pattern(inf)],
                },
            ),
        ];
        let view = ctx.freeze();
        for pat in &ranges {
            let mut seen = false;
            walk_pattern(&view, pat, &mut |t| {
                if t == inf {
                    seen = true;
                }
            });
            assert!(seen, "infer var not visited through {pat:?}");
        }
    }

    fn leaf_pattern(ty: Ty) -> thir::Pattern {
        thir::Pattern {
            kind: thir::PatternKind::Wild,
            ty,
            span: Span::DUMMY,
        }
    }

    #[test]
    fn zonk_ty_folds_every_compound_shape() {
        use glyim_type::{FnSig, GenericArg, Region, TyKind as K};
        let (mut ctx, infer, inf) = infer_ty();
        let sub = ctx.intern_substitution(vec![GenericArg::Ty(inf)]);
        let ref_ty = ctx.mk_ref(Region::Erased, inf, Mutability::Not);
        let raw_ty = ctx.mk_ty(K::RawPtr(inf, Mutability::Not));
        let slice_ty = ctx.mk_ty(K::Slice(inf));
        let array_ty = ctx.mk_ty(K::Array(
            inf,
            glyim_type::Const {
                kind: glyim_type::ConstKind::Int(2),
                ty: Ty::USIZE,
            },
        ));
        let adt_ty = ctx.mk_adt(AdtId::from_usize(0), sub);
        let tuple_ty = ctx.mk_tuple(sub);
        let fn_def_ty = ctx.mk_ty(K::FnDef(FnDefId::from_usize(0), sub));
        let closure_ty = ctx.mk_ty(K::Closure(ClosureId::from_usize(0), sub));
        let opaque_ty = ctx.mk_ty(K::Opaque(OpaqueTyId::from_usize(0), sub));
        let fn_ptr_ty = ctx.mk_ty(K::FnPtr(FnSig {
            inputs: sub,
            output: inf,
            c_variadic: false,
            unsafety: glyim_core::primitives::Safety::Safe,
            abi: glyim_core::primitives::Abi::Glyim,
        }));
        let view = ctx.freeze();
        let i32_ty = Ty::I32;
        assert_eq!(zonk_ty(&infer, &view, inf), i32_ty);
        for ty in [
            ref_ty, raw_ty, slice_ty, array_ty, adt_ty, tuple_ty, fn_def_ty, closure_ty, opaque_ty,
            fn_ptr_ty,
        ] {
            let out = zonk_ty(&infer, &view, ty);
            assert!(
                !has_infer_int_or_float(&view, out),
                "infer var survived zonking through {out:?}"
            );
        }
    }

    #[test]
    fn body_has_infer_through_return_and_params() {
        let (ctx, _infer, inf) = infer_ty();
        let body = thir::Body {
            owner: DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0)),
            params: vec![thir::Param {
                name: ctx.resolver().intern("p"),
                ty: inf,
                span: Span::DUMMY,
                pat: leaf_pattern(Ty::UNIT),
                local: thir::LocalVarId::from_usize(0),
            }],
            return_ty: Ty::UNIT,
            stmts: Vec::new(),
            span: Span::DUMMY,
        };
        let view = ctx.freeze();
        assert!(body_has_infer_ints_or_floats(&view, &body));

        let (ctx, _infer, inf) = infer_ty();
        let body = thir::Body {
            owner: DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0)),
            params: Vec::new(),
            return_ty: inf,
            stmts: Vec::new(),
            span: Span::DUMMY,
        };
        let view = ctx.freeze();
        assert!(body_has_infer_ints_or_floats(&view, &body));
    }
}
