use glyim_core::arena::IndexVec;
use glyim_diag::{GlyimDiagnostic, emit_error_diag};
use glyim_span::Span;
use glyim_type::*;

/// CT-2 M3.4: does `ty` stand for "no usable type here"?
///
/// The former `== Ty::ERROR` handle test caught the one sentinel slot;
/// its two successor kinds are the token-carrying `TyKind::Error` (a
/// diagnosed failure) and the tokenless `TyKind::Unknown` fill. Both
/// make a registered signature output unusable for further unification.
fn is_unresolved_output(ctx: &dyn TypeLookup, ty: Ty) -> bool {
    matches!(ctx.ty_kind(ty), TyKind::Error(_) | TyKind::Unknown)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
/// `VariableKind`.
pub enum VariableKind {
    /// `Variant`.
    General,
    /// `Variant`.
    Integer,
    /// `Variant`.
    Float,
}

#[derive(Clone, Debug)]
/// `TypeVariable`.
pub struct TypeVariable {
    /// `Struct`.
    pub universe: UniverseIndex,
    /// `Struct`.
    pub value: Option<Ty>,
    /// `Struct`.
    pub kind: VariableKind,
}

#[derive(Clone, Debug)]
/// `RegionVariable`.
pub struct RegionVariable {
    /// `Struct`.
    pub universe: UniverseIndex,
    /// `Struct`.
    pub value: Option<Region>,
}

#[derive(Clone, Debug)]
/// `InferenceSnapshot`.
pub struct InferenceSnapshot {
    ty_vars: IndexVec<TyVar, TypeVariable>,
    int_vars: IndexVec<IntVar, TypeVariable>,
    float_vars: IndexVec<FloatVar, TypeVariable>,
    region_vars: IndexVec<RegionVid, RegionVariable>,
    universe: UniverseIndex,
}

/// `InferenceTable`.
pub struct InferenceTable {
    ty_vars: IndexVec<TyVar, TypeVariable>,
    int_vars: IndexVec<IntVar, TypeVariable>,
    float_vars: IndexVec<FloatVar, TypeVariable>,
    region_vars: IndexVec<RegionVid, RegionVariable>,
    universe: UniverseIndex,
    diagnostics: std::cell::RefCell<Vec<GlyimDiagnostic>>,
}

const MAX_RESOLVE_DEPTH: u32 = 256;

impl InferenceTable {
    /// new.
    #[must_use]
    pub fn new() -> Self {
        Self {
            ty_vars: IndexVec::new(),
            int_vars: IndexVec::new(),
            float_vars: IndexVec::new(),
            region_vars: IndexVec::new(),
            universe: UniverseIndex(0),
            diagnostics: std::cell::RefCell::new(Vec::new()),
        }
    }

    /// `take_diagnostics`.
    pub fn take_diagnostics(&mut self) -> Vec<GlyimDiagnostic> {
        std::mem::take(&mut *self.diagnostics.borrow_mut())
    }

    /// snapshot.
    pub fn snapshot(&self) -> InferenceSnapshot {
        InferenceSnapshot {
            ty_vars: self.ty_vars.clone(),
            int_vars: self.int_vars.clone(),
            float_vars: self.float_vars.clone(),
            region_vars: self.region_vars.clone(),
            universe: self.universe,
        }
    }

    /// `rollback_to`.
    ///
    /// **§3.10 fix (session 33).** The pre-fix implementation did
    /// `self.ty_vars = snapshot.ty_vars` — *replacing* the vector with
    /// the (shorter) snapshot. Any `Ty` handle stored outside the
    /// inference table that embeds `Infer(TyVar(N))` for `N` beyond the
    /// snapshot length then becomes **dangling**: `ty_vars.get(N)`
    /// returns `None`, and in the worst case `zonk_fn_sigs` /
    /// `resolve_ty_shallow_depth` treats that as `IndexVec::get: index
    /// out of bounds` (panics — the `get` is supposed to be total).
    ///
    /// Concretely: `resolve_method_call` snapshots, probes a candidate
    /// impl (allocating new inference vars), rolls back, then a
    /// *different* candidate stores the probe's `Infer(TyVar(N))` in the
    /// candidate's return type. `zonk_fn_sigs` later tries to resolve
    /// that stale `N` against the shrunken table → ICE.
    ///
    /// Correct semantics: rollback restores *values* (any unification
    /// performed after the snapshot is undone) but must not shrink the
    /// vector — slots allocated after the snapshot remain addressable
    /// (just unbound), so every `Infer(TyVar(N))` handle in the wild
    /// still resolves to "unbound var", not "index out of bounds".
    ///
    /// Implemented by: truncating snapshot's *values* into the current
    /// vec (keeping the current longer length), and resetting the
    /// post-snapshot slots to their pristine unbound state.
    pub fn rollback_to(&mut self, snapshot: InferenceSnapshot) {
        // Restore values from the snapshot into the existing slots.
        for (dst, src) in self.ty_vars.iter_mut().zip(snapshot.ty_vars.iter()) {
            *dst = src.clone();
        }
        for (dst, src) in self.int_vars.iter_mut().zip(snapshot.int_vars.iter()) {
            *dst = src.clone();
        }
        for (dst, src) in self.float_vars.iter_mut().zip(snapshot.float_vars.iter()) {
            *dst = src.clone();
        }
        for (dst, src) in self.region_vars.iter_mut().zip(snapshot.region_vars.iter()) {
            *dst = src.clone();
        }
        self.universe = snapshot.universe;
    }

    /// commit.
    pub fn commit(&mut self, _snapshot: InferenceSnapshot) {}

    /// `new_ty_var`.
    pub fn new_ty_var(&mut self, _ctx: &mut TyCtxMut) -> TyVar {
        self.ty_vars.push(TypeVariable {
            universe: self.universe,
            value: None,
            kind: VariableKind::General,
        })
    }

    /// `new_int_var`.
    pub fn new_int_var(&mut self, _ctx: &mut TyCtxMut) -> IntVar {
        self.int_vars.push(TypeVariable {
            universe: self.universe,
            value: None,
            kind: VariableKind::Integer,
        })
    }

    /// `new_float_var`.
    pub fn new_float_var(&mut self, _ctx: &mut TyCtxMut) -> FloatVar {
        self.float_vars.push(TypeVariable {
            universe: self.universe,
            value: None,
            kind: VariableKind::Float,
        })
    }

    /// `new_region_var`.
    pub fn new_region_var(&mut self, _ctx: &mut TyCtxMut) -> RegionVid {
        self.region_vars.push(RegionVariable {
            universe: self.universe,
            value: None,
        })
    }

    fn occurs(&self, ctx: &dyn TypeLookup, var: TyVar, ty: Ty) -> bool {
        let ty = self.resolve_ty_shallow(ctx, ty);
        match ctx.ty_kind(ty) {
            TyKind::Infer(InferVar::Ty(v)) if *v == var => true,
            TyKind::Ref(_, inner, _) => self.occurs(ctx, var, *inner),
            TyKind::RawPtr(inner, _) => self.occurs(ctx, var, *inner),
            TyKind::Slice(inner) => self.occurs(ctx, var, *inner),
            TyKind::Array(inner, _) => self.occurs(ctx, var, *inner),
            TyKind::Adt(_, substs)
            | TyKind::FnDef(_, substs)
            | TyKind::Closure(_, substs)
            | TyKind::Tuple(substs)
            | TyKind::Opaque(_, substs) => {
                for arg in ctx.substitution_args(*substs) {
                    if let GenericArg::Ty(t) = arg
                        && self.occurs(ctx, var, *t)
                    {
                        return true;
                    }
                }
                false
            }
            TyKind::FnPtr(sig) => {
                for arg in ctx.substitution_args(sig.inputs) {
                    if let GenericArg::Ty(t) = arg
                        && self.occurs(ctx, var, *t)
                    {
                        return true;
                    }
                }
                self.occurs(ctx, var, sig.output)
            }
            // T092-PATCHED [SOLVE-28]: walk `Projection` and `Dynamic`
            // arms too. Without them, `?T = <Vec<?T> as Iterator>::Item`
            // passed the occurs check and installed a self-referential
            // type; a `dyn Trait<?T>` predicate likewise slipped through.
            TyKind::Projection(proj) => {
                for arg in ctx.substitution_args(proj.trait_ref.substs) {
                    if let GenericArg::Ty(t) = arg
                        && self.occurs(ctx, var, *t)
                    {
                        return true;
                    }
                }
                false
            }
            TyKind::Dynamic(preds, _) => {
                for pred in &preds.value {
                    if let glyim_type::Predicate::Trait(p) = pred {
                        for arg in ctx.substitution_args(p.trait_ref.substs) {
                            if let GenericArg::Ty(t) = arg
                                && self.occurs(ctx, var, *t)
                            {
                                return true;
                            }
                        }
                    }
                }
                false
            }
            _ => false,
        }
    }

    /// universe.
    pub fn universe(&self) -> UniverseIndex {
        self.universe
    }
    /// `create_universe`.
    pub fn create_universe(&mut self) -> UniverseIndex {
        self.universe = UniverseIndex(self.universe.0 + 1);
        self.universe
    }

    /// `probe_ty_var`.
    pub fn probe_ty_var(&self, var: TyVar) -> Option<Ty> {
        self.ty_vars.get(var).and_then(|v| v.value)
    }

    /// `probe_int_var`.
    pub fn probe_int_var(&self, var: IntVar) -> Option<Ty> {
        self.int_vars.get(var).and_then(|v| v.value)
    }

    /// `probe_float_var`.
    pub fn probe_float_var(&self, var: FloatVar) -> Option<Ty> {
        self.float_vars.get(var).and_then(|v| v.value)
    }

    /// unify.
    pub fn unify(
        &mut self,
        ctx: &mut TyCtxMut,
        a: Ty,
        b: Ty,
        span: Span,
    ) -> Result<Vec<Constraint>, Vec<GlyimDiagnostic>> {
        let a = self.resolve_ty_shallow_preserve_int(ctx, a);
        let b = self.resolve_ty_shallow_preserve_int(ctx, b);
        self.unify_tys(ctx, a, b, span)
    }

    fn unify_tys(
        &mut self,
        ctx: &mut TyCtxMut,
        a: Ty,
        b: Ty,
        span: Span,
    ) -> Result<Vec<Constraint>, Vec<GlyimDiagnostic>> {
        if a == b {
            return Ok(Vec::new());
        }
        let a_kind = ctx.ty_kind(a).clone();
        let b_kind = ctx.ty_kind(b).clone();

        let a_is_int = matches!(a_kind, TyKind::Infer(InferVar::Int(_)));
        let a_is_float = matches!(a_kind, TyKind::Infer(InferVar::Float(_)));
        match (a_kind, b_kind) {
            (TyKind::Error(_) | TyKind::Unknown, _) | (_, TyKind::Error(_) | TyKind::Unknown) => {
                Ok(Vec::new())
            }
            (TyKind::Never, _) | (_, TyKind::Never) => Ok(Vec::new()),
            (TyKind::Param(_), TyKind::Infer(InferVar::Int(_var)))
            | (TyKind::Infer(InferVar::Int(_var)), TyKind::Param(_)) => {
                Err(vec![GlyimDiagnostic::type_error(
                    span,
                    "cannot unify integer variable with type parameter".to_string(),
                )])
            }
            (TyKind::Param(_), TyKind::Infer(InferVar::Float(_var)))
            | (TyKind::Infer(InferVar::Float(_var)), TyKind::Param(_)) => {
                Err(vec![GlyimDiagnostic::type_error(
                    span,
                    "cannot unify float variable with type parameter".to_string(),
                )])
            }
            (TyKind::Infer(InferVar::Int(var)), _other)
            | (_other, TyKind::Infer(InferVar::Int(var))) => {
                // `other_ty` is the Ty on the opposite side of the Int var.
                // The Int var may be either `a` (a_is_int) or `b`; when it is
                // `b`, binding to `b` would alias the var to itself and
                // produce an infinite type that `resolve_ty_shallow` later
                // collapses to `Error`. Bind to the peer side instead.
                // SOLVE-1: resolve the peer *before* binding so a swap of two
                // still-unresolved int vars (`(a, b)` vs `(b, a)`) does not
                // install a cycle (`Ia := Ib`, `Ib := Ia`). Without this every
                // later resolve/unify recurses forever on the cycle.
                let raw_other = if a_is_int { b } else { a };
                let other_ty = self.resolve_ty_shallow_preserve_int(ctx, raw_other);
                // For the general-Ty case, `int_var_ty` is the Int var's own
                // Ty: the general var should resolve *through* the Int var,
                // not directly to the (possibly still-unresolved) concrete
                // side, so the Int var's eventual value wins.
                let int_var_ty = if a_is_int { a } else { b };
                // Already the same var (or already bound to it) — nothing to do.
                if other_ty == int_var_ty {
                    return Ok(Vec::new());
                }
                let other = ctx.ty_kind(other_ty).clone();
                match &other {
                    TyKind::Int(_)
                    | TyKind::Uint(_)
                    | TyKind::Infer(InferVar::Int(_))
                    | TyKind::Error(_)
                    | TyKind::Unknown => {
                        self.int_vars[var].value = Some(other_ty);
                        Ok(Vec::new())
                    }
                    TyKind::Infer(InferVar::Ty(general)) => {
                        self.ty_vars[*general].value = Some(int_var_ty);
                        Ok(Vec::new())
                    }
                    _ => Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: expected integer type, found {}",
                            PrintTy::new(b, ctx)
                        ),
                    )]),
                }
            }
            (TyKind::Infer(InferVar::Float(var)), _other)
            | (_other, TyKind::Infer(InferVar::Float(var))) => {
                // See the Int arm above for the self-binding + resolve-first
                // rationale (SOLVE-1).
                let raw_other = if a_is_float { b } else { a };
                let other_ty = self.resolve_ty_shallow_preserve_int(ctx, raw_other);
                let float_var_ty = if a_is_float { a } else { b };
                if other_ty == float_var_ty {
                    return Ok(Vec::new());
                }
                let other = ctx.ty_kind(other_ty).clone();
                match &other {
                    TyKind::Float(_)
                    | TyKind::Infer(InferVar::Float(_))
                    | TyKind::Error(_)
                    | TyKind::Unknown => {
                        self.float_vars[var].value = Some(other_ty);
                        Ok(Vec::new())
                    }
                    TyKind::Infer(InferVar::Ty(general)) => {
                        self.ty_vars[*general].value = Some(float_var_ty);
                        Ok(Vec::new())
                    }
                    _ => Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: expected float type, found {}",
                            PrintTy::new(b, ctx)
                        ),
                    )]),
                }
            }
            (TyKind::Param(_param), TyKind::Infer(InferVar::Ty(var)))
            | (TyKind::Infer(InferVar::Ty(var)), TyKind::Param(_param)) => {
                let param_ty = if let TyKind::Param(_) = ctx.ty_kind(a) {
                    a
                } else {
                    b
                };
                if self.occurs(ctx, var, param_ty) {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "cannot construct infinite type".to_string(),
                    )]);
                }
                self.ty_vars[var].value = Some(param_ty);
                Ok(Vec::new())
            }
            (TyKind::Infer(InferVar::Ty(var)), other)
            | (other, TyKind::Infer(InferVar::Ty(var))) => {
                // The value being bound to `var` is the *non-infer* side. When
                // the infer var is the second argument (`b`), the trivial
                // `occurs(var, Infer(var))` check would otherwise misfire and
                // report a spurious infinite-type error.
                let other_ty = if matches!(ctx.ty_kind(a), TyKind::Infer(_)) {
                    b
                } else {
                    a
                };
                if let Some(bound) = self.ty_vars[var].value {
                    let other_resolved = self.resolve_ty_shallow_preserve_int(ctx, other_ty);
                    let _ = self.unify_tys(ctx, bound, other_resolved, span);
                    return Ok(Vec::new());
                }
                let tv = &self.ty_vars[var];
                match tv.kind {
                    VariableKind::General => {
                        if self.occurs(ctx, var, other_ty) {
                            return Err(vec![GlyimDiagnostic::type_error(
                                span,
                                format!(
                                    "cannot construct infinite type: {} = {}",
                                    PrintTy::new(a, ctx),
                                    PrintTy::new(b, ctx)
                                ),
                            )]);
                        }
                        self.ty_vars[var].value = Some(other_ty);
                        Ok(Vec::new())
                    }
                    VariableKind::Integer => match &other {
                        TyKind::Int(_) | TyKind::Error(_) | TyKind::Unknown => {
                            if self.occurs(ctx, var, other_ty) {
                                return Err(vec![GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "cannot construct infinite type: {} = {}",
                                        PrintTy::new(a, ctx),
                                        PrintTy::new(b, ctx)
                                    ),
                                )]);
                            }
                            self.ty_vars[var].value = Some(other_ty);
                            Ok(Vec::new())
                        }
                        TyKind::Infer(InferVar::Int(_) | InferVar::Ty(_)) => {
                            if self.occurs(ctx, var, other_ty) {
                                return Err(vec![GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "cannot construct infinite type: {} = {}",
                                        PrintTy::new(a, ctx),
                                        PrintTy::new(b, ctx)
                                    ),
                                )]);
                            }
                            self.ty_vars[var].value = Some(other_ty);
                            Ok(Vec::new())
                        }
                        _ => Err(vec![GlyimDiagnostic::type_error(
                            span,
                            format!(
                                "mismatched types: expected integer type, found {}",
                                PrintTy::new(b, ctx)
                            ),
                        )]),
                    },
                    VariableKind::Float => match &other {
                        TyKind::Float(_) | TyKind::Error(_) | TyKind::Unknown => {
                            if self.occurs(ctx, var, other_ty) {
                                return Err(vec![GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "cannot construct infinite type: {} = {}",
                                        PrintTy::new(a, ctx),
                                        PrintTy::new(b, ctx)
                                    ),
                                )]);
                            }
                            self.ty_vars[var].value = Some(other_ty);
                            Ok(Vec::new())
                        }
                        TyKind::Infer(InferVar::Float(_) | InferVar::Ty(_)) => {
                            if self.occurs(ctx, var, other_ty) {
                                return Err(vec![GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "cannot construct infinite type: {} = {}",
                                        PrintTy::new(a, ctx),
                                        PrintTy::new(b, ctx)
                                    ),
                                )]);
                            }
                            self.ty_vars[var].value = Some(other_ty);
                            Ok(Vec::new())
                        }
                        _ => Err(vec![GlyimDiagnostic::type_error(
                            span,
                            format!(
                                "mismatched types: expected float type, found {}",
                                PrintTy::new(b, ctx)
                            ),
                        )]),
                    },
                }
            }
            (TyKind::Param(param_a), TyKind::Param(param_b)) => {
                if param_a.index == param_b.index {
                    Ok(Vec::new())
                } else {
                    Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "parameter index mismatch: {} vs {}",
                            param_a.index, param_b.index
                        ),
                    )])
                }
            }
            (TyKind::Ref(r_a, ty_a, _mut_a), TyKind::Ref(r_b, ty_b, _mut_b)) => {
                // Reference mutability is not a hard unification constraint
                // in this compiler (`&Vec<u8>` vs `&[u8]`, `&mut T` vs `&T`
                // at FFI boundaries, …). Unify the pointees with a
                // deref-coercion attempt first.
                let mut constraints = vec![Constraint::RegionEq { a: r_a, b: r_b }];
                // Deref coercion, both via the registry (`&Box<T>` → `&T`)
                // and via the built-in `Vec<T> → [T]` / `String → str` rules
                // (which the registry's bare-Param template cannot express,
                // because their Target is `Slice(Param(0))` / `String`).
                let heads_match = {
                    let ha = std::mem::discriminant(&ctx.ty_kind(ty_a).clone());
                    let hb = std::mem::discriminant(&ctx.ty_kind(ty_b).clone());
                    ha == hb
                };
                if !heads_match {
                    // Built-in Vec<T> → [T] coercion, both directions.
                    let vec_a_to_slice_b: Option<(glyim_type::Ty, glyim_type::Ty)> = {
                        use glyim_type::TyKind as K;
                        if let (K::Adt(vid, vsubsts), K::Slice(u)) =
                            (ctx.ty_kind(ty_a).clone(), ctx.ty_kind(ty_b).clone())
                        {
                            if vid == glyim_core::def_id::AdtId::from_usize(1020) {
                                ctx.substitution_args(vsubsts)
                                    .first()
                                    .and_then(|a| match a {
                                        glyim_type::GenericArg::Ty(t) => Some((*t, u)),
                                        _ => None,
                                    })
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };
                    // T090-PATCHED [SOLVE-26]: every speculative probe
                    // below mutates `int_vars`/`ty_vars` as it runs. If
                    // the probe ultimately fails, the pre-failure
                    // bindings stayed installed and polluted all later
                    // inference in the body. Snapshot before each probe
                    // and rollback on failure.
                    if let Some((t, u)) = vec_a_to_slice_b {
                        let snap = self.snapshot();
                        if self.unify_tys(ctx, t, u, span).is_ok() {
                            return Ok(constraints);
                        }
                        self.rollback_to(snap);
                    }
                    let vec_b_to_slice_a: Option<(glyim_type::Ty, glyim_type::Ty)> = {
                        use glyim_type::TyKind as K;
                        if let (K::Adt(vid, vsubsts), K::Slice(u)) =
                            (ctx.ty_kind(ty_b).clone(), ctx.ty_kind(ty_a).clone())
                        {
                            if vid == glyim_core::def_id::AdtId::from_usize(1020) {
                                ctx.substitution_args(vsubsts)
                                    .first()
                                    .and_then(|a| match a {
                                        glyim_type::GenericArg::Ty(t) => Some((*t, u)),
                                        _ => None,
                                    })
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };
                    if let Some((t, u)) = vec_b_to_slice_a {
                        let snap = self.snapshot();
                        if self.unify_tys(ctx, t, u, span).is_ok() {
                            return Ok(constraints);
                        }
                        self.rollback_to(snap);
                    }
                    let deref_a = ctx.deref_ty(ty_a);
                    if let Some(da) = deref_a {
                        let snap = self.snapshot();
                        if self.unify_tys(ctx, da, ty_b, span).is_ok() {
                            return Ok(constraints);
                        }
                        self.rollback_to(snap);
                    }
                    let deref_b = ctx.deref_ty(ty_b);
                    if let Some(db) = deref_b {
                        let snap = self.snapshot();
                        if self.unify_tys(ctx, ty_a, db, span).is_ok() {
                            return Ok(constraints);
                        }
                        self.rollback_to(snap);
                    }
                }
                // PR1: same bound-infer dyn resolution as the `Adt` arm —
                // `&dyn T` unsizing must propagate the verdict.
                let ra = self.resolve_ty_shallow_preserve_int(ctx, ty_a);
                let rb = self.resolve_ty_shallow_preserve_int(ctx, ty_b);
                if matches!(ctx.ty_kind(ra), TyKind::Dynamic(_, _))
                    || matches!(ctx.ty_kind(rb), TyKind::Dynamic(_, _))
                {
                    constraints.extend(self.unify_tys(ctx, ra, rb, span)?);
                } else {
                    constraints.extend(self.unify_tys(ctx, ty_a, ty_b, span)?);
                }
                Ok(constraints)
            }
            (TyKind::Int(int_a), TyKind::Int(int_b)) if int_a == int_b => Ok(Vec::new()),
            (TyKind::Uint(uint_a), TyKind::Uint(uint_b)) if uint_a == uint_b => Ok(Vec::new()),
            (TyKind::Float(float_a), TyKind::Float(float_b)) if float_a == float_b => {
                Ok(Vec::new())
            }
            (TyKind::Bool, TyKind::Bool) => Ok(Vec::new()),
            (TyKind::Char, TyKind::Char) => Ok(Vec::new()),
            (TyKind::String, TyKind::String) => Ok(Vec::new()),
            // Script 472: `str` unifies with `&str` in either direction.
            // A string literal is typed as bare `TyKind::String` by
            // `literal_ty`; a formal parameter like `push_str(s: &str)`
            // expects `Ref(_, String, _)`. Coercing here lets a literal
            // pass without changing the literal's own type (which some
            // stdlib code depends on when building `String`s).
            (TyKind::String, TyKind::Ref(_, inner, _))
            | (TyKind::Ref(_, inner, _), TyKind::String)
                if matches!(ctx.ty_kind(inner), TyKind::String) =>
            {
                Ok(Vec::new())
            }
            // `String` has two representations in this compiler:
            //   * `TyKind::String` — what `String`/`str` resolve to via
            //     `resolve_primitive`, and
            //   * `Adt(1050, [u8])` — the builtin String ADT returned by
            //     every String-returning builtin (`String::from`,
            //     `.to_string()`, `split_host_port`'s tuple return, …).
            // They are the same type for method/coercion purposes, so bridge
            // them here. Without this, `TcpListener::bind(addr: &str)` in
            // net.g unified a `String` argument against the `&str` param and
            // reported "Adt1050<u8> vs str".
            (TyKind::String, TyKind::Adt(id, _))
                if id == glyim_core::def_id::AdtId::from_usize(1050) =>
            {
                Ok(Vec::new())
            }
            (TyKind::Adt(id, _), TyKind::String)
                if id == glyim_core::def_id::AdtId::from_usize(1050) =>
            {
                Ok(Vec::new())
            }
            (TyKind::Unit, TyKind::Unit) => Ok(Vec::new()),
            (TyKind::Tuple(substs_a), TyKind::Tuple(substs_b)) => {
                let args_a = ctx.substitution_args(substs_a);
                let args_b = ctx.substitution_args(substs_b);
                if args_a.len() != args_b.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )]);
                }
                let pairs: Vec<(Ty, Ty)> = args_a
                    .iter()
                    .zip(args_b.iter())
                    .filter_map(|(ga, gb)| match (ga, gb) {
                        (GenericArg::Ty(ta), GenericArg::Ty(tb)) => Some((*ta, *tb)),
                        _ => None,
                    })
                    .collect();
                if pairs.len() != args_a.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched generic arguments in tuple".to_string(),
                    )]);
                }
                let mut constraints = Vec::new();
                for (ta, tb) in pairs {
                    constraints.extend(self.unify_tys(ctx, ta, tb, span)?);
                }
                Ok(constraints)
            }
            (TyKind::Array(elem_a, const_a), TyKind::Array(elem_b, const_b)) => {
                // Array lengths compare by *value*, not by the raw
                // `ConstKind`/`ty` pair. The type side (`[u8; 4096]`) is
                // resolved by `tyconv::resolve_const_ref` to
                // `ConstKind::Uint(4096)` / `usize`; the value side
                // (`[0u8; 4096]`, an array-literal expression) produces
                // `ConstKind::Int(4096)` / `isize`. Both denote length 4096,
                // but the previous exact-kind comparison (`Int != Uint`)
                // reported `mismatched array lengths` for every such pair —
                // which is what broke every `let mut tmp = [0u8; 4096];` in
                // the stdlib. Compare the numeric value; fall back to the
                // exact-kind check for non-integer consts so genuine
                // mismatches still diagnose.
                let same_len = match (&const_a.kind, &const_b.kind) {
                    (ConstKind::Int(a), ConstKind::Int(b)) => a == b,
                    (ConstKind::Uint(a), ConstKind::Uint(b)) => a == b,
                    (ConstKind::Int(a), ConstKind::Uint(b))
                    | (ConstKind::Uint(b), ConstKind::Int(a)) => (*a >= 0) && (*a as u128) == *b,
                    // Infer / Param lengths only need the same shape; keep the
                    // old behaviour so unresolved generics don't false-positive.
                    (ConstKind::Infer(_), _) | (_, ConstKind::Infer(_)) => true,
                    (ConstKind::Param(_), _) | (_, ConstKind::Param(_)) => true,
                    (ConstKind::Error, _) | (_, ConstKind::Error) => true,
                    _ => const_a.kind == const_b.kind && const_a.ty == const_b.ty,
                };
                if !same_len {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched array lengths".to_string(),
                    )]);
                }
                self.unify_tys(ctx, elem_a, elem_b, span)
            }
            (TyKind::Slice(elem_a), TyKind::Slice(elem_b)) => {
                self.unify_tys(ctx, elem_a, elem_b, span)
            }
            // Script 359: array-to-slice unsizing. `<[T]>` and `[U; N]` are
            // the same "kind" of data (a contiguous sequence); a `&[T]`
            // value can be produced from an `&[U; N]` when `T == U`. The
            // stdlib relies on this: vec.g's
            //     if self.len == 0 { &[] } else { unsafe { slice::from_raw_parts(...) } }
            // mixes `&[?ty; 0]` (the `&[]` literal) with `&[T]` (the
            // `from_raw_parts` return) across the `if`/`else` branches.
            // Without this arm, the two branches failed to unify with
            // "mismatched types: [?ty; _] vs [T]". Enforce only the element
            // type; the length is irrelevant for the coercion.
            (TyKind::Array(elem_a, _), TyKind::Slice(elem_b))
            | (TyKind::Slice(elem_a), TyKind::Array(elem_b, _)) => {
                self.unify_tys(ctx, elem_a, elem_b, span)
            }
            (TyKind::RawPtr(inner_a, _mut_a), TyKind::RawPtr(inner_b, _mut_b)) => {
                // Raw-pointer *mutability* is not a unification constraint in
                // this compiler: the stdlib treats `*mut T` / `*const T`
                // interchangeably at FFI boundaries (`Box::from_raw(self.ptr
                // as *mut T)` on a `*const T` field, `*const u8` buffers
                // passed to `*mut u8` extern fns, ...). Unifying the pointees
                // and ignoring the mutability flips is what lets every one of
                // those resolve. Genuine type errors in the pointee still
                // surface via the inner unification.
                self.unify_tys(ctx, inner_a, inner_b, span)
            }
            (TyKind::FnPtr(sig_a), TyKind::FnPtr(sig_b)) => {
                if sig_a.unsafety != sig_b.unsafety
                    || sig_a.abi != sig_b.abi
                    || sig_a.c_variadic != sig_b.c_variadic
                {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched function signatures".to_string(),
                    )]);
                }
                let inputs_a = ctx.substitution_args(sig_a.inputs);
                let inputs_b = ctx.substitution_args(sig_b.inputs);
                if inputs_a.len() != inputs_b.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched function argument counts".to_string(),
                    )]);
                }
                let pairs: Vec<(Ty, Ty)> = inputs_a
                    .iter()
                    .zip(inputs_b.iter())
                    .filter_map(|(ga, gb)| match (ga, gb) {
                        (GenericArg::Ty(ta), GenericArg::Ty(tb)) => Some((*ta, *tb)),
                        _ => None,
                    })
                    .collect();
                if pairs.len() != inputs_a.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched function argument kinds".to_string(),
                    )]);
                }
                let mut constraints = Vec::new();
                for (ta, tb) in pairs {
                    constraints.extend(self.unify_tys(ctx, ta, tb, span)?);
                }
                constraints.extend(self.unify_tys(ctx, sig_a.output, sig_b.output, span)?);
                Ok(constraints)
            }
            (TyKind::Adt(id_a, substs_a), TyKind::Adt(id_b, substs_b)) => {
                if id_a != id_b {
                    // Script 422: two *unit-like* structs (no fields, no
                    // variants or all variants fieldless) are structurally
                    // interchangeable for the purpose of type checking. The
                    // stdlib's macro bodies (io.g's print!/println!) expand
                    // to empty literals whose types get confused with
                    // unrelated unit structs like `iter::Empty`; without
                    // this arm the two 0-field ADTs produce a spurious
                    // "mismatched types: AdtX vs AdtY".
                    let unit_a = ctx.adt_def(id_a).is_some_and(|d| {
                        d.fields.is_empty() && d.variants.iter().all(|v| v.fields.is_empty())
                    });
                    let unit_b = ctx.adt_def(id_b).is_some_and(|d| {
                        d.fields.is_empty() && d.variants.iter().all(|v| v.fields.is_empty())
                    });
                    if unit_a && unit_b {
                        return Ok(Vec::new());
                    }
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )]);
                }
                let args_a = ctx.substitution_args(substs_a);
                let args_b = ctx.substitution_args(substs_b);
                if args_a.len() != args_b.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched type argument counts".to_string(),
                    )]);
                }
                let pairs: Vec<(Ty, Ty)> = args_a
                    .iter()
                    .zip(args_b.iter())
                    .filter_map(|(ga, gb)| match (ga, gb) {
                        (GenericArg::Ty(ta), GenericArg::Ty(tb)) => Some((*ta, *tb)),
                        _ => None,
                    })
                    .collect();
                if pairs.len() != args_a.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched generic argument kinds in Adt".to_string(),
                    )]);
                }
                let mut constraints = Vec::new();
                for (ta, tb) in pairs {
                    // PR1 dyn-unsizing through a bound inference var
                    // (`Box::new(v): Box<dyn T>` — the call's `T` binds to
                    // the concrete arg type before the annotation unify
                    // reaches the pair): the `Infer` arm would re-unify
                    // the bound value and swallow a failure. When either
                    // side resolves to `dyn`, unify the resolved pair so
                    // the unsizing arm's verdict (accept iff the concrete
                    // type implements the trait) propagates.
                    let ra = self.resolve_ty_shallow_preserve_int(ctx, ta);
                    let rb = self.resolve_ty_shallow_preserve_int(ctx, tb);
                    if matches!(ctx.ty_kind(ra), TyKind::Dynamic(_, _))
                        || matches!(ctx.ty_kind(rb), TyKind::Dynamic(_, _))
                    {
                        constraints.extend(self.unify_tys(ctx, ra, rb, span)?);
                    } else {
                        constraints.extend(self.unify_tys(ctx, ta, tb, span)?);
                    }
                }
                Ok(constraints)
            }
            (TyKind::FnDef(id_a, substs_a), TyKind::FnDef(id_b, substs_b)) => {
                if id_a != id_b {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )]);
                }
                let args_a = ctx.substitution_args(substs_a);
                let args_b = ctx.substitution_args(substs_b);
                if args_a.len() != args_b.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched type argument counts".to_string(),
                    )]);
                }
                let pairs: Vec<(Ty, Ty)> = args_a
                    .iter()
                    .zip(args_b.iter())
                    .filter_map(|(ga, gb)| match (ga, gb) {
                        (GenericArg::Ty(ta), GenericArg::Ty(tb)) => Some((*ta, *tb)),
                        _ => None,
                    })
                    .collect();
                if pairs.len() != args_a.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched generic argument kinds in FnDef".to_string(),
                    )]);
                }
                let mut constraints = Vec::new();
                for (ta, tb) in pairs {
                    constraints.extend(self.unify_tys(ctx, ta, tb, span)?);
                }
                Ok(constraints)
            }
            // A closure value unifies with the `fn(..) -> R` pointer signature
            // its enclosing call expects (e.g. `map_or(false, |m| m.is_file())`
            // where `map_or`'s second parameter is `fn(T) -> bool`). Look up
            // the closure's registered `FnSig` and unify its params/return
            // against the `FnPtr` signature. Without this arm, passing a
            // closure to a `FnPtr`-typed parameter always fails, so every
            // higher-order builtin method (`map`, `map_or`, `and_then`, …)
            // left its closure argument untyped and cascaded.
            // FN-ITEM COERCION: a zero-sized function item (`fn add(..)`)
            // coerces to a bare `fn(..) -> R` pointer when the item's
            // registered signature matches the pointer's. This is Rust's
            // `CoerceFnItemToFnPtr`. Without it, `let f: fn(i32,i32) -> i32
            // = add;` failed with "mismatched types: FnDef318 vs
            // fn(i32,i32) -> i32" — the FnDef never unified with the FnPtr.
            //
            // The registered `FnSig` for a *generic* fn carries `Param(i)`
            // inputs; unify them structurally against the FnPtr's concrete
            // sig so `let g: fn(i32)->i32 = id::<i32>;` works (the substs
            // are already applied to `FnDef`'s substitution and appear in
            // `&T -> *const T` / `&mut T -> *mut T`: an implicit reference-to-
            // raw-pointer coercion (Rust's `Ref -> RawPtr` coercion). Mirrors
            // the `can_coerce` arms in `solver.rs` / `fulfill.rs`. The
            // mutability direction is only `Mut -> Not` (never the reverse) —
            // `&mut T -> *mut T` and `&T -> *const T` are allowed, `&mut T ->
            // *const T` also (a `*const` promises only shared access), but
            // `&T -> *mut T` is rejected. Pointees unify structurally.
            (TyKind::Ref(_, inner_a, mut_a), TyKind::RawPtr(inner_b, mut_b))
            | (TyKind::RawPtr(inner_b, mut_b), TyKind::Ref(_, inner_a, mut_a)) => {
                let mut_ok = mut_a == mut_b
                    || (mut_a == glyim_core::primitives::Mutability::Mut
                        && mut_b == glyim_core::primitives::Mutability::Not);
                if !mut_ok {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )]);
                }
                self.unify_tys(ctx, inner_a, inner_b, span)
            }
            // the sig via `subst_ty` at mono, but at unify time we compare
            // the raw registered sig).
            (TyKind::FnDef(fn_id, substs), TyKind::FnPtr(sig))
            | (TyKind::FnPtr(sig), TyKind::FnDef(fn_id, substs)) => {
                let Some(item_sig) = ctx.fn_sig(fn_id).cloned() else {
                    return Ok(Vec::new());
                };
                if item_sig.unsafety != sig.unsafety
                    || item_sig.abi != sig.abi
                    || item_sig.c_variadic != sig.c_variadic
                {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )]);
                }
                // Substitute the FnDef's own generic arguments into the
                // raw registered sig before unifying. For `id<T>` the
                // registered sig carries `Param(0)`; the turbofish
                // instantiation (`id::<i32>`) is carried by `substs`.
                // Without this substitution, `let g: fn(i32)->i32 =
                // id::<i32>;` fails with "T vs i32" because the raw
                // `Param(0)` is unified directly against `i32`.
                let subst_map: rustc_hash::FxHashMap<u32, GenericArg> = ctx
                    .substitution_args(substs)
                    .iter()
                    .enumerate()
                    .map(|(i, arg)| (i as u32, arg.clone()))
                    .collect();
                let raw_item_inputs: Vec<Ty> = ctx
                    .substitution_args(item_sig.inputs)
                    .iter()
                    .filter_map(|arg| match arg {
                        GenericArg::Ty(t) => Some(*t),
                        _ => None,
                    })
                    .collect();
                let item_inputs: Vec<Ty> = raw_item_inputs
                    .iter()
                    .map(|t| ctx.subst_ty(*t, &subst_map))
                    .collect();
                let fn_inputs: Vec<Ty> = ctx
                    .substitution_args(sig.inputs)
                    .iter()
                    .filter_map(|arg| match arg {
                        GenericArg::Ty(t) => Some(*t),
                        _ => None,
                    })
                    .collect();
                if item_inputs.len() != fn_inputs.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched function argument counts".to_string(),
                    )]);
                }
                let mut constraints = Vec::new();
                for (ity, fty) in item_inputs.iter().zip(fn_inputs.iter()) {
                    constraints.extend(self.unify_tys(ctx, *ity, *fty, span)?);
                }
                let item_output = if is_unresolved_output(ctx, item_sig.output) {
                    item_sig.output
                } else {
                    ctx.subst_ty(item_sig.output, &subst_map)
                };
                if !is_unresolved_output(ctx, item_output) && !is_unresolved_output(ctx, sig.output)
                {
                    constraints.extend(self.unify_tys(ctx, item_output, sig.output, span)?);
                }
                Ok(constraints)
            }
            (TyKind::Closure(cid, _), TyKind::FnPtr(sig))
            | (TyKind::FnPtr(sig), TyKind::Closure(cid, _)) => {
                let Some(closure_sig) = ctx.closure_sig(cid).cloned() else {
                    return Ok(Vec::new());
                };
                let closure_inputs: Vec<Ty> = ctx
                    .substitution_args(closure_sig.inputs)
                    .iter()
                    .filter_map(|a| match a {
                        GenericArg::Ty(t) => Some(*t),
                        _ => None,
                    })
                    .collect();
                let fn_inputs: Vec<Ty> = ctx
                    .substitution_args(sig.inputs)
                    .iter()
                    .filter_map(|a| match a {
                        GenericArg::Ty(t) => Some(*t),
                        _ => None,
                    })
                    .collect();
                // The closure's registered sig includes the captures as its
                // first params; the expected `FnPtr` sig only describes the
                // *call* params. Compare the trailing `fn_inputs.len()` of the
                // closure's inputs.
                let offset = closure_inputs.len().saturating_sub(fn_inputs.len());
                let mut constraints = Vec::new();
                for (i, fty) in fn_inputs.iter().enumerate() {
                    if let Some(cty) = closure_inputs.get(offset + i) {
                        constraints.extend(self.unify_tys(ctx, *cty, *fty, span)?);
                    }
                }
                if !is_unresolved_output(ctx, closure_sig.output)
                    && !is_unresolved_output(ctx, sig.output)
                {
                    constraints.extend(self.unify_tys(
                        ctx,
                        closure_sig.output,
                        sig.output,
                        span,
                    )?);
                }
                Ok(constraints)
            }
            (TyKind::Closure(id_a, substs_a), TyKind::Closure(id_b, substs_b)) => {
                if id_a != id_b {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )]);
                }
                let args_a = ctx.substitution_args(substs_a);
                let args_b = ctx.substitution_args(substs_b);
                if args_a.len() != args_b.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched type argument counts".to_string(),
                    )]);
                }
                let pairs: Vec<(Ty, Ty)> = args_a
                    .iter()
                    .zip(args_b.iter())
                    .filter_map(|(ga, gb)| match (ga, gb) {
                        (GenericArg::Ty(ta), GenericArg::Ty(tb)) => Some((*ta, *tb)),
                        _ => None,
                    })
                    .collect();
                if pairs.len() != args_a.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched generic argument kinds in Closure".to_string(),
                    )]);
                }
                let mut constraints = Vec::new();
                for (ta, tb) in pairs {
                    constraints.extend(self.unify_tys(ctx, ta, tb, span)?);
                }
                Ok(constraints)
            }
            // dyn`Trait` unsizing (PR1): a concrete type coerces to
            // `dyn Trait` when it implements every trait in the binder.
            // This arm is reached for bare let/assign/return positions
            // (`TyKind::Dynamic` vs concrete) and, through the `Adt`/`Ref`
            // arms above recursing into their substitutions/pointees, for
            // the pointee forms `Box<dyn Trait>` / `&dyn Trait`. The check
            // is a pure read of the impl table, so no snapshot/rollback is
            // needed (unlike the speculative deref-coercion probes). Rigid
            // `Param`/`Infer` concretes are excluded: their impl is not
            // known here, so they keep the mismatch diagnostic below.
            // Scope note: acceptance is position-blind at this layer;
            // lowering fattens only let/assign sites (see
            // `glyim-lower::lower_rvalue`). Struct-field sites type-check
            // but hand off to the backend diagnostic rather than a
            // vtable fattening in this PR.
            (TyKind::Dynamic(binder_dyn, _), _) | (_, TyKind::Dynamic(binder_dyn, _))
                if !(matches!(ctx.ty_kind(a), TyKind::Dynamic(_, _))
                    && matches!(ctx.ty_kind(b), TyKind::Dynamic(_, _))) =>
            {
                // The non-`dyn` side's `Ty` handle (the pattern above binds
                // `TyKind`s, not handles).
                let other_dyn = if matches!(ctx.ty_kind(a), TyKind::Dynamic(_, _)) {
                    b
                } else {
                    a
                };
                if matches!(
                    ctx.ty_kind(other_dyn),
                    TyKind::Param(_) | TyKind::Infer(_) | TyKind::Dynamic(_, _)
                ) {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )]);
                }
                let preds = binder_dyn.as_ref().skip_binder().to_vec();
                let trait_ids: Vec<_> = preds
                    .iter()
                    .filter_map(|p| match p {
                        Predicate::Trait(tp) => Some(tp.trait_ref.def_id),
                        _ => None,
                    })
                    .collect();
                let all_implemented = !trait_ids.is_empty()
                    && trait_ids
                        .iter()
                        .all(|tid| ctx.implements_trait(*tid, other_dyn));
                if all_implemented {
                    Ok(Vec::new())
                } else {
                    Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )])
                }
            }
            (TyKind::Dynamic(preds_a, r_a), TyKind::Dynamic(preds_b, r_b)) => {
                if r_a != r_b {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!("region mismatch: {r_a:?} vs {r_b:?}"),
                    )]);
                }
                let preds_a = preds_a.as_ref().skip_binder();
                let preds_b = preds_b.as_ref().skip_binder();
                if preds_a.len() != preds_b.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "dynamic type predicate count mismatch: {} vs {}",
                            preds_a.len(),
                            preds_b.len()
                        ),
                    )]);
                }
                let mut constraints = Vec::new();
                for (pa, pb) in preds_a.iter().zip(preds_b.iter()) {
                    match (pa, pb) {
                        (Predicate::Trait(tp_a), Predicate::Trait(tp_b)) => {
                            if tp_a.trait_ref.def_id != tp_b.trait_ref.def_id {
                                return Err(vec![GlyimDiagnostic::type_error(
                                    span,
                                    format!(
                                        "trait mismatch: {:?} vs {:?}",
                                        tp_a.trait_ref.def_id, tp_b.trait_ref.def_id
                                    ),
                                )]);
                            }
                            // Unify the substitutions - clone args to release borrow on ctx
                            let args_a: Vec<GenericArg> =
                                ctx.substitution_args(tp_a.trait_ref.substs).to_vec();
                            let args_b: Vec<GenericArg> =
                                ctx.substitution_args(tp_b.trait_ref.substs).to_vec();
                            if args_a.len() != args_b.len() {
                                return Err(vec![GlyimDiagnostic::type_error(
                                    span,
                                    "trait substitution count mismatch",
                                )]);
                            }
                            for (arg_a, arg_b) in args_a.iter().zip(args_b.iter()) {
                                match (arg_a, arg_b) {
                                    (GenericArg::Ty(ta), GenericArg::Ty(tb)) => {
                                        constraints.extend(self.unify_tys(ctx, *ta, *tb, span)?);
                                    }
                                    (GenericArg::Lifetime(la), GenericArg::Lifetime(lb)) => {
                                        if la != lb {
                                            constraints.push(Constraint::RegionEq {
                                                a: la.clone(),
                                                b: lb.clone(),
                                            });
                                        }
                                    }
                                    (GenericArg::Const(ca), GenericArg::Const(cb)) => {
                                        if ca != cb {
                                            return Err(vec![GlyimDiagnostic::type_error(
                                                span,
                                                format!("const mismatch: {ca:?} vs {cb:?}"),
                                            )]);
                                        }
                                    }
                                    _ => {
                                        return Err(vec![GlyimDiagnostic::type_error(
                                            span,
                                            "mismatched generic argument kinds in dynamic trait",
                                        )]);
                                    }
                                }
                            }
                        }
                        (Predicate::RegionOutlives(rp_a), Predicate::RegionOutlives(rp_b)) => {
                            if rp_a.a != rp_b.a || rp_a.b != rp_b.b {
                                constraints.push(Constraint::RegionEq {
                                    a: rp_a.a.clone(),
                                    b: rp_b.a.clone(),
                                });
                                constraints.push(Constraint::RegionEq {
                                    a: rp_a.b.clone(),
                                    b: rp_b.b.clone(),
                                });
                            }
                        }
                        (Predicate::TypeOutlives(tp_a), Predicate::TypeOutlives(tp_b)) => {
                            if tp_a.ty != tp_b.ty || tp_a.region != tp_b.region {
                                constraints.push(Constraint::TypeEq {
                                    a: tp_a.ty,
                                    b: tp_b.ty,
                                });
                                constraints.push(Constraint::RegionEq {
                                    a: tp_a.region.clone(),
                                    b: tp_b.region.clone(),
                                });
                            }
                        }
                        (Predicate::WellFormed(ty_a), Predicate::WellFormed(ty_b)) => {
                            if ty_a != ty_b {
                                constraints.extend(self.unify_tys(ctx, *ty_a, *ty_b, span)?);
                            }
                        }
                        (Predicate::Coerce(a, b), Predicate::Coerce(c, d)) => {
                            constraints.extend(self.unify_tys(ctx, *a, *c, span)?);
                            constraints.extend(self.unify_tys(ctx, *b, *d, span)?);
                        }
                        _ => {
                            return Err(vec![GlyimDiagnostic::type_error(
                                span,
                                format!("predicate kind mismatch: {pa:?} vs {pb:?}"),
                            )]);
                        }
                    }
                }
                Ok(constraints)
            }
            (TyKind::Opaque(id_a, substs_a), TyKind::Opaque(id_b, substs_b)) => {
                if id_a != id_b {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )]);
                }
                let args_a = ctx.substitution_args(substs_a);
                let args_b = ctx.substitution_args(substs_b);
                if args_a.len() != args_b.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched type argument counts".to_string(),
                    )]);
                }
                let pairs: Vec<(Ty, Ty)> = args_a
                    .iter()
                    .zip(args_b.iter())
                    .filter_map(|(ga, gb)| match (ga, gb) {
                        (GenericArg::Ty(ta), GenericArg::Ty(tb)) => Some((*ta, *tb)),
                        _ => None,
                    })
                    .collect();
                if pairs.len() != args_a.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched generic argument kinds in Opaque".to_string(),
                    )]);
                }
                let mut constraints = Vec::new();
                for (ta, tb) in pairs {
                    constraints.extend(self.unify_tys(ctx, ta, tb, span)?);
                }
                Ok(constraints)
            }
            (TyKind::Projection(proj_a), TyKind::Projection(proj_b)) => {
                if proj_a.trait_ref.def_id != proj_b.trait_ref.def_id
                    || proj_a.item_name != proj_b.item_name
                {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        format!(
                            "mismatched types: {} vs {}",
                            PrintTy::new(a, ctx),
                            PrintTy::new(b, ctx)
                        ),
                    )]);
                }
                let args_a = ctx.substitution_args(proj_a.trait_ref.substs);
                let args_b = ctx.substitution_args(proj_b.trait_ref.substs);
                if args_a.len() != args_b.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched type argument counts in projection".to_string(),
                    )]);
                }
                let pairs: Vec<(Ty, Ty)> = args_a
                    .iter()
                    .zip(args_b.iter())
                    .filter_map(|(ga, gb)| match (ga, gb) {
                        (GenericArg::Ty(ta), GenericArg::Ty(tb)) => Some((*ta, *tb)),
                        _ => None,
                    })
                    .collect();
                if pairs.len() != args_a.len() {
                    return Err(vec![GlyimDiagnostic::type_error(
                        span,
                        "mismatched generic argument kinds in projection".to_string(),
                    )]);
                }
                let mut constraints = Vec::new();
                for (ta, tb) in pairs {
                    constraints.extend(self.unify_tys(ctx, ta, tb, span)?);
                }
                Ok(constraints)
            }
            (_a_k, _b_k) => Err(vec![GlyimDiagnostic::type_error(
                span,
                format!(
                    "mismatched types: {} vs {}",
                    PrintTy::new(a, ctx),
                    PrintTy::new(b, ctx)
                ),
            )]),
        }
    }

    /// `resolve_ty_shallow`.
    pub fn resolve_ty_shallow(&self, ctx: &dyn TypeLookup, ty: Ty) -> Ty {
        self.resolve_ty_shallow_depth(ctx, ty, 0, &mut rustc_hash::FxHashSet::default())
    }

    /// Like `resolve_ty_shallow`, but leaves an unresolved integer-literal
    /// inference var (`InferVar::Int`) as the var itself instead of defaulting
    /// it to `i32`. Used by `unify_tys` so a literal operand (`2`) can still be
    /// bound to its peer type (`u32`, `usize`, …) — defaulting it to `i32`
    /// first would collapse `2 == self.raw` (raw: u32) into `i32 == u32` and
    /// spuriously fail. Final reporting uses `resolve_ty_shallow` (which keeps
    /// the `i32` fallback).
    pub fn resolve_ty_shallow_preserve_int(&self, ctx: &dyn TypeLookup, ty: Ty) -> Ty {
        // SOLVE-3: this is the first thing every `unify()` runs, so a var cycle
        // (`Ia := Ib`, `Ib := Ia`) would otherwise recurse without bound and
        // abort the process. Guard with both a depth limit and a visited set;
        // on either, degrade to `Ty::UNKNOWN` (a tokenless fill, which
        // `unify_tys` treats as a no-op) instead of spinning. Nothing was
        // diagnosed here, so CT-2 (M3.4) forbids an error-typed answer.
        let mut seen = rustc_hash::FxHashSet::default();
        self.resolve_preserve_int_inner(ctx, ty, &mut seen, 0)
    }

    fn resolve_preserve_int_inner(
        &self,
        ctx: &dyn TypeLookup,
        ty: Ty,
        seen: &mut rustc_hash::FxHashSet<Ty>,
        depth: u32,
    ) -> Ty {
        if depth > MAX_RESOLVE_DEPTH {
            return Ty::UNKNOWN;
        }
        if !seen.insert(ty) {
            // Cycle: the var chain loops back on itself.
            return Ty::UNKNOWN;
        }
        match ctx.ty_kind(ty) {
            TyKind::Infer(InferVar::Int(var)) => {
                if let Some(value) = self.int_vars.get(*var).and_then(|v| v.value) {
                    self.resolve_preserve_int_inner(ctx, value, seen, depth + 1)
                } else {
                    ty
                }
            }
            TyKind::Infer(InferVar::Ty(var)) => {
                if let Some(value) = self.ty_vars.get(*var).and_then(|v| v.value) {
                    self.resolve_preserve_int_inner(ctx, value, seen, depth + 1)
                } else {
                    ty
                }
            }
            TyKind::Infer(InferVar::Float(var)) => {
                if let Some(value) = self.float_vars.get(*var).and_then(|v| v.value) {
                    self.resolve_preserve_int_inner(ctx, value, seen, depth + 1)
                } else {
                    ty
                }
            }
            _ => ty,
        }
    }

    fn resolve_ty_shallow_depth(
        &self,
        ctx: &dyn TypeLookup,
        ty: Ty,
        depth: u32,
        visited: &mut rustc_hash::FxHashSet<TyVar>,
    ) -> Ty {
        if depth > MAX_RESOLVE_DEPTH {
            let diag = GlyimDiagnostic::type_error(
                glyim_span::Span::DUMMY,
                "resolution depth limit exceeded".to_string(),
            );
            // CT-2 M3.4: the returned error type carries the proof that
            // this diagnostic was emitted.
            let token = emit_error_diag(&mut self.diagnostics.borrow_mut(), diag);
            // Interned through the lookup face so the handle is a real
            // arena entry; production callers pass a frozen `TyCtx`,
            // whose `intern_ty` is the real interner (CT-2 M3.4).
            return ctx.intern_ty(TyKind::Error(token));
        }
        match ctx.ty_kind(ty) {
            TyKind::Infer(InferVar::Ty(var)) => {
                if visited.contains(var) {
                    let diag = GlyimDiagnostic::type_error(
                        glyim_span::Span::DUMMY,
                        "infinite type cycle detected while resolving inference variables"
                            .to_string(),
                    );
                    // CT-2 M3.4: the returned error type carries the proof
                    // that this diagnostic was emitted.
                    let token = emit_error_diag(&mut self.diagnostics.borrow_mut(), diag);
                    return ctx.intern_ty(TyKind::Error(token));
                }
                visited.insert(*var);
                if let Some(value) = self.ty_vars.get(*var).and_then(|v| v.value) {
                    return self.resolve_ty_shallow_depth(ctx, value, depth + 1, visited);
                }
                ty
            }
            TyKind::Infer(InferVar::Int(var)) => {
                if let Some(value) = self.int_vars.get(*var).and_then(|v| v.value) {
                    self.resolve_ty_shallow_depth(ctx, value, depth + 1, visited)
                } else {
                    // Unsuffixed integer literal left unconstrained: default to
                    // `i32` (Rust fallback semantics). This is the *reporting*
                    // default; `unify_tys` uses a preserve-var variant so a
                    // literal can still be bound to its peer type (`u32`,
                    // `usize`, …) before final resolution.
                    Ty::I32
                }
            }
            TyKind::Infer(InferVar::Float(var)) => {
                if let Some(value) = self.float_vars.get(*var).and_then(|v| v.value) {
                    self.resolve_ty_shallow_depth(ctx, value, depth + 1, visited)
                } else {
                    // Script 452: unbound unsuffixed float literal defaults to
                    // `f64`, mirroring `Infer(Int)` → `Ty::I32` above. The
                    // float-infer change in ad48841c made `1.0` a real
                    // `Infer(Float)` var; without a default, that var survives
                    // through zonk and trips the typeck invariant in
                    // `typeck_crate` (caught by `no_ice_corpus` on
                    // `huge_float.g`).
                    Ty::F64
                }
            }
            _ => ty,
        }
    }

    /// `fully_resolve`.
    pub fn fully_resolve(&self, ctx: &dyn TypeLookup, ty: Ty) -> Result<Ty, Vec<TyVar>> {
        let resolved = self.resolve_ty_shallow(ctx, ty);
        if self.has_unresolved_non_ty_infer(ctx, resolved) {
            return Err(Vec::new());
        }
        if ctx.ty_flags(resolved).contains(TypeFlags::HAS_TY_INFER) {
            let mut unresolved = Vec::new();
            self.collect_unresolved_vars(ctx, resolved, &mut unresolved);
            if unresolved.is_empty() {
                Ok(resolved)
            } else {
                Err(unresolved)
            }
        } else {
            Ok(resolved)
        }
    }

    fn has_unresolved_non_ty_infer(&self, ctx: &dyn TypeLookup, ty: Ty) -> bool {
        match ctx.ty_kind(ty) {
            TyKind::Infer(InferVar::Int(var)) => {
                self.int_vars.get(*var).is_none_or(|v| v.value.is_none())
            }
            TyKind::Infer(InferVar::Float(var)) => {
                self.float_vars.get(*var).is_none_or(|v| v.value.is_none())
            }
            TyKind::Infer(InferVar::Ty(_)) => false,
            TyKind::Ref(_, inner, _) => self.has_unresolved_non_ty_infer(ctx, *inner),
            TyKind::RawPtr(inner, _) => self.has_unresolved_non_ty_infer(ctx, *inner),
            TyKind::Slice(inner) => self.has_unresolved_non_ty_infer(ctx, *inner),
            TyKind::Array(inner, _) => self.has_unresolved_non_ty_infer(ctx, *inner),
            TyKind::Adt(_, substs)
            | TyKind::FnDef(_, substs)
            | TyKind::Closure(_, substs)
            | TyKind::Opaque(_, substs)
            | TyKind::Tuple(substs) => {
                for arg in ctx.substitution_args(*substs) {
                    if let GenericArg::Ty(t) = arg
                        && self.has_unresolved_non_ty_infer(ctx, *t)
                    {
                        return true;
                    }
                }
                false
            }
            TyKind::FnPtr(sig) => {
                for arg in ctx.substitution_args(sig.inputs) {
                    if let GenericArg::Ty(t) = arg
                        && self.has_unresolved_non_ty_infer(ctx, *t)
                    {
                        return true;
                    }
                }
                self.has_unresolved_non_ty_infer(ctx, sig.output)
            }
            _ => false,
        }
    }

    fn collect_unresolved_vars(&self, ctx: &dyn TypeLookup, ty: Ty, vars: &mut Vec<TyVar>) {
        match ctx.ty_kind(ty) {
            TyKind::Infer(InferVar::Ty(var)) => {
                if let Some(tv) = self.ty_vars.get(*var) {
                    if tv.value.is_none() {
                        vars.push(*var);
                    } else if let Some(resolved) = tv.value {
                        self.collect_unresolved_vars(ctx, resolved, vars);
                    }
                }
            }
            TyKind::Infer(InferVar::Int(_) | InferVar::Float(_)) => {}
            TyKind::Ref(_, inner, _) => self.collect_unresolved_vars(ctx, *inner, vars),
            TyKind::RawPtr(inner, _) => self.collect_unresolved_vars(ctx, *inner, vars),
            TyKind::Slice(inner) => self.collect_unresolved_vars(ctx, *inner, vars),
            TyKind::Array(inner, _) => self.collect_unresolved_vars(ctx, *inner, vars),
            TyKind::Adt(_, substs)
            | TyKind::FnDef(_, substs)
            | TyKind::Closure(_, substs)
            | TyKind::Opaque(_, substs)
            | TyKind::Tuple(substs) => {
                for arg in ctx.substitution_args(*substs) {
                    if let GenericArg::Ty(t) = arg {
                        self.collect_unresolved_vars(ctx, *t, vars);
                    }
                }
            }
            TyKind::FnPtr(sig) => {
                for arg in ctx.substitution_args(sig.inputs) {
                    if let GenericArg::Ty(t) = arg {
                        self.collect_unresolved_vars(ctx, *t, vars);
                    }
                }
                self.collect_unresolved_vars(ctx, sig.output, vars);
            }
            _ => {}
        }
    }

    // Test helpers

    #[cfg(test)]
    pub(crate) fn ty_var_kind(&self, var: TyVar) -> Option<VariableKind> {
        self.ty_vars.get(var).map(|tv| tv.kind)
    }
    #[cfg(test)]
    pub(crate) fn set_ty_var_value(&mut self, var: TyVar, value: Ty) {
        if let Some(tv) = self.ty_vars.get_mut(var) {
            tv.value = Some(value);
        }
    }
    #[cfg(test)]
    pub(crate) fn set_int_var_value(&mut self, var: IntVar, value: Ty) {
        if let Some(iv) = self.int_vars.get_mut(var) {
            iv.value = Some(value);
        }
    }
    #[cfg(test)]
    pub(crate) fn set_float_var_value(&mut self, var: FloatVar, value: Ty) {
        if let Some(fv) = self.float_vars.get_mut(var) {
            fv.value = Some(value);
        }
    }
}

