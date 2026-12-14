//! Mid-Level IR — CFG form.
//!
//! [F2] Uses `Ty::UNKNOWN` instead of `Ty::from_raw(0)`.
//! [F9] `Place::ty()` matches on `&TyKind` and extracts `Copy`
//! fields (`Ty`, `Substitution`) without cloning the entire `TyKind`.
#![warn(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

/// MIR well-formedness validator (M5.5): local-declaredness invariant.
pub mod validate;

/// Textual MIR — the `.gmir` round-trippable format (plan M5.7 / CO-2).
pub mod text;

use glyim_core::arena::IndexVec;
use glyim_core::def_id::*;
use glyim_core::def_id::{ConstDefId, FnDefId};
use glyim_core::interner::Name;
use glyim_core::primitives::*;
use glyim_span::Span;
use glyim_type::*;

glyim_core::define_idx!(BasicBlockIdx);
glyim_core::define_idx!(LocalIdx);
glyim_core::define_idx!(VariantIdx);

#[derive(Clone, Debug)]
/// `Body`.
pub struct Body {
    /// `Struct`.
    pub owner: DefId,
    /// `Struct`.
    pub basic_blocks: IndexVec<BasicBlockIdx, BasicBlockData>,
    /// `Struct`.
    pub locals: IndexVec<LocalIdx, LocalDecl>,
    /// `Struct`.
    pub arg_count: usize,
    /// `Struct`.
    pub return_ty: Ty,
    /// `Struct`.
    pub span: Span,
    /// `Struct`.
    pub var_debug_info: Vec<VarDebugInfo>,
}

#[derive(Clone, Debug)]
/// `VarDebugInfo`.
pub struct VarDebugInfo {
    /// `Struct`.
    pub name: Name,
    /// `Struct`.
    pub value: VarDebugInfoValue,
}

#[derive(Clone, Debug)]
/// `VarDebugInfoValue`.
pub enum VarDebugInfoValue {
    /// `Place`.
    Place(Place),
    /// Const item.
    Const(MirConst),
}

#[derive(Clone, Debug)]
/// `BasicBlockData`.
pub struct BasicBlockData {
    /// `Struct`.
    pub statements: Vec<Statement>,
    /// `Struct`.
    pub terminator: Terminator,
}

impl BasicBlockData {
    /// new.
    #[must_use]
    pub fn new(terminator: Terminator) -> Self {
        Self {
            statements: Vec::new(),
            terminator,
        }
    }
}

#[derive(Clone, Debug)]
/// `Statement`.
pub struct Statement {
    /// `Struct`.
    pub kind: StatementKind,
    /// `Struct`.
    pub source_info: SourceInfo,
}

#[derive(Clone, Debug)]
/// `StatementKind`.
pub enum StatementKind {
    /// `Assign`.
    Assign(Place, Rvalue),
    /// `StorageLive`.
    StorageLive(LocalIdx),
    /// `StorageDead`.
    StorageDead(LocalIdx),
    /// `Variant`.
    Nop,
}

#[derive(Clone, Debug)]
/// `Rvalue`.
pub enum Rvalue {
    /// Use item.
    Use(Operand),
    /// `Ref`.
    Ref(Place, BorrowKind),
    /// `BinaryOp`. The operand pair is stored **inline** (plan PF-12 /
    /// M2.7 quick win: no `Box<(Operand, Operand)>` heap allocation per
    /// binary op). Construct through [`Rvalue::binary_op`].
    BinaryOp(BinOp, [Operand; 2]),
    /// `UnaryOp`.
    UnaryOp(UnOp, Operand),
    /// `Aggregate`.
    Aggregate(AggregateKind, Vec<Operand>),
    /// `Discriminant`.
    Discriminant(Place),
    /// `Len`.
    Len(Place),

    /// Dynamic call via vtable.
    Cast(CastKind, Operand, Ty),
    /// `Repeat`.
    Repeat(Operand, MirConst),
}

