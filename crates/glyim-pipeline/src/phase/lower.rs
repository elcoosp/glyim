//! THIR → MIR lowering + borrow-check + optimization phase (M5.1 Phase 2):
//! the per-body loop that lowers each `thir::Body` to MIR, borrow-checks it,
//! optimizes it, and recurses into the closures lowering captured — extracted
//! verbatim from `prepare_compilation`'s inline `Phase::Lower`/`Phase::Borrowck`/
//! `Phase::Opt` block.
//!
//! # Why this stays one phase (not three)
//!
//! `CompilerPhase::run` produces one typed output per call, and the per-body
//! loop interleaves lower → borrowck → opt with a short-circuit `has_errors`
//! gate *after each borrow check* (the original monolith returned early the
//! moment a body's borrow check failed, never lowering the next body).
//! `DiagSink::into_diagnostics` sorts + dedups on a total key (file, lo, hi,
//! code, message), so the final diagnostic *set* is order-independent — but
//! the short-circuit gates which bodies get lowered at all, so a clean staged
//! split (lower-all, then borrowck-all, then opt-all) would lower bodies the
//! original never reached and surface their lowering warnings. Keeping the
//! loop intact inside one phase preserves 100% parity. Splitting borrowck/opt
//! into their own staged phases is deferred to M5.1 Phase 3, where the typed
//! `PhaseContext` hardening (no `Option`-filled-later state) lets each stage
//! carry its own typed input and the short-circuit moves onto the phase
//! boundary rather than inside one body loop.
//!
//! # What moves out of the monolith
//!
//! The `ty_ctx_after_analysis` guard, the `PipelineLowerCtx`/
//! `PipelineBorrowckCtx` construction, the `glyim_lower::lower_body` →
//! `drop_raw_generic_err_warnings` → `glyim_borrowck::check_borrows` →
//! `glyim_opt::optimize_at_level` sequence, the pre-opt body capture
//! (`--emit=mir` reads the pre-DCE image), the closure recursion (P6.2:
//! closures are real MIR bodies that must be optimized + emitted as
//! `__glyim_fn_{closure_id}`), and the `closure_body_has_unmonomorphized_ty`
//! skip (Script 640: generic stdlib closures never reach codegen). The output
//! carries the optimized body map, the pre-opt body map, and the closure
//! codegen pairs `prepare_compilation` threads into mono + the symbol pairing.
use crate::Phase;
use crate::phase::{CompilerPhase, PhaseCtx, extract_diagnostics};
use crate::pipeline_context::{PipelineBorrowckCtx, PipelineLowerCtx};
use crate::{
    closure_body_has_unmonomorphized_ty, drop_raw_generic_err_warnings, ty_ctx_after_analysis,
};
use glyim_const_eval::ConstValue;
use glyim_core::def_id::{ConstDefId, DefId, LocalDefId};
use glyim_db::{QueryKind, RebuildOutcome};
use glyim_diag::{CompResult, GlyimDiagnostic};
use glyim_hir::{CrateHir, Expr, GsxAttrHIR, GsxAttrValue, GsxChildHIR, GsxExpr, GsxTag};
use glyim_mir::{Body, MirConst};
use glyim_typeck::TypedBody;
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Output of [`LowerPhase`]: the optimized MIR body map, the pre-optimization
/// body map (`--emit=mir`), the closure bodies paired with their codegen
/// symbols, and the per-pass optimization stats (M5.11).
pub struct LowerOutput {
    /// `DefId` → optimized MIR body, ready for monomorphization.
    pub mir_bodies_map: BTreeMap<DefId, Arc<Body>>,
    /// `DefId` → the same bodies *before* `glyim_opt::optimize`, so
    /// `--emit=mir` shows lowering artifacts DCE would otherwise erase.
    pub pre_opt_bodies_map: FxHashMap<DefId, Arc<Body>>,
    /// Per-pass optimization stats, one row per planned pass per optimized
    /// body (M5.11 `--opt-bisect-limit` observability). Populated only when
    /// the compile runs bisected (`LowerPhase::opt_bisect_limit` is
    /// `Some`); empty otherwise, so the default path pays nothing. Rows are
    /// appended in the per-body loop order, which is the deterministic
    /// `typed_bodies` order, so the aggregation the CLI prints under
    /// `--time-passes` is reproducible across runs (C6).
    pub pass_stats: Vec<(DefId, glyim_opt::PassStats)>,
    /// Closure bodies captured while lowering, each paired with its
    /// `__glyim_fn_{closure_id}` codegen symbol.
    pub closure_bodies_codegen: Vec<(glyim_type::Symbol, Arc<Body>)>,
    /// GSX blueprint statics minted from the HIR views found in this crate
    /// (see [`mint_gsx_blueprint_statics`]): one immutable synthetic
    /// `StaticRef` [`MirConst`] per distinct bridged view root.
    ///
    /// Additive publication only in this slice: THIR has no GSX node
    /// (typeck folds views to SSR strings), so no MIR body references
    /// these constants yet — mono's `StaticRef` scan
    /// (`glyim-lower` `mono.rs`) and LLVM's lazy `__glyim_static_<id>`
    /// global emission therefore cannot see them until a Retained
    /// mount/reference node exists. Existing SSR output is untouched:
    /// minting never mutates a lowered body.
    pub gsx_blueprint_statics: Vec<MirConst>,
}