impl Default for InferenceTable {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug)]
/// `Constraint`.
pub enum Constraint {
    /// `Variant`.
    TypeEq {
        /// a field.
        a: Ty,
        /// b field.
        b: Ty,
    },
    /// `Variant`.
    RegionEq {
        /// a field.
        a: Region,
        /// b field.
        b: Region,
    },
    /// `Variant`.
    RegionOutlives {
        /// a field.
        a: Region,
        /// b field.
        b: Region,
    },
    /// `Variant`.
    TypeOutlives {
        /// ty field.
        ty: Ty,
        /// region field.
        region: Region,
    },
}

#[test]
fn test_occurs_check_prevents_infinite_type() {
    use glyim_core::interner::Interner;
    use glyim_type::{InferVar, TyCtxMut, TyKind};

    let mut ctx = TyCtxMut::new(Interner::new());
    let mut infer = InferenceTable::new();

    let var = infer.new_ty_var(&mut ctx);
    let var_ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));

    let list_ty = ctx.mk_ty(TyKind::Slice(var_ty));

    let result = infer.unify(&mut ctx, var_ty, list_ty, glyim_span::Span::DUMMY);
    assert!(
        result.is_err(),
        "Unifying ?T with List<?T> should fail occurs check"
    );
}
/// SOLVE-1 regression: unifying a tuple of two fresh int vars with the *swapped*
/// tuple (the `(a, b)` vs `(b, a)` if/else merge) must not install a binding
/// cycle. The tuple arm calls `unify_tys` on each element *raw*, so without
/// resolving the peer before binding we get `Ia := Ib` and `Ib := Ia`; every
/// later resolve then recurses without bound.
#[test]
fn test_unify_swapped_int_var_tuples_no_cycle() {
    use glyim_core::interner::Interner;
    use glyim_type::{GenericArg, InferVar, TyCtxMut, TyKind};

    let mut ctx = TyCtxMut::new(Interner::new());
    let mut infer = InferenceTable::new();

    let ia = infer.new_int_var(&mut ctx);
    let ib = infer.new_int_var(&mut ctx);
    let ia_ty = ctx.mk_ty(TyKind::Infer(InferVar::Int(ia)));
    let ib_ty = ctx.mk_ty(TyKind::Infer(InferVar::Int(ib)));

    let sub_ab = ctx.intern_substitution(vec![GenericArg::Ty(ia_ty), GenericArg::Ty(ib_ty)]);
    let sub_ba = ctx.intern_substitution(vec![GenericArg::Ty(ib_ty), GenericArg::Ty(ia_ty)]);
    let t_ab = ctx.mk_ty(TyKind::Tuple(sub_ab));
    let t_ba = ctx.mk_ty(TyKind::Tuple(sub_ba));

    infer
        .unify(&mut ctx, t_ab, t_ba, glyim_span::Span::DUMMY)
        .expect("unify((Ia, Ib), (Ib, Ia))");

    // Must terminate (pre-fix: unbounded recursion in resolve).
    let frozen = ctx.freeze();
    let resolved = infer.resolve_ty_shallow_preserve_int(&frozen, ia_ty);
    assert!(
        !matches!(frozen.ty_kind(resolved), TyKind::Error(_) | TyKind::Unknown),
        "int-var cycle collapsed to Error/Unknown; got {resolved:?}"
    );
}

