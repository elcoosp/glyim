use crate::adt_def::AdtDef;
use crate::flags::TypeFlags;
use crate::predicate::Predicate;
use crate::region::{BoundRegionKind, Region};
use crate::substitution::*;
use crate::ty::*;
use glyim_core::AdtId;
use glyim_core::def_id::OpaqueTyId;
use glyim_core::interner::Name;
use glyim_core::primitives::{Abi, Mutability, Safety};
use std::fmt;

/// `TypeLookup`.
pub trait TypeLookup {
    /// `ty_kind`.
    fn ty_kind(&self, ty: Ty) -> &TyKind;
    /// `ty_flags`.
    fn ty_flags(&self, ty: Ty) -> TypeFlags;
    /// `substitution_args`.
    fn substitution_args(&self, sub: Substitution) -> &[GenericArg];
    /// `name_str`.
    fn name_str(&self, name: Name) -> &str;
    /// `unknown_ty`.
    ///
    /// Plan §6 M3.4 / §5.2 CT-2: the tokenless fill face (formerly
    /// `error_ty`). Used for missing lookups — it asserts nothing about
    /// diagnostics, unlike the token-carrying `TyKind::Error`.
    fn unknown_ty(&self) -> Ty;
    /// Returns `true` if the given ADT has interior mutability (contains `UnsafeCell`).
    fn is_interior_mutable_adt(&self, _adt_id: AdtId) -> bool {
        false
    }
    /// Returns the `AdtDef` for the given ADT, if registered.
    /// Default returns `None`.
    fn adt_def(&self, _adt_id: AdtId) -> Option<&AdtDef> {
        None
    }
    /// Returns the concrete hidden type for an opaque type (`impl Trait` /
    /// `type X = impl Trait` position), if it has been resolved at its
    /// defining use. Used by auto-trait computation (§7.2) to recurse into the
    /// underlying type rather than assuming zero auto traits. Defaults to
    /// `None` (no hidden type known — treated as no auto traits).
    fn opaque_hidden_ty(&self, _id: OpaqueTyId) -> Option<Ty> {
        None
    }
    /// Whether the ADT has a `Drop` impl (or is an owning builtin).
    /// Default `false`; the concrete contexts override from their
    /// `drop_impls` sets.
    fn has_drop_impl(&self, _adt_id: AdtId) -> bool {
        false
    }

    /// `is_copy` — the single structural definition shared by `TyCtx`
    /// and `TyCtxMut` (GAP-0014): primitives, shared refs, raw pointers,
    /// fn pointers/items, arrays/tuples of Copy, and ADTs with no `Drop`
    /// impl whose fields are all Copy under the substitution. (The two
    /// contexts previously carried divergent copies of this logic.)
    fn is_copy(&self, ty: Ty) -> bool {
        let mut visited = rustc_hash::FxHashSet::default();
        self.is_copy_rec(ty, &mut visited)
    }

    /// Recursive worker for [`TypeLookup::is_copy`]; `visited` guards
    /// recursive ADTs (a revisit conservatively reads as non-Copy).
    fn is_copy_rec(&self, ty: Ty, visited: &mut rustc_hash::FxHashSet<Ty>) -> bool {
        match self.ty_kind(ty) {
            TyKind::Bool | TyKind::Int(_) | TyKind::Uint(_) | TyKind::Float(_) | TyKind::Char => {
                true
            }
            TyKind::Never | TyKind::Unit => true,
            TyKind::FnPtr(_) | TyKind::FnDef(_, _) => true,
            // Shared references are `Copy`; `&mut` is not.
            TyKind::Ref(_, _, m) => *m == Mutability::Not,
            // Raw pointers ARE Copy in Rust.
            TyKind::RawPtr(_, _) => true,
            TyKind::Slice(_) => false,
            TyKind::Array(inner, _) => self.is_copy_rec(*inner, visited),
            TyKind::Tuple(substs) => {
                for arg in self.substitution_args(*substs) {
                    if let GenericArg::Ty(t) = arg
                        && !self.is_copy_rec(*t, visited)
                    {
                        return false;
                    }
                }
                true
            }
            TyKind::Adt(adt_id, substs) => {
                if self.has_drop_impl(*adt_id) {
                    return false;
                }
                if !visited.insert(ty) {
                    return false;
                }
                // Struct fields live in `def.fields`; enum payloads in
                // `variants[].fields` — consult the kind-appropriate
                // source (an empty source must not vacuously pass for a
                // struct whose `variants` list is unpopulated).
                let result = match self.adt_def(*adt_id) {
                    Some(adt) => match adt.kind {
                        crate::adt_def::AdtKind::Struct => adt
                            .fields
                            .iter()
                            .all(|f| self.is_copy_field(f.ty, *substs, visited)),
                        crate::adt_def::AdtKind::Enum => adt.variants.iter().all(|v| {
                            v.fields
                                .iter()
                                .all(|f| self.is_copy_field(f.ty, *substs, visited))
                        }),
                        crate::adt_def::AdtKind::Union => false,
                    },
                    None => false,
                };
                visited.remove(&ty);
                result
            }
            _ => false,
        }
    }