/// Lower every type-checked THIR body to MIR, borrow-check it, optimize it,
/// and recurse into captured closures. Extracted verbatim from
/// `prepare_compilation`'s inline `Phase::Lower`/`Phase::Borrowck`/`Phase::Opt`
/// block so the per-body short-circuit (`has_errors` after each borrow check)
/// is preserved exactly.
pub struct LowerPhase<'a> {
    /// The verified THIR bodies (`typeck_result.typed_bodies`, plan M5.2):
    /// lowering accepts only `TypedBody`, so a body whose signature slots
    /// still carry an inference variable or the `Ty::ERROR` sentinel never
    /// reaches this phase.
    pub typed_bodies: &'a [(LocalDefId, TypedBody)],
    /// The lowered HIR crate.
    pub hir: &'a CrateHir,
    /// Const values resolved by typeck (`typeck_result.const_values`).
    pub const_values: &'a FxHashMap<ConstDefId, ConstValue>,
    /// The caller's `--opt-level`, threaded into `glyim_opt::optimize_at_level`.
    pub opt_level: u8,
    /// The caller's `--opt-bisect-limit=N` (M5.11). `Some(n)` runs only the
    /// first `n` passes of [`glyim_opt::PassPlan::for_opt_level`] via
    /// `glyim_opt::optimize_with_bisect` and collects one
    /// [`glyim_opt::PassStats`] row per planned pass; `None` keeps the
    /// plain `optimize_at_level` path (no stats collected, no bisect).
    pub opt_bisect_limit: Option<usize>,
}