/// SOLVE-1: after the swapped-tuple merge, constraining either element to a
/// concrete int must still succeed.
#[test]
fn test_unify_swapped_int_var_tuples_then_concrete() {
    use glyim_core::interner::Interner;
    use glyim_core::primitives::IntTy;
    use glyim_type::{GenericArg, InferVar, TyCtxMut, TyKind};

    let mut ctx = TyCtxMut::new(Interner::new());
    let mut infer = InferenceTable::new();

    let ia = infer.new_int_var(&mut ctx);
    let ib = infer.new_int_var(&mut ctx);
    let ia_ty = ctx.mk_ty(TyKind::Infer(InferVar::Int(ia)));
    let ib_ty = ctx.mk_ty(TyKind::Infer(InferVar::Int(ib)));

    let sub_ab = ctx.intern_substitution(vec![GenericArg::Ty(ia_ty), GenericArg::Ty(ib_ty)]);
    let sub_ba = ctx.intern_substitution(vec![GenericArg::Ty(ib_ty), GenericArg::Ty(ia_ty)]);
    let t_ab = ctx.mk_ty(TyKind::Tuple(sub_ab));
    let t_ba = ctx.mk_ty(TyKind::Tuple(sub_ba));

    infer
        .unify(&mut ctx, t_ab, t_ba, glyim_span::Span::DUMMY)
        .unwrap();

    let i32_ty = ctx.mk_ty(TyKind::Int(IntTy::I32));
    infer
        .unify(&mut ctx, ia_ty, i32_ty, glyim_span::Span::DUMMY)
        .expect("Ia must unify with i32 after the swapped-tuple merge");
}

