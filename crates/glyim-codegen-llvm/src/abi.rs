use glyim_core::primitives::TargetInfo;
use glyim_layout::{
    Align, ArgAbi, CallConvention, FieldsShape, FnAbi, Layout, LayoutComputer, LayoutError,
    PassMode, SimpleLayoutComputer, Size, VariantsShape,
};
use glyim_type::{Ty, TyCtx, TyKind};

pub(crate) struct FullLayoutComputer<'a> {
    simple: SimpleLayoutComputer<'a>,
    ctx: &'a TyCtx,
    /// T123-PATCHED [LL-22]: per-instance layout cache. `layout_of` is
    /// field-offset query in the codegen backend; without memoization
    /// the same recursive layout is recomputed for every operand.
    cache: std::cell::RefCell<rustc_hash::FxHashMap<Ty, Layout>>,
}

impl<'a> FullLayoutComputer<'a> {
    pub fn new(ctx: &'a TyCtx, target: TargetInfo) -> Self {
        Self {
            simple: SimpleLayoutComputer::new(ctx, target),
            ctx,
            cache: std::cell::RefCell::new(rustc_hash::FxHashMap::default()),
        }
    }

    fn classify_arg(&self, ty: Ty, layout: &Layout) -> PassMode {
        let size = layout.size.as_u64();
        if size == 0 {
            return PassMode::Ignore;
        }

        let kind = self.ctx.ty_kind(ty);
        // `&[T]` / `&str` (fat pointers, 16 bytes) use `PassMode::Direct`,
        // correct for two-register passing on both AArch64 and x86_64 SysV.
        // Special-cased before the scalar list below so the aggregate path
        // (which would pick Indirect for AArch64) does not catch them.
        if let TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _) = kind
            && matches!(self.ctx.ty_kind(*inner), TyKind::Slice(_) | TyKind::String)
        {
            return PassMode::Direct;
        }
        let is_scalar = matches!(
            kind,
            TyKind::Bool
                | TyKind::Int(_)
                | TyKind::Uint(_)
                | TyKind::Float(_)
                | TyKind::Char
                | TyKind::Ref(..)
                | TyKind::RawPtr(..)
                | TyKind::FnPtr(_)
                | TyKind::FnDef(..)
        );

        if is_scalar {
            return PassMode::Direct;
        }

        // For aggregates, we need to consider the target ABI.
        let target_abi = self.simple.target_info().abi;

        match target_abi {
            glyim_core::primitives::TargetAbi::X86_64SystemV => {
                if size <= 16 && layout.align.as_u64() <= 8 {
                    PassMode::Direct
                } else {
                    PassMode::Indirect { meta_attrs: false }
                }
            }
            glyim_core::primitives::TargetAbi::AArch64AAPCS => {
                // AArch64 returns small aggregates in a single x0 register, but
                // the aggregate-return lowering reads them back from w0+w1 (two
                // registers), silently miscompiling every composite return. Route
                // all non-scalar aggregates through a hidden sret pointer, which
                // is always correct.
                PassMode::Indirect { meta_attrs: false }
            }
            glyim_core::primitives::TargetAbi::X86_64Windows => {
                if size <= 8 && layout.align.as_u64() <= 8 {
                    PassMode::Direct
                } else {
                    PassMode::Indirect { meta_attrs: false }
                }
            }
            glyim_core::primitives::TargetAbi::AArch64Windows => {
                if size <= 8 && layout.align.as_u64() <= 8 {
                    PassMode::Direct
                } else {
                    PassMode::Indirect { meta_attrs: false }
                }
            }
            glyim_core::primitives::TargetAbi::Wasm32 => PassMode::Direct,
        }
    }
}

impl LayoutComputer for FullLayoutComputer<'_> {
    fn layout_of(&self, ty: Ty) -> Result<Layout, LayoutError> {
        // T123-PATCHED [LL-22]: memoized wrapper. `layout_of` is called
        // recursively from every place_ptr / alloc_local / field-offset
        // query in codegen — without the cache, the same type's layout
        // (and every nested type's layout) is recomputed for every
        // operand, making large bodies quadratic. Layouts are
        // deterministic per (ty, target), so caching is safe.
        if let Some(cached) = self.cache.borrow().get(&ty) {
            return Ok(cached.clone());
        }
        let layout = self.layout_of_compute(ty)?;
        self.cache.borrow_mut().insert(ty, layout.clone());
        Ok(layout)
    }

    fn fn_abi_of(&self, sig: &glyim_type::FnSig) -> Result<FnAbi, LayoutError> {
        let ret_layout = self.layout_of(sig.output)?;
        let ret_mode = self.classify_arg(sig.output, &ret_layout);

        let args = self.ctx.substitution_args(sig.inputs);
        let mut arg_abis = Vec::with_capacity(args.len());
        for arg in args {
            if let glyim_type::GenericArg::Ty(t) = arg {
                let layout = self.layout_of(*t)?;
                let mode = self.classify_arg(*t, &layout);
                arg_abis.push(ArgAbi {
                    ty: *t,
                    layout,
                    mode,
                });
            }
        }
        Ok(FnAbi {
            args: arg_abis,
            ret: ArgAbi {
                ty: sig.output,
                layout: ret_layout,
                mode: ret_mode,
            },
            conv: CallConvention::from(sig.abi),
            c_variadic: sig.c_variadic,
        })
    }

    fn ptr_size(&self) -> Size {
        self.simple.ptr_size()
    }
    fn ptr_align(&self) -> Align {
        self.simple.ptr_align()
    }
    fn target_info(&self) -> &TargetInfo {
        self.simple.target_info()
    }
}