impl CompilerPhase for LowerPhase<'_> {
    type Output = LowerOutput;
    fn name(&self) -> &'static str {
        "lower-borrowck-opt"
    }
    fn run(&self, ctx: &mut PhaseCtx) -> CompResult<Self::Output> {
        let mut mir_bodies_map: BTreeMap<DefId, Arc<Body>> = BTreeMap::new();
        let mut pre_opt_bodies_map: FxHashMap<DefId, Arc<Body>> = FxHashMap::default();
        let mut closure_bodies_codegen: Vec<(glyim_type::Symbol, Arc<Body>)> = Vec::new();
        let mut pass_stats: Vec<(DefId, glyim_opt::PassStats)> = Vec::new();

        let ty_ctx_guard = ty_ctx_after_analysis(ctx.db, "lowering")?;
        let ty_ctx_ref = ty_ctx_guard.as_ref();

        let lower_ctx = PipelineLowerCtx::new(ty_ctx_ref, self.hir, self.const_values.clone());
        let const_fp = crate::body_queries::const_values_fingerprint(self.const_values);

        for (_owner_def_id, typed_body) in self.typed_bodies {
            let owner_def_id = typed_body.get().owner;
            // M6 wiring: the per-body check query. Its key is the
            // span-insensitive THIR fingerprint + opt level + const values,
            // so a body-only edit anywhere else in the crate leaves this
            // body's cache entry valid and skips lower/borrowck/opt for it.
            // The query is bypassed under `--opt-bisect-limit` (which must
            // collect per-pass stats).
            let cache_id = crate::body_queries::body_cache_id(owner_def_id);
            let cache_fp = (self.opt_bisect_limit.is_none()).then(|| {
                crate::body_queries::checked_body_fingerprint(
                    crate::body_queries::thir_body_fingerprint(typed_body.get()),
                    self.opt_level,
                    const_fp,
                )
            });
            if let Some(fp) = cache_fp
                && ctx.db.query_cache_hash(QueryKind::MirCheck, cache_id) == Some(fp)
                && let Some(cached) = ctx.db.query_cache_value(QueryKind::MirCheck, cache_id)
                && let Ok(checked) = cached.downcast::<CheckedBody>()
            {
                ctx.db
                    .record_rebuild(QueryKind::MirCheck, cache_id, RebuildOutcome::Hit);
                // Replay the lowering diagnostics verbatim (M6.5 contract):
                // a cached run prints the same diagnostics as a fresh one.
                ctx.sink
                    .borrow_mut()
                    .extend(checked.diagnostics.iter().cloned());
                pre_opt_bodies_map.insert(owner_def_id, checked.pre_opt.clone());
                mir_bodies_map.insert(owner_def_id, checked.post_opt.clone());
                closure_bodies_codegen.extend(checked.closures.iter().cloned());
                continue;
            }
            let mut cached_diags: Vec<GlyimDiagnostic> = Vec::new();
            let mut lower_result = {
                let _guard = ctx.recorder.enter(Phase::Lower);
                glyim_lower::lower_typed_body(&lower_ctx, typed_body)
            };
            // A never-instantiated generic template's placeholder `Err`
            // nodes are expected; drop only that warning for such bodies.
            drop_raw_generic_err_warnings(
                &mut lower_result.diagnostics,
                &lower_result.body,
                ty_ctx_ref,
            );
            cached_diags.extend(lower_result.diagnostics.iter().cloned());
            ctx.sink.borrow_mut().extend(lower_result.diagnostics);
            if ctx.sink.borrow().has_errors() {
                return Err(extract_diagnostics(ctx));
            }
            let mir_body = lower_result.body;
            let owner = mir_body.owner;
            let mir_arc = Arc::new(mir_body);
            let pre_opt_arc = mir_arc.clone();

            let borrowck_ctx = PipelineBorrowckCtx::new(ty_ctx_ref, &mir_arc);
            let borrowck_result = {
                let _guard = ctx.recorder.enter(Phase::Borrowck);
                glyim_borrowck::check_borrows(&borrowck_ctx, &mir_arc)
            };
            ctx.sink.borrow_mut().extend(borrowck_result.errors);
            if ctx.sink.borrow().has_errors() {
                return Err(extract_diagnostics(ctx));
            }

            // Capture the pre-optimization body so `--emit=mir` can
            // show the lowering artifacts (DCE would otherwise erase
            // writes to dead locals, which the compound-assign
            // regression test relies on seeing).
            pre_opt_bodies_map.insert(owner, pre_opt_arc.clone());

            // M5.11: with `--opt-bisect-limit` the plan runs bisected and
            // collects one `PassStats` row per planned pass; without it the
            // plain path runs (no stats, no collection cost).
            let (opt_body, body_stats) = {
                let _guard = ctx.recorder.enter(Phase::Opt);
                match self.opt_bisect_limit {
                    Some(limit) => {
                        let plan = glyim_opt::PassPlan::for_opt_level(self.opt_level);
                        glyim_opt::optimize_with_bisect(ty_ctx_ref, mir_arc, &plan, limit)
                    }
                    None => glyim_opt::optimize_at_level(ty_ctx_ref, mir_arc, self.opt_level)
                        .map(|optimized| (optimized, Vec::new())),
                }
            }
            .map_err(|e| {
                vec![GlyimDiagnostic::internal_error(format!(
                    "MIR optimization failed for {owner:?}: {e:?}"
                ))]
            })?;
            pass_stats.extend(body_stats.into_iter().map(|s| (owner, s)));
            let post_opt_arc = Arc::new(opt_body.body);
            mir_bodies_map.insert(owner, post_opt_arc.clone());

            // P6.2: closures captured while lowering this function are real
            // MIR bodies that must also be optimized, registered, and emitted
            // as `__glyim_fn_{closure_id}` by codegen.
            let mut body_closures: Vec<(glyim_type::Symbol, Arc<Body>)> = Vec::new();
            for (_cid, _substs, cbody) in lower_result.closure_bodies {
                // Script 640: skip closures whose locals still reference
                // an un-resolved type. These come from *generic* stdlib
                // definitions lowered in bulk; they are never
                // monomorphized because `main` never reaches them, but
                // pushing them unconditionally aborts codegen
                // (`fn_abi_of` → `UnknownType`). A reachable closure
                // always arrives here with concrete locals.
                if closure_body_has_unmonomorphized_ty(&cbody, ty_ctx_ref) {
                    continue;
                }
                let c_mir_arc = Arc::new(cbody);
                let c_borrowck_ctx = PipelineBorrowckCtx::new(ty_ctx_ref, &c_mir_arc);
                let c_borrowck_result = {
                    let _guard = ctx.recorder.enter(Phase::Borrowck);
                    glyim_borrowck::check_borrows(&c_borrowck_ctx, &c_mir_arc)
                };
                ctx.sink.borrow_mut().extend(c_borrowck_result.errors);
                if ctx.sink.borrow().has_errors() {
                    return Err(extract_diagnostics(ctx));
                }
                let c_owner = c_mir_arc.owner;
                let (c_opt, c_stats) = {
                    let _guard = ctx.recorder.enter(Phase::Opt);
                    match self.opt_bisect_limit {
                        Some(limit) => {
                            let plan = glyim_opt::PassPlan::for_opt_level(self.opt_level);
                            glyim_opt::optimize_with_bisect(ty_ctx_ref, c_mir_arc, &plan, limit)
                        }
                        None => glyim_opt::optimize_at_level(ty_ctx_ref, c_mir_arc, self.opt_level)
                            .map(|optimized| (optimized, Vec::new())),
                    }
                }
                .map_err(|e| {
                    vec![GlyimDiagnostic::internal_error(format!(
                        "MIR optimization failed for closure body: {e:?}"
                    ))]
                })?;
                pass_stats.extend(c_stats.into_iter().map(|s| (c_owner, s)));
                let c_body = c_opt.body;
                // The closure body's owner local id is the re-typed
                // `ClosureId` the call sites carry in `MirConstKind::Fn`
                // (see the LLVM backend's closure arm), so the mangler
                // mints the same spelling here and at every call site.
                let c_sym = glyim_type::Symbol::closure(glyim_core::def_id::ClosureId::from_usize(
                    c_body.owner.local_id.to_raw() as usize,
                ));
                let c_arc = Arc::new(c_body);
                closure_bodies_codegen.push((c_sym.clone(), c_arc.clone()));
                body_closures.push((c_sym, c_arc));
            }
            if let Some(fp) = cache_fp {
                let checked = Arc::new(CheckedBody {
                    pre_opt: pre_opt_arc,
                    post_opt: post_opt_arc,
                    closures: body_closures,
                    diagnostics: cached_diags,
                });
                ctx.db
                    .query_cache_insert(QueryKind::MirCheck, cache_id, fp, checked);
                ctx.db
                    .record_rebuild(QueryKind::MirCheck, cache_id, RebuildOutcome::Miss);
            }
        }

        // GSX blueprint minting (driver slice c): HIR still carries the
        // views typeck folded away, so walk it here — `LowerPhase` is the
        // first phase holding both the HIR and the frozen `TyCtx` the
        // mint needs. Purely additive: failures skip a view (typeck owns
        // view diagnostics) and no body is mutated.
        let gsx_blueprint_statics = mint_gsx_blueprint_statics(self.hir, ty_ctx_ref);

        Ok(LowerOutput {
            mir_bodies_map,
            pre_opt_bodies_map,
            pass_stats,
            closure_bodies_codegen,
            gsx_blueprint_statics,
        })
    }
}

