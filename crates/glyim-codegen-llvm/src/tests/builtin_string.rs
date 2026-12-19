//! `String::from_utf8_lossy(&[u8]) -> String` lowers to the byte-copy
//! runtime helper (`glyim_string_from_bytes`), matching the MIR
//! interpreter's model (the argument's byte payload becomes the String).
//!
//! End-to-end verification through `--with-stdlib` is currently blocked by
//! an unrelated gap (`str::from_utf8` inside `String`'s `Deref`/`as_str`
//! impl leaves its error type as an unresolved `Param`, so the `Result`
//! destination lowers to an empty struct). This unit test pins the
//! `from_utf8_lossy` lowering itself.

use super::helpers::*;
use crate::LlvmBackend;
use glyim_core::{AdtId, Interner};
use glyim_mir::*;
use glyim_type::*;

#[test]
fn from_utf8_lossy_calls_string_from_bytes_helper() {
    let interner = Interner::default();
    let mut ctx = TyCtxMut::new(interner);
    ctx.register_builtin_ranges();

    let string_adt = AdtId::from_usize(1050);
    let string_ty = ctx.mk_ty(TyKind::Adt(string_adt, Substitution::empty()));
    let u8_ty = ctx.mk_ty(TyKind::Uint(glyim_core::primitives::UintTy::U8));
    let slice_u8_ty = ctx.mk_ty(TyKind::Slice(u8_ty));
    let ref_slice_u8_ty = ctx.mk_ty(TyKind::Ref(
        Region::Erased,
        slice_u8_ty,
        glyim_core::primitives::Mutability::Not,
    ));

    let method_name = ctx.resolver().intern("from_utf8_lossy");
    let (fn_id, _sig) = ctx
        .lookup_builtin_method(string_adt, method_name)
        .expect("from_utf8_lossy must be registered as a String builtin");
    let fn_ty = ctx.mk_ty(TyKind::FnDef(fn_id, Substitution::empty()));
    let bytes_name = ctx.resolver().intern("abc");
    let frozen = ctx.freeze();

    let mut builder = BodyBuilder::new(string_ty);
    let recv = builder.add_local(ref_slice_u8_ty);
    let next = builder.add_block(Terminator {
        kind: TerminatorKind::Return,
        source_info: SourceInfo::new(glyim_span::Span::DUMMY),
    });
    builder.set_terminator(Terminator {
        kind: TerminatorKind::Call {
            func: Operand::Constant(MirConst {
                kind: MirConstKind::Fn(fn_id, Substitution::empty()),
                ty: fn_ty,
                span: glyim_span::Span::DUMMY,
            }),
            args: vec![Operand::Constant(MirConst {
                kind: MirConstKind::String(bytes_name),
                ty: ref_slice_u8_ty,
                span: glyim_span::Span::DUMMY,
            })],
            destination: Place::new(recv),
            target: Some(next),
        },
        source_info: SourceInfo::new(glyim_span::Span::DUMMY),
    });
    let body = builder.build();

    let backend = LlvmBackend::new().with_ty_ctx(frozen);
    let ir = backend.generate_ir(&body);
    assert!(ir.is_ok(), "generate_ir should succeed: {:?}", ir.err());
    let ir = ir.unwrap();
    assert!(
        ir.contains("@glyim_string_from_bytes"),
        "from_utf8_lossy must lower to the byte-copy helper, got:\n{ir}"
    );
    assert!(
        !ir.contains("unsupported intrinsic"),
        "lowering must not fall through to the unsupported-intrinsic arm:\n{ir}"
    );
}
