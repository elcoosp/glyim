//! High-Level IR — name-resolved, untyped.
//!
//! This crate depends only on `glyim-core` and `glyim-span`,
//! NOT on `glyim-type`. This ensures the frontend does not pull
//! in the heavy type system machinery.
//!
//! [F12] Uses `glyim_core::path::PathKind` (shared). Defines its
//! own `PathSegment` with `generic_args: Option<Vec<TypeRef>>`,
//! which differs from `glyim_core::path::PathSegment` (name-only).
// Stylistic clippy lints suppressed crate-wide (test-noise lints).

// Plan §3.1 (ratchet, not a hard ban): HIR lowering consumes untrusted user
// input, so `unwrap`/`expect`/`panic!` on source-derived values must become
// `Diagnostic`/Result. `#[warn]` (not `#[deny]`) surfaces the count under
// `cargo clippy` so the sweep is tracked and ratcheted per-PR without
// breaking the build.
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// Test code routinely asserts with `unwrap`/`expect`/`panic`. Keep
// the production-code opt-in strict (warn) but allow the same lints
// inside `#[cfg(test)]` modules so test helpers stay concise.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
use glyim_core::arena::IndexVec;
use glyim_core::def_id::LocalDefId;
use glyim_core::interner::{Interner, Name};
use glyim_core::path::PathKind;
use glyim_core::primitives::*;
use glyim_span::Span;

glyim_core::define_idx!(ExprId);
glyim_core::define_idx!(PatId);
glyim_core::define_idx!(BodyId);
glyim_core::define_idx!(ItemId);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
/// `HirId`.
pub struct HirId {
    /// `Struct`.
    pub owner: LocalDefId,
    /// `Struct`.
    pub local: u32,
}

#[derive(Clone, Debug)]
/// `CrateHir`.
pub struct CrateHir {
    /// `Struct`.
    pub items: IndexVec<ItemId, Item>,
    /// `Struct`.
    pub bodies: IndexVec<BodyId, Body>,
    /// `Struct`.
    pub body_owners: IndexVec<BodyId, LocalDefId>,
    /// The `Interner` used while lowering this crate. Names embedded in the
    /// HIR (`Body::pats`, `PathSegment`s, …) are valid `Name` ids in THIS
    /// interner. The type-checker is typically built from the same shared
    /// database interner, but in some call paths (e.g. a freshly lowered HIR
    /// paired with a separately-constructed `TyCtx`) the two can diverge, so
    /// pattern/reference names must be re-mapped through this interner before
    /// being added to the lexical environment.
    pub interner: Interner,
}

#[derive(Clone, Debug)]
/// `Item`.
pub struct Item {
    /// `Struct`.
    pub id: ItemId,
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub kind: ItemKind,
    /// `Struct`.
    pub visibility: Visibility,
    /// `Struct`.
    pub span: Span,
}