/// The cached payload of the pipeline's per-body check query
/// ([`QueryKind::MirCheck`]): everything the lower/borrowck/opt loop would
/// have produced for one body, so an unchanged body skips all three phases.
struct CheckedBody {
    /// The lowered MIR body before optimization (`--emit=mir`).
    pre_opt: Arc<Body>,
    /// The optimized MIR body (codegen / mono).
    post_opt: Arc<Body>,
    /// Optimized closure bodies captured while lowering this function.
    closures: Vec<(glyim_type::Symbol, Arc<Body>)>,
    /// Non-fatal lowering diagnostics, replayed verbatim on a cache hit.
    diagnostics: Vec<GlyimDiagnostic>,
}

/// Structural fingerprint of a HIR GSX view (names resolved through the
/// HIR interner, hole `ExprId`s by raw index). Used only to tell view
/// *roots* from their nested twins: HIR lowering
/// (`glyim-hir` `lower_expr.rs`) allocates every nested element as its
/// own arena `Expr::Gsx` and then peels a clone into the parent's
/// `GsxChildHIR::Node`, so the arena holds both the root and each
/// descendant as separate `Expr::Gsx` entries. A fingerprint that also
/// appears as a nested `Node` subtree is a descendant, not a root.
fn gsx_fingerprint(interner: &glyim_core::interner::Interner, g: &GsxExpr) -> String {
    fn value(interner: &glyim_core::interner::Interner, v: &GsxAttrValue, out: &mut String) {
        match v {
            GsxAttrValue::Lit(n) => {
                out.push('=');
                out.push_str(interner.resolve(*n));
            }
            GsxAttrValue::Bare => out.push_str("=bare"),
            GsxAttrValue::Expr(eid) => {
                out.push_str("={");
                out.push_str(&eid.to_raw().to_string());
                out.push('}');
            }
        }
    }
    fn push_children(
        interner: &glyim_core::interner::Interner,
        children: &[GsxChildHIR],
        out: &mut String,
    ) {
        use std::fmt::Write as _;
        for c in children {
            match c {
                GsxChildHIR::Text(n) => {
                    out.push_str("text:");
                    out.push_str(interner.resolve(*n));
                    out.push(';');
                }
                GsxChildHIR::Expr(eid) => {
                    out.push_str("hole:");
                    out.push_str(&eid.to_raw().to_string());
                    out.push(';');
                }
                GsxChildHIR::Node(inner) => {
                    out.push_str("node:");
                    out.push_str(&gsx_fingerprint(interner, inner));
                    out.push(';');
                }
                GsxChildHIR::For {
                    pat,
                    iter,
                    key,
                    body,
                } => {
                    let _ = write!(out, "for:{pat:?}:{}:{key:?}:", iter.to_raw());
                    push_children(interner, body, out);
                    out.push(';');
                }
            }
        }
    }
    let mut out = String::new();
    match &g.tag {
        GsxTag::Intrinsic(n) => {
            out.push_str("i:");
            out.push_str(interner.resolve(*n));
        }
        GsxTag::Dialect(a, b) => {
            out.push_str("d:");
            out.push_str(interner.resolve(*a));
            out.push(':');
            out.push_str(interner.resolve(*b));
        }
        GsxTag::Component(segs) => {
            out.push_str("c:");
            for (i, s) in segs.iter().enumerate() {
                if i > 0 {
                    out.push('/');
                }
                out.push_str(interner.resolve(*s));
            }
        }
    }
    for a in &g.attrs {
        match a {
            GsxAttrHIR::Plain { name, value: v } => {
                out.push_str(" attr:");
                out.push_str(interner.resolve(*name));
                value(interner, v, &mut out);
            }
            GsxAttrHIR::Directive { ns, name, value: v } => {
                out.push_str(" dir:");
                out.push_str(interner.resolve(*ns));
                out.push(':');
                out.push_str(interner.resolve(*name));
                value(interner, v, &mut out);
            }
            GsxAttrHIR::Spread(eid) => {
                out.push_str(" spread:");
                out.push_str(&eid.to_raw().to_string());
            }
        }
    }
    if g.self_closing {
        out.push_str(" self-closing");
    }
    out.push_str(" [");
    push_children(interner, &g.children, &mut out);
    out.push(']');
    out
}