impl Rvalue {
    /// Smart constructor for [`Rvalue::BinaryOp`]: builds the inline
    /// `[Operand; 2]` payload (plan PF-12 / M2.7 quick win) without any
    /// heap allocation for the pair itself.
    ///
    /// Keeping every construction site on this constructor keeps the
    /// operand-pair representation replaceable: a later MIR-diet slice can
    /// change the payload shape without touching producers.
    pub fn binary_op(op: BinOp, lhs: Operand, rhs: Operand) -> Rvalue {
        Rvalue::BinaryOp(op, [lhs, rhs])
    }
}

#[derive(Clone, Debug)]
/// `AggregateKind`.
pub enum AggregateKind {
    /// `Array`.
    Array(Ty),
    /// `Variant`.
    Tuple,
    /// `Adt`.
    Adt(AdtId, VariantIdx, Substitution),
    /// `Closure`.
    Closure(ClosureId, Substitution),
}

#[derive(Clone, Debug)]
/// `Operand`.
pub enum Operand {
    /// `Copy`.
    Copy(Place),
    /// `Move`.
    Move(Place),
    /// `Constant`.
    Constant(MirConst),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
/// `Place`.
pub struct Place {
    /// `Struct`.
    pub local: LocalIdx,
    /// `Struct`.
    pub projection: Box<[ProjectionElem]>,
}

impl Place {
    /// new.
    #[must_use]
    pub fn new(local: LocalIdx) -> Self {
        Self {
            local,
            projection: Box::new([]),
        }
    }

