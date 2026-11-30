//! Plan §6 M3.4 / §5.2 CT-4 — `MonoTy`/`NormalizedTy` scaffolding, and
//! plan §6 M5.3 — the `Instance`/`Symbol` single-mangler seam.
//!
//! CT-4 requires the codegen boundary to consume only fully monomorphic,
//! normalized, region-erased types, so `Projection`/`Param`/`Infer`
//! cannot reach LLVM. This module is the type-level first step of that
//! rule (M5.3 retargets the backends onto `CodegenItem`): a
//! [`NormalizedTy`] is a type with no inference variables left, and a
//! [`MonoTy`] is a normalized type with no generic parameters,
//! projections, or diagnostics-carrying/unknown forms either.
//!
//! Both wrappers are deliberately *not* constructible except through the
//! validating constructors — an unnormalized type cannot be wrapped and
//! then silently passed downstream, and neither wrapper can be forged
//! from a raw `Ty` handle.
//!
//! # The symbol seam (M5.3)
//!
//! [`Instance`] is the `(FnDefId, Substitution)` pair that identifies one
//! monomorphized instantiation; [`Symbol`] is the linker-visible name it
//! mangles to. Every spelling is minted by exactly one private formatter
//! behind the typed constructors — before this seam the codebase minted
//! symbols in four places (`mangle_fn_symbol`, the closure fallback in
//! the pipeline's lower phase, the empty-CGU fallback in the emit phase,
//! and a `format!("{item:?}")` Debug fallback for non-function mono
//! items), and the Debug fallback produced non-LLVM-safe spellings
//! (spaces/braces) for drop glue, statics, and consts. The mangler is
//! injective over its identities and `Symbol::parse` round-trips every
//! glyim-mangled spelling (proptest-pinned in `tests/symbol_proptests`).

use crate::Ty;
use crate::substitution::Substitution;
use crate::ty::TyKind;
use crate::ty_ctx::TyCtx;
use glyim_core::def_id::{ClosureId, ConstDefId, FnDefId, StaticDefId};

/// Why a type is not fully monomorphic (plan §6 M3.4 / M5.3).
///
/// The error names the exact CT-4 class the offending kind belongs to;
/// M5.3's `CodegenItem` boundary upgrades these to diagnostics with
/// spans, the scaffold keeps them plain so the wrapping sites stay
/// mechanical.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MonoError {
    /// A `TyKind::Infer` variable survived normalization.
    UnresolvedInfer,
    /// A `TyKind::Param` generic parameter reached the boundary.
    GenericParam,
    /// A `TyKind::Bound` binder variable reached the boundary.
    BoundVar,
    /// A `TyKind::Projection` reached the boundary instead of being
    /// normalized to its defining type.
    Projection,
    /// A token-carrying `TyKind::Error` reached the boundary: the
    /// pipeline must stop on the carried `ErrorGuaranteed` first.
    ErrorTy,
    /// A `TyKind::Unknown` fill reached the boundary: the type was never
    /// known, so there is nothing to monomorphize.
    UnknownTy,
}

/// A type with no inference variables left in it.
///
/// The caller must zonk first (`glyim-typeck::zonk` is the production
/// face); the constructor validates that claim instead of trusting it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NormalizedTy {
    ty: Ty,
}

impl NormalizedTy {
    /// Wrap `ty` if it carries no `TyKind::Infer` variable.
    ///
    /// Returns `None` for unresolved inference variables — the caller
    /// then reports "type annotations needed" instead of lowering a
    /// half-resolved type.
    #[must_use]
    pub fn new(ctx: &TyCtx, ty: Ty) -> Option<Self> {
        if walk_has_infer(ctx, ty) {
            None
        } else {
            Some(Self { ty })
        }
    }

    /// The wrapped, inference-free type.
    #[must_use]
    pub fn ty(self) -> Ty {
        self.ty
    }
}

/// A fully monomorphic type: normalized, generic-parameter-free,
/// projection-free, and neither a diagnosed error nor an unknown fill.
///
/// CT-4: this is the type the codegen boundary (M5.3 `CodegenItem`)
/// will accept; `Projection`/`Param`/`Infer`/`Error`/`Unknown` cannot
/// be wrapped, so they cannot reach the backends through it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MonoTy {
    ty: Ty,
}