/// Fingerprints of every `GsxChildHIR::Node` subtree under `children`
/// (recursively, including `For` bodies): arena `Expr::Gsx` entries with
/// one of these fingerprints are nested twins, not view roots.
fn nested_gsx_fingerprints(
    interner: &glyim_core::interner::Interner,
    children: &[GsxChildHIR],
    out: &mut rustc_hash::FxHashSet<String>,
) {
    for c in children {
        match c {
            GsxChildHIR::Node(inner) => {
                out.insert(gsx_fingerprint(interner, inner));
                nested_gsx_fingerprints(interner, &inner.children, out);
            }
            GsxChildHIR::For { body, .. } => nested_gsx_fingerprints(interner, body, out),
            GsxChildHIR::Text(_) | GsxChildHIR::Expr(_) => {}
        }
    }
}

/// Mint a synthetic blueprint `StaticRef` for every GSX view root in the
/// HIR crate: bridge to the `glyim-gsx` AST
/// ([`glyim_typeck::gsx_ast_bridge`], tried static-first exactly like
/// typeck's folds, then with placeholder holes), build VIR against the
/// standard schema registry, and mint via Retained emission with a
/// per-compilation [`glyim_def_map::SyntheticStaticAllocator`].
///
/// Flavor note: the pipeline cannot distinguish Retained from Stream
/// views today (no host/mount information reaches this phase), so every
/// bridged view is minted. That is sound for this slice because the
/// blueprint encoding is flavor-independent (the flavor only gates
/// SSR/patch artifacts — see `glyim-lower` `gsx_blueprint`); picking the
/// flavor per view is deferred to the slice that adds a referencing
/// mount node.
///
/// Views the bridge cannot represent (components, unresolved spreads —
/// `spread_fields` are computed inside typeck and not published) and
/// blueprints that fail validation are skipped: typeck already owns
/// their diagnostics, and minting must never change a compile outcome.
/// Identical roots (same fingerprint) mint once.
fn mint_gsx_blueprint_statics(hir: &CrateHir, ty_ctx: &glyim_type::TyCtx) -> Vec<MirConst> {
    let mut nested: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    for body in hir.bodies.iter() {
        for expr in body.exprs.iter() {
            if let Expr::Gsx(g) = expr {
                nested_gsx_fingerprints(&hir.interner, &g.children, &mut nested);
            }
        }
    }

    let registry = glyim_gsx::schema::SchemaRegistry::standard();
    let mut allocator = glyim_def_map::SyntheticStaticAllocator::new();
    let mut minted: Vec<MirConst> = Vec::new();
    let mut seen_roots: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();

    for body in hir.bodies.iter() {
        for (eid, expr) in body.exprs.iter_enumerated() {
            let Expr::Gsx(g) = expr else {
                continue;
            };
            let fp = gsx_fingerprint(&hir.interner, g);
            if nested.contains(&fp) || !seen_roots.insert(fp) {
                continue;
            }
            let Some(root) = glyim_typeck::gsx_ast_bridge(&hir.interner, g, false, &[])
                .or_else(|| glyim_typeck::gsx_ast_bridge(&hir.interner, g, true, &[]))
            else {
                continue;
            };
            let vir =
                glyim_gsx::vir::VirBuilder::new(glyim_gsx::vir::VirOptions::default(), &registry)
                    .build(&root);
            if let Ok(minted_const) =
                glyim_lower::gsx_blueprint::mint_retained_blueprint_static_synthetic(
                    ty_ctx,
                    &vir,
                    &mut allocator,
                    body.expr_spans[eid],
                )
            {
                minted.push(minted_const);
            }
        }
    }
    minted
}