    /// ty.
    pub fn ty(&self, ctx: &dyn TypeLookup, local_decls: &IndexVec<LocalIdx, LocalDecl>) -> Ty {
        let mut ty = local_decls[self.local].ty;
        // Tracks the variant selected by a `Downcast`, so that a subsequent
        // `Field` projection on an enum reads the correct variant's fields
        // (enum fields live in `AdtDef.variants[variant].fields`, not in the
        // struct-only `AdtDef.fields` used by `field_ty`).
        let mut downcast: Option<VariantIdx> = None;

        for elem in &self.projection {
            ty = match elem {
                ProjectionElem::Deref => match ctx.ty_kind(ty) {
                    TyKind::Ref(_, inner_ty, _) => *inner_ty,
                    TyKind::RawPtr(inner_ty, _) => *inner_ty,
                    // `Deref` on `Vec<T>` (AdtId 1020) is a *trait* deref
                    // (`impl<T> Deref for Vec<T> { type Target = [T]; }`).
                    // `self.v[i]` inside an `impl<T> Iterator for VecIter<T>`
                    // body lowers to `[Deref, Field(0), Deref, Index(..)]` —
                    // the second `Deref` derefs a `Vec<i32>` to `Slice(i32)`.
                    // codegen's `place_ptr` handles the same shape (reads the
                    // Vec header into a slice alloca); here we just need the
                    // resulting *type* so the following `Index` arm's
                    // classification succeeds.
                    TyKind::Adt(adt_id, substs) if adt_id.to_raw() == 1020 => {
                        let args = ctx.substitution_args(*substs);
                        match args.first() {
                            Some(glyim_type::GenericArg::Ty(t)) => ctx.intern_ty(TyKind::Slice(*t)),
                            _ => ctx.unknown_ty(),
                        }
                    }
                    _ => {
                        tracing::error!("Place::ty(): Deref on non-pointer type");
                        ctx.unknown_ty()
                    }
                },
                ProjectionElem::Field(idx) => match ctx.ty_kind(ty) {
                    // A slice `[T]` / `str` (`TyKind::String`) is represented
                    // as a fat pointer `{data_ptr, i64 len}`. Reading `Field(0)`
                    // / `Field(1)` off it yields the data pointer / length —
                    // both 8 bytes. `TypeLookup` is read-only and cannot intern
                    // the exact `&T` type, and the only consumer
                    // (`lower_dynamic_range_slice`) stores the field into a
                    // `Ty::USIZE` local, so returning `Ty::USIZE` for both
                    // slots is both correct in size and type-consistent with
                    // the destination. Needed because
                    // `lower_dynamic_range_slice` derefs a `&[T]` to `[T]` and
                    // then projects `Field(0)`.
                    TyKind::Slice(_) | TyKind::String => Ty::USIZE,
                    // A closure value is `{ fn_ptr, captures... }`: field 0
                    // is the pointer-sized code pointer, fields 1..N are the
                    // captured variables in `substs` order (see
                    // `glyim-lower/src/builder.rs::lower_closure`, which
                    // builds the aggregate as `[fn_operand, capture_0, ..]`).
                    // Codegen reads a capture via `Field(1 + i)`; without
                    // this arm `Place::ty` returned `Error` and codegen
                    // panicked with "Attempted to lower TyKind::Error".
                    TyKind::Closure(_closure_id, substs) => {
                        if idx.to_raw() == 0 {
                            // The code pointer; pointer-sized. Callers that
                            // read it go through the function-pointer path,
                            // not `lower_operand`, so `USIZE` is only ever
                            // used for its size here.
                            Ty::USIZE
                        } else {
                            let args = ctx.substitution_args(*substs);
                            if let Some(GenericArg::Ty(t)) = args.get((idx.to_raw() - 1) as usize) {
                                *t
                            } else {
                                tracing::error!(
                                    "Place::ty(): Field({}) out of bounds for closure with {} captures",
                                    idx.to_raw(),
                                    args.len()
                                );
                                ctx.unknown_ty()
                            }
                        }
                    }
                    TyKind::Tuple(substs) => {
                        let args = ctx.substitution_args(*substs);
                        if let Some(GenericArg::Ty(field_ty)) = args.get(idx.to_raw() as usize) {
                            *field_ty
                        } else {
                            tracing::error!("Place::ty(): Field index out of bounds for tuple");
                            ctx.unknown_ty()
                        }
                    }
                    TyKind::Adt(adt_id, substs) => {
                        let sub_args = ctx.substitution_args(*substs);
                        let field_idx = idx.to_raw() as usize;
                        let field_ty = if let Some(adt_def) = ctx.adt_def(*adt_id) {
                            // Structs carry their fields in `AdtDef.fields`. For
                            // enums, the field lives in a variant's
                            // `fields`; prefer the downcast variant, else the
                            // first variant that actually has a field at this
                            // index (enums lay the value field out at a fixed
                            // offset regardless of which variant is active, so a
                            // bare `Field` on the enum local still reads the
                            // right slot). Fall back to the first variant.
                            let struct_field =
                                adt_def.fields.as_slice().get(field_idx).map(|f| f.ty);
                            struct_field
                                .or_else(|| {
                                    let variant = downcast
                                        .and_then(|vi| adt_def.variants.get(vi.to_raw() as usize))
                                        .or_else(|| {
                                            adt_def
                                                .variants
                                                .iter()
                                                .find(|v| v.fields.len() > field_idx)
                                        })
                                        .or_else(|| adt_def.variants.first());
                                    variant.and_then(|v| {
                                        v.fields.as_slice().get(field_idx).map(|f| f.ty)
                                    })
                                })
                                .unwrap_or_else(|| ctx.field_ty(*adt_id, field_idx))
                        } else {
                            ctx.field_ty(*adt_id, field_idx)
                        };
                        // Monomorphization: a generic ADT's variant field type
                        // may reference `Param(i)`, which must be substituted
                        // with the ADT's own `substs[i]` so that e.g. `Poll<T>`'s
                        // `Ready(T)` field resolves to the concrete `T` (e.g.
                        // `i32`) instead of a bare `Param`. Read-only
                        // `TypeLookup` cannot intern, but substituting a leaf
                        // `Param` for an already-interned concrete handle needs
                        // no allocation.
                        // Recursive substitution via `TypeLookup::subst_ty`.
                        // The trait default only substitutes a top-level
                        // `Param`; `TyCtx` overrides to recurse. See
                        // KNOWN_GAPS §3.4 Bug A.
                        let _ = &sub_args; // keep the earlier binding live
                        TypeLookup::subst_ty_in(ctx, field_ty, *substs)
                    }
                    // §3.8: `Unit`/`Never` have no fields. A `Field` projection
                    // here is benign — the polymorphize pass calls `Place::ty`
                    // on every place to recover parameter references, and any
                    // place whose base is `()` or `!` will land here. Return
                    // `unknown_ty()` silently; do NOT log (the log fires on every
                    // `Vec::new() + push` build via the call at
                    // `polymorphize::mark_used_params_in_place`).
                    TyKind::Unit | TyKind::Never => ctx.unknown_ty(),
                    _ => {
                        tracing::error!("Place::ty(): Field projection on non-tuple/ADT type");
                        ctx.unknown_ty()
                    }
                },
                ProjectionElem::Index(_) => match ctx.ty_kind(ty) {
                    TyKind::Array(inner_ty, _) => *inner_ty,
                    TyKind::Slice(inner_ty) => *inner_ty,
                    // STR-INDEX: a `str` / `String` indexes to a `u8` byte.
                    // Codegen already lowers a str index to a `{ptr, len}`
                    // data-pointer GEP + `i8` load, so the element type
                    // here must be `u8`. Without this arm, `"abc"[0]`
                    // tripped the "Index on non-array/slice type"
                    // invariant and returned `Ty::UNKNOWN`.
                    TyKind::String => Ty::U8,
                    // `Vec<T>` (AdtId 1020) indexes like `[T]`; typeck
                    // accepts it (`get_index_info`), so the MIR element type
                    // must be `T` too or `place.ty()` yields `ERROR` and the
                    // load is mis-typed.
                    TyKind::Adt(adt_id, substs) if adt_id.to_raw() == 1020 => ctx
                        .substitution_args(*substs)
                        .first()
                        .and_then(|a| match a {
                            glyim_type::GenericArg::Ty(t) => Some(*t),
                            _ => None,
                        })
                        .unwrap_or(Ty::UNKNOWN),
                    _ => {
                        tracing::error!("Place::ty(): Index on non-array/slice type");
                        ctx.unknown_ty()
                    }
                },
                ProjectionElem::Downcast(variant_idx) => {
                    // Downcast selects the variant; the variant's fields are
                    // accessed via `Field` projections. Record the variant so a
                    // following `Field` reads the right variant's field types.
                    downcast = Some(*variant_idx);
                    ty
                }
                ProjectionElem::ConstantIndex {
                    offset: _,
                    min_length: _,
                    from_end: _,
                } => {
                    // Constant index returns the element type of the array/slice.
                    match ctx.ty_kind(ty) {
                        TyKind::Array(inner_ty, _) | TyKind::Slice(inner_ty) => *inner_ty,
                        TyKind::String => Ty::U8,
                        _ => {
                            tracing::error!("Place::ty(): ConstantIndex on non-array/slice type");
                            ctx.unknown_ty()
                        }
                    }
                }
                ProjectionElem::Subslice {
                    from: _,
                    to: _,
                    from_end: _,
                } => {
                    // A subslice projection yields a slice type `[T]`. If the
                    // base is already a slice, keep it unchanged (the common
                    // `[T]`/`&[T]` slicing case). If the base is an array
                    // `[T; N]`, the read-only `TypeLookup` cannot intern a new
                    // `[T; len]` type, so we fall back to the element type; the
                    // allocating `ty_mut` computes the precise `[T; len]` (plan
                    // §11.1).
                    match ctx.ty_kind(ty) {
                        TyKind::Slice(_) => ty,
                        TyKind::Array(inner, _) => *inner,
                        _ => {
                            tracing::error!("Place::ty(): Subslice on non-array/slice type");
                            ctx.unknown_ty()
                        }
                    }
                }
            };
        }

        ty
    }

