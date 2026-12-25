use crate::abi::FullLayoutComputer;
use glyim_core::primitives::TargetInfo;
use glyim_diag::{CompResult, GlyimDiagnostic};
use glyim_layout::LayoutComputer;
use glyim_type::{Ty, TyCtx, TyKind};
use inkwell::context::Context;
use inkwell::types::{BasicType, BasicTypeEnum, IntType};
use std::num::NonZeroU32;

pub(crate) fn llvm_type_for_ty<'ctx>(
    ctx: &TyCtx,
    target_info: &TargetInfo,
    context: &'ctx Context,
    ty: Ty,
) -> CompResult<BasicTypeEnum<'ctx>> {
    Ok(match ctx.ty_kind(ty) {
        // CT-2 M3.4: a diagnosed error type can only reach this boundary
        // if the pipeline ignored the carried `ErrorGuaranteed` — a hard
        // internal error, never silently lowered.
        TyKind::Error(_) => {
            return Err(vec![GlyimDiagnostic::internal_error(
                "Attempted to lower TyKind::Error to LLVM. Type checking failed to resolve this type.",
            )]);
        }
        TyKind::Unknown => {
            return Err(vec![GlyimDiagnostic::internal_error(
                "Attempted to lower TyKind::Unknown to LLVM. The type was never resolved.",
            )]);
        }
        TyKind::Never | TyKind::Unit => context.struct_type(&[], false).into(),
        TyKind::Bool => int_type(context, 1).into(),
        TyKind::Int(it) => int_type(context, it.bit_width(target_info)).into(),
        TyKind::Uint(ut) => int_type(context, ut.bit_width(target_info)).into(),
        TyKind::Float(ft) => match ft.bit_width() {
            32 => context.f32_type().into(),
            64 => context.f64_type().into(),
            other => {
                return Err(vec![GlyimDiagnostic::internal_error(format!(
                    "Unsupported float width {other} in TyKind::Float"
                ))]);
            }
        },
        TyKind::Char => int_type(context, 32).into(),
        TyKind::String => {
            let ptr_ty = context.ptr_type(inkwell::AddressSpace::default());
            let len_ty = int_type(context, target_info.pointer_width());
            context
                .struct_type(&[ptr_ty.into(), len_ty.into()], false)
                .into()
        }
        // `&[T]` / `&str` (unsized pointees) lower to a fat pointer
        // `{data_ptr, len}`, matching `glyim-layout`'s 16-byte layout.
        TyKind::Ref(_, inner, _) | TyKind::RawPtr(inner, _)
            if matches!(ctx.ty_kind(*inner), TyKind::Slice(_) | TyKind::String) =>
        {
            let ptr_ty = context.ptr_type(inkwell::AddressSpace::default());
            let len_ty = int_type(context, target_info.pointer_width());
            context
                .struct_type(&[ptr_ty.into(), len_ty.into()], false)
                .into()
        }
        TyKind::Ref(..) | TyKind::RawPtr(..) => {
            context.ptr_type(inkwell::AddressSpace::default()).into()
        }
        TyKind::FnPtr(_) | TyKind::FnDef(..) => {
            context.ptr_type(inkwell::AddressSpace::default()).into()
        }
        TyKind::Tuple(subst) => {
            // Structural tuple: one LLVM field per element, in order, so a
            // `{i32, i32}` (not the opaque `{[2 x i32]}` `opaque_sized_type`
            // produced). The opaque form has a single field, so
            // `lower_const`'s `build_insert_value(cur, val, i)` for the 2nd
            // element failed with `ExtractOutOfRange`. Structural tuples
            // also lay out identically to `glyim-layout`'s tuple offsets, so
            // the byte-GEP store path in `build_layout_aggregate` is
            // unaffected. Fall back to the opaque form only if an element
            // type can't be lowered.
            let args = ctx.substitution_args(*subst);
            let mut fields: Vec<BasicTypeEnum<'ctx>> = Vec::with_capacity(args.len());
            let mut ok = true;
            for a in args {
                if let glyim_type::GenericArg::Ty(t) = a {
                    if let Ok(bt) = llvm_type_for_ty(ctx, target_info, context, *t) {
                        fields.push(bt);
                    } else {
                        ok = false;
                        break;
                    }
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                context.struct_type(&fields, false).into()
            } else {
                let layout_computer =
                    glyim_layout::SimpleLayoutComputer::new(ctx, target_info.clone());
                let layout = layout_computer
                    .layout_of(ty)
                    .unwrap_or_else(|_| glyim_layout::Layout::unit());
                if layout.size.as_u64() == 0 {
                    context.struct_type(&[], false).into()
                } else {
                    opaque_sized_type(context, layout.size.as_u64(), layout.align.as_u64())
                }
            }
        }
        TyKind::Array(elem, count) => {
            let elem_llvm = llvm_type_for_ty(ctx, target_info, context, *elem)?;
            // T189-PATCHED [LL-23]: reject counts that do not fit in u32
            // instead of truncating (`[u8; 4294967296]` silently became
            // `[i8; 0]`) and reject negative `Int` counts. Layout uses
            // u64 with checked arithmetic, so any count reaching this
            // point that exceeds u32::MAX is a genuine codegen error.
            let n = match &count.kind {
                glyim_type::ConstKind::Uint(n) => {
                    if *n > u128::from(u32::MAX) {
                        return Err(vec![GlyimDiagnostic::internal_error(
                            "array count exceeds u32::MAX",
                        )]);
                    }
                    *n as u32
                }
                glyim_type::ConstKind::Int(n) => {
                    if *n < 0 || (*n as u128) > u128::from(u32::MAX) {
                        return Err(vec![GlyimDiagnostic::internal_error(
                            "array count is negative or exceeds u32::MAX",
                        )]);
                    }
                    *n as u32
                }
                _ => {
                    return Err(vec![GlyimDiagnostic::internal_error(
                        "internal compiler error: Array with non-integer count in TyKind::Array",
                    )]);
                }
            };
            elem_llvm.array_type(n).into()
        }
        TyKind::Slice(_) => {
            let ptr_ty = context.ptr_type(inkwell::AddressSpace::default());
            let len_ty = int_type(context, target_info.pointer_width());
            context
                .struct_type(&[ptr_ty.into(), len_ty.into()], false)
                .into()
        }
        TyKind::Adt(adt_id, subst) => {
            // `Box<T>` holds a real pointer field: lower it as that pointer
            // (`Box<dyn T>` is the fat `{data, vtable}` pair).
            if adt_id.to_raw() == 1040
                && let Some(glyim_type::GenericArg::Ty(inner)) =
                    ctx.substitution_args(*subst).first()
            {
                // `Box<dyn T>` stores the PR1 fat `{data, vtable}` pair
                // inline, not a thin pointer to the unsized `dyn T`.
                if matches!(ctx.ty_kind(*inner), TyKind::Dynamic(..)) {
                    return llvm_type_for_ty(ctx, target_info, context, *inner);
                }
                return llvm_type_for_ty(
                    ctx,
                    target_info,
                    context,
                    ctx.mk_ty(TyKind::RawPtr(
                        *inner,
                        glyim_core::primitives::Mutability::Mut,
                    )),
                );
            }
            // A by-value recursive ADT cannot be lowered: reject with the
            // user-facing layout diagnostic before recursively building its
            // structural field list (which would otherwise overflow the
            // stack). Recursion behind a pointer (`Box`) never reaches here.
            {
                let layout_computer = FullLayoutComputer::new(ctx, target_info.clone());
                if let Err(glyim_layout::LayoutError::Cycle(cyc)) = layout_computer.layout_of(ty) {
                    return Err(vec![GlyimDiagnostic::type_error(
                        glyim_span::Span::DUMMY,
                        format!(
                            "recursive type has infinite size: {cyc:?} (a type cannot contain itself by value; put it behind a pointer)"
                        ),
                    )]);
                }
            }
            // Mirror the tuple structural fix. For a non-enum ADT (struct
            // / union), build an LLVM struct with one field per declared
            // field so `lower_const`'s `build_insert_value(cur, val, i)`
            // for field >= 1 doesn't fail with `ExtractOutOfRange` (the
            // opaque `{[N x align_ty]}` form has exactly 1 field). LLVM's
            // automatic inter-field padding matches `glyim-layout`'s ADT
            // offsets for the same ABI, so the byte-GEP store path in
            // `build_layout_aggregate` and the byte-GEP read path in
            // `place_ptr` are unaffected.
            //
            // Enum ADTs keep the opaque form: their layout is a
            // tag-plus-variant-payload shape that doesn't map 1:1 to a
            // structural LLVM struct field list, and the byte-GEP
            // offsets that readers/writers already use are their
            // contract.
            // Builtin ADTs (ids 1000..2000) keep the opaque form. Their
            // `AdtDef` field lists are compiler-synthesized placeholders, and
            // numerous codegen sites hard-code their ABI shape — e.g.
            // `String`/`Vec` are read as `{[3 x i64]}` (one field) by the
            // `to_string` / `as_bytes` / `len` lowerings at
            // `lower.rs:6322`, `:6505`, `:6878`. Expanding them structurally
            // (as this arm does for user structs) changes the shape to
            // `{{ptr, i64}, i64}` and those sites panic with
            // "Found StructValue … but expected the ArrayValue variant".
            // User structs (ids < 1000) are the ones that needed the
            // structural form for `lower_const`'s per-field inserts.
            let is_builtin = (1000..2000).contains(&adt_id.to_raw());
            let adt_def = ctx.adt_def(*adt_id);
            let is_struct = !is_builtin
                && adt_def.is_some_and(|d| d.kind == glyim_type::adt_def::AdtKind::Struct);
            if is_struct {
                let field_tys: Vec<glyim_type::Ty> = adt_def
                    .map(|d| d.fields.iter().map(|f| f.ty).collect())
                    .unwrap_or_default();
                // Apply the ADT's substitution to each field type (generic
                // structs). `subst_ty` handles Param/Tuple/Adt/Ref/RawPtr.
                let mut local_ctx = glyim_type::TyCtxMut::from_ty_ctx(ctx);
                let subst_map: rustc_hash::FxHashMap<u32, glyim_type::GenericArg> = ctx
                    .substitution_args(*subst)
                    .iter()
                    .enumerate()
                    .map(|(i, a)| (i as u32, a.clone()))
                    .collect();
                let resolved: Vec<glyim_type::Ty> = field_tys
                    .iter()
                    .map(|t| local_ctx.subst_ty(*t, &subst_map))
                    .collect();
                let mut fields: Vec<BasicTypeEnum<'ctx>> = Vec::with_capacity(resolved.len());
                let mut ok = true;
                for ft in &resolved {
                    if let Ok(bt) = llvm_type_for_ty(ctx, target_info, context, *ft) {
                        fields.push(bt);
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    return Ok(context.struct_type(&fields, false).into());
                }
            }
            let layout_computer = FullLayoutComputer::new(ctx, target_info.clone());
            if let Ok(layout) = layout_computer.layout_of(ty) {
                if layout.size.as_u64() == 0 {
                    return Ok(context.struct_type(&[], false).into());
                }
                opaque_sized_type(context, layout.size.as_u64(), layout.align.as_u64())
            } else {
                context.struct_type(&[], false).into()
            }
        }
        TyKind::Closure(_closure_id, _subst) => {
            let layout_computer = FullLayoutComputer::new(ctx, target_info.clone());
            if let Ok(layout) = layout_computer.layout_of(ty) {
                if layout.size.as_u64() == 0 {
                    return Ok(context.struct_type(&[], false).into());
                }
                opaque_sized_type(context, layout.size.as_u64(), layout.align.as_u64())
            } else {
                context.struct_type(&[], false).into()
            }
        }
        TyKind::Dynamic(..) => {
            let ptr_ty = context.ptr_type(inkwell::AddressSpace::default());
            context
                .struct_type(&[ptr_ty.into(), ptr_ty.into()], false)
                .into()
        }
        TyKind::Opaque(_, _subst) => {
            let layout_computer = FullLayoutComputer::new(ctx, target_info.clone());
            if let Ok(layout) = layout_computer.layout_of(ty) {
                if layout.size.as_u64() == 0 {
                    return Ok(context.struct_type(&[], false).into());
                }
                opaque_sized_type(context, layout.size.as_u64(), layout.align.as_u64())
            } else {
                context.struct_type(&[], false).into()
            }
        }
        TyKind::Projection(proj) => {
            // <F as Future>::Output (and similar associated-type projections)
            // must be normalized to the concrete defining type before an LLVM
            // type can be computed. This is the codegen half of the single-await
            // `block_on` resolution: the future's `Output` projection resolves
            // to the awaited type (e.g. `i32`). Mirror `lower.rs`'s
            // `resolve_associated_type` path, substituting a `Param` `self` type
            // with the projection's trait substs first.
            let subst_args = ctx.substitution_args(proj.trait_ref.substs);
            let proj_self = subst_args.first().and_then(|a| match a {
                glyim_type::GenericArg::Ty(t) => Some(*t),
                _ => None,
            });
            let concrete_self = match proj_self {
                Some(st) => match ctx.ty_kind(st) {
                    TyKind::Param(p) => subst_args
                        .get(p.index as usize)
                        .and_then(|a| match a {
                            glyim_type::GenericArg::Ty(t) => Some(*t),
                            _ => None,
                        })
                        .unwrap_or(st),
                    _ => st,
                },
                None => {
                    return Err(vec![GlyimDiagnostic::internal_error(
                        "internal compiler error: TyKind::Projection with no self type reached LLVM codegen",
                    )]);
                }
            };
            match ctx.resolve_associated_type(concrete_self, proj.trait_ref.def_id, proj.item_name)
            {
                Some(resolved) => return llvm_type_for_ty(ctx, target_info, context, resolved),
                None => {
                    return Err(vec![GlyimDiagnostic::internal_error(
                        "internal compiler error: TyKind::Projection reached LLVM codegen – type normalization incomplete",
                    )]);
                }
            }
        }
        TyKind::Param(param) => {
            return Err(vec![GlyimDiagnostic::internal_error(format!(
                "internal compiler error: TyKind::Param({param:?}) reached LLVM codegen – monomorphization should have resolved this"
            ))]);
        }
        TyKind::Bound(debruijn, var) => {
            return Err(vec![GlyimDiagnostic::internal_error(format!(
                "internal compiler error: TyKind::Bound({debruijn:?}, {var:?}) reached LLVM codegen – binder instantiation failed"
            ))]);
        }
        TyKind::Infer(var) => {
            return Err(vec![GlyimDiagnostic::internal_error(format!(
                "internal compiler error: TyKind::Infer({var:?}) reached LLVM codegen – type inference incomplete"
            ))]);
        }
    })
}

fn int_type(context: &Context, bits: u32) -> IntType<'_> {
    let non_zero = NonZeroU32::new(bits).unwrap_or(NonZeroU32::new(64).unwrap_or(NonZeroU32::MIN));
    match context.custom_width_int_type(non_zero) {
        Ok(ty) => ty,
        // INVARIANT (C4): `custom_width_int_type` only rejects zero-bit
        // widths and `non_zero` is non-zero by construction — fall back to
        // i64 rather than panicking on a compiler invariant.
        Err(_) => context.i64_type(),
    }
}