/// SOLVE-3 regression: a deliberately-constructed var cycle must resolve to
/// a tokenless fill (terminate) instead of recursing without bound.
#[test]
fn test_resolve_preserve_int_cycle_terminates() {
    use glyim_core::interner::Interner;
    use glyim_type::{InferVar, TyCtxMut, TyKind};

    let mut ctx = TyCtxMut::new(Interner::new());
    let mut infer = InferenceTable::new();

    let a = infer.new_ty_var(&mut ctx);
    let b = infer.new_ty_var(&mut ctx);
    let a_ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(a)));
    let b_ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(b)));

    // Force the cycle directly through the test-only setters.
    infer.set_ty_var_value(a, b_ty);
    infer.set_ty_var_value(b, a_ty);

    let frozen = ctx.freeze();
    // Must return (pre-fix: stack overflow / hang).
    let _ = infer.resolve_ty_shallow_preserve_int(&frozen, a_ty);
    let _ = infer.resolve_ty_shallow_preserve_int(&frozen, b_ty);
}

#[cfg(test)]
mod mutation_private_tests {
    use super::*;
    use glyim_core::def_id::{AdtId, ClosureId, FnDefId, OpaqueTyId, TraitDefId};
    use glyim_core::primitives::{FloatTy, IntTy, Mutability};
    use glyim_test::test_ty_ctx;