    /// `is_copy` for one ADT field type, resolving a `Param` field
    /// through the ADT instantiation's substitution first.
    /// `is_copy` for one ADT field type, resolving a `Param` field
    /// through the ADT instantiation's substitution first. Worker for
    /// [`TypeLookup::is_copy`].
    fn is_copy_field(
        &self,
        field_ty: Ty,
        substs: Substitution,
        visited: &mut rustc_hash::FxHashSet<Ty>,
    ) -> bool {
        if let TyKind::Param(param) = self.ty_kind(field_ty) {
            return match self.substitution_args(substs).get(param.index as usize) {
                Some(GenericArg::Ty(t)) => self.is_copy_rec(*t, visited),
                _ => false,
            };
        }
        self.is_copy_rec(field_ty, visited)
    }

    /// Returns the type of the field at the given index in the ADT.
    /// Default implementation uses `adt_def`; returns `unknown_ty()` if
    /// not found (CT-2 M3.4: a missing lookup is a fill, not a reported
    /// error).
    fn field_ty(&self, adt_id: AdtId, field_idx: usize) -> Ty {
        self.adt_def(adt_id)
            .and_then(|def| {
                // Use as_slice().get() to avoid debug_assert! in IndexVec::get()
                // which panics on out-of-bounds even though the method returns Option.
                def.fields.as_slice().get(field_idx).map(|f| f.ty)
            })
            .unwrap_or_else(|| self.unknown_ty())
    }

    /// Build (intern) a fresh `Ty` from `kind`.
    ///
    /// The default returns `unknown_ty()` — safe for `TyCtxMut`, whose
    /// real `mk_ty` requires `&mut self`. `TyCtx` (frozen, `mk_ty(&self)`)
    /// overrides with the real implementation.
    ///
    /// Used by [`subst_ty_in`](Self::subst_ty_in) and by the recursive
    /// `Deref`-on-`Vec<T>` arm in `Place::ty` / `Place::ty_mut`.
    fn intern_ty(&self, _kind: TyKind) -> Ty {
        self.unknown_ty()
    }

    /// Substitute a type's `Param(i)` leaves with `subst[i]`.
    ///
    /// **Default substitutes only a top-level `Param`.** Safe on
    /// `&dyn TypeLookup` where the underlying context is `TyCtxMut`
    /// (`mk_ty` requires `&mut self`). `TyCtx` overrides to recurse into
    /// `Adt`/`Tuple`/`Ref`/`RawPtr`/`Slice`/`Array`.
    ///
    /// Needed by `Place::ty` on a generic ADT's field: `wrap.v` for
    /// `struct Wrap<T> { v: Vec<T> }` is `Adt(1020, [Param(0)])` — a
    /// *nested* Param that leaf-only substitution leaves in place, so
    /// `Index` then extracts `Param(0)`. See `KNOWN_GAPS` §3.4 Bug A.
    fn subst_ty_in(&self, ty: Ty, subst: Substitution) -> Ty {
        if let TyKind::Param(p) = self.ty_kind(ty) {
            return self
                .substitution_args(subst)
                .get(p.index as usize)
                .and_then(|a| match a {
                    GenericArg::Ty(t) => Some(*t),
                    _ => None,
                })
                .unwrap_or(ty);
        }
        ty
    }
}