/// Creates an opaque LLVM type of exactly the given size and alignment.
/// This is used for aggregate types (structs, tuples, enums) where the internal
/// LLVM struct layout might not match the compiler's layout due to padding.
/// By using an opaque block of the correct size and alignment, we can safely
/// use byte-offset GEPs to access fields, matching the behavior of `build_layout_aggregate`.
pub(crate) fn opaque_sized_type<'ctx>(
    context: &'ctx Context,
    size: u64,
    align: u64,
) -> BasicTypeEnum<'ctx> {
    let align = align.max(1);
    let align_ty: BasicTypeEnum<'ctx> = match align {
        1 => context.i8_type().into(),
        2 => context.i16_type().into(),
        4 => context.i32_type().into(),
        8 => context.i64_type().into(),
        16 => context
            .struct_type(
                &[context.i64_type().into(), context.i64_type().into()],
                false,
            )
            .into(),
        _ => {
            // Size-correct only. An LLVM type cannot express an arbitrary
            // alignment above 16 bytes through its type alone (there is no
            // "i256-aligned-to-64" type), so we fall back to a naturally
            // 1-aligned i8 array. Callers that emit an `alloca`/`GlobalVariable`
            // for a type with `align > 16` MUST set the real alignment
            // explicitly via `set_alignment` — relying on this type's own
            // alignment is wrong for any align > 16 (see `alloc_local` /
            // global emission in lower.rs).
            return context.i8_type().array_type(size as u32).into();
        }
    };
    let num_elems = size / align;
    let remainder = size % align;
    let mut fields: Vec<BasicTypeEnum<'ctx>> = vec![align_ty.array_type(num_elems as u32).into()];
    if remainder > 0 {
        fields.push(context.i8_type().array_type(remainder as u32).into());
    }
    context.struct_type(&fields, false).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use inkwell::context::Context;
    use inkwell::targets::{InitializationConfig, Target, TargetData};

    #[test]
    fn test_int_type_zero_width_falls_back() {
        let context = Context::create();
        assert_eq!(int_type(&context, 0).get_bit_width(), 64);
        assert_eq!(int_type(&context, 32).get_bit_width(), 32);
    }

    #[test]
    fn test_opaque_sized_type() {
        let context = Context::create();
        let ty = opaque_sized_type(&context, 24, 8);
        assert!(ty.is_struct_type());
        // We don't assert exact size here because StructType::size_of() can return None
        // without a TargetData layout attached to the context.

        let ty = opaque_sized_type(&context, 10, 4);
        assert!(ty.is_struct_type());

        let ty = opaque_sized_type(&context, 0, 1);
        assert!(ty.is_struct_type());
    }

    #[test]
    fn test_opaque_sized_type_over_aligned_is_size_correct() {
        // Tier 5.1: the `>16` fallback (align 32) must produce a type whose
        // *size* is correct even though its natural alignment is only 1. The
        // alignment itself is enforced at the alloca/global use site via
        // `set_alignment`, not through this type.
        Target::initialize_all(&InitializationConfig::default());
        let context = Context::create();
        let target_data = TargetData::create("e-m:e-p:32:32-i64:64-v128:64");

        // align 32, size 64 -> i8 array of 64 elements == 64 bytes.
        // The >16 fallback returns a naturally 1-aligned i8 array (ArrayType),
        // NOT a struct; the real alignment is enforced at the use site.
        let ty = opaque_sized_type(&context, 64, 32);
        assert!(
            ty.is_array_type(),
            "over-aligned fallback should be an i8 array"
        );
        let size = target_data.get_store_size(&ty);
        assert_eq!(
            size, 64,
            "over-aligned (>16) fallback must preserve exact byte size"
        );

        // align 64, size 100 -> i8 array of 100 elements == 100 bytes.
        let ty = opaque_sized_type(&context, 100, 64);
        assert!(
            ty.is_array_type(),
            "over-aligned fallback should be an i8 array"
        );
        let size = target_data.get_store_size(&ty);
        assert_eq!(
            size, 100,
            "over-aligned (>16) fallback must preserve exact byte size"
        );
    }
}