impl MonoTy {
    /// Wrap a normalized type if it is fully monomorphic.
    ///
    /// # Errors
    /// [`MonoError`] naming the first non-monomorphic form found in the
    /// type's structure (params and projections are searched
    /// recursively through substitutions' component types).
    pub fn from_normalized(ctx: &TyCtx, normalized: NormalizedTy) -> Result<Self, MonoError> {
        let ty = normalized.ty();
        match ctx.ty_kind(ty) {
            TyKind::Infer(_) => Err(MonoError::UnresolvedInfer),
            TyKind::Param(_) => Err(MonoError::GenericParam),
            TyKind::Bound(_, _) => Err(MonoError::BoundVar),
            TyKind::Projection(_) => Err(MonoError::Projection),
            TyKind::Error(_) => Err(MonoError::ErrorTy),
            TyKind::Unknown => Err(MonoError::UnknownTy),
            TyKind::Never
            | TyKind::Unit
            | TyKind::Bool
            | TyKind::Int(_)
            | TyKind::Uint(_)
            | TyKind::Float(_)
            | TyKind::Char
            | TyKind::String
            | TyKind::FnPtr(_)
            | TyKind::Dynamic(_, _) => Ok(Self { ty }),
            // Composite kinds: the monomorphism obligation flows into
            // the component types through the substitution.
            TyKind::Adt(_, substs)
            | TyKind::FnDef(_, substs)
            | TyKind::Closure(_, substs)
            | TyKind::Opaque(_, substs)
            | TyKind::Tuple(substs) => {
                for arg in ctx.substitution_args(*substs) {
                    if let crate::substitution::GenericArg::Ty(component) = arg {
                        check_component(ctx, *component)?;
                    }
                }
                Ok(Self { ty })
            }
            TyKind::Ref(_, inner, _)
            | TyKind::RawPtr(inner, _)
            | TyKind::Slice(inner)
            | TyKind::Array(inner, _) => {
                check_component(ctx, *inner)?;
                Ok(Self { ty })
            }
        }
    }

    /// The wrapped, fully monomorphic type.
    #[must_use]
    pub fn ty(self) -> Ty {
        self.ty
    }
}

/// Validate one composite component (recursion through the kind spine).
fn check_component(ctx: &TyCtx, ty: Ty) -> Result<(), MonoError> {
    match ctx.ty_kind(ty) {
        TyKind::Infer(_) => Err(MonoError::UnresolvedInfer),
        TyKind::Param(_) => Err(MonoError::GenericParam),
        TyKind::Bound(_, _) => Err(MonoError::BoundVar),
        TyKind::Projection(_) => Err(MonoError::Projection),
        TyKind::Error(_) => Err(MonoError::ErrorTy),
        TyKind::Unknown => Err(MonoError::UnknownTy),
        // Leaf kinds are monomorphic as they stand; nested composites
        // recurse through the same component rules via `MonoTy`'s
        // constructor on the wrapper path. Walk the structure directly
        // to keep the check total without re-wrapping.
        TyKind::Never
        | TyKind::Unit
        | TyKind::Bool
        | TyKind::Int(_)
        | TyKind::Uint(_)
        | TyKind::Float(_)
        | TyKind::Char
        | TyKind::String
        | TyKind::FnPtr(_)
        | TyKind::Dynamic(_, _) => Ok(()),
        TyKind::Adt(_, substs)
        | TyKind::FnDef(_, substs)
        | TyKind::Closure(_, substs)
        | TyKind::Opaque(_, substs)
        | TyKind::Tuple(substs) => {
            for arg in ctx.substitution_args(*substs) {
                if let crate::substitution::GenericArg::Ty(component) = arg {
                    check_component(ctx, *component)?;
                }
            }
            Ok(())
        }
        TyKind::Ref(_, inner, _)
        | TyKind::RawPtr(inner, _)
        | TyKind::Slice(inner)
        | TyKind::Array(inner, _) => check_component(ctx, *inner),
    }
}