const MAX_DISPLAY_DEPTH: u32 = 10;

/// `PrintTy`.
pub struct PrintTy<'a, L: TypeLookup> {
    ty: Ty,
    lookup: &'a L,
    depth: u32,
}

impl<'a, L: TypeLookup> PrintTy<'a, L> {
    /// new.
    pub fn new(ty: Ty, lookup: &'a L) -> Self {
        Self {
            ty,
            lookup,
            depth: 0,
        }
    }
    fn nested(&self, ty: Ty) -> Self {
        Self {
            ty,
            lookup: self.lookup,
            depth: self.depth + 1,
        }
    }
}

impl<L: TypeLookup> fmt::Display for PrintTy<'_, L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.depth > MAX_DISPLAY_DEPTH {
            return write!(f, "…");
        }
        match self.lookup.ty_kind(self.ty) {
            TyKind::Bool => write!(f, "bool"),
            TyKind::Never => write!(f, "!"),
            TyKind::Unit => write!(f, "()"),
            TyKind::Int(i) => write!(f, "{}", i.name()),
            TyKind::Uint(u) => write!(f, "{}", u.name()),
            TyKind::Float(fl) => write!(f, "{}", fl.name()),
            TyKind::Char => write!(f, "char"),
            TyKind::String => write!(f, "str"),
            TyKind::Unknown => write!(f, "<unknown>"),
            TyKind::Error(_) => write!(f, "<error>"),
            TyKind::Infer(InferVar::Ty(v)) => write!(f, "?ty{}", v.to_raw()),
            TyKind::Infer(InferVar::Int(v)) => write!(f, "?int{}", v.to_raw()),
            TyKind::Infer(InferVar::Float(v)) => write!(f, "?float{}", v.to_raw()),
            TyKind::Ref(_, ty, Mutability::Mut) => write!(f, "&mut {}", self.nested(*ty)),
            TyKind::Ref(_, ty, Mutability::Not) => write!(f, "&{}", self.nested(*ty)),
            TyKind::RawPtr(ty, Mutability::Mut) => write!(f, "*mut {}", self.nested(*ty)),
            TyKind::RawPtr(ty, Mutability::Not) => write!(f, "*const {}", self.nested(*ty)),
            TyKind::Slice(ty) => write!(f, "[{}]", self.nested(*ty)),
            TyKind::Array(ty, _) => write!(f, "[{}; _]", self.nested(*ty)),
            TyKind::Tuple(substs) => {
                let args = self.lookup.substitution_args(*substs);
                write!(f, "(")?;
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match arg {
                        GenericArg::Ty(t) => write!(f, "{}", self.nested(*t))?,
                        GenericArg::Lifetime(_) => write!(f, "'_")?,
                        GenericArg::Const(_) => write!(f, "{{const}}")?,
                    }
                }
                write!(f, ")")
            }
            TyKind::FnPtr(sig) => {
                if sig.unsafety == Safety::Unsafe {
                    write!(f, "unsafe ")?;
                }
                if sig.abi != Abi::Glyim {
                    write!(f, "extern \"{}\" ", sig.abi.name())?;
                }
                write!(f, "fn(")?;
                let inputs = self.lookup.substitution_args(sig.inputs);
                for (i, arg) in inputs.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match arg {
                        GenericArg::Ty(t) => write!(f, "{}", self.nested(*t))?,
                        _ => write!(f, "_")?,
                    }
                }
                if sig.c_variadic {
                    if !inputs.is_empty() {
                        write!(f, ", ")?;
                    }
                    write!(f, "...")?;
                }
                write!(f, ")")?;
                write!(f, " -> {}", self.nested(sig.output))
            }
            TyKind::Adt(adt_id, substs) => {
                write!(f, "Adt{}", adt_id.to_raw())?;
                if !substs.is_empty() {
                    write!(f, "<")?;
                    let args = self.lookup.substitution_args(*substs);
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        match arg {
                            GenericArg::Ty(t) => write!(f, "{}", self.nested(*t))?,
                            GenericArg::Lifetime(_) => write!(f, "'_")?,
                            GenericArg::Const(_) => write!(f, "{{const}}")?,
                        }
                    }
                    write!(f, ">")?;
                }
                Ok(())
            }
            TyKind::FnDef(fn_id, substs) => {
                write!(f, "FnDef{}", fn_id.to_raw())?;
                if !substs.is_empty() {
                    write!(f, "<...>")?;
                }
                Ok(())
            }
            TyKind::Closure(closure_id, substs) => {
                write!(f, "Closure{}", closure_id.to_raw())?;
                if !substs.is_empty() {
                    write!(f, "<...>")?;
                }
                Ok(())
            }
            TyKind::Dynamic(preds, region) => {
                write!(f, "dyn ")?;
                let predicates = preds.as_ref().skip_binder().as_ref();
                for (i, pred) in predicates.iter().enumerate() {
                    if i > 0 {
                        write!(f, " + ")?;
                    }
                    match pred {
                        Predicate::Trait(tp) => {
                            write!(f, "Trait{}", tp.trait_ref.def_id.to_raw())?;
                        }
                        _ => write!(f, "?")?,
                    }
                }
                match region {
                    Region::Static => write!(f, " + 'static")?,
                    Region::Placeholder(p) => write!(f, " + '!{}", p.index)?,
                    _ => {}
                }
                Ok(())
            }
            TyKind::Opaque(opaque_id, substs) => {
                write!(f, "Opaque{}", opaque_id.to_raw())?;
                if !substs.is_empty() {
                    write!(f, "<...>")?;
                }
                Ok(())
            }
            TyKind::Projection(proj) => {
                write!(f, "<")?;
                let args = self.lookup.substitution_args(proj.trait_ref.substs);
                if args.len() == 1 {
                    if let GenericArg::Ty(t) = args[0] {
                        write!(f, "{}", self.nested(t))?;
                    } else {
                        write!(f, "?")?;
                    }
                } else {
                    write!(f, "?")?;
                }
                write!(
                    f,
                    " as Trait{}>::{}",
                    proj.trait_ref.def_id.to_raw(),
                    self.lookup.name_str(proj.item_name)
                )
            }
            TyKind::Param(param) => write!(f, "{}", self.lookup.name_str(param.name)),
            TyKind::Bound(var, bound) => match bound.kind {
                BoundTyKind::Param(n) => write!(f, "{}", self.lookup.name_str(n)),
                BoundTyKind::Anon => write!(f, "?{var}"),
            },
        }
    }
}