    /// Intern-capable variant of [`Place::ty`].
    ///
    /// Like `ty`, but when the projection yields a *new* type that must be
    /// allocated in the type arena (currently only `ProjectionElem::Subslice`
    /// applied to a fixed-size array base `[T; N]`, which produces `[T; len]`),
    /// this method interns that type via the mutable `TyCtxMut`. The
    /// read-only `ty` cannot do this because `Ty` is an interned index and
    /// `TypeLookup` is immutable (see plan §11.1).
    ///
    /// For every other projection the behavior is identical to `ty`.
    pub fn ty_mut(&self, ctx: &mut TyCtxMut, local_decls: &IndexVec<LocalIdx, LocalDecl>) -> Ty {
        let mut ty = local_decls[self.local].ty;

        for elem in &self.projection {
            ty = match elem {
                ProjectionElem::Deref => match ctx.ty_kind(ty) {
                    TyKind::Ref(_, inner_ty, _) => *inner_ty,
                    TyKind::RawPtr(inner_ty, _) => *inner_ty,
                    // See `Place::ty`'s Deref arm.
                    TyKind::Adt(adt_id, substs) if adt_id.to_raw() == 1020 => {
                        let args = ctx.substitution_args(*substs);
                        match args.first() {
                            Some(glyim_type::GenericArg::Ty(t)) => ctx.intern_ty(TyKind::Slice(*t)),
                            _ => ctx.unknown_ty(),
                        }
                    }
                    _ => {
                        tracing::error!("Place::ty_mut(): Deref on non-pointer type");
                        ctx.unknown_ty()
                    }
                },
                ProjectionElem::Field(idx) => match ctx.ty_kind(ty) {
                    // See the `ty` variant above: fat-pointer `Field(0)`/
                    // `Field(1)` on `[T]`/`str` are both 8-byte slots.
                    TyKind::Slice(_) | TyKind::String => Ty::USIZE,
                    TyKind::Tuple(substs) => {
                        let args = ctx.substitution_args(*substs);
                        if let Some(GenericArg::Ty(field_ty)) = args.get(idx.to_raw() as usize) {
                            *field_ty
                        } else {
                            tracing::error!("Place::ty_mut(): Field index out of bounds for tuple");
                            ctx.unknown_ty()
                        }
                    }
                    TyKind::Adt(adt_id, substs) => {
                        let ft = ctx.field_ty(*adt_id, idx.to_raw() as usize);
                        TypeLookup::subst_ty_in(ctx, ft, *substs)
                    }
                    _ => {
                        tracing::error!("Place::ty_mut(): Field projection on non-tuple/ADT type");
                        ctx.unknown_ty()
                    }
                },
                ProjectionElem::Index(_) => match ctx.ty_kind(ty) {
                    TyKind::Array(inner_ty, _) => *inner_ty,
                    TyKind::Slice(inner_ty) => *inner_ty,
                    TyKind::String => ctx.alloc_ty(TyKind::Uint(UintTy::U8)),
                    TyKind::Adt(adt_id, substs) if adt_id.to_raw() == 1020 => ctx
                        .substitution_args(*substs)
                        .first()
                        .and_then(|a| match a {
                            glyim_type::GenericArg::Ty(t) => Some(*t),
                            _ => None,
                        })
                        .unwrap_or_else(|| ctx.alloc_ty(TyKind::Unknown)),
                    _ => {
                        tracing::error!("Place::ty_mut(): Index on non-array/slice type");
                        ctx.unknown_ty()
                    }
                },
                ProjectionElem::Downcast(_variant_idx) => ty,
                ProjectionElem::ConstantIndex {
                    offset: _,
                    min_length: _,
                    from_end: _,
                } => match ctx.ty_kind(ty) {
                    TyKind::Array(inner_ty, _) | TyKind::Slice(inner_ty) => *inner_ty,
                    TyKind::String => ctx.alloc_ty(TyKind::Uint(UintTy::U8)),
                    _ => {
                        tracing::error!("Place::ty_mut(): ConstantIndex on non-array/slice type");
                        ctx.unknown_ty()
                    }
                },
                ProjectionElem::Subslice { from, to, from_end } => match ctx.ty_kind(ty) {
                    TyKind::Slice(_) => ty,
                    TyKind::Array(inner, len_const) => {
                        // Subslice of a fixed-size array `[T; N]` yields
                        // `[T; len]` where `len` is the subslice's element count.
                        let n = match len_const.kind {
                            ConstKind::Uint(v) => v as u64,
                            ConstKind::Int(v) => v as u64,
                            _ => {
                                // Unknown array length: cannot compute the
                                // subslice length without interned constants;
                                // fall back to the element type (old behavior).
                                tracing::warn!(
                                    "Place::ty_mut(): Subslice on array with non-constant length"
                                );
                                return *inner;
                            }
                        };
                        let len = if *from_end {
                            // `to` is the number of trailing elements to drop.
                            let end = n.saturating_sub(*to);
                            end.saturating_sub(*from)
                        } else {
                            // `to` is the exclusive end index.
                            to.saturating_sub(*from)
                        };
                        let subslice_const = Const {
                            kind: ConstKind::Uint(u128::from(len)),
                            ty: Ty::USIZE,
                        };
                        ctx.alloc_ty(TyKind::Array(*inner, subslice_const))
                    }
                    _ => {
                        tracing::error!("Place::ty_mut(): Subslice on non-array/slice type");
                        ctx.unknown_ty()
                    }
                },
            };
        }

        ty
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
/// `ProjectionElem`.
pub enum ProjectionElem {
    /// `Variant`.
    Deref,
    /// `Field`.
    Field(FieldIdx),
    /// `Index`.
    Index(LocalIdx),
    /// `Downcast`.
    Downcast(VariantIdx),
    /// Fixed index into a slice/array, used by slice patterns.
    /// For arrays, offset is always from the start.
    ConstantIndex {
        /// `Struct`.
        offset: u64,
        /// `Struct`.
        min_length: u64,
        /// `Struct`.
        from_end: bool,
    },
    /// Represents a subslice in a pattern: [prefix, .., suffix]
    Subslice {
        /// `Struct`.
        from: u64,
        /// `Struct`.
        to: u64,
        /// `Struct`.
        from_end: bool,
    },
}

#[derive(Clone, Debug)]
/// `LocalDecl`.
pub struct LocalDecl {
    /// `Struct`.
    pub ty: Ty,
    /// `Struct`.
    pub mutability: Mutability,
    /// `Struct`.
    pub source_info: SourceInfo,
}

#[derive(Clone, Debug)]
/// `MirConst`.
pub struct MirConst {
    /// `Struct`.
    pub kind: MirConstKind,
    /// `Struct`.
    pub ty: Ty,
    /// `Struct`.
    pub span: Span,
}

#[derive(Clone, Debug)]
/// `MirConstKind`.
pub enum MirConstKind {
    /// `Int`.
    Int(i128),
    /// `Uint`.
    Uint(u128),
    /// `FloatBits`.
    FloatBits(u64),
    /// `Bool`.
    Bool(bool),
    /// `Char`.
    Char(char),
    /// `String`.
    String(Name),
    /// `Variant`.
    Unit,
    /// Function item.
    Fn(FnDefId, Substitution),
    /// `ConstRef`.
    ConstRef(ConstDefId, Substitution),
    /// Reference to a `static` item. Carries the already-const-evaluated
    /// initializer (`init`) so codegen can emit a real LLVM global with
    /// that initializer, and `is_mut` so the global's mutability/linkage
    /// reflect `static mut`. Codegen's lowering of this variant returns
    /// the **address** of the global; by-value reads must load through
    /// a `Deref` projection (see `lower_rvalue`).
    StaticRef {
        /// The static's def id. Used to form the `__glyim_static_<id>` symbol.
        def_id: StaticDefId,
        /// The initializer value (already const-evaluated by typeck,
        /// boxed to keep `MirConstKind` small).
        init: Box<MirConst>,
        /// Whether the static is `static mut`.
        is_mut: bool,
    },
    /// A trait-method reference that must be devirtualized at
    /// monomorphization (or resolved at interpretation) against the concrete
    /// type of the call's first argument (the receiver). Used for calls on a
    /// generic-bound receiver (`f.poll()` where `f: F` and `F: Future`): the
    /// concrete `impl` method `FnDefId` is not known until the generic is
    /// instantiated, so the method identity is carried here and resolved from
    /// the receiver's (monomorphized) type via `TyCtx::resolve_trait_method`.
    VirtualMethod {
        /// The trait the method belongs to.
        trait_def_id: TraitDefId,
        /// The method name within the trait.
        method_name: Name,
        /// The `Self` type to resolve against, for a call with no receiver
        /// value carrying it (param-bound `T::method(..)`). `None` = derive
        /// from the call's first argument.
        self_ty: Option<Ty>,
    },
    /// `Variant`.
    Aggregate(Vec<MirConst>),
    /// A constant enum value: `adt_id` + `variant_idx` select the
    /// discriminant, `fields` are the variant's payload. Distinct from
    /// `Aggregate`, which carries no tag — codegen lowers an enum to an
    /// opaque byte block whose tag lives at a layout-computed offset, so a
    /// plain per-index insert cannot express it.
    Variant {
        /// The enum's ADT id.
        adt_id: glyim_core::def_id::AdtId,
        /// Which variant (the discriminant value).
        variant_idx: VariantIdx,
        /// The variant's payload fields, in declaration order.
        fields: Vec<MirConst>,
    },
    /// A `dyn Trait` vtable for a concrete type (PR1). Slots are
    /// `[drop, size, align, methods...]` in `TraitDef::methods` order;
    /// the drop slot is null in v1 (leak-on-drop: the fat `Box<dyn T>`
    /// value must not inherit `Box<T>`'s drop glue, whose layout is the
    /// concrete `T`'s and unknown at the `dyn` site). GAM materializes
    /// this as `Aggregate[Int(0), Int(size), Int(align), Fn(def)..]`;
    /// LLVM rejects it with a clean diagnostic until PR2.
    VTable {
        /// The trait whose methods populate the vtable.
        trait_def_id: TraitDefId,
        /// The concrete implementing type.
        concrete_ty: Ty,
        /// The trait's substitution arguments.
        substs: Substitution,
    },
    /// A `dyn Trait` method call (PR1): the first argument is the fat
    /// trait-object receiver `{data, vtable}`; the callee is
    /// `vtable[3 + method_index]`, invoked with the data word as `self`.
    /// Distinct from `VirtualMethod` (generic-bound devirtualization,
    /// resolved at mono against a *static* receiver type): a dyn call's
    /// concrete type is only in the runtime vtable, so mono must not
    /// devirtualize it and post-mono checks exempt it.
    DynMethod {
        /// The trait the method belongs to.
        trait_def_id: TraitDefId,
        /// The method name within the trait.
        method_name: Name,
        /// Index into `TraitDef::methods` (vtable slot `3 + index`).
        method_index: u32,
    },
    /// The size in bytes of a type, resolved *after* monomorphization.
    /// The slice-range lowering (`lower_dynamic_range_slice`) needs
    /// `size_of::<T>()` to scale a start index into a byte offset, but the
    /// element type may still be a generic `Param(T)` at lowering time
    /// (where `layout_of` fails). Baking `1` there miscompiles every
    /// generic slice range (`&slice[1..]` advanced by 1 byte). Carrying the
    /// type here defers the size computation to mono / const-fold, where the
    /// type is concrete.
    SizeOf(Ty),
    /// `Variant`.
    Error,
}

#[derive(Clone, Debug)]
/// `Terminator`.
pub struct Terminator {
    /// `Struct`.
    pub kind: TerminatorKind,
    /// `Struct`.
    pub source_info: SourceInfo,
}

#[derive(Clone, Debug)]
/// `TerminatorKind`.
pub enum TerminatorKind {
    /// `Variant`.
    Goto {
        /// `Struct`.
        target: BasicBlockIdx,
    },
    /// `Variant`.
    SwitchInt {
        /// `Struct`.
        discr: Operand,
        /// `Struct`.
        switch_ty: Ty,
        /// `Struct`.
        targets: SwitchTargets,
    },
    /// `Variant`.
    Return,
    /// `Variant`.
    Unreachable,
    /// `Variant`.
    Call {
        /// `Struct`.
        func: Operand,
        /// `Struct`.
        args: Vec<Operand>,
        /// `Struct`.
        destination: Place,
        /// `Struct`.
        target: Option<BasicBlockIdx>,
    },
    /// `Variant`.
    Assert {
        /// `Struct`.
        cond: Operand,
        /// `Struct`.
        expected: bool,
        /// `Struct`.
        target: BasicBlockIdx,
        /// `Struct`.
        msg: AssertMessage,
    },
    /// `Variant`.
    Drop {
        /// `Struct`.
        place: Place,
        /// `Struct`.
        target: BasicBlockIdx,
    },
}

#[derive(Clone, Debug)]
/// `AssertMessage`.
pub enum AssertMessage {
    /// `Overflow`.
    Overflow(BinOp),
    /// `Variant`.
    DivisionByZero,
    /// `Variant`.
    RemainderByZero,
    /// `Variant`.
    BoundsCheck,
}

#[derive(Clone, Debug)]
/// `SwitchTargets`.
pub struct SwitchTargets {
    branches: Box<[(u128, BasicBlockIdx)]>,
    otherwise: BasicBlockIdx,
}

impl SwitchTargets {
    /// new.
    #[must_use]
    pub fn new(branches: Box<[(u128, BasicBlockIdx)]>, otherwise: BasicBlockIdx) -> Self {
        Self {
            branches,
            otherwise,
        }
    }
    /// otherwise.
    #[must_use]
    pub fn otherwise(&self) -> BasicBlockIdx {
        self.otherwise
    }
    /// iter.
    pub fn iter(&self) -> impl Iterator<Item = (u128, BasicBlockIdx)> + '_ {
        self.branches.iter().copied()
    }
    /// `if_switch`.
    #[must_use]
    pub fn if_switch(then_bb: BasicBlockIdx, else_bb: BasicBlockIdx) -> Self {
        Self {
            branches: Box::new([(1, then_bb)]),
            otherwise: else_bb,
        }
    }
}

#[derive(Clone, Debug)]
/// `SourceInfo`.
pub struct SourceInfo {
    /// `Struct`.
    pub span: Span,
}

impl SourceInfo {
    /// new.
    #[must_use]
    pub fn new(span: Span) -> Self {
        Self { span }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
/// `BorrowKind`.
pub enum BorrowKind {
    /// `Variant`.
    Shared,
    /// `Variant`.
    Unique,
    /// `Variant`.
    Mut {
        /// `allow_two_phase_borrow` field.
        allow_two_phase_borrow: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// `CastKind`.
pub enum CastKind {
    /// `Variant`.
    IntToInt,
    /// `Variant`.
    FloatToInt,
    /// `Variant`.
    IntToFloat,
    /// `Variant`.
    FloatToFloat,
    /// `Variant`.
    PtrToPtr,
    /// `Variant`.
    FnPtrToPtr,
    /// `Variant`.
    PtrToInt,
    /// `Variant`.
    IntToPtr,
}

impl Body {
    /// dummy.
    #[must_use]
    pub fn dummy(owner: DefId) -> Self {
        let mut basic_blocks = IndexVec::new();
        let _bb0 = basic_blocks.push(BasicBlockData::new(Terminator {
            kind: TerminatorKind::Unreachable,
            source_info: SourceInfo::new(Span::DUMMY),
        }));

        let mut locals = IndexVec::new();
        locals.push(LocalDecl {
            ty: Ty::UNIT,
            mutability: Mutability::Not,
            source_info: SourceInfo::new(Span::DUMMY),
        });

        Self {
            owner,
            basic_blocks,
            locals,
            arg_count: 0,
            return_ty: Ty::UNIT,
            span: Span::DUMMY,
            var_debug_info: Vec::new(),
        }
    }

    /// args.
    #[must_use]
    pub fn args(&self) -> &[LocalDecl] {
        &self.locals.as_slice()[1..=self.arg_count]
    }
    /// `return_place`.
    #[must_use]
    pub fn return_place(&self) -> Place {
        Place::new(LocalIdx::from_usize(0))
    }
}

#[cfg(test)]
mod tests;