/// Does `ty` (transitively) contain an unresolved inference variable?
fn walk_has_infer(ctx: &TyCtx, ty: Ty) -> bool {
    match ctx.ty_kind(ty) {
        TyKind::Infer(_) => true,
        TyKind::Never
        | TyKind::Unit
        | TyKind::Bool
        | TyKind::Int(_)
        | TyKind::Uint(_)
        | TyKind::Float(_)
        | TyKind::Char
        | TyKind::String
        | TyKind::Param(_)
        | TyKind::Bound(_, _)
        | TyKind::Projection(_)
        | TyKind::Error(_)
        | TyKind::Unknown
        | TyKind::FnPtr(_)
        | TyKind::Dynamic(_, _) => false,
        TyKind::Adt(_, substs)
        | TyKind::FnDef(_, substs)
        | TyKind::Closure(_, substs)
        | TyKind::Opaque(_, substs)
        | TyKind::Tuple(substs) => ctx.substitution_args(*substs).iter().any(
            |arg| matches!(arg, crate::substitution::GenericArg::Ty(t) if walk_has_infer(ctx, *t)),
        ),
        TyKind::Ref(_, inner, _)
        | TyKind::RawPtr(inner, _)
        | TyKind::Slice(inner)
        | TyKind::Array(inner, _) => walk_has_infer(ctx, *inner),
    }
}

/// The one mangler input: which family a symbol belongs to and the
/// identity that names it. Every [`Symbol`] in the compiler is minted by
/// [`mangle`] over one of these shapes — no call site formats its own
/// symbol string (plan M5.3: "single mangler").
enum MangledKind {
    /// A monomorphized function instantiation: `__glyim_fn_<def_id>` for
    /// the empty substitution (the legacy non-generic shape) and
    /// `__glyim_fn_<def_id>_<subst_index>_<subst_len>` otherwise.
    Fn {
        def_id: u32,
        subst_index: u32,
        subst_len: u16,
    },
    /// A closure body. Closures live in their own id space
    /// (`ClosureId`), so the spelling carries its own `__glyim_closure_`
    /// prefix instead of sharing the plain-function one — the shared
    /// prefix was a cross-id-space collision hazard the mangler now
    /// makes unrepresentable.
    Closure { closure_id: u32 },
    /// A static item: `__glyim_static_<def_id>`.
    Static { def_id: u32 },
    /// A monomorphized const item: `__glyim_const_<def_id>` or
    /// `__glyim_const_<def_id>_<subst_index>_<subst_len>`.
    Const {
        def_id: u32,
        subst_index: u32,
        subst_len: u16,
    },
    /// Drop glue for one interned type: `__glyim_drop_glue_ty_<ty_raw>`.
    /// The spelling keys on the interned handle (stable within a
    /// deterministic compile; content-based fingerprints are the M6.1
    /// `DefPathHash` territory), replacing the old `format!("{item:?}")`
    /// Debug spelling whose spaces/braces were not even LLVM-safe.
    DropGlue { ty_raw: u32 },
}

/// The single symbol mangler (plan M5.3). Every spelling the compiler
/// mints is produced here, so the definition and every call site that
/// resolves the same identity cannot disagree, and the image is
/// injective over the mangled families with a parseable shape.
fn mangle(kind: MangledKind) -> Symbol {
    let spelling = match kind {
        MangledKind::Fn {
            def_id,
            subst_index,
            subst_len,
        } => {
            if subst_len == 0 {
                format!("__glyim_fn_{def_id}")
            } else {
                format!("__glyim_fn_{def_id}_{subst_index}_{subst_len}")
            }
        }
        MangledKind::Closure { closure_id } => format!("__glyim_closure_{closure_id}"),
        MangledKind::Static { def_id } => format!("__glyim_static_{def_id}"),
        MangledKind::Const {
            def_id,
            subst_index,
            subst_len,
        } => {
            if subst_len == 0 {
                format!("__glyim_const_{def_id}")
            } else {
                format!("__glyim_const_{def_id}_{subst_index}_{subst_len}")
            }
        }
        MangledKind::DropGlue { ty_raw } => format!("__glyim_drop_glue_ty_{ty_raw}"),
    };
    Symbol { spelling }
}