impl FullLayoutComputer<'_> {
    /// T123-PATCHED [LL-22]: uncached inner computation. Recursive calls
    /// re-enter through the trait method `layout_of`, which is
    /// cache-aware — so nested types are memoized transparently.
    fn layout_of_compute(&self, ty: Ty) -> Result<Layout, LayoutError> {
        match self.ctx.ty_kind(ty) {
            TyKind::Tuple(subst) => {
                let args = self.ctx.substitution_args(*subst);
                if args.is_empty() {
                    return Ok(Layout::unit());
                }
                let mut field_layouts = Vec::new();
                for arg in args {
                    if let glyim_type::GenericArg::Ty(t) = arg {
                        field_layouts.push(self.layout_of(*t)?);
                    }
                }
                if field_layouts.is_empty() {
                    return Ok(Layout::unit());
                }
                let mut size = Size::ZERO;
                let mut align = Align::ONE;
                let mut offsets = glyim_core::arena::IndexVec::new();
                let mut cursor = glyim_layout::Offset::ZERO;
                for layout in &field_layouts {
                    let offset = cursor
                        .checked_align_to(layout.align)
                        .ok_or(LayoutError::SizeOverflow(ty))?;
                    offsets.push(offset.to_size());
                    size = offset
                        .checked_add(layout.size)
                        .ok_or(LayoutError::SizeOverflow(ty))?
                        .to_size();
                    cursor = offset
                        .checked_add(layout.size)
                        .ok_or(LayoutError::SizeOverflow(ty))?;
                    align = align.max(layout.align);
                }
                size = size
                    .checked_align_to(align)
                    .ok_or(LayoutError::SizeOverflow(ty))?;
                Ok(Layout {
                    size,
                    align,
                    fields: FieldsShape::Arbitrary { offsets },
                    variants: VariantsShape::Single { index: 0 },
                    is_unsized: false,
                })
            }
            TyKind::Array(elem, count) => {
                let elem_ty = *elem;
                let count = match &count.kind {
                    glyim_type::ConstKind::Uint(n) => *n as u64,
                    glyim_type::ConstKind::Int(n) => *n as u64,
                    _ => return Err(LayoutError::UnknownType(ty)),
                };
                let elem_layout = self.layout_of(elem_ty)?;
                let stride = elem_layout
                    .size
                    .checked_align_to(elem_layout.align)
                    .ok_or(LayoutError::SizeOverflow(ty))?;
                let size = stride
                    .checked_mul(count)
                    .ok_or(LayoutError::SizeOverflow(ty))?;
                Ok(Layout {
                    size,
                    align: elem_layout.align,
                    fields: FieldsShape::Array { stride, count },
                    variants: VariantsShape::Single { index: 0 },
                    is_unsized: false,
                })
            }
            TyKind::Adt(..) => {
                // Plan CO-9a / M4.9: the backend consumes the *canonical*
                // glyim-layout encoding — niche-capable enums, unions laid
                // out from `AdtDef.fields` — instead of a private duplicate.
                // The duplicate silently disagreed with the canonical face
                // the interpreter and the bytecode backend share: niche
                // enums were direct-tagged to 16 bytes here where the
                // canonical face niches them to 8, and every union collapsed
                // to `Layout::unit()` because the single-variant walk reads
                // `variants[0].fields`, which is empty for unions (their
                // members live in `AdtDef.fields`). One layout source of
                // truth; the memoization wrapper and the FnAbi classifier
                // remain the reason this type exists.
                self.simple.layout_of(ty)
            }
            TyKind::Projection(proj) => {
                let self_ty = self
                    .ctx
                    .substitution_args(proj.trait_ref.substs)
                    .first()
                    .and_then(|a| match a {
                        glyim_type::GenericArg::Ty(t) => Some(*t),
                        _ => None,
                    });
                if let Some(self_ty) = self_ty {
                    if let Some(resolved) = self.ctx.resolve_associated_type(
                        self_ty,
                        proj.trait_ref.def_id,
                        proj.item_name,
                    ) {
                        return self.layout_of(resolved);
                    }
                }
                self.simple.layout_of(ty)
            }
            _ => self.simple.layout_of(ty),
        }
    }
}