/// Display a region in type position, given a `TypeLookup` for resolving names.
pub fn write_region<L: TypeLookup>(
    f: &mut fmt::Formatter<'_>,
    region: &Region,
    lookup: &L,
) -> fmt::Result {
    match region {
        Region::Static => write!(f, "'static"),
        Region::EarlyBound(e) => write!(f, "'{}", e.index),
        Region::LateBound(_, _idx, kind) => match kind {
            BoundRegionKind::BrNamed(name) => write!(f, "'{}", lookup.name_str(*name)),
            BoundRegionKind::BrAnon(n) => write!(f, "'_{n}"),
            BoundRegionKind::BrEnv => write!(f, "'_env"),
        },
        Region::Var(v) => write!(f, "'?{}", v.to_raw()),
        Region::Placeholder(p) => match &p.bound {
            BoundRegionKind::BrNamed(name) => write!(f, "'!{}", lookup.name_str(*name)),
            BoundRegionKind::BrAnon(_) => write!(f, "'!{}", p.index),
            BoundRegionKind::BrEnv => write!(f, "'!env"),
        },
        Region::Erased => Ok(()),
        Region::Error => write!(f, "'<error>"),
    }
}

/// `DebugTy`.
pub struct DebugTy<'a, L: TypeLookup>(pub PrintTy<'a, L>);

impl<L: TypeLookup> fmt::Debug for DebugTy<'_, L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