/// A linker-visible symbol: the string a backend emits as the function
/// name, a call site resolves against, and the bytecode string pool
/// carries.
///
/// The type is deliberately opaque: the spelling is minted only by the
/// single mangler ([`mangle`]) through [`Instance::symbol`] (the
/// function family) and the family constructors ([`Symbol::closure`],
/// [`Symbol::extern_fn`], [`Symbol::static_item`], [`Symbol::const_item`],
/// [`Symbol::drop_glue`]), so two sites can never disagree about how an
/// identity is spelled. `as_str` is the read face for the boundaries
/// that genuinely need the string (LLVM function names, the linker, the
/// bytecode emitter).
///
/// # Extern names
///
/// [`Symbol::extern_fn`] carries a user-specified ABI name verbatim —
/// the mangler never rewrites it. A user name that *looks* like a
/// glyim spelling (e.g. an extern named `__glyim_closure_3`) parses as
/// the glyim shape in [`Symbol::parse`]; that ambiguity is the
/// pre-existing linker reality, narrowed by the dedicated closure
/// prefix.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol {
    spelling: String,
}

impl Symbol {
    /// The spelling as passed to LLVM/the linker/the bytecode emitter.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.spelling
    }

    /// Mangle a monomorphized function instantiation (the
    /// [`Instance::symbol`] face; see [`mangle`] for the spelling).
    #[must_use]
    pub fn fn_symbol(def_id: FnDefId, substs: Substitution) -> Self {
        Instance::new(def_id, substs).symbol()
    }

    /// Mangle a closure body (its own `__glyim_closure_` namespace).
    #[must_use]
    pub fn closure(closure_id: ClosureId) -> Self {
        mangle(MangledKind::Closure {
            closure_id: closure_id.to_raw(),
        })
    }

    /// Carry a user-specified extern (ABI) name verbatim.
    ///
    /// The name is *not* mangled: extern fns are resolved by the linker
    /// against the user's spelling, so the compiler must not rewrite it.
    #[must_use]
    pub fn extern_fn(name: &str) -> Self {
        Symbol {
            spelling: name.to_string(),
        }
    }

    /// Mangle a static item (its own `__glyim_static_` namespace).
    #[must_use]
    pub fn static_item(def_id: StaticDefId) -> Self {
        mangle(MangledKind::Static {
            def_id: def_id.to_raw(),
        })
    }

    /// Mangle a (possibly monomorphized) const item.
    #[must_use]
    pub fn const_item(def_id: ConstDefId, substs: Substitution) -> Self {
        mangle(MangledKind::Const {
            def_id: def_id.to_raw(),
            subst_index: substs.index(),
            subst_len: substs.len(),
        })
    }

    /// Mangle drop glue for one interned type.
    #[must_use]
    pub fn drop_glue(ty: Ty) -> Self {
        mangle(MangledKind::DropGlue {
            ty_raw: ty.to_raw(),
        })
    }

    /// Parse a symbol string back to the identity that minted it.
    ///
    /// Inverts every glyim-mangled spelling (`__glyim_fn_*`,
    /// `__glyim_closure_*`, `__glyim_static_*`, `__glyim_const_*`,
    /// `__glyim_drop_glue_ty_*`); any other string is carried verbatim by
    /// the extern family, so the parse is total over the compiler's own
    /// symbol universe. Round-trip and injectivity are proptest-pinned in
    /// `tests/symbol_proptests` (plan M5.3).
    #[must_use]
    pub fn parse(spelling: &str) -> Option<ParsedSymbol> {
        let Some(rest) = spelling.strip_prefix("__glyim_") else {
            return Some(ParsedSymbol::Extern);
        };
        if let Some(rest) = rest.strip_prefix("fn_") {
            return parse_with_optional_substs(rest).map(|(def_id, index, len)| ParsedSymbol::Fn {
                def_id,
                subst_index: index,
                subst_len: len,
            });
        }
        if let Some(rest) = rest.strip_prefix("closure_") {
            return rest
                .parse::<u32>()
                .ok()
                .map(|closure_id| ParsedSymbol::Closure { closure_id });
        }
        if let Some(rest) = rest.strip_prefix("static_") {
            return rest
                .parse::<u32>()
                .ok()
                .map(|def_id| ParsedSymbol::Static { def_id });
        }
        if let Some(rest) = rest.strip_prefix("const_") {
            return parse_with_optional_substs(rest).map(|(def_id, index, len)| {
                ParsedSymbol::Const {
                    def_id,
                    subst_index: index,
                    subst_len: len,
                }
            });
        }
        if let Some(rest) = rest.strip_prefix("drop_glue_ty_") {
            return rest
                .parse::<u32>()
                .ok()
                .map(|ty_raw| ParsedSymbol::DropGlue { ty_raw });
        }
        Some(ParsedSymbol::Extern)
    }
}

