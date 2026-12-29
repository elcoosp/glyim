//! Type layout computation — sizes, alignments, ABI details.

use glyim_core::abi::ALIGN_MAX;
use glyim_core::arena::IndexVec;
use glyim_core::def_id::TraitDefId;
use glyim_core::primitives::{Abi, TargetInfo};
use glyim_type::adt_def::{AdtDef, AdtKind};
use glyim_type::*;

/// The brute-force layout reference core (plan §6 M4.11 / §5.3 CO-10):
/// minimal valid layouts derived by exhaustive search over byte offsets,
/// for differential testing against [`SimpleLayoutComputer`]. Public so
/// benches, examples and cross-crate oracles can consume it; the
/// differential tests live in `src/tests`.
pub mod brute_force;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
/// `Size` — a byte count that never lies about overflow (plan §6 M3.2 /
/// §5.2 CT-3: layout newtypes with checked arithmetic).
///
/// The field is private: every arithmetic step is `checked_*` and returns
/// `None` past `u64::MAX`, so a silent saturate-or-wrap (the old `Add`
/// impl and `align_to` mask arithmetic) cannot reach an ABI decision.
pub struct Size(u64);

impl Size {
    /// `ZERO`.
    pub const ZERO: Size = Size(0);
    /// The largest representable byte count (`u64::MAX`) — the `checked_*`
    /// methods return `None` past it.
    pub const MAX: Size = Size(u64::MAX);
    /// Total constructor: wrap a byte count (any `u64` is a valid size).
    #[must_use]
    pub const fn bytes(b: u64) -> Self {
        Size(b)
    }
    /// The size in bytes.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    /// The size in bits, if `bytes * 8` fits `u64` (checked — the old
    /// `saturating_mul` silently clamped instead of reporting).
    #[must_use]
    pub const fn checked_bits(self) -> Option<u64> {
        match self.0.checked_mul(8) {
            Some(bits) => Some(bits),
            None => None,
        }
    }
    /// Checked addition (the old `Add` impl saturated silently).
    #[must_use]
    pub const fn checked_add(self, rhs: Self) -> Option<Self> {
        match self.0.checked_add(rhs.0) {
            Some(sum) => Some(Size(sum)),
            None => None,
        }
    }
    /// Checked multiplication (element counts into array sizes).
    #[must_use]
    pub const fn checked_mul(self, rhs: u64) -> Option<Self> {
        match self.0.checked_mul(rhs) {
            Some(prod) => Some(Size(prod)),
            None => None,
        }
    }
    /// Round the size up to `align`, or `None` when the rounding addition
    /// would overflow (the old mask arithmetic wrapped silently) — the
    /// checked CT-3 form the layout computer turns into
    /// [`LayoutError::SizeOverflow`].
    #[must_use]
    pub const fn checked_align_to(self, align: Align) -> Option<Self> {
        let mask = align.0 - 1;
        match self.0.checked_add(mask) {
            Some(ceil) => Some(Size(ceil & !mask)),
            None => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
/// `Align` — a power-of-two alignment in bytes (plan §6 M3.2 / §5.2 CT-3:
/// checked construction instead of a `debug_assert` that vanishes in
/// release builds).
///
/// The field is private; [`Align::from_bytes`] is the only mint and
/// refuses non-power-of-two (and zero) values with `None`, so an illegal
/// alignment is unrepresentable instead of silently mis-masking.
pub struct Align(u64);

impl Align {
    /// `ONE`.
    pub const ONE: Align = Align(1);
    /// `EIGHT`.
    pub const EIGHT: Align = Align(8);
    /// Checked constructor: `bytes` must be a non-zero power of two.
    ///
    /// Returns `None` for 0 or any non-power-of-two value (the old
    /// `debug_assert!` only fired in debug builds; the FIXES §4 class).
    #[must_use]
    pub const fn from_bytes(bytes: u64) -> Option<Self> {
        if bytes == 0 || bytes & (bytes - 1) != 0 {
            None
        } else {
            Some(Align(bytes))
        }
    }
    /// The alignment in bytes.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    /// The stricter of the two alignments.
    #[must_use]
    pub const fn max(self, other: Self) -> Self {
        if self.0 >= other.0 { self } else { other }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
/// `Offset` — a byte offset of a field inside a composite (plan §6 M3.2 /
/// §5.2 CT-3: the layout vocabulary distinguishes *offsets* from *sizes*
/// and checks the arithmetic between them).
///
/// The field is private; arithmetic is `checked_*` and [`Offset::to_size`]
/// converts to a [`Size`] when a byte count is wanted.
pub struct Offset(u64);

impl Offset {
    /// `ZERO` — the first field of any composite starts at byte 0.
    pub const ZERO: Offset = Offset(0);
    /// Total constructor: wrap a byte offset (any `u64` is a valid offset).
    #[must_use]
    pub const fn at_byte(b: u64) -> Self {
        Offset(b)
    }
    /// The offset in bytes.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    /// Checked advance by `size` (the field-accumulator step).
    #[must_use]
    pub const fn checked_add(self, size: Size) -> Option<Self> {
        match self.0.checked_add(size.0) {
            Some(next) => Some(Offset(next)),
            None => None,
        }
    }
    /// Round the offset up to `align`, or `None` on overflow (checked
    /// padding computation — the old mask arithmetic wrapped silently).
    #[must_use]
    pub const fn checked_align_to(self, align: Align) -> Option<Self> {
        let mask = align.0 - 1;
        match self.0.checked_add(mask) {
            Some(ceil) => Some(Offset(ceil & !mask)),
            None => None,
        }
    }
    /// View the offset as a size (a field's offset is the prefix size
    /// before it).
    #[must_use]
    pub const fn to_size(self) -> Size {
        Size(self.0)
    }
}

#[derive(Clone, Debug)]
/// `Layout`.
pub struct Layout {
    /// `Struct`.
    pub size: Size,
    /// `Struct`.
    pub align: Align,
    /// `Struct`.
    pub fields: FieldsShape,
    /// `Struct`.
    pub variants: VariantsShape,
    /// `Struct`.
    pub is_unsized: bool,
}

impl Layout {
    /// scalar.
    #[must_use]
    pub fn scalar(size: Size, align: Align) -> Self {
        Self {
            size,
            align,
            fields: FieldsShape::Primitive,
            variants: VariantsShape::Single { index: 0 },
            is_unsized: false,
        }
    }
    /// unit.
    #[must_use]
    pub fn unit() -> Self {
        Self {
            size: Size::ZERO,
            align: Align::ONE,
            fields: FieldsShape::Arbitrary {
                offsets: IndexVec::new(),
            },
            variants: VariantsShape::Single { index: 0 },
            is_unsized: false,
        }
    }
}

#[derive(Clone, Debug)]
/// `FieldsShape`.
pub enum FieldsShape {
    /// `Variant`.
    Primitive,
    /// `Variant`.
    Array {
        /// stride field.
        stride: Size,
        /// count field.
        count: u64,
    },
    /// `Struct`.
    Arbitrary {
        /// offsets field.
        offsets: IndexVec<FieldIdx, Size>,
    },
}

#[derive(Clone, Debug)]
/// `VariantsShape`.
pub enum VariantsShape {
    /// `Variant`.
    Single {
        /// `Struct`.
        index: u32,
    },
    /// `Variant`.
    Multiple {
        /// `Struct`.
        tag: Ty,
        /// `Struct`.
        tag_field: u32,
        /// `Struct`.
        tag_encoding: TagEncoding,
        /// `Struct`.
        variants: Vec<Layout>,
        /// `Struct`.
        tag_size: Size, // ← ADDED
        /// `Struct`.
        tag_align: Align, // ← ADDED
    },
}

#[derive(Clone, Debug)]
/// `TagEncoding`.
pub enum TagEncoding {
    /// `Variant`.
    Direct,
    /// `Variant`.
    Niche {
        /// `Struct`.
        untagged_variant: u32,
        /// `Struct`.
        niche_variants: std::ops::RangeInclusive<u32>,
        /// `Struct`.
        niche_start: u128,
    },
}

#[derive(Clone, Debug)]
/// `FnAbi`.
pub struct FnAbi {
    /// `Struct`.
    pub args: Vec<ArgAbi>,
    /// `Struct`.
    pub ret: ArgAbi,
    /// `Struct`.
    pub conv: CallConvention,
    /// `Struct`.
    pub c_variadic: bool,
}

#[derive(Clone, Debug)]
/// `ArgAbi`.
pub struct ArgAbi {
    /// `Struct`.
    pub ty: Ty,
    /// `Struct`.
    pub layout: Layout,
    /// `Struct`.
    pub mode: PassMode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// `PassMode`.
pub enum PassMode {
    /// `Variant`.
    Direct,
    /// `Variant`.
    Indirect {
        /// `meta_attrs` field.
        meta_attrs: bool,
    },
    /// `Variant`.
    Ignore,
    /// `Struct`.
    Cast {
        /// to field.
        to: Ty,
        /// `cast_int` field.
        cast_int: bool,
    },
    /// `Struct`.
    HomogeneousAggregate {
        /// `element_ty` field.
        element_ty: Ty,
        /// count field.
        count: u32,
    },
    /// `Variant`.
    Split {
        /// pieces field.
        pieces: Vec<PassMode>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// `CallConvention`.
pub enum CallConvention {
    /// `Variant`.
    Glyim,
    /// `Variant`.
    C,
    /// `Variant`.
    System,
}

impl From<Abi> for CallConvention {
    fn from(abi: Abi) -> Self {
        match abi {
            Abi::C => CallConvention::C,
            Abi::Glyim => CallConvention::Glyim,
            Abi::System => CallConvention::System,
        }
    }
}

/// `LayoutComputer`.
pub trait LayoutComputer {
    /// `layout_of`.
    fn layout_of(&self, ty: Ty) -> Result<Layout, LayoutError>;
    /// `fn_abi_of`.
    fn fn_abi_of(&self, sig: &FnSig) -> Result<FnAbi, LayoutError>;
    /// `ptr_size`.
    fn ptr_size(&self) -> Size;
    /// `ptr_align`.
    fn ptr_align(&self) -> Align;
    /// `target_info`.
    fn target_info(&self) -> &TargetInfo;
}

#[derive(Clone, Debug)]
/// `LayoutError`.
pub enum LayoutError {
    /// `UnknownType`.
    UnknownType(Ty),
    /// `SizeOverflow`.
    SizeOverflow(Ty),
    /// `Unsized`.
    Unsized(Ty),
    /// `Cycle`.
    Cycle(Ty),
    /// `Struct`.
    AlignmentExceedsRuntime {
        /// ty field.
        ty: Ty,
        /// align field.
        align: u64,
        /// max field.
        max: u64,
    },
    /// A trait object's trait definition could not be resolved during vtable
    /// construction. This indicates a pipeline-ordering bug: an unresolvable
    /// trait should have been caught by typeck's object-safety check long
    /// before layout runs, so layout surfaces it as a hard error rather than
    /// emitting a silently-empty vtable that would miscall through null slots.
    UnknownTrait(TraitDefId),
}

/// `SimpleLayoutComputer`.
pub struct SimpleLayoutComputer<'a> {
    ctx: &'a TyCtx,
    target: TargetInfo,
    /// Types currently being laid out on the recursion stack. A type that
    /// reappears before its own layout completes is infinitely sized —
    /// `struct Node { next: Node }` or mutually recursive `struct A { b: B }` /
    /// `struct B { a: A }` — and must be reported as `LayoutError::Cycle`
    /// rather than recursing until the host stack overflows. `RefCell` (not
    /// `Cell`/plain `FxHashSet`) because `layout_of` takes `&self` and is called
    /// re-entrantly through the field walk; the borrows are short-lived and
    /// never overlap.
    in_progress: std::cell::RefCell<rustc_hash::FxHashSet<Ty>>,
}

impl<'a> SimpleLayoutComputer<'a> {
    /// new.
    #[must_use]
    pub fn new(ctx: &'a TyCtx, target: TargetInfo) -> Self {
        const _: () = assert!(ALIGN_MAX >= 8, "ALIGN_MAX must be at least 8");
        Self {
            ctx,
            target,
            in_progress: std::cell::RefCell::new(rustc_hash::FxHashSet::default()),
        }
    }

    fn layout_tuple(&self, substs: Substitution, outer_ty: Ty) -> Result<Layout, LayoutError> {
        let args = self.ctx.substitution_args(substs);
        if args.is_empty() {
            return Ok(Layout::unit());
        }
        let mut offsets = IndexVec::new();
        let mut struct_align = Align::ONE;
        // CT-3: the field-offset accumulator is an `Offset` and every step
        // is checked — an oversized field sequence reports SizeOverflow
        // instead of silently wrapping the offsets the ABI lays out by.
        let mut current_offset = Offset::ZERO;
        for arg in args {
            if let GenericArg::Ty(field_ty) = arg {
                let field_layout = self.layout_of(*field_ty)?;
                struct_align = struct_align.max(field_layout.align);
                let field_start = current_offset
                    .checked_align_to(field_layout.align)
                    .ok_or(LayoutError::SizeOverflow(outer_ty))?;
                offsets.push(field_start.to_size());
                current_offset = field_start
                    .checked_add(field_layout.size)
                    .ok_or(LayoutError::SizeOverflow(outer_ty))?;
            }
        }
        let size = current_offset
            .checked_align_to(struct_align)
            .ok_or(LayoutError::SizeOverflow(outer_ty))?
            .to_size();
        Ok(Layout {
            size,
            align: struct_align,
            fields: FieldsShape::Arbitrary { offsets },
            variants: VariantsShape::Single { index: 0 },
            is_unsized: false,
        })
    }

    fn layout_array(&self, inner: Ty, count: &Const, outer_ty: Ty) -> Result<Layout, LayoutError> {
        let inner_layout = self.layout_of(inner)?;
        let count_val: u64 = match &count.kind {
            ConstKind::Uint(n) => {
                u64::try_from(*n).map_err(|_| LayoutError::SizeOverflow(outer_ty))?
            }
            ConstKind::Int(n) => {
                if *n < 0 {
                    return Err(LayoutError::SizeOverflow(outer_ty));
                }
                u64::try_from(*n).map_err(|_| LayoutError::SizeOverflow(outer_ty))?
            }
            _ => return Err(LayoutError::UnknownType(outer_ty)),
        };
        let stride = inner_layout
            .size
            .checked_align_to(inner_layout.align)
            .ok_or(LayoutError::SizeOverflow(inner))?;
        let size = stride
            .checked_mul(count_val)
            .ok_or(LayoutError::SizeOverflow(outer_ty))?;
        Ok(Layout {
            size,
            align: inner_layout.align,
            fields: FieldsShape::Array {
                stride,
                count: count_val,
            },
            variants: VariantsShape::Single { index: 0 },
            is_unsized: false,
        })
    }

    fn layout_struct(
        &self,
        adt_def: &AdtDef,
        substs: &[GenericArg],
        outer_ty: Ty,
    ) -> Result<Layout, LayoutError> {
        let mut offsets = IndexVec::new();
        let mut struct_align = Align::ONE;
        let mut current_offset = Offset::ZERO;
        for field in adt_def.fields.iter() {
            let field_layout = self.layout_of(self.subst_params(field.ty, substs))?;
            struct_align = struct_align.max(field_layout.align);
            let field_start = current_offset
                .checked_align_to(field_layout.align)
                .ok_or(LayoutError::SizeOverflow(outer_ty))?;
            offsets.push(field_start.to_size());
            current_offset = field_start
                .checked_add(field_layout.size)
                .ok_or(LayoutError::SizeOverflow(outer_ty))?;
        }
        let size = current_offset
            .checked_align_to(struct_align)
            .ok_or(LayoutError::SizeOverflow(outer_ty))?
            .to_size();
        Ok(Layout {
            size,
            align: struct_align,
            fields: FieldsShape::Arbitrary { offsets },
            variants: VariantsShape::Single { index: 0 },
            is_unsized: false,
        })
    }

    fn layout_union(
        &self,
        adt_def: &AdtDef,
        substs: &[GenericArg],
        outer_ty: Ty,
    ) -> Result<Layout, LayoutError> {
        let mut union_size = Size::ZERO;
        let mut union_align = Align::ONE;
        let mut offsets = IndexVec::new();
        for field in adt_def.fields.iter() {
            let field_layout = self.layout_of(self.subst_params(field.ty, substs))?;
            union_align = union_align.max(field_layout.align);
            union_size = union_size.max(field_layout.size);
            offsets.push(Size::ZERO);
        }
        let size = union_size
            .checked_align_to(union_align)
            .ok_or(LayoutError::SizeOverflow(outer_ty))?;
        Ok(Layout {
            size,
            align: union_align,
            fields: FieldsShape::Arbitrary { offsets },
            variants: VariantsShape::Single { index: 0 },
            is_unsized: false,
        })
    }

    fn layout_enum(
        &self,
        adt_def: &AdtDef,
        outer_ty: Ty,
        substs: &[GenericArg],
    ) -> Result<Layout, LayoutError> {
        let variant_count = adt_def.variants.len();
        if variant_count == 0 {
            return Err(LayoutError::UnknownType(outer_ty));
        }
        if variant_count == 1 {
            return self.layout_single_variant_enum(adt_def, substs, outer_ty);
        }
        let variant_layouts: Vec<Layout> = adt_def
            .variants
            .iter()
            .map(|v| self.layout_variant_data(v, substs, outer_ty))
            .collect::<Result<Vec<_>, LayoutError>>()?;
        if let Some(result) = self.try_niche_encoding(adt_def, &variant_layouts)? {
            return Ok(result);
        }
        let d = self.direct_tag_encoding(adt_def, &variant_layouts, outer_ty)?;
        Ok(d)
    }

    fn layout_single_variant_enum(
        &self,
        adt_def: &AdtDef,
        substs: &[GenericArg],
        outer_ty: Ty,
    ) -> Result<Layout, LayoutError> {
        let variant_fields = &adt_def.variants[0].fields;
        let mut offsets = IndexVec::new();
        let mut enum_align = Align::ONE;
        let mut current_offset = Offset::ZERO;
        for field in variant_fields.iter() {
            let field_layout = self.layout_of(self.subst_params(field.ty, substs))?;
            enum_align = enum_align.max(field_layout.align);
            let field_start = current_offset
                .checked_align_to(field_layout.align)
                .ok_or(LayoutError::SizeOverflow(outer_ty))?;
            offsets.push(field_start.to_size());
            current_offset = field_start
                .checked_add(field_layout.size)
                .ok_or(LayoutError::SizeOverflow(outer_ty))?;
        }
        let size = current_offset
            .checked_align_to(enum_align)
            .ok_or(LayoutError::SizeOverflow(outer_ty))?
            .to_size();
        Ok(Layout {
            size,
            align: enum_align,
            fields: FieldsShape::Arbitrary { offsets },
            variants: VariantsShape::Single { index: 0 },
            is_unsized: false,
        })
    }

    fn layout_variant_data(
        &self,
        variant: &glyim_type::adt_def::VariantDef,
        substs: &[GenericArg],
        outer_ty: Ty,
    ) -> Result<Layout, LayoutError> {
        let mut offsets = IndexVec::new();
        let mut var_align = Align::ONE;
        let mut current_offset = Offset::ZERO;
        for field in variant.fields.iter() {
            let field_layout = self.layout_of(self.subst_params(field.ty, substs))?;
            var_align = var_align.max(field_layout.align);
            let field_start = current_offset
                .checked_align_to(field_layout.align)
                .ok_or(LayoutError::SizeOverflow(outer_ty))?;
            offsets.push(field_start.to_size());
            current_offset = field_start
                .checked_add(field_layout.size)
                .ok_or(LayoutError::SizeOverflow(outer_ty))?;
        }
        let size = current_offset
            .checked_align_to(var_align)
            .ok_or(LayoutError::SizeOverflow(outer_ty))?
            .to_size();
        Ok(Layout {
            size,
            align: var_align,
            fields: FieldsShape::Arbitrary { offsets },
            variants: VariantsShape::Single { index: 0 },
            is_unsized: false,
        })
    }

    fn try_niche_encoding(
        &self,
        adt_def: &AdtDef,
        variant_layouts: &[Layout],
    ) -> Result<Option<Layout>, LayoutError> {
        let variant_count = adt_def.variants.len();
        let niche_variants_needed =
            u128::try_from(variant_count.saturating_sub(1)).unwrap_or(u128::MAX);
        for (vi, variant) in adt_def.variants.iter().enumerate() {
            for (fi, field) in variant.fields.iter().enumerate() {
                if let Some((niche_start, niche_count)) = self.niche_info(field.ty)
                    && niche_count >= niche_variants_needed
                {
                    // T118-PATCHED [LAY-3]: only encode the niche when the
                    // holder variant is the *first* or *last* variant. The
                    // current `build_niche_layout` assigns a valid encoded
                    // value to variants before (or after) the holder, but
                    // leaves the variants on the *other* side without any
                    // encoding — constructing them would write a value
                    // that reads back as the holder variant. Rejecting the
                    // middle-holder case keeps correctness at the cost of
                    // a slightly larger tag for a rare enum shape.
                    if vi != 0 && vi + 1 != variant_count {
                        continue;
                    }
                    return Ok(Some(self.build_niche_layout(
                        variant_layouts,
                        vi,
                        fi,
                        field.ty,
                        niche_start,
                        niche_count,
                        variant_count,
                    )?));
                }
            }
        }
        Ok(None)
    }

    fn build_niche_layout(
        &self,
        variant_layouts: &[Layout],
        niche_variant_idx: usize,
        niche_field_idx: usize,
        niche_field_ty: Ty,
        niche_start: u128,
        _niche_count: u128,
        variant_count: usize,
    ) -> Result<Layout, LayoutError> {
        let data_layout = &variant_layouts[niche_variant_idx];
        let niche_variants = if niche_variant_idx == 0 {
            1..=u32::try_from(variant_count - 1).unwrap_or(u32::MAX)
        } else {
            0..=u32::try_from(niche_variant_idx - 1).unwrap_or(0)
        };
        let mut max_size = Size::ZERO;
        let mut max_align = Align::ONE;
        for vl in variant_layouts {
            max_size = max_size.max(vl.size);
            max_align = max_align.max(vl.align);
        }
        let size = max_size
            .checked_align_to(max_align)
            .ok_or(LayoutError::SizeOverflow(niche_field_ty))?;
        let output_variants: Vec<Layout> = variant_layouts.to_vec();
        let niche_layout = self.layout_of(niche_field_ty)?; // ← Compute tag size/align
        Ok(Layout {
            size,
            align: max_align,
            fields: FieldsShape::Arbitrary {
                offsets: match &data_layout.fields {
                    FieldsShape::Arbitrary { offsets } => offsets.clone(),
                    FieldsShape::Primitive => {
                        let mut o = IndexVec::new();
                        o.push(Size::ZERO);
                        o
                    }
                    FieldsShape::Array { stride, count } => {
                        let mut o = IndexVec::new();
                        let mut off = Size::ZERO;
                        for _ in 0..*count {
                            o.push(off);
                            off = off
                                .checked_add(*stride)
                                .ok_or(LayoutError::SizeOverflow(niche_field_ty))?;
                        }
                        o
                    }
                },
            },
            variants: VariantsShape::Multiple {
                tag: niche_field_ty,
                // The niche's tag field / untagged variant are laid out into
                // the u32 index space the rest of the layout uses. A failed
                // conversion is an index-space overflow, and silently
                // substituting `0` used to wire every Field(0) read of the
                // enum to the niche slot instead (a silent miscompile); hard
                // error like any other layout overflow.
                tag_field: u32::try_from(niche_field_idx)
                    .map_err(|_| LayoutError::SizeOverflow(niche_field_ty))?,
                tag_encoding: TagEncoding::Niche {
                    untagged_variant: u32::try_from(niche_variant_idx)
                        .map_err(|_| LayoutError::SizeOverflow(niche_field_ty))?,
                    niche_variants,
                    niche_start,
                },
                variants: output_variants,
                tag_size: niche_layout.size,   // ← ADDED
                tag_align: niche_layout.align, // ← ADDED
            },
            is_unsized: false,
        })
    }

    fn niche_info(&self, ty: Ty) -> Option<(u128, u128)> {
        self.niche_info_inner(ty, 0)
    }

    /// Available niche of `ty`: the `(start, count)` of bit-patterns `ty` provably
    /// *cannot* represent, which an enclosing enum may reuse as its discriminant niche.
    ///
    /// Built recursively (depth-guarded): a nested enum whose own layout already
    /// niche-encodes exposes its *free* discriminant values, which is what makes
    /// `Option<Option<bool>>` collapse to a single byte.
    fn niche_info_inner(&self, ty: Ty, depth: usize) -> Option<(u128, u128)> {
        if depth >= 8 {
            return None;
        }
        match self.ctx.ty_kind(ty) {
            TyKind::Bool => Some((2, 254)),
            TyKind::Ref(_, _, _) | TyKind::RawPtr(_, _) => Some((0, 1)),
            // T117-PATCHED [LAY-2]: signed `i8..i64` have no invalid bit
            // patterns — every bit pattern represents a distinct value.
            // The previous code reported a niche at `iN::MIN`, which made
            // niche-encoded enums reuse a *representable* value as the
            // discriminant (constructing `Variant(i8::MIN)` stored a bit
            // pattern indistinguishable from the encoded discriminant of a
            // different variant). Only `Bool`, `Char`, and nullable
            // references/pointers have real niches.
            TyKind::Char => Some((0x110000, u128::MAX - 0x110000 + 1)),
            TyKind::Adt(adt_id, _) => {
                let adt_def = self.ctx.adt_def(*adt_id)?;
                if adt_def.kind != AdtKind::Enum {
                    return None;
                }
                let layout = self.layout_of(ty).ok()?;
                let VariantsShape::Multiple {
                    tag, tag_encoding, ..
                } = &layout.variants
                else {
                    return None;
                };
                let full = self.tag_value_count(*tag)?;
                // Sound available niche: every used discriminant value is strictly
                // below `first_free`, so the tail `[first_free, full)` is provably
                // unused and safe for an enclosing enum to reuse.
                let (start, count) = match tag_encoding {
                    TagEncoding::Direct => {
                        let used = adt_def.variants.len() as u128;
                        if full > used {
                            (used, full - used)
                        } else {
                            return None;
                        }
                    }
                    TagEncoding::Niche { niche_variants, .. } => {
                        let sv_start = *niche_variants.start();
                        let sv_end = *niche_variants.end();
                        if sv_start > 0 {
                            // Free contiguous block `[0, sv_start)`.
                            (0, u128::from(sv_start))
                        } else {
                            // Free contiguous block `[sv_end + 1, niche_start)`.
                            let start = u128::from(sv_end) + 1;
                            let count = full.saturating_sub(start);
                            (start, count)
                        }
                    }
                };
                if count > 0 {
                    Some((start, count))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Number of distinct values the discriminant `tag` type can hold.
    fn tag_value_count(&self, tag_ty: Ty) -> Option<u128> {
        match self.ctx.ty_kind(tag_ty) {
            TyKind::Bool => Some(256),
            TyKind::Int(i) => {
                let bw = u128::from(i.bit_width(&self.target));
                1u128.checked_shl(bw as u32)
            }
            TyKind::Uint(i) => {
                let bw = u128::from(i.bit_width(&self.target));
                1u128.checked_shl(bw as u32)
            }
            _ => None,
        }
    }

    /// Discriminant width selection (de-stubbing plan §7.1 / §13.1).
    ///
    /// Previously this always returned `bool_ty()`, which is wrong for any enum with
    /// more than two variants: an `i64`-tagged enum or a >256-variant enum needs a
    /// real integer tag whose width covers the variant count. `glyim-codegen-llvm`
    /// already emits `U8`/`U16`/`U32` for the tag (see `abi.rs`), so this must agree
    /// with that scheme or the codegen-side tag type would silently disagree with the
    /// layout-side tag type — a latent ABI mismatch. We therefore pick the smallest
    /// unsigned integer whose value range covers `variant_count` discriminants.
    fn discriminant_info(
        &self,
        variant_count: usize,
        outer_ty: Ty,
    ) -> Result<(Size, Align, Ty), LayoutError> {
        if variant_count <= 256 {
            Ok((Size::bytes(1), Align::ONE, Ty::U8))
        } else if variant_count <= 65_536 {
            Ok((
                Size::bytes(2),
                Align::from_bytes(2).ok_or(LayoutError::SizeOverflow(outer_ty))?,
                Ty::U16,
            ))
        } else if variant_count <= 4_294_967_296 {
            Ok((
                Size::bytes(4),
                Align::from_bytes(4).ok_or(LayoutError::SizeOverflow(outer_ty))?,
                Ty::U32,
            ))
        } else {
            Ok((Size::bytes(8), Align::EIGHT, Ty::U64))
        }
    }

    fn direct_tag_encoding(
        &self,
        adt_def: &AdtDef,
        variant_layouts: &[Layout],
        outer_ty: Ty,
    ) -> Result<Layout, LayoutError> {
        let variant_count = adt_def.variants.len();
        let (tag_size, tag_align, tag_ty) = self.discriminant_info(variant_count, outer_ty)?;
        let mut max_variant_size = Size::ZERO;
        let mut overall_align = tag_align;
        let mut tagged_variant_layouts: Vec<Layout> = Vec::with_capacity(variant_count);
        for variant_data in variant_layouts {
            overall_align = overall_align.max(variant_data.align);
            let data_start = tag_size
                .checked_align_to(variant_data.align)
                .ok_or(LayoutError::SizeOverflow(outer_ty))?;
            let variant_end = data_start
                .checked_add(variant_data.size)
                .ok_or(LayoutError::SizeOverflow(outer_ty))?;
            max_variant_size = max_variant_size.max(variant_end);
            tagged_variant_layouts.push(variant_data.clone());
        }
        let size = max_variant_size
            .checked_align_to(overall_align)
            .ok_or(LayoutError::SizeOverflow(outer_ty))?;
        let mut offsets = IndexVec::new();
        offsets.push(Size::ZERO);
        let data_start = tag_size
            .checked_align_to(
                variant_layouts
                    .iter()
                    .map(|v| v.align)
                    .max()
                    .unwrap_or(Align::ONE),
            )
            .ok_or(LayoutError::SizeOverflow(outer_ty))?;
        offsets.push(data_start);
        Ok(Layout {
            size,
            align: overall_align,
            fields: FieldsShape::Arbitrary { offsets },
            variants: VariantsShape::Multiple {
                tag: tag_ty,
                tag_field: 0,
                tag_encoding: TagEncoding::Direct,
                variants: tagged_variant_layouts,
                tag_size,  // ← ADDED
                tag_align, // ← ADDED
            },
            is_unsized: false,
        })
    }

    /// Substitute generic `Param(i)` types in `ty` with the corresponding
    /// entry of `substs` (used when laying out a monomorphized ADT whose
    /// field/variant types still reference the generic params, e.g. the
    /// `T` in `Poll<T>`'s `Ready(T)` variant). Without this, `layout_of`
    /// reaches a bare `Param` and ICEs. The substitution is recursive over
    /// `Ref`/`RawPtr`/`Adt`/`Tuple` so nested generics resolve too.
    fn subst_params(&self, ty: Ty, substs: &[GenericArg]) -> Ty {
        if substs.is_empty() {
            return ty;
        }
        match self.ctx.ty_kind(ty) {
            TyKind::Param(p) => match substs.get(p.index as usize) {
                Some(GenericArg::Ty(t)) => *t,
                _ => ty,
            },
            TyKind::Ref(region, inner, mutbl) => {
                let new_inner = self.subst_params(*inner, substs);
                self.ctx
                    .mk_ty(TyKind::Ref(region.clone(), new_inner, *mutbl))
            }
            TyKind::RawPtr(inner, mutbl) => {
                let new_inner = self.subst_params(*inner, substs);
                self.ctx.mk_ty(TyKind::RawPtr(new_inner, *mutbl))
            }
            TyKind::Adt(adt_id, s) => {
                let new_args: Vec<GenericArg> = self
                    .ctx
                    .substitution_args(*s)
                    .iter()
                    .map(|a| match a {
                        GenericArg::Ty(t) => GenericArg::Ty(self.subst_params(*t, substs)),
                        other => other.clone(),
                    })
                    .collect();
                let new_s = self.ctx.intern_substitution(new_args);
                self.ctx.mk_ty(TyKind::Adt(*adt_id, new_s))
            }
            TyKind::Tuple(s) => {
                let new_args: Vec<GenericArg> = self
                    .ctx
                    .substitution_args(*s)
                    .iter()
                    .map(|a| match a {
                        GenericArg::Ty(t) => GenericArg::Ty(self.subst_params(*t, substs)),
                        other => other.clone(),
                    })
                    .collect();
                let new_s = self.ctx.intern_substitution(new_args);
                self.ctx.mk_ty(TyKind::Tuple(new_s))
            }
            _ => ty,
        }
    }

    fn layout_adt(
        &self,
        adt_id: glyim_core::AdtId,
        substs: Substitution,
        outer_ty: Ty,
    ) -> Result<Layout, LayoutError> {
        let adt_def = if let Some(def) = self.ctx.adt_def(adt_id) {
            def
        } else {
            if let Some(repr) = self.ctx.adt_repr(adt_id) {
                let mut offsets = IndexVec::new();
                let mut struct_align = Align::ONE;
                let mut current_offset = Offset::ZERO;
                for field_ty in &repr.field_tys {
                    let field_layout = self.layout_of(*field_ty)?;
                    struct_align = struct_align.max(field_layout.align);
                    let field_start = current_offset
                        .checked_align_to(field_layout.align)
                        .ok_or(LayoutError::SizeOverflow(outer_ty))?;
                    offsets.push(field_start.to_size());
                    current_offset = field_start
                        .checked_add(field_layout.size)
                        .ok_or(LayoutError::SizeOverflow(outer_ty))?;
                }
                let size = current_offset
                    .checked_align_to(struct_align)
                    .ok_or(LayoutError::SizeOverflow(outer_ty))?
                    .to_size();
                return Ok(Layout {
                    size,
                    align: struct_align,
                    fields: FieldsShape::Arbitrary { offsets },
                    variants: VariantsShape::Single { index: 0 },
                    is_unsized: false,
                });
            }
            return Err(LayoutError::UnknownType(outer_ty));
        };
        let _args = self.ctx.substitution_args(substs);
        let args = _args;
        match adt_def.kind {
            AdtKind::Struct => self.layout_struct(adt_def, args, outer_ty),
            AdtKind::Enum => self.layout_enum(adt_def, outer_ty, args),
            AdtKind::Union => self.layout_union(adt_def, args, outer_ty),
        }
    }

    fn pass_mode_for(&self, ty: Ty, layout: &Layout, conv: CallConvention) -> PassMode {
        if matches!(self.ctx.ty_kind(ty), TyKind::Never) {
            return PassMode::Ignore;
        }
        if matches!(self.ctx.ty_kind(ty), TyKind::Unit) {
            return PassMode::Ignore;
        }
        if layout.size == Size::ZERO && !layout.is_unsized {
            return PassMode::Ignore;
        }
        match conv {
            CallConvention::C | CallConvention::System => {
                if layout.size.as_u64() > 16 {
                    PassMode::Indirect { meta_attrs: false }
                } else {
                    PassMode::Direct
                }
            }
            CallConvention::Glyim => {
                // Composite return values (structs/tuples/ADTs/arrays) cannot be
                // reliably passed in registers across all targets (e.g. AArch64
                // returns an 8-byte `{i32,i32}` in a single x0 register, which the
                // aggregate-return lowering reads back incorrectly from w0+w1).
                // Return them via a hidden sret pointer, which is always correct.
                match self.ctx.ty_kind(ty) {
                    TyKind::Tuple(_) | TyKind::Adt(_, _) | TyKind::Array(_, _) => {
                        PassMode::Indirect { meta_attrs: false }
                    }
                    _ => PassMode::Direct,
                }
            }
        }
    }
}

impl LayoutComputer for SimpleLayoutComputer<'_> {
    fn layout_of(&self, ty: Ty) -> Result<Layout, LayoutError> {
        // Cycle guard: a type already on the recursion stack is infinitely
        // sized. Without this, `struct Node { next: Node }` recurses until the
        // host stack overflows (an uncatchable abort). Insert on entry, remove
        // on every exit path; only ADT types can cycle, but checking every
        // type keeps the guard trivially correct.
        let already_active = !self.in_progress.borrow_mut().insert(ty);
        if already_active {
            return Err(LayoutError::Cycle(ty));
        }
        let result = self.layout_of_inner(ty);
        self.in_progress.borrow_mut().remove(&ty);
        result
    }

    fn fn_abi_of(&self, sig: &FnSig) -> Result<FnAbi, LayoutError> {
        let conv = CallConvention::from(sig.abi);
        let args = self.ctx.substitution_args(sig.inputs);
        // T116-PATCHED [LAY-1]: propagate a layout failure instead of
        // silently dropping the argument. The previous `filter_map(...ok()?)`
        // skipped any arg whose layout failed (e.g. a bare Param, Slice,
        // or Infer at this stage), shifting every later argument's ABI
        // position for consumers of the SimpleLayoutComputer (bytecode
        // backend's provider paths, debug info).
        let mut arg_abis: Vec<ArgAbi> = Vec::with_capacity(args.len());
        for arg in args {
            if let GenericArg::Ty(t) = arg {
                let layout = self.layout_of(*t)?;
                let mode = self.pass_mode_for(*t, &layout, conv);
                arg_abis.push(ArgAbi {
                    ty: *t,
                    layout,
                    mode,
                });
            }
        }
        let ret_layout = self.layout_of(sig.output)?;
        let ret_mode = self.pass_mode_for(sig.output, &ret_layout, conv);
        Ok(FnAbi {
            args: arg_abis,
            ret: ArgAbi {
                ty: sig.output,
                layout: ret_layout,
                mode: ret_mode,
            },
            conv,
            c_variadic: sig.c_variadic,
        })
    }

    fn ptr_size(&self) -> Size {
        Size::bytes(self.target.pointer_size())
    }
    fn ptr_align(&self) -> Align {
        // INVARIANT: the target's pointer alignment is a construction
        // invariant of `TargetInfo` (it is always a power of two); a target
        // that violates it is refused loudly instead of silently
        // mis-masking every pointer layout (listed in ledger/panic-allowlist.toml).
        match Align::from_bytes(self.target.pointer_align()) {
            Some(align) => align,
            None => panic!(
                "target pointer_align {} is not a power of two",
                self.target.pointer_align()
            ),
        }
    }
    fn target_info(&self) -> &TargetInfo {
        &self.target
    }
}

impl SimpleLayoutComputer<'_> {
    fn layout_of_inner(&self, ty: Ty) -> Result<Layout, LayoutError> {
        let ptr_size = Size::bytes(self.target.pointer_size());
        let ptr_align = self.ptr_align();
        let layout = match self.ctx.ty_kind(ty) {
            TyKind::Bool => Layout::scalar(Size::bytes(1), Align::ONE),
            TyKind::Int(i) => {
                let bw = i.bit_width(&self.target);
                let byte_width = u64::from(bw) / 8;
                Layout::scalar(
                    Size::bytes(byte_width),
                    Align::from_bytes(byte_width).ok_or(LayoutError::SizeOverflow(ty))?,
                )
            }
            TyKind::Uint(u) => {
                let bw = u.bit_width(&self.target);
                let byte_width = u64::from(bw) / 8;
                Layout::scalar(
                    Size::bytes(byte_width),
                    Align::from_bytes(byte_width).ok_or(LayoutError::SizeOverflow(ty))?,
                )
            }
            TyKind::Float(f) => {
                let bw = f.bit_width();
                let byte_width = u64::from(bw) / 8;
                Layout::scalar(
                    Size::bytes(byte_width),
                    Align::from_bytes(byte_width).ok_or(LayoutError::SizeOverflow(ty))?,
                )
            }
            TyKind::Char => Layout::scalar(
                Size::bytes(4),
                Align::from_bytes(4).ok_or(LayoutError::SizeOverflow(ty))?,
            ),
            TyKind::Never => Layout::scalar(Size::ZERO, Align::ONE),
            TyKind::Unit => Layout::unit(),
            // A reference / raw pointer to an *unsized* pointee — a slice
            // `[T]` or `str` (the `TyKind::String` primitive) — is a fat
            // pointer `{data_ptr, len}`, 16 bytes. Sized references stay
            // 8-byte scalars.
            TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _)
                if matches!(self.ctx.ty_kind(*inner), TyKind::Slice(_) | TyKind::String) =>
            {
                let raw = self.target.pointer_size();
                Layout {
                    size: Size::bytes(raw.saturating_mul(2)),
                    align: ptr_align,
                    fields: FieldsShape::Arbitrary {
                        offsets: {
                            let mut off = IndexVec::new();
                            off.push(Size::ZERO);
                            off.push(Size::bytes(raw));
                            off
                        },
                    },
                    variants: VariantsShape::Single { index: 0 },
                    is_unsized: false,
                }
            }
            TyKind::Ref(_, _, _) | TyKind::RawPtr(_, _) => Layout::scalar(ptr_size, ptr_align),
            TyKind::FnPtr(_) => Layout::scalar(ptr_size, ptr_align),
            TyKind::Dynamic(_binder, _region) => {
                let raw_size = self.target.pointer_size();
                Layout {
                    size: Size::bytes(raw_size.saturating_mul(2)),
                    align: ptr_align,
                    fields: FieldsShape::Arbitrary {
                        offsets: {
                            let mut off = IndexVec::new();
                            off.push(Size::ZERO);
                            off.push(Size::bytes(raw_size));
                            off
                        },
                    },
                    variants: VariantsShape::Single { index: 0 },
                    is_unsized: false,
                }
            }
            TyKind::Slice(_) => return Err(LayoutError::Unsized(ty)),
            TyKind::String => {
                let raw_size = self.target.pointer_size();
                Layout {
                    size: Size::bytes(raw_size.saturating_mul(2)),
                    align: ptr_align,
                    fields: FieldsShape::Arbitrary {
                        offsets: {
                            let mut off = IndexVec::new();
                            off.push(Size::ZERO);
                            off.push(Size::bytes(raw_size));
                            off
                        },
                    },
                    variants: VariantsShape::Single { index: 0 },
                    is_unsized: false,
                }
            }
            TyKind::Tuple(substs) => return self.layout_tuple(*substs, ty),
            TyKind::Array(inner, count) => return self.layout_array(*inner, count, ty),
            TyKind::Adt(adt_id, substs) => return self.layout_adt(*adt_id, *substs, ty),
            TyKind::Infer(_) => {
                return Err(LayoutError::UnknownType(ty));
            }
            // CT-2 M3.4: both the diagnosed error kind and the unknown
            // fill have no layout — the caller reports the carried
            // token (or the missing-type gap) itself.
            TyKind::Error(_) => {
                return Err(LayoutError::UnknownType(ty));
            }
            TyKind::Unknown => {
                return Err(LayoutError::UnknownType(ty));
            }
            TyKind::Param(_) | TyKind::Bound(_, _) => {
                return Err(LayoutError::UnknownType(ty));
            }
            TyKind::Opaque(_, _) => {
                return Err(LayoutError::UnknownType(ty));
            }
            TyKind::Projection(_) => {
                return Err(LayoutError::UnknownType(ty));
            }
            TyKind::Closure(_, substs) => {
                // A closure value is `{ fn_ptr, captures... }`. The MIR
                // builder's `Rvalue::Aggregate(Closure(..), operands)`
                // puts the function pointer in operand 0, followed by one
                // operand per captured variable (see
                // `glyim-lower/src/builder.rs::lower_closure`). The layout
                // must mirror that operand order: field 0 is the
                // pointer-sized code pointer, fields 1..N are the captures.
                // Previously only the captures were counted, so a
                // non-capturing closure got `Layout::unit()` and its value
                // was treated as zero-sized — the aggregate store then went
                // through a null alloca (SIGBUS).
                let ptr_size = Size::bytes(self.target.pointer_size());
                let ptr_align = self.ptr_align();
                let args = self.ctx.substitution_args(*substs);
                let mut align = Align::ONE;
                let mut offsets = glyim_core::arena::IndexVec::new();
                // CT-3: the field-offset cursor is an `Offset` and every
                // step is checked (the fn-pointer slot lands at the first
                // aligned offset, the captures follow it).
                let fn_ptr_slot = Offset::ZERO
                    .checked_align_to(ptr_align)
                    .ok_or(LayoutError::SizeOverflow(ty))?;
                let cursor_start = fn_ptr_slot
                    .checked_add(ptr_size)
                    .ok_or(LayoutError::SizeOverflow(ty))?;
                let mut size = cursor_start.to_size();
                offsets.push(fn_ptr_slot.to_size());
                align = align.max(ptr_align);
                let mut cursor = cursor_start;
                for arg in args {
                    if let glyim_type::GenericArg::Ty(t) = arg {
                        let l = self.layout_of(*t)?;
                        let offset = cursor
                            .checked_align_to(l.align)
                            .ok_or(LayoutError::SizeOverflow(ty))?;
                        offsets.push(offset.to_size());
                        cursor = offset
                            .checked_add(l.size)
                            .ok_or(LayoutError::SizeOverflow(ty))?;
                        size = cursor.to_size();
                        align = align.max(l.align);
                    }
                }
                size = size
                    .checked_align_to(align)
                    .ok_or(LayoutError::SizeOverflow(ty))?;
                Layout {
                    size,
                    align,
                    fields: FieldsShape::Arbitrary { offsets },
                    variants: VariantsShape::Single { index: 0 },
                    is_unsized: false,
                }
            }
            // TyKind::String is handled above alongside TyKind::Slice
            TyKind::FnDef(_, _) => return Err(LayoutError::UnknownType(ty)),
        };
        if layout.align.0 > ALIGN_MAX {
            return Err(LayoutError::AlignmentExceedsRuntime {
                ty,
                align: layout.align.0,
                max: ALIGN_MAX,
            });
        }
        Ok(layout)
    }
}

#[cfg(test)]
mod tests;

pub mod vtable;

impl crate::vtable::VTableComputer for SimpleLayoutComputer<'_> {
    fn vtable_of(
        &self,
        trait_def_id: glyim_core::TraitDefId,
        concrete_ty: glyim_type::Ty,
    ) -> Result<crate::vtable::VTableLayout, crate::LayoutError> {
        // Propagate any real layout error (e.g. unsized/concrete type issues)
        // directly; it is independent of trait resolution.
        let concrete_layout = self.layout_of(concrete_ty)?;

        // Plan §10.1: a missing trait definition is a hard error, not a
        // silently-empty vtable. An unresolvable trait should have been caught
        // by typeck's object-safety check (§9.4) long before layout runs.
        let trait_def = self
            .ctx
            .trait_def(trait_def_id)
            .ok_or(crate::LayoutError::UnknownTrait(trait_def_id))?;

        let methods = trait_def
            .methods
            .iter()
            .map(|method| crate::vtable::VTableEntry {
                name: method.name,
                sig: method.sig.clone(),
                fn_def_id: method
                    .fn_def_id
                    .unwrap_or_else(|| glyim_core::def_id::FnDefId::from_usize(u32::MAX as usize)),
            })
            .collect::<Vec<_>>();

        Ok(crate::vtable::VTableLayout {
            trait_def_id,
            concrete_ty,
            size: concrete_layout.size,
            align: concrete_layout.align,
            drop_fn: None,
            methods,
        })
    }
}