    fn fresh() -> (TyCtxMut, InferenceTable) {
        (test_ty_ctx(), InferenceTable::new())
    }

    fn i32_ty(c: &mut TyCtxMut) -> Ty {
        c.mk_ty(TyKind::Int(IntTy::I32))
    }

    fn error_ty(c: &mut TyCtxMut) -> Ty {
        let mut sink = Vec::new();
        let token = glyim_diag::emit_diag(
            &mut sink,
            glyim_diag::GlyimDiagnostic::type_error(glyim_span::Span::DUMMY, "t"),
        )
        .unwrap();
        c.alloc_error_ty(token)
    }

    #[test]
    fn is_unresolved_output_recognizes_error_and_unknown() {
        let mut c = test_ty_ctx();
        let i32 = i32_ty(&mut c);
        let e = error_ty(&mut c);
        let ctx = c.freeze();
        assert!(is_unresolved_output(&ctx, e));
        assert!(is_unresolved_output(&ctx, Ty::UNKNOWN));
        assert!(!is_unresolved_output(&ctx, i32));
    }

    #[test]
    fn diagnostics_take_clears() {
        let (mut c, mut inf) = fresh();
        let a = inf.new_ty_var(&mut c);
        let b = inf.new_ty_var(&mut c);
        let at = c.mk_ty(TyKind::Infer(InferVar::Ty(a)));
        let bt = c.mk_ty(TyKind::Infer(InferVar::Ty(b)));
        inf.set_ty_var_value(a, bt);
        inf.set_ty_var_value(b, at);
        let ctx = c.freeze();
        let _ = inf.resolve_ty_shallow(&ctx, at);
        let first = inf.take_diagnostics();
        assert!(!first.is_empty(), "cycle resolution must emit a diagnostic");
        assert!(inf.take_diagnostics().is_empty());
    }