/// Parse `<def_id>` or `<def_id>_<index>_<len>` (the shared shape of the
/// function and const families' suffixed spellings).
fn parse_with_optional_substs(rest: &str) -> Option<(u32, u32, u32)> {
    match rest.split_once('_') {
        None => rest.parse::<u32>().ok().map(|def_id| (def_id, 0, 0)),
        Some((def_id, substs)) => {
            let (index, len) = substs.split_once('_')?;
            Some((def_id.parse().ok()?, index.parse().ok()?, len.parse().ok()?))
        }
    }
}

/// A parsed-back symbol identity ([`Symbol::parse`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParsedSymbol {
    /// A function instantiation: the raw fn id plus the substitution
    /// `(index, len)` key (empty substitutions parse to `(0, 0)`).
    Fn {
        /// The raw `FnDefId` the spelling carries.
        def_id: u32,
        /// The interned substitution slot index.
        subst_index: u32,
        /// The interned substitution length.
        subst_len: u32,
    },
    /// A closure body (raw `ClosureId`).
    Closure {
        /// The raw closure id the spelling carries.
        closure_id: u32,
    },
    /// A static item (raw `StaticDefId`).
    Static {
        /// The raw static id the spelling carries.
        def_id: u32,
    },
    /// A const item: raw id plus the substitution `(index, len)` key.
    Const {
        /// The raw const id the spelling carries.
        def_id: u32,
        /// The interned substitution slot index.
        subst_index: u32,
        /// The interned substitution length.
        subst_len: u32,
    },
    /// Drop glue for the interned type handle `ty_raw`.
    DropGlue {
        /// The raw `Ty` handle the spelling carries.
        ty_raw: u32,
    },
    /// A user-specified ABI name, carried verbatim.
    Extern,
}

/// One monomorphized function instantiation: the `(FnDefId, Substitution)`
/// pair that identifies a generic function at concrete type arguments
/// (plan §6 M5.3 / PF-15).
///
/// The pair uniquely identifies the instantiation — two call sites that
/// resolve to the same concrete arguments produce the same [`Symbol`],
/// two different instantiations (e.g. `Option<i32>::unwrap` vs
/// `Option<Option<i32>>::unwrap`) produce different ones — and
/// [`Instance::symbol`] is the *only* way a function spelling enters a
/// backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Instance {
    def_id: FnDefId,
    substs: Substitution,
}

impl Instance {
    /// Pair a function definition with its (possibly empty) substitutions.
    #[must_use]
    pub fn new(def_id: FnDefId, substs: Substitution) -> Self {
        Self { def_id, substs }
    }

    /// The function definition being instantiated.
    #[must_use]
    pub fn def_id(self) -> FnDefId {
        self.def_id
    }

    /// The substitutions the instantiation applies.
    #[must_use]
    pub fn substs(self) -> Substitution {
        self.substs
    }

    /// Mangle this instantiation to its linker-visible [`Symbol`] — the
    /// single-mangler entry point for the function family (plan M5.3).
    ///
    /// The spelling is byte-identical to the legacy `mangle_fn_symbol`
    /// form, so link symbol tables and bytecode wire strings keep their
    /// shape across the seam swap.
    #[must_use]
    pub fn symbol(self) -> Symbol {
        mangle(MangledKind::Fn {
            def_id: self.def_id.to_raw(),
            subst_index: self.substs.index(),
            subst_len: self.substs.len(),
        })
    }
}
