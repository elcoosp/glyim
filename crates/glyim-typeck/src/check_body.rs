//! Per-function type-checking engine.

use glyim_core::interner::Name;
use rustc_hash::FxHashMap;

use glyim_core::def_id::{DefId, LocalDefId};
use glyim_diag::GlyimDiagnostic;
use glyim_hir::*;
use glyim_solve::InferenceTable;
use glyim_type::{Ty, TyCtxMut};

use crate::env::LocalEnv;
use crate::thir;

pub struct FnCtxt<'a> {
    pub ctx: &'a mut TyCtxMut,
    pub infer: &'a mut InferenceTable,
    pub diagnostics: &'a mut Vec<GlyimDiagnostic>,
    pub hir: &'a CrateHir,
    pub body: &'a Body,
    pub env: LocalEnv,
    pub return_ty: Ty,
    pub owner: DefId,
    pub expr_cache: FxHashMap<ExprId, (thir::Expr, Ty)>,
    pub def_map: &'a glyim_def_map::CrateDefMap,
    /// Module that declares the function currently being checked. Used as the
    /// starting point for path resolution so bare names resolve against the
    /// function's own module (and walk up to the crate root), matching Rust's
    /// lexical scoping for paths rather than only the root scope.
    pub current_module: glyim_def_map::ModuleId,
    /// Per-body capture log: every `VarRef` id/type resolved while checking a
    /// `let`/closure body, in resolution order. Used by closure capture
    /// analysis (Tier 1.1) to classify captures by mutability and to filter
    /// out bindings that belong to the closure's own scope via the
    /// `LocalVarId` boundary.
    pub capture_log: Vec<(thir::LocalVarId, Ty, bool /* is_mut_use */)>,
    /// Maps each impl-method `BodyId` (HIR def-counter) to the `LocalDefId`
    /// typeck allocated for its MIR body, so trait-method static dispatch can
    /// resolve to the body key stored during monomorphization.
    pub body_owner_map: &'a rustc_hash::FxHashMap<glyim_hir::BodyId, LocalDefId>,
    /// Generic parameters in scope for the body being checked (the enclosing
    /// fn's own params, plus any impl-level params for methods). Used by
    /// `check_expr` when resolving a `TypeRef` written *inside* the body
    /// (cast target, struct-literal path, …) so `T` / `F` resolve to the
    /// body's rigid type param rather than an "unresolved type" error.
    pub param_map: FxHashMap<Name, Ty>,
    /// Expected `FnPtr` signature for a closure literal about to be checked.
    /// `Expr::MethodCall` sets this before invoking `check_expr` on a closure
    /// argument whose formal type is a `FnPtr`; the `Expr::Closure` arm
    /// consumes it to seed the closure's own param/return types from the
    /// expected signature.
    pub pending_closure_expectation: Option<Ty>,
    /// Expected type of the expression currently being checked, set by the
    /// enclosing context (a `let` annotation, a return/tail position, …).
    /// Consumed at the top of `check_expr` so only the outermost expression
    /// sees it: `Default::default()` can then pin the trait's `Self` from
    /// `let n: i32 = ..` instead of guessing the first registered impl.
    pub expected_ty: Option<Ty>,
    /// Set while `check_expr` is being invoked on the *callee* of a `Call`.
    /// The trait-method path arm of `check_path` returns a benign error node
    /// (the `Call` arm rewrites it after static/virtual dispatch), but a
    /// trait-method path used as a *value* (`let x = T::f;`) has no such
    /// rewrite. This flag lets `check_path` emit a diagnostic for the value
    /// case only, so the error node never reaches codegen silently.
    pub in_callee_position: bool,
    /// Depth of `unsafe { }` blocks currently open during body checking
    /// (§3.5.30). Incremented in `check_block_expr` when entering a block
    /// listed in `Body::unsafe_blocks`, decremented on exit. `0` at the
    /// top level of a safe fn body; `>=1` inside any enclosing `unsafe { }`.
    pub unsafe_depth: u32,
    pub body_attrs: Vec<glyim_hir::Attribute>,
    /// LANG-SYN-NESTED-FN: nested `fn` items visible in this body,
    /// keyed by their written (unmangled) name. Populated by
    /// `check_body` in `lib.rs` from the enclosing body's nested items
    /// (plus, when this body is itself a nested fn, its siblings and
    /// itself for recursion). `check_path` (in `unify.rs`) consults it
    /// after the local-environment lookup, so a local binding shadows a
    /// nested fn of the same name, and nested fns never capture locals:
    /// a nested body is checked with a fresh environment holding only
    /// its own params, so a capture attempt stays an unresolved name.
    /// Each entry is `(block span, written name, id)`: a nested fn is
    /// visible only to use sites inside its innermost enclosing block
    /// (and blocks nested within it), so a fn declared in an inner
    /// block is invisible after it ends and in sibling blocks. The
    /// innermost containing block wins on lookup.
    pub nested_fns: Vec<((usize, usize), Name, glyim_core::def_id::FnDefId)>,
}