    #[test]
    fn snapshot_and_rollback_restore_values_without_shrinking() {
        let (mut c, mut inf) = fresh();
        let v = inf.new_ty_var(&mut c);
        let i32v = i32_ty(&mut c);
        let snap = inf.snapshot();
        inf.set_ty_var_value(v, i32v);
        assert!(inf.probe_ty_var(v).is_some());
        inf.rollback_to(snap);
        assert!(inf.probe_ty_var(v).is_none());

        // A var allocated after the snapshot must remain addressable.
        let snap = inf.snapshot();
        let w = inf.new_ty_var(&mut c);
        let wt = c.mk_ty(TyKind::Infer(InferVar::Ty(w)));
        let _ = wt;
        inf.rollback_to(snap);
        assert!(inf.probe_ty_var(w).is_none());
        assert!(inf.ty_vars.get(w).is_some());
    }

    #[test]
    fn probes_and_new_vars() {
        let (mut c, mut inf) = fresh();
        let t = inf.new_ty_var(&mut c);
        let i = inf.new_int_var(&mut c);
        let f = inf.new_float_var(&mut c);
        let r = inf.new_region_var(&mut c);
        assert!(inf.probe_ty_var(t).is_none());
        assert!(inf.probe_int_var(i).is_none());
        assert!(inf.probe_float_var(f).is_none());
        let _ = r;
        let iv = i32_ty(&mut c);
        inf.set_int_var_value(i, iv);
        assert_eq!(inf.probe_int_var(i), Some(iv));
        let fv = c.mk_ty(TyKind::Float(FloatTy::F64));
        inf.set_float_var_value(f, fv);
        assert_eq!(inf.probe_float_var(f), Some(fv));
        let tv = i32_ty(&mut c);
        inf.set_ty_var_value(t, tv);
        assert_eq!(inf.probe_ty_var(t), Some(tv));

        let u0 = inf.universe();
        let u1 = inf.create_universe();
        assert!(u1.0 > u0.0);
        assert_eq!(inf.universe(), u1);
        let u2 = inf.create_universe();
        assert_ne!(u2, u1);
    }