#[derive(Clone, Debug)]
/// `ItemKind`.
pub enum ItemKind {
    /// Function item.
    Fn(FnItem),
    /// Struct item.
    Struct(StructItem),
    /// Enum item.
    Enum(EnumItem),
    /// Trait item.
    Trait(TraitItem),
    /// Impl item.
    Impl(ImplItem),
    /// Type alias item.
    TypeAlias(TypeAliasItem),
    /// Const item.
    Const(ConstItem),
    /// Static item.
    Static(StaticItem),
    /// Module item.
    Mod(ModItem),
    /// Use item.
    Use(UseItem),
    /// Extern block item.
    Extern(ExternBlockItem),
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// §3.5.30 attribute resolution: a parsed `#[...]` attribute on an item.
pub struct Attribute {
    /// Attribute name path (e.g. `test`, `allow`, `cfg`).
    pub path: Vec<Name>,
    /// Raw argument text inside `(...)`, if any (e.g. `warnings`).
    pub args: Option<String>,
    /// Whether the attribute was `#![...]` (inner).
    pub is_inner: bool,
}

#[derive(Clone, Debug)]
/// `FnItem`.
pub struct FnItem {
    /// `Struct`.
    pub params: Vec<Param>,
    /// `Struct`.
    pub return_ty: Option<TypeRef>,
    /// `Struct`.
    pub body: Option<BodyId>,
    /// `Struct`.
    pub is_unsafe: bool,
    /// `Struct`.
    pub is_async: bool,
    /// `Struct`.
    pub is_const: bool,
    /// `Struct`.
    pub generic_params: Vec<GenericParam>,
    /// `Struct`.
    pub where_clauses: Vec<crate::where_clause::WhereClause>,
    /// Calling convention for FFI (`extern "C" fn`), if declared. `None`
    /// means the default Glyim ABI (unstub-5 Phase 4).
    pub abi: Option<Name>,
    /// §3.5.30 attribute resolution: parsed `#[...]` attributes on this
    /// function, in source order. Empty for compiler-synthesized fns.
    pub attrs: Vec<Attribute>,
}

#[derive(Clone, Debug)]
/// `StructItem`.
pub struct StructItem {
    /// `Struct`.
    pub fields: Vec<Field>,
    /// `Struct`.
    pub kind: StructKind,
    /// `Struct`.
    pub generic_params: Vec<GenericParam>,
    /// `Struct`.
    pub where_clauses: Vec<crate::where_clause::WhereClause>,
}

#[derive(Clone, Debug)]
/// `EnumItem`.
pub struct EnumItem {
    /// `Struct`.
    pub variants: Vec<Variant>,
    /// `Struct`.
    pub generic_params: Vec<GenericParam>,
    /// `Struct`.
    pub where_clauses: Vec<crate::where_clause::WhereClause>,
}

#[derive(Clone, Debug)]
/// `Variant`.
pub struct Variant {
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub fields: Vec<Field>,
    /// `Struct`.
    pub kind: StructKind,
    /// `Struct`.
    pub span: Span,
}

#[derive(Clone, Debug)]
/// `TraitMethod`.
pub struct TraitMethod {
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub params: Vec<Param>,
    /// `Struct`.
    pub return_ty: Option<TypeRef>,
    /// `Struct`.
    pub default_body: Option<BodyId>,
    /// §3.5.30: whether this trait method was declared `unsafe fn`.
    /// Populated by `lower_item::lower_trait_def` from the sibling
    /// `KwUnsafe` token on the method's `FnDef` node.
    pub is_unsafe: bool,
    /// §3.5.30 attribute resolution: parsed `#[...]` attributes on this
    /// trait method, in source order. Empty when none were written.
    pub attrs: Vec<Attribute>,
    /// T178-PATCHED [TCK-28]: declared generic parameters on the method.
    /// Carried through so typeck can populate `MethodDef::generic_params`
    /// and the object-safety check can correctly reject
    /// `trait It { fn next_of<T>(&mut self, x: T); }` used as `dyn It`.
    pub generic_params: Vec<GenericParam>,
}

#[derive(Clone, Debug)]
/// `ImplMethod`.
pub struct ImplMethod {
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub body: Option<BodyId>,
    /// `Struct`.
    pub params: Vec<Param>,
    /// `Struct`.
    pub generic_params: Vec<GenericParam>,
    /// `Struct`.
    pub return_ty: Option<TypeRef>,
    /// §3.5.30: whether this method was declared `unsafe fn`. Populated by
    /// `lower_item::lower_impl_block` from the sibling `KwUnsafe` token on
    /// the method's `FnDef` node; synthetic methods (async desugarings) are
    /// always `false`.
    pub is_unsafe: bool,
    /// §3.5.30 attribute resolution: parsed `#[...]` attributes on this
    /// method, in source order. Populated from the sibling `Attribute`
    /// nodes on the method's `FnDef`; empty for synthesized methods.
    pub attrs: Vec<Attribute>,
    /// `where` clauses written on the method (e.g.
    /// `fn fill(&mut self) where T: Clone`). Recorded as assumptions for
    /// the method's generics during body checking; empty when absent.
    pub where_clauses: Vec<crate::where_clause::WhereClause>,
}

#[derive(Clone, Debug)]
/// `AssociatedTy`.
pub struct AssociatedTy {
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub bounds: Vec<TypeRef>,
    /// `Struct`.
    pub default: Option<TypeRef>,
}

#[derive(Clone, Debug)]
/// `TraitItem`.
pub struct TraitItem {
    /// `Struct`.
    pub associated_types: Vec<AssociatedTy>,
    /// `Struct`.
    pub methods: Vec<TraitMethod>,
    /// `Struct`.
    pub generic_params: Vec<GenericParam>,
    /// `Struct`.
    pub where_clauses: Vec<crate::where_clause::WhereClause>,
}

#[derive(Clone, Debug)]
/// `ImplItem`.
pub struct ImplItem {
    /// `Struct`.
    pub trait_ref: Option<Path>,
    /// `Struct`.
    pub self_ty: TypeRef,
    /// `Struct`.
    pub methods: Vec<ImplMethod>,
    /// `Struct`.
    pub generic_params: Vec<GenericParam>,
    /// `Struct`.
    pub where_clauses: Vec<crate::where_clause::WhereClause>,
    /// Associated type definitions, e.g. `type Output = i32;` inside
    /// `impl MyFuture for AddOne`. Captured so projection (`Self::Output`,
    /// `F::Output`) can be resolved to the defining type. Previously dropped,
    /// which is why associated-type projection had nothing to resolve against.
    pub associated_types: Vec<AssociatedTy>,
}

#[derive(Clone, Debug)]
/// `TypeAliasItem`.
pub struct TypeAliasItem {
    /// `Struct`.
    pub ty: Option<TypeRef>,
    /// `Struct`.
    pub generic_params: Vec<GenericParam>,
    /// `Struct`.
    pub where_clauses: Vec<crate::where_clause::WhereClause>,
}

#[derive(Clone, Debug)]
/// `ConstItem`.
pub struct ConstItem {
    /// `Struct`.
    pub ty: TypeRef,
    /// `Struct`.
    pub body: Option<BodyId>,
    /// Root expression of the constant's initializer body, used by const
    /// evaluation (Part C: const value materialization) to evaluate the value.
    pub root_expr: Option<ExprId>,
}

#[derive(Clone, Debug)]
/// `StaticItem`.
pub struct StaticItem {
    /// `Struct`.
    pub ty: TypeRef,
    /// `Struct`.
    pub body: Option<BodyId>,
    /// Root expression of the static's initializer body, used by const
    /// evaluation in typeck (mirrors `ConstItem::root_expr`).
    pub root_expr: Option<ExprId>,
    /// `Struct`.
    pub is_mut: bool,
}

#[derive(Clone, Debug)]
/// `ModItem`.
pub struct ModItem {
    /// `Struct`.
    pub children: Vec<ItemId>,
}

#[derive(Clone, Debug)]
/// `UseItem`.
pub struct UseItem {
    /// `Struct`.
    pub path: Path,
    /// `Struct`.
    pub alias: Option<Name>,
}

#[derive(Clone, Debug)]
/// `ExternBlockItem`.
pub struct ExternBlockItem {
    /// `Struct`.
    pub items: Vec<ItemId>,
    /// `Struct`.
    pub abi: Option<Name>,
}

#[derive(Clone, Debug)]
/// `Param`.
pub struct Param {
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub ty: Option<TypeRef>,
    /// `Struct`.
    pub span: Span,
}

#[derive(Clone, Debug)]
/// `Field`.
pub struct Field {
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub ty: TypeRef,
    /// `Struct`.
    pub span: Span,
}

#[derive(Clone, Debug)]
/// `GenericParam`.
pub struct GenericParam {
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub kind: GenericParamKind,
    /// `Struct`.
    pub span: Span,
}

#[derive(Clone, Debug)]
/// `GenericParamKind`.
pub enum GenericParamKind {
    /// `Variant`.
    Type {
        /// `Struct`.
        default: Option<TypeRef>,
        /// Trait bounds declared on the param, e.g. the `MyFuture` in
        /// `fn block_on<F: MyFuture>`. Captured so typeck can solve the bound
        /// and project associated types (`F::Output`); previously dropped.
        bounds: Vec<TypeRef>,
    },
    /// `Variant`.
    Lifetime,
    /// `Variant`.
    Const {
        /// `Struct`.
        ty: TypeRef,
        /// `Struct`.
        default: Option<ConstRef>,
    },
}

#[derive(Clone, Debug)]
/// `TypeRef`.
pub enum TypeRef {
    /// `Path`.
    Path(Path),
    /// `Variant`.
    Fn {
        /// `Struct`.
        params: Vec<TypeRef>,
        /// `Struct`.
        ret: Option<Box<TypeRef>>,
    },
    /// `Variant`.
    Ref {
        /// `Struct`.
        inner: Box<TypeRef>,
        /// `Struct`.
        mutability: Mutability,
        /// Explicit lifetime name (`'a` in `&'a T`), if written.
        lifetime: Option<Name>,
    },
    /// A raw pointer type `*const T` / `*mut T`.
    RawPtr {
        /// `Struct`.
        inner: Box<TypeRef>,
        /// `Struct`.
        mutability: Mutability,
    },
    /// `Slice`.
    Slice(Box<TypeRef>),
    /// `Variant`.
    Array {
        /// `Struct`.
        inner: Box<TypeRef>,
        /// `Struct`.
        len: ConstRef,
    },
    /// `Tuple`.
    Tuple(Vec<TypeRef>),
    /// Higher-ranked binder: `for<'a> ...` over a function-pointer type or a
    /// trait bound body.
    For {
        /// Bound lifetime names, in binder order.
        lifetimes: Vec<Name>,
        /// The type or bound under the binder.
        inner: Box<TypeRef>,
    },
    /// `Variant`.
    Never,
    /// `Variant`.
    Infer,
    /// `dyn Trait` — an unsized trait object. The inner `TypeRef` is the
    /// trait (with its bounds). Lowered from `SyntaxKind::DynType` so that
    /// `dyn Trait` is distinguishable from merely naming the trait type.
    Dyn(Box<TypeRef>),
    /// `Variant`.
    Error,
}

#[derive(Clone, Debug)]
/// `ConstRef`.
pub enum ConstRef {
    /// `Literal`.
    Literal(Literal),
    /// `Path`.
    Path(Path),
    /// `Variant`.
    Error,
}

#[derive(Clone, Debug)]
/// `Path`.
pub struct Path {
    /// `Struct`.
    pub segments: Vec<PathSegment>,
    /// `Struct`.
    pub kind: PathKind,
}

impl Path {
    /// `from_single`.
    #[must_use]
    pub fn from_single(name: Name) -> Self {
        Self {
            segments: vec![PathSegment {
                name,
                generic_args: None,
            }],
            kind: PathKind::Plain,
        }
    }
    /// `as_name`.
    #[must_use]
    pub fn as_name(&self) -> Option<Name> {
        if self.segments.len() == 1 && self.kind == PathKind::Plain {
            Some(self.segments[0].name)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
/// `PathSegment`.
pub struct PathSegment {
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub generic_args: Option<Vec<TypeRef>>,
}

#[derive(Clone, Debug)]
/// `Body`.
pub struct Body {
    /// `Struct`.
    pub owner: LocalDefId,
    /// `Struct`.
    pub exprs: IndexVec<ExprId, Expr>,
    /// `Struct`.
    pub pats: IndexVec<PatId, Pat>,
    /// T053-PATCHED [LSP-4]: source span for every `PatId`. Parallel to
    /// `pats`; entries for compiler-synthesized patterns (async desugar,
    /// etc.) are `Span::DUMMY`. Consumers (LSP rename / find-refs, HIR
    /// diagnostics) can now produce an accurate range for real
    /// user-authored patterns instead of falling back to `0..0`.
    pub pat_spans: IndexVec<PatId, Span>,
    /// `Struct`.
    pub params: Vec<PatId>,
    /// `Struct`.
    pub span: Span,
    /// `Struct`.
    pub expr_spans: IndexVec<ExprId, Span>, // Added field
    /// §3.5.30 piece (1b): `ExprId`s of `Expr::Block` nodes whose source
    /// was `unsafe { ... }`. Populated by `lower_block_to_expr` via a
    /// preceding-sibling scan for `KwUnsafe` (parser emits it as a bare
    /// sibling token of an ordinary Block node — confirmed via
    /// --emit=syntax in de5028d2).
    ///
    /// Currently inert. Exists so the future -W unsafe lint (§3.5.30
    /// pieces 2-4) has a source of truth.
    pub unsafe_blocks: rustc_hash::FxHashSet<ExprId>,
}

#[derive(Clone, Debug)]
/// `Expr`.
pub enum Expr {
    /// `Variant`.
    Missing,
    /// `Path`.
    Path(Path),
    /// `Literal`.
    Literal(Literal),
    /// `Variant`.
    Block {
        /// `Struct`.
        stmts: Vec<ExprId>,
        /// `Struct`.
        tail: Option<ExprId>,
    },
    /// `Variant`.
    If {
        /// `Struct`.
        cond: ExprId,
        /// `Struct`.
        then_branch: ExprId,
        /// `Struct`.
        else_branch: Option<ExprId>,
    },
    /// `Variant`.
    While {
        /// `Struct`.
        cond: ExprId,
        /// `Struct`.
        body: ExprId,
    },
    /// `Variant`.
    Loop {
        /// `Struct`.
        body: ExprId,
    },
    /// `Variant`.
    For {
        /// `Struct`.
        pat: PatId,
        /// `Struct`.
        iterable: ExprId,
        /// `Struct`.
        body: ExprId,
    },
    /// `Variant`.
    Match {
        /// `Struct`.
        scrutinee: ExprId,
        /// `Struct`.
        arms: Vec<MatchArm>,
    },
    /// `Variant`.
    Call {
        /// `Struct`.
        func: ExprId,
        /// `Struct`.
        args: Vec<ExprId>,
    },
    /// `Variant`.
    MethodCall {
        /// `Struct`.
        receiver: ExprId,
        /// `Struct`.
        method: Name,
        /// `Struct`.
        args: Vec<ExprId>,
        /// Turbofish type arguments written after the method name
        /// (`x.parse::<i32>()`), if any. These are the call-site's explicit
        /// generic arguments; `check_expr` uses them to build the callee's
        /// `FnDef` substitution when the receiver's type does not determine
        /// them (e.g. `str::parse<T>` where `T` is not the receiver type).
        generic_args: Option<Vec<TypeRef>>,
    },
    /// `Variant`.
    Field {
        /// `Struct`.
        receiver: ExprId,
        /// `Struct`.
        field: Name,
    },
    /// `Variant`.
    Index {
        /// `Struct`.
        base: ExprId,
        /// `Struct`.
        index: ExprId,
    },
    /// `Variant`.
    Unary {
        /// `Struct`.
        op: UnOp,
        /// `Struct`.
        expr: ExprId,
    },
    /// `Variant`.
    Binary {
        /// `Struct`.
        op: BinOp,
        /// `Struct`.
        lhs: ExprId,
        /// `Struct`.
        rhs: ExprId,
    },
    /// `Variant`.
    Cast {
        /// `Struct`.
        expr: ExprId,
        /// `Struct`.
        ty: TypeRef,
    },
    /// `Variant`.
    Ref {
        /// `Struct`.
        expr: ExprId,
        /// `Struct`.
        mutability: Mutability,
    },
    /// `Variant`.
    Assign {
        /// `Struct`.
        lhs: ExprId,
        /// `Struct`.
        rhs: ExprId,
    },
    /// `Variant`.
    Return {
        /// `Struct`.
        value: Option<ExprId>,
    },
    /// `Variant`.
    Break {
        /// `Struct`.
        value: Option<ExprId>,
    },
    /// `Variant`.
    Continue,
    /// `Variant`.
    Closure {
        /// `Struct`.
        params: Vec<PatId>,
        /// Per-param type annotations written in source (`|x: &i32| ..`).
        /// `Pat::Binding` has no `ty` field, so without this the annotation
        /// is lost at HIR lowering — the typeck closure arm can then only
        /// seed params from an expected `fn(..)` sig, and a closure used
        /// standalone (`let f = |x: &i32| *x; f(&n)`) gets fresh unbound
        /// vars, making `*x` fail with "cannot dereference non-pointer
        /// type". Parallel to `params`; `None` where unannotated.
        param_tys: Vec<Option<TypeRef>>,
        /// `Struct`.
        body: ExprId,
        /// `Struct`.
        is_move: bool,
    },
    /// `Array`.
    Array(Vec<ExprId>),
    /// `Tuple`.
    Tuple(Vec<ExprId>),
    /// `let <pat> = <value>` — a named-binding statement (and the only place a
    /// new local is introduced). The pattern is bound into the local
    /// environment when this is converted to THIR `Stmt::Let`.
    Let {
        /// `Struct`.
        pat: PatId,
        /// Span of the pattern (specifically the bound identifier), for
        /// precise LSP rename edits. Without it, a rename used the whole
        /// `let` statement's span and clobbered the initializer.
        pat_span: Span,
        /// `Struct`.
        value: ExprId,
        /// Optional type annotation written after the pattern (`let x: T = ..`).
        /// Without it, `let r: Result<M, i32> = Result::Ok(M { .. })` bound
        /// `r` to the *initializer's* type with unconstrained generic args —
        /// every subsequent use of `r` saw `Result<?t, ?e>` instead of
        /// `Result<M, i32>`, and generic methods dispatched on `r` (`.map`,
        /// `.map_or`, …) instantiated against fresh vars rather than the
        /// declared element type.
        ty: Option<TypeRef>,
    },
    /// `Variant`.
    Struct {
        /// `Struct`.
        path: Path,
        #[doc = "field"]
        fields: Vec<(Name, ExprId)>,
        /// `Struct`.
        spread: Option<ExprId>,
    },
    /// `Variant`.
    Range {
        /// `Struct`.
        start: Option<ExprId>,
        /// `Struct`.
        end: Option<ExprId>,
        /// `Struct`.
        inclusive: bool,
    },
    /// `e.await` — suspends until the future `e` resolves. Lowered by the
    /// async desugaring pass (`lower_async`) into a poll loop.
    /// `Struct`.
    Await {
        /// expr field.
        expr: ExprId,
    },
    /// The `?` operator: `expr?`. Lowers to an early-return on the error/None
    /// branch. `expr` is the operand (a `Result<T, E>` or `Option<T>`).
    Try {
        /// expr field.
        expr: ExprId,
    },
    /// GSX view expression (GSX-in-Glyim §4.1, finding F7): the element
    /// structure is preserved into the middle of the compiler — NOT desugared
    /// to a call tree. The dedicated `glyim-gsx` stage lowers it to VIR/
    /// blueprints/patches; typeck validates it against dialect schemas.
    Gsx(Box<GsxExpr>),
    /// `Variant`.
    Err,
}

/// A GSX element in the HIR (§3): tag, attributes, children.
#[derive(Clone, Debug)]
pub struct GsxExpr {
    /// Tag (classification per §3.2).
    pub tag: GsxTag,
    /// Attributes in source order.
    pub attrs: Vec<GsxAttrHIR>,
    /// Children in source order.
    pub children: Vec<GsxChildHIR>,
    /// Written as `<tag/>`.
    pub self_closing: bool,
}

/// Tag classification (§3.2): intrinsic / dialect-namespaced / component.
#[derive(Clone, Debug)]
pub enum GsxTag {
    /// Lowercase intrinsic — resolved through the dialect schema.
    Intrinsic(Name),
    /// `<ns:tag>` — host-specific element (§3.2).
    Dialect(Name, Name),
    /// Uppercase / path — resolved through the def-map like any item.
    Component(Vec<Name>),
}

/// One attribute in the HIR.
#[derive(Clone, Debug)]
pub enum GsxAttrHIR {
    /// `name=value`.
    Plain {
        /// Attribute name.
        name: Name,
        /// `Value`.
        value: GsxAttrValue,
    },
    /// `ns:name=value` — `on:`/`class:`/`style:`/`bind:` directives (§3.2).
    Directive {
        /// Directive namespace (`on`, `class`, `style`, `bind`).
        ns: Name,
        /// Directive sub-name (`click`, `warn`, `width`, `value`).
        name: Name,
        /// `Value`.
        value: GsxAttrValue,
    },
    /// `{..props}` — spread a struct value's fields as attributes (§3.2).
    Spread(ExprId),
}

/// An attribute value: constant string, bare (`= true`), or a hole expr.
#[derive(Clone, Debug)]
pub enum GsxAttrValue {
    /// `="lit"` — the interned literal body.
    Lit(Name),
    /// Bare attribute — `true` (§3.2).
    Bare,
    /// `={expr}` — a hole expression allocated in the body.
    Expr(ExprId),
}

/// One child of a GSX element in the HIR.
#[derive(Clone, Debug)]
pub enum GsxChildHIR {
    /// Text is always a string literal (§3.2); the interned content keeps
    /// interpolation holes verbatim (`"Count: {s.count}"`) — the GSX stage
    /// splits them at VIR time.
    Text(Name),
    /// `{expr}` dynamic child (§3.2).
    Expr(ExprId),
    /// A nested element.
    Node(Box<GsxExpr>),
    /// `{for pat in iter by key { body }}` keyed-iteration region (§7.6):
    /// the pattern, iterable and optional key expressions, plus the body
    /// fragment's children (GSX nodes/text/holes).
    For {
        /// Loop pattern (`PatId` into the body arena).
        pat: PatId,
        /// Iterable expression.
        iter: ExprId,
        /// Key expression (`by <expr>`), when present.
        key: Option<ExprId>,
        /// Body fragment children.
        body: Vec<GsxChildHIR>,
    },
}

#[derive(Clone, Debug)]
/// `MatchArm`.
pub struct MatchArm {
    /// `Struct`.
    pub pat: PatId,
    /// `Struct`.
    pub guard: Option<ExprId>,
    /// `Struct`.
    pub body: ExprId,
}

#[derive(Clone, Debug)]
/// `Pat`.
pub enum Pat {
    /// `Variant`.
    Wild,
    /// `Variant`.
    Binding {
        /// `Struct`.
        name: Name,
        /// `Struct`.
        mutability: Mutability,
        /// `Struct`.
        subpattern: Option<PatId>,
    },
    /// `ref x` / `ref mut x` — binds a *reference* to the matched place
    /// instead of moving/copying it. A distinct variant (rather than a
    /// `bool` field on `Binding`) so the 50+ existing `Pat::Binding`
    /// sites need no edit. `Option::Some(ref v) => *v` requires this;
    /// without it the `ref` was dropped and `v` typed `T`, so `*v`
    /// reported "cannot dereference non-pointer type".
    RefBinding {
        /// `Struct`.
        name: Name,
        /// Mutability of the *binding* (`ref mut` → `Mut`).
        mutability: Mutability,
        /// Mutability of the *reference* (`ref mut` → `&mut T`).
        ref_mutability: Mutability,
        /// `Struct`.
        subpattern: Option<PatId>,
    },
    /// `Variant`.
    Struct {
        /// `Struct`.
        path: Path,
        #[doc = "field"]
        fields: Vec<(Name, PatId)>,
        /// `Struct`.
        rest: bool,
    },
    /// `Tuple`.
    Tuple(Vec<PatId>),
    /// `Slice` (`[a, b]`, `[a, .., c]`, `[a, ..rest, c]`). `rest` is
    /// `Some` when the pattern contains `..`: it binds the middle
    /// (a synthesized wild for a bare `..`, the written pattern for
    /// `..rest`). Without it the pattern requires the exact length.
    Slice {
        /// Elements before the `..`.
        prefix: Vec<PatId>,
        /// The `..` middle: `Some` binds the remainder.
        rest: Option<PatId>,
        /// Elements after the `..`.
        suffix: Vec<PatId>,
    },
    /// `Or`.
    Or(Vec<PatId>),
    /// `Literal`.
    Literal(Literal),
    /// `Variant`.
    Range {
        /// `Struct`.
        start: Option<Literal>,
        /// `Struct`.
        end: Option<Literal>,
        /// `Struct`.
        inclusive: bool,
    },
    /// `Path`.
    Path(Path),
    /// `Variant`.
    Err,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// `Literal`.
pub enum Literal {
    /// `Int`.
    Int(i128, Option<IntTy>),
    /// `Uint`.
    Uint(u128, Option<UintTy>),
    /// `Float`.
    Float(u64, FloatTy),
    /// `Bool`.
    Bool(bool),
    /// `Char`.
    Char(char),
    /// `String`.
    String(Name),
    /// `Variant`.
    Unit,
}

mod lower;

/// `pipeline_api`.
pub mod pipeline_api;
#[cfg(test)]
mod tests;
/// `where_clause`.
pub mod where_clause;

impl Body {
    /// Allocate a new expression with its span. This is the ONLY correct way
    /// to add an expression — it guarantees `exprs` and `expr_spans` stay
    /// in sync.
    #[inline]
    pub fn alloc_expr(&mut self, expr: Expr, span: Span) -> ExprId {
        debug_assert_eq!(
            self.exprs.len(),
            self.expr_spans.len(),
            "Body::alloc_expr: exprs and expr_spans out of sync before push"
        );
        let id = self.exprs.push(expr);
        self.expr_spans.push(span);
        id
    }

    /// Convenience: allocate a `Expr::Missing` placeholder.
    #[inline]
    pub fn alloc_missing(&mut self, span: Span) -> ExprId {
        self.alloc_expr(Expr::Missing, span)
    }

    /// Runtime invariant check. Call this after body construction.
    pub fn verify_invariants(&self) -> Result<(), String> {
        if self.exprs.len() != self.expr_spans.len() {
            return Err(format!(
                "Body invariant violated: exprs has {} entries but expr_spans has {}",
                self.exprs.len(),
                self.expr_spans.len()
            ));
        }
        Ok(())
    }
}