#[cfg(test)]
mod abi_tests {
    use super::*;
    use glyim_core::interner::Interner;
    use glyim_core::primitives::TargetInfo;
    use glyim_type::{Ty, TyCtxMut, TyKind};

    // Shared test context.

    fn classify_with_ctx(ctx: &TyCtx, ty: Ty, target: TargetInfo) -> PassMode {
        let computer = FullLayoutComputer::new(ctx, target);
        let layout = computer.layout_of(ty).unwrap();
        computer.classify_arg(ty, &layout)
    }

    // Helper to create a target.
    fn target_for_abi(abi: glyim_core::primitives::TargetAbi) -> TargetInfo {
        let triple = match abi {
            glyim_core::primitives::TargetAbi::X86_64SystemV => "x86_64-unknown-linux-gnu",
            glyim_core::primitives::TargetAbi::AArch64AAPCS => "aarch64-unknown-linux-gnu",
            glyim_core::primitives::TargetAbi::X86_64Windows => "x86_64-pc-windows-msvc",
            glyim_core::primitives::TargetAbi::AArch64Windows => "aarch64-pc-windows-msvc",
            glyim_core::primitives::TargetAbi::Wasm32 => "wasm32-unknown-unknown",
        };
        TargetInfo::from_triple(triple)
    }

    #[test]
    fn test_classify_scalar_i32() {
        let ctx_mut = TyCtxMut::new(Interner::new());
        let ty = Ty::I32;
        let ctx = ctx_mut.freeze();
        let target = target_for_abi(glyim_core::primitives::TargetAbi::X86_64SystemV);
        let mode = classify_with_ctx(&ctx, ty, target);
        assert_eq!(mode, PassMode::Direct);
    }

    #[test]
    fn test_classify_struct_8_bytes() {
        let mut ctx_mut = TyCtxMut::new(Interner::new());
        let i32_ty = ctx_mut.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
        let substs = ctx_mut.intern_substitution(vec![
            glyim_type::GenericArg::Ty(i32_ty),
            glyim_type::GenericArg::Ty(i32_ty),
        ]);
        let struct_ty = ctx_mut.mk_ty(TyKind::Tuple(substs));
        let ctx = ctx_mut.freeze();
        let target = target_for_abi(glyim_core::primitives::TargetAbi::X86_64SystemV);
        let mode = classify_with_ctx(&ctx, struct_ty, target);
        assert_eq!(mode, PassMode::Direct);
    }

    #[test]
    fn test_classify_struct_16_bytes() {
        let mut ctx_mut = TyCtxMut::new(Interner::new());
        let i32_ty = ctx_mut.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
        let substs = ctx_mut.intern_substitution(vec![
            glyim_type::GenericArg::Ty(i32_ty),
            glyim_type::GenericArg::Ty(i32_ty),
            glyim_type::GenericArg::Ty(i32_ty),
            glyim_type::GenericArg::Ty(i32_ty),
        ]);
        let struct_ty = ctx_mut.mk_ty(TyKind::Tuple(substs));
        let ctx = ctx_mut.freeze();
        let target = target_for_abi(glyim_core::primitives::TargetAbi::X86_64SystemV);
        let mode = classify_with_ctx(&ctx, struct_ty, target);
        assert_eq!(mode, PassMode::Direct);
    }

    #[test]
    fn test_classify_struct_24_bytes() {
        let mut ctx_mut = TyCtxMut::new(Interner::new());
        let i32_ty = ctx_mut.mk_ty(TyKind::Int(glyim_core::primitives::IntTy::I32));
        let substs = ctx_mut.intern_substitution(vec![
            glyim_type::GenericArg::Ty(i32_ty),
            glyim_type::GenericArg::Ty(i32_ty),
            glyim_type::GenericArg::Ty(i32_ty),
            glyim_type::GenericArg::Ty(i32_ty),
            glyim_type::GenericArg::Ty(i32_ty),
            glyim_type::GenericArg::Ty(i32_ty),
        ]);
        let struct_ty = ctx_mut.mk_ty(TyKind::Tuple(substs));
        let ctx = ctx_mut.freeze();
        let target = target_for_abi(glyim_core::primitives::TargetAbi::X86_64SystemV);
        let mode = classify_with_ctx(&ctx, struct_ty, target);
        assert_eq!(mode, PassMode::Indirect { meta_attrs: false });
    }
}