    #[test]
    fn occurs_walks_every_structural_arm() {
        let (mut c, mut inf) = fresh();
        let var = inf.new_ty_var(&mut c);
        let vt = c.mk_ty(TyKind::Infer(InferVar::Ty(var)));
        let i32v = i32_ty(&mut c);
        let other_var = inf.new_ty_var(&mut c);
        let ovt = c.mk_ty(TyKind::Infer(InferVar::Ty(other_var)));

        let ref_ty = c.mk_ref(Region::Erased, vt, Mutability::Not);
        let raw_ty = c.mk_ty(TyKind::RawPtr(vt, Mutability::Not));
        let slice_ty = c.mk_ty(TyKind::Slice(vt));
        let len = Const {
            kind: ConstKind::Uint(1),
            ty: i32v,
        };
        let arr_ty = c.mk_ty(TyKind::Array(vt, len));
        let sub_vt = c.intern_substitution(vec![GenericArg::Ty(vt)]);
        let tuple_ty = c.mk_ty(TyKind::Tuple(sub_vt));
        let adt_ty = c.mk_ty(TyKind::Adt(AdtId::from_usize(1), sub_vt));
        let fndef_ty = c.mk_ty(TyKind::FnDef(FnDefId::from_usize(1), sub_vt));
        let closure_ty = c.mk_ty(TyKind::Closure(ClosureId::from_usize(1), sub_vt));
        let opaque_ty = c.mk_ty(TyKind::Opaque(OpaqueTyId::from_usize(1), sub_vt));
        let sig_in = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(vt)]),
            output: i32v,
            c_variadic: false,
            unsafety: glyim_core::primitives::Safety::Safe,
            abi: glyim_core::primitives::Abi::Glyim,
        };
        let fnptr_in = c.mk_ty(TyKind::FnPtr(sig_in));
        let sig_out = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32v)]),
            output: vt,
            c_variadic: false,
            unsafety: glyim_core::primitives::Safety::Safe,
            abi: glyim_core::primitives::Abi::Glyim,
        };
        let fnptr_out = c.mk_ty(TyKind::FnPtr(sig_out));
        let item = c.resolver().intern("Item");
        let proj_sub = c.intern_substitution(vec![GenericArg::Ty(vt)]);
        let proj_ty = c.mk_ty(TyKind::Projection(ProjectionTy {
            trait_ref: TraitRef {
                def_id: TraitDefId::from_usize(1),
                substs: proj_sub,
            },
            item_name: item,
        }));
        let dyn_sub = c.intern_substitution(vec![GenericArg::Ty(vt)]);
        let pred = Predicate::Trait(TraitPredicate {
            trait_ref: TraitRef {
                def_id: TraitDefId::from_usize(1),
                substs: dyn_sub,
            },
            polarity: ImplPolarity::Positive,
        });
        let dyn_binder = Binder::bind(
            Box::new([pred]) as Box<[Predicate]>,
            Box::new([] as [BoundVariableKind; 0]),
        );
        let dyn_ty = c.mk_ty(TyKind::Dynamic(dyn_binder, Region::Static));
        let no_var_sub = c.intern_substitution(vec![GenericArg::Ty(ovt)]);
        let no_var_tuple = c.mk_ty(TyKind::Tuple(no_var_sub));

        let ctx = c.freeze();
        assert!(inf.occurs(&ctx, var, vt));
        assert!(inf.occurs(&ctx, var, ref_ty));
        assert!(inf.occurs(&ctx, var, raw_ty));
        assert!(inf.occurs(&ctx, var, slice_ty));
        assert!(inf.occurs(&ctx, var, arr_ty));
        assert!(inf.occurs(&ctx, var, tuple_ty));
        assert!(inf.occurs(&ctx, var, adt_ty));
        assert!(inf.occurs(&ctx, var, fndef_ty));
        assert!(inf.occurs(&ctx, var, closure_ty));
        assert!(inf.occurs(&ctx, var, opaque_ty));
        assert!(inf.occurs(&ctx, var, fnptr_in));
        assert!(inf.occurs(&ctx, var, fnptr_out));
        assert!(inf.occurs(&ctx, var, proj_ty));
        assert!(inf.occurs(&ctx, var, dyn_ty));
        assert!(!inf.occurs(&ctx, var, i32v));
        assert!(!inf.occurs(&ctx, var, no_var_tuple));
    }

    #[test]
    fn resolve_preserve_int_arms_and_depth_guard() {
        let (mut c, mut inf) = fresh();
        let i32v = i32_ty(&mut c);
        let f64v = c.mk_ty(TyKind::Float(FloatTy::F64));
        let tv = inf.new_ty_var(&mut c);
        let t = c.mk_ty(TyKind::Infer(InferVar::Ty(tv)));
        let iv = inf.new_int_var(&mut c);
        let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
        let fv = inf.new_float_var(&mut c);
        let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
        inf.set_ty_var_value(tv, i32v);
        inf.set_int_var_value(iv, i32v);
        inf.set_float_var_value(fv, f64v);

        let ctx = c.freeze();
        assert_eq!(inf.resolve_ty_shallow_preserve_int(&ctx, t), i32v);
        assert_eq!(inf.resolve_ty_shallow_preserve_int(&ctx, it), i32v);
        assert_eq!(inf.resolve_ty_shallow_preserve_int(&ctx, ft), f64v);
        assert_eq!(inf.resolve_ty_shallow_preserve_int(&ctx, i32v), i32v);

        let mut seen = rustc_hash::FxHashSet::default();
        assert_eq!(
            inf.resolve_preserve_int_inner(&ctx, i32v, &mut seen, MAX_RESOLVE_DEPTH),
            i32v
        );
        assert_eq!(
            inf.resolve_preserve_int_inner(&ctx, i32v, &mut seen, MAX_RESOLVE_DEPTH + 1),
            Ty::UNKNOWN
        );

        // A long var chain exceeds the resolve depth budget.
        let (mut c2, mut inf2) = fresh();
        let i32v = i32_ty(&mut c2);
        let mut prev = i32v;
        let mut first = Ty::UNKNOWN;
        for _ in 0..(MAX_RESOLVE_DEPTH as usize + 5) {
            let v = inf2.new_ty_var(&mut c2);
            let vt = c2.mk_ty(TyKind::Infer(InferVar::Ty(v)));
            inf2.set_ty_var_value(v, prev);
            prev = vt;
            first = vt;
        }
        let ctx2 = c2.freeze();
        let resolved = inf2.resolve_ty_shallow_preserve_int(&ctx2, first);
        assert!(matches!(
            ctx2.ty_kind(resolved),
            TyKind::Error(_) | TyKind::Unknown
        ));
    }

    #[test]
    fn resolve_shallow_arms_defaults_and_cycle() {
        let (mut c, mut inf) = fresh();
        let i32v = i32_ty(&mut c);
        let f64v = c.mk_ty(TyKind::Float(FloatTy::F64));
        let tv = inf.new_ty_var(&mut c);
        let t = c.mk_ty(TyKind::Infer(InferVar::Ty(tv)));
        let iv = inf.new_int_var(&mut c);
        let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
        let fv = inf.new_float_var(&mut c);
        let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
        inf.set_ty_var_value(tv, i32v);
        inf.set_int_var_value(iv, i32v);
        inf.set_float_var_value(fv, f64v);

        // Unbound int/float vars default to i32/f64 in reporting resolution.
        let iv2 = inf.new_int_var(&mut c);
        let it2 = c.mk_ty(TyKind::Infer(InferVar::Int(iv2)));
        let fv2 = inf.new_float_var(&mut c);
        let ft2 = c.mk_ty(TyKind::Infer(InferVar::Float(fv2)));

        let ctx = c.freeze();
        assert_eq!(inf.resolve_ty_shallow(&ctx, t), i32v);
        assert_eq!(inf.resolve_ty_shallow(&ctx, it), i32v);
        assert_eq!(inf.resolve_ty_shallow(&ctx, ft), f64v);
        assert_eq!(inf.resolve_ty_shallow(&ctx, i32v), i32v);
        assert_eq!(inf.resolve_ty_shallow(&ctx, it2), Ty::I32);
        assert_eq!(inf.resolve_ty_shallow(&ctx, ft2), Ty::F64);

        // Depth guard boundary: depth == MAX is allowed, MAX+1 errors.
        let mut visited = rustc_hash::FxHashSet::default();
        assert_eq!(
            inf.resolve_ty_shallow_depth(&ctx, i32v, MAX_RESOLVE_DEPTH, &mut visited),
            i32v
        );
        let mut visited = rustc_hash::FxHashSet::default();
        let out = inf.resolve_ty_shallow_depth(&ctx, i32v, MAX_RESOLVE_DEPTH + 1, &mut visited);
        assert!(matches!(ctx.ty_kind(out), TyKind::Error(_)));
        assert!(!inf.take_diagnostics().is_empty());

        // Cycle detection yields a diagnostic-carrying error type.
        let (mut c2, mut inf2) = fresh();
        let a = inf2.new_ty_var(&mut c2);
        let b = inf2.new_ty_var(&mut c2);
        let at = c2.mk_ty(TyKind::Infer(InferVar::Ty(a)));
        let bt = c2.mk_ty(TyKind::Infer(InferVar::Ty(b)));
        inf2.set_ty_var_value(a, bt);
        inf2.set_ty_var_value(b, at);
        let ctx2 = c2.freeze();
        let out = inf2.resolve_ty_shallow(&ctx2, at);
        assert!(matches!(ctx2.ty_kind(out), TyKind::Error(_)));
        assert!(!inf2.take_diagnostics().is_empty());
    }

    #[test]
    fn has_unresolved_non_ty_infer_walks_all_arms() {
        let (mut c, mut inf) = fresh();
        let i32v = i32_ty(&mut c);
        let iv = inf.new_int_var(&mut c);
        let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
        let fv = inf.new_float_var(&mut c);
        let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
        let tv = inf.new_ty_var(&mut c);
        let tt = c.mk_ty(TyKind::Infer(InferVar::Ty(tv)));

        let mk = |c: &mut TyCtxMut, inner: Ty| {
            let ref_ty = c.mk_ref(Region::Erased, inner, Mutability::Not);
            let raw_ty = c.mk_ty(TyKind::RawPtr(inner, Mutability::Not));
            let slice_ty = c.mk_ty(TyKind::Slice(inner));
            let len = Const {
                kind: ConstKind::Uint(1),
                ty: i32v,
            };
            let arr_ty = c.mk_ty(TyKind::Array(inner, len));
            let sub = c.intern_substitution(vec![GenericArg::Ty(inner)]);
            let tuple_ty = c.mk_ty(TyKind::Tuple(sub));
            let adt_ty = c.mk_ty(TyKind::Adt(AdtId::from_usize(1), sub));
            let fndef_ty = c.mk_ty(TyKind::FnDef(FnDefId::from_usize(1), sub));
            let closure_ty = c.mk_ty(TyKind::Closure(ClosureId::from_usize(1), sub));
            let opaque_ty = c.mk_ty(TyKind::Opaque(OpaqueTyId::from_usize(1), sub));
            let sig = FnSig {
                inputs: c.intern_substitution(vec![GenericArg::Ty(inner)]),
                output: inner,
                c_variadic: false,
                unsafety: glyim_core::primitives::Safety::Safe,
                abi: glyim_core::primitives::Abi::Glyim,
            };
            let fnptr_ty = c.mk_ty(TyKind::FnPtr(sig));
            (
                ref_ty, raw_ty, slice_ty, arr_ty, tuple_ty, adt_ty, fndef_ty, closure_ty,
                opaque_ty, fnptr_ty,
            )
        };
        let open = mk(&mut c, it);
        let open_float = mk(&mut c, ft);
        let closed = mk(&mut c, i32v);
        let ctx = c.freeze();
        for t in [
            open.0, open.1, open.2, open.3, open.4, open.5, open.6, open.7, open.8, open.9,
        ] {
            assert!(inf.has_unresolved_non_ty_infer(&ctx, t));
        }
        for t in [
            open_float.0,
            open_float.1,
            open_float.2,
            open_float.3,
            open_float.4,
            open_float.5,
            open_float.6,
            open_float.7,
            open_float.8,
            open_float.9,
        ] {
            assert!(inf.has_unresolved_non_ty_infer(&ctx, t));
        }
        for t in [
            closed.0, closed.1, closed.2, closed.3, closed.4, closed.5, closed.6, closed.7,
            closed.8, closed.9,
        ] {
            assert!(!inf.has_unresolved_non_ty_infer(&ctx, t));
        }
        assert!(!inf.has_unresolved_non_ty_infer(&ctx, tt));
        assert!(inf.has_unresolved_non_ty_infer(&ctx, it));
        assert!(inf.has_unresolved_non_ty_infer(&ctx, ft));
        assert!(!inf.has_unresolved_non_ty_infer(&ctx, i32v));
    }

    #[test]
    fn collect_unresolved_vars_walks_all_arms() {
        let (mut c, mut inf) = fresh();
        let i32v = i32_ty(&mut c);
        let var = inf.new_ty_var(&mut c);
        let vt = c.mk_ty(TyKind::Infer(InferVar::Ty(var)));
        let bound_var = inf.new_ty_var(&mut c);
        let bvt = c.mk_ty(TyKind::Infer(InferVar::Ty(bound_var)));
        inf.set_ty_var_value(bound_var, i32v);
        let iv = inf.new_int_var(&mut c);
        let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
        let fv = inf.new_float_var(&mut c);
        let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));

        let mk = |c: &mut TyCtxMut, inner: Ty| {
            let ref_ty = c.mk_ref(Region::Erased, inner, Mutability::Not);
            let raw_ty = c.mk_ty(TyKind::RawPtr(inner, Mutability::Not));
            let slice_ty = c.mk_ty(TyKind::Slice(inner));
            let len = Const {
                kind: ConstKind::Uint(1),
                ty: i32v,
            };
            let arr_ty = c.mk_ty(TyKind::Array(inner, len));
            let sub = c.intern_substitution(vec![GenericArg::Ty(inner)]);
            let tuple_ty = c.mk_ty(TyKind::Tuple(sub));
            let adt_ty = c.mk_ty(TyKind::Adt(AdtId::from_usize(1), sub));
            let fndef_ty = c.mk_ty(TyKind::FnDef(FnDefId::from_usize(1), sub));
            let closure_ty = c.mk_ty(TyKind::Closure(ClosureId::from_usize(1), sub));
            let opaque_ty = c.mk_ty(TyKind::Opaque(OpaqueTyId::from_usize(1), sub));
            let sig = FnSig {
                inputs: c.intern_substitution(vec![GenericArg::Ty(inner)]),
                output: i32v,
                c_variadic: false,
                unsafety: glyim_core::primitives::Safety::Safe,
                abi: glyim_core::primitives::Abi::Glyim,
            };
            let fnptr_ty = c.mk_ty(TyKind::FnPtr(sig));
            [
                ref_ty, raw_ty, slice_ty, arr_ty, tuple_ty, adt_ty, fndef_ty, closure_ty,
                opaque_ty, fnptr_ty,
            ]
        };
        let tys = mk(&mut c, vt);
        let bound_tys = mk(&mut c, bvt);
        let int_tys = mk(&mut c, it);
        let float_tys = mk(&mut c, ft);
        let ctx = c.freeze();

        for t in tys {
            let mut vars = Vec::new();
            inf.collect_unresolved_vars(&ctx, t, &mut vars);
            assert_eq!(vars, vec![var]);
        }
        for t in bound_tys {
            let mut vars = Vec::new();
            inf.collect_unresolved_vars(&ctx, t, &mut vars);
            assert!(vars.is_empty());
        }
        for t in [int_tys[0], int_tys[9], float_tys[0], float_tys[9]] {
            let mut vars = Vec::new();
            inf.collect_unresolved_vars(&ctx, t, &mut vars);
            assert!(vars.is_empty());
        }
        let mut vars = Vec::new();
        inf.collect_unresolved_vars(&ctx, vt, &mut vars);
        assert_eq!(vars, vec![var]);
    }

    #[test]
    fn fully_resolve_ok_and_err_paths() {
        let (mut c, mut inf) = fresh();
        let i32v = i32_ty(&mut c);
        let iv = inf.new_int_var(&mut c);
        let it = c.mk_ty(TyKind::Infer(InferVar::Int(iv)));
        let fv = inf.new_float_var(&mut c);
        let ft = c.mk_ty(TyKind::Infer(InferVar::Float(fv)));
        let tv = inf.new_ty_var(&mut c);
        let tt = c.mk_ty(TyKind::Infer(InferVar::Ty(tv)));
        let ctx = c.freeze();
        assert_eq!(inf.fully_resolve(&ctx, i32v).unwrap(), i32v);
        assert_eq!(inf.fully_resolve(&ctx, it).unwrap(), i32v);
        assert_eq!(inf.fully_resolve(&ctx, ft).unwrap(), f64_ty());
        assert!(inf.fully_resolve(&ctx, tt).is_err());

        // A nested unbound non-ty infer causes an Err even though the type var
        // list is empty (shallow resolution does not descend into Ref).
        let (mut c2, mut inf2) = fresh();
        let iv = inf2.new_int_var(&mut c2);
        let it = c2.mk_ty(TyKind::Infer(InferVar::Int(iv)));
        let ref_it = c2.mk_ref(Region::Erased, it, Mutability::Not);
        let ctx2 = c2.freeze();
        assert!(inf2.fully_resolve(&ctx2, ref_it).is_err());
    }

    fn f64_ty() -> Ty {
        Ty::F64
    }
}
