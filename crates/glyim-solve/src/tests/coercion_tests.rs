//! Tests for type coercions: array→slice, &mut→&, &→*const, &mut→*mut, *mut→*const

use crate::solver::TraitSolver;
use crate::{SimpleTraitSolver, SolverResult, TraitContext};
use glyim_core::primitives::{IntTy, Mutability, UintTy};
use glyim_test::with_fresh_ty_ctx;
use glyim_type::{Const, ConstKind, Predicate, Region, TyKind};

fn mk_int_ty(ctx: &mut glyim_type::TyCtxMut, ty: IntTy) -> glyim_type::Ty {
    ctx.mk_ty(TyKind::Int(ty))
}

fn mk_uint_ty(ctx: &mut glyim_type::TyCtxMut, ty: UintTy) -> glyim_type::Ty {
    ctx.mk_ty(TyKind::Uint(ty))
}

fn mk_array(ctx: &mut glyim_type::TyCtxMut, elem: glyim_type::Ty, len: i128) -> glyim_type::Ty {
    let len_const = Const {
        kind: ConstKind::Int(len),
        ty: mk_uint_ty(ctx, UintTy::Usize),
    };
    ctx.mk_ty(TyKind::Array(elem, len_const))
}

fn mk_slice(ctx: &mut glyim_type::TyCtxMut, elem: glyim_type::Ty) -> glyim_type::Ty {
    ctx.mk_ty(TyKind::Slice(elem))
}

fn mk_ref(
    ctx: &mut glyim_type::TyCtxMut,
    inner: glyim_type::Ty,
    mutability: Mutability,
) -> glyim_type::Ty {
    ctx.mk_ref(Region::Erased, inner, mutability)
}

fn mk_raw_ptr(
    ctx: &mut glyim_type::TyCtxMut,
    inner: glyim_type::Ty,
    mutability: Mutability,
) -> glyim_type::Ty {
    ctx.mk_ty(TyKind::RawPtr(inner, mutability))
}

#[test]
fn coerce_array_to_slice() {
    let (ctx, (a, b)) = with_fresh_ty_ctx(|ctx_mut| {
        let elem = mk_int_ty(ctx_mut, IntTy::I32);
        let arr = mk_array(ctx_mut, elem, 3);
        let slice = mk_slice(ctx_mut, elem);
        (arr, slice)
    });
    let trait_ctx = TraitContext::new();
    let mut solver = SimpleTraitSolver::new(&trait_ctx);
    let predicate = Predicate::Coerce(a, b);
    let result = solver.evaluate_predicate(&ctx, &predicate);
    assert_eq!(result, SolverResult::Proven);
}

#[test]
fn coerce_mut_ref_to_imm_ref() {
    let (ctx, (a, b)) = with_fresh_ty_ctx(|ctx_mut| {
        let inner = mk_int_ty(ctx_mut, IntTy::I32);
        let mut_ref = mk_ref(ctx_mut, inner, Mutability::Mut);
        let imm_ref = mk_ref(ctx_mut, inner, Mutability::Not);
        (mut_ref, imm_ref)
    });
    let trait_ctx = TraitContext::new();
    let mut solver = SimpleTraitSolver::new(&trait_ctx);
    let predicate = Predicate::Coerce(a, b);
    let result = solver.evaluate_predicate(&ctx, &predicate);
    assert_eq!(result, SolverResult::Proven);
}

#[test]
fn coerce_imm_ref_to_const_raw_ptr() {
    let (ctx, (a, b)) = with_fresh_ty_ctx(|ctx_mut| {
        let inner = mk_int_ty(ctx_mut, IntTy::I32);
        let imm_ref = mk_ref(ctx_mut, inner, Mutability::Not);
        let raw_ptr = mk_raw_ptr(ctx_mut, inner, Mutability::Not);
        (imm_ref, raw_ptr)
    });
    let trait_ctx = TraitContext::new();
    let mut solver = SimpleTraitSolver::new(&trait_ctx);
    let predicate = Predicate::Coerce(a, b);
    let result = solver.evaluate_predicate(&ctx, &predicate);
    assert_eq!(result, SolverResult::Proven);
}

#[test]
fn coerce_mut_ref_to_mut_raw_ptr() {
    let (ctx, (a, b)) = with_fresh_ty_ctx(|ctx_mut| {
        let inner = mk_int_ty(ctx_mut, IntTy::I32);
        let mut_ref = mk_ref(ctx_mut, inner, Mutability::Mut);
        let raw_ptr = mk_raw_ptr(ctx_mut, inner, Mutability::Mut);
        (mut_ref, raw_ptr)
    });
    let trait_ctx = TraitContext::new();
    let mut solver = SimpleTraitSolver::new(&trait_ctx);
    let predicate = Predicate::Coerce(a, b);
    let result = solver.evaluate_predicate(&ctx, &predicate);
    assert_eq!(result, SolverResult::Proven);
}

#[test]
fn coerce_mut_raw_ptr_to_const_raw_ptr() {
    let (ctx, (a, b)) = with_fresh_ty_ctx(|ctx_mut| {
        let inner = mk_int_ty(ctx_mut, IntTy::I32);
        let mut_ptr = mk_raw_ptr(ctx_mut, inner, Mutability::Mut);
        let const_ptr = mk_raw_ptr(ctx_mut, inner, Mutability::Not);
        (mut_ptr, const_ptr)
    });
    let trait_ctx = TraitContext::new();
    let mut solver = SimpleTraitSolver::new(&trait_ctx);
    let predicate = Predicate::Coerce(a, b);
    let result = solver.evaluate_predicate(&ctx, &predicate);
    assert_eq!(result, SolverResult::Proven);
}

#[test]
fn coerce_invalid_imm_ref_to_mut_raw_ptr_fails() {
    let (ctx, (a, b)) = with_fresh_ty_ctx(|ctx_mut| {
        let inner = mk_int_ty(ctx_mut, IntTy::I32);
        let imm_ref = mk_ref(ctx_mut, inner, Mutability::Not);
        let mut_raw = mk_raw_ptr(ctx_mut, inner, Mutability::Mut);
        (imm_ref, mut_raw)
    });
    let trait_ctx = TraitContext::new();
    let mut solver = SimpleTraitSolver::new(&trait_ctx);
    let predicate = Predicate::Coerce(a, b);
    let result = solver.evaluate_predicate(&ctx, &predicate);
    assert_eq!(result, SolverResult::Ambiguous);
}

mod fulfill_mutation_strength {
    use crate::fulfill::{
        FulfillmentCtx, Obligation, ObligationCause, ObligationCauseCode, can_coerce,
    };
    use crate::{SolverIteratorNextInfo, SolverResult, TraitSolver};
    use glyim_core::Interner;
    use glyim_core::def_id::{ClosureId, FnDefId};
    use glyim_core::primitives::{Abi, IntTy, Mutability, Safety, UintTy};
    use glyim_span::Span;
    use glyim_test::test_ty_ctx;
    use glyim_type::*;

    fn ref_ty(ctx: &mut TyCtxMut, inner: Ty, m: Mutability) -> Ty {
        ctx.mk_ref(Region::Erased, inner, m)
    }

    #[test]
    fn coerce_ref_and_rawptr_mutability_matrix() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = c.mk_ty(TyKind::Uint(UintTy::U32));
        let not_i32 = ref_ty(&mut c, i32_ty, Mutability::Not);
        let mut_i32 = ref_ty(&mut c, i32_ty, Mutability::Mut);
        let not_u32 = ref_ty(&mut c, u32_ty, Mutability::Not);
        let raw_not_i32 = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Not));
        let raw_mut_i32 = c.mk_ty(TyKind::RawPtr(i32_ty, Mutability::Mut));
        let raw_not_u32 = c.mk_ty(TyKind::RawPtr(u32_ty, Mutability::Not));
        let ctx = c.freeze();

        assert!(can_coerce(&ctx, not_i32, not_i32));
        assert!(!can_coerce(&ctx, not_i32, mut_i32));
        assert!(can_coerce(&ctx, mut_i32, not_i32));
        assert!(!can_coerce(&ctx, not_i32, not_u32));
        assert!(!can_coerce(&ctx, not_u32, not_i32));

        assert!(can_coerce(&ctx, raw_not_i32, raw_not_i32));
        assert!(!can_coerce(&ctx, raw_not_i32, raw_mut_i32));
        assert!(can_coerce(&ctx, raw_mut_i32, raw_not_i32));
        assert!(!can_coerce(&ctx, raw_not_i32, raw_not_u32));

        // &T -> *const T / *mut T, and the rejected &T -> *mut T.
        assert!(can_coerce(&ctx, not_i32, raw_not_i32));
        assert!(can_coerce(&ctx, mut_i32, raw_mut_i32));
        assert!(can_coerce(&ctx, mut_i32, raw_not_i32));
        assert!(!can_coerce(&ctx, not_i32, raw_mut_i32));
        assert!(!can_coerce(&ctx, not_u32, raw_not_i32));
        assert!(!can_coerce(&ctx, raw_not_i32, not_i32));
    }

    #[test]
    fn coerce_array_to_slice_requires_equal_elem() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = c.mk_ty(TyKind::Uint(UintTy::U32));
        let usz = c.mk_ty(TyKind::Uint(UintTy::Usize));
        let len = Const {
            kind: ConstKind::Uint(2),
            ty: usz,
        };
        let arr_i32 = c.mk_ty(TyKind::Array(i32_ty, len.clone()));
        let arr_u32 = c.mk_ty(TyKind::Array(u32_ty, len));
        let slice_i32 = c.mk_ty(TyKind::Slice(i32_ty));
        let slice_u32 = c.mk_ty(TyKind::Slice(u32_ty));
        let ctx = c.freeze();
        assert!(can_coerce(&ctx, arr_i32, slice_i32));
        assert!(!can_coerce(&ctx, arr_i32, slice_u32));
        assert!(!can_coerce(&ctx, arr_u32, slice_i32));
        assert!(!can_coerce(&ctx, slice_i32, arr_i32));
    }

    #[test]
    fn coerce_fn_item_and_closure_details() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = c.mk_ty(TyKind::Uint(UintTy::U32));
        let sig = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let other_sig = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(u32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        let fn_id = FnDefId::from_usize(7001);
        c.register_fn_sig(fn_id, sig.clone());
        let empty_sub = c.intern_substitution(vec![]);
        let fn_def = c.mk_ty(TyKind::FnDef(fn_id, empty_sub));
        let fn_ptr = c.mk_ty(TyKind::FnPtr(sig.clone()));
        let fn_ptr_other = c.mk_ty(TyKind::FnPtr(other_sig));
        let empty_sub2 = c.intern_substitution(vec![]);
        let missing_fn = c.mk_ty(TyKind::FnDef(FnDefId::from_usize(7002), empty_sub2));

        // Non-capturing closure.
        let adt_id = c.register_closure(vec![]);
        let closure_id = ClosureId::from_usize(adt_id.index());
        c.register_closure_sig(closure_id, sig.clone());
        let clo_sub = c.intern_substitution(vec![]);
        let clo = c.mk_ty(TyKind::Closure(closure_id, clo_sub));

        // Capturing closure: one capture field in the synthetic ADT.
        let captured_adt = c.register_closure(vec![(c.resolver().intern("x"), i32_ty)]);
        let captured_id = ClosureId::from_usize(captured_adt.index());
        c.register_closure_sig(captured_id, sig.clone());
        let cap_sub = c.intern_substitution(vec![]);
        let captured = c.mk_ty(TyKind::Closure(captured_id, cap_sub));

        // Closure with an unregistered signature.
        let no_sig_adt = c.register_closure(vec![]);
        let no_sig_id = ClosureId::from_usize(no_sig_adt.index());
        let nosig_sub = c.intern_substitution(vec![]);
        let no_sig = c.mk_ty(TyKind::Closure(no_sig_id, nosig_sub));

        let ctx = c.freeze();
        assert!(can_coerce(&ctx, fn_def, fn_ptr));
        assert!(!can_coerce(&ctx, fn_def, fn_ptr_other));
        assert!(!can_coerce(&ctx, missing_fn, fn_ptr));
        assert!(can_coerce(&ctx, clo, fn_ptr));
        assert!(!can_coerce(&ctx, captured, fn_ptr));
        assert!(!can_coerce(&ctx, no_sig, fn_ptr));
    }

    #[test]
    fn coerce_closure_input_count_and_kind_and_output_mismatch() {
        let mut c = test_ty_ctx();
        let i32_ty = c.mk_ty(TyKind::Int(IntTy::I32));
        let u32_ty = c.mk_ty(TyKind::Uint(UintTy::U32));
        let adt_id = c.register_closure(vec![]);
        let cid = ClosureId::from_usize(adt_id.index());
        let closure_sig = FnSig {
            inputs: c.intern_substitution(vec![GenericArg::Ty(i32_ty)]),
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        };
        c.register_closure_sig(cid, closure_sig);
        let clo_sub = c.intern_substitution(vec![]);
        let clo = c.mk_ty(TyKind::Closure(cid, clo_sub));

        let two_in_sub =
            c.intern_substitution(vec![GenericArg::Ty(i32_ty), GenericArg::Ty(i32_ty)]);
        let two_inputs = c.mk_ty(TyKind::FnPtr(FnSig {
            inputs: two_in_sub,
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        }));
        let one_in_sub = c.intern_substitution(vec![GenericArg::Ty(i32_ty)]);
        let output_mismatch = c.mk_ty(TyKind::FnPtr(FnSig {
            inputs: one_in_sub,
            output: u32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        }));
        let u32_in_sub = c.intern_substitution(vec![GenericArg::Ty(u32_ty)]);
        let input_mismatch = c.mk_ty(TyKind::FnPtr(FnSig {
            inputs: u32_in_sub,
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        }));
        let life_sub = c.intern_substitution(vec![GenericArg::Lifetime(Region::Erased)]);
        let lifetime_input = c.mk_ty(TyKind::FnPtr(FnSig {
            inputs: life_sub,
            output: i32_ty,
            c_variadic: false,
            unsafety: Safety::Safe,
            abi: Abi::Glyim,
        }));
        let ctx = c.freeze();
        assert!(!can_coerce(&ctx, clo, two_inputs));
        assert!(!can_coerce(&ctx, clo, output_mismatch));
        assert!(!can_coerce(&ctx, clo, input_mismatch));
        assert!(!can_coerce(&ctx, clo, lifetime_input));
    }

    struct FixedSolver(SolverResult);
    impl TraitSolver for FixedSolver {
        fn can_prove(&mut self, _ctx: &TyCtx, _p: &TraitPredicate) -> SolverResult {
            self.0.clone()
        }
        fn evaluate_predicate(&mut self, _ctx: &TyCtx, _p: &Predicate) -> SolverResult {
            self.0.clone()
        }
        fn iterator_next_info(
            &self,
            _ctx_mut: &mut TyCtxMut,
            _iter_ty: Ty,
            _elem_ty: Ty,
        ) -> Option<SolverIteratorNextInfo> {
            None
        }
    }

    fn trait_obligation() -> Obligation {
        let interner = Interner::new();
        let trait_name = interner.intern("T");
        let mut c = test_ty_ctx();
        let sub = c.intern_substitution(vec![]);
        let _ = trait_name;
        Obligation {
            predicate: Predicate::Trait(TraitPredicate {
                trait_ref: TraitRef {
                    def_id: glyim_core::def_id::TraitDefId::from_usize(1),
                    substs: sub,
                },
                polarity: ImplPolarity::Positive,
            }),
            cause: ObligationCause {
                span: Span::DUMMY,
                code: ObligationCauseCode::WellFormed,
            },
        }
    }

    #[test]
    fn fulfillment_overflow_and_diagnostics() {
        let c = test_ty_ctx();
        let ctx = c.freeze();

        let mut solver = FixedSolver(SolverResult::Proven);
        let mut f = FulfillmentCtx::new(&ctx, &mut solver);
        f.register_obligation(trait_obligation());
        assert!(f.process_obligations(1).is_ok());
        assert!(f.into_diagnostics().is_empty());

        // Overflow when processed_count exceeds the limit.
        let mut solver = FixedSolver(SolverResult::Proven);
        let mut f = FulfillmentCtx::new(&ctx, &mut solver);
        f.register_obligation(trait_obligation());
        let err = f.process_obligations(0).expect_err("limit 0 must overflow");
        assert_eq!(err.depth, 1);

        // Ambiguous trait bound produces a diagnostic.
        let mut solver = FixedSolver(SolverResult::Ambiguous);
        let mut f = FulfillmentCtx::new(&ctx, &mut solver);
        f.register_obligation(trait_obligation());
        assert!(f.process_obligations(10).is_ok());
        let diags = f.into_diagnostics();
        assert_eq!(diags.len(), 1);
        assert!(format!("{:?}", diags[0]).contains("ambiguous"));

        // DefiniteNo produces a diagnostic.
        let mut solver = FixedSolver(SolverResult::DefiniteNo);
        let mut f = FulfillmentCtx::new(&ctx, &mut solver);
        f.register_obligation(trait_obligation());
        assert!(f.process_obligations(10).is_ok());
        let diags = f.into_diagnostics();
        assert_eq!(diags.len(), 1);
        assert!(format!("{:?}", diags[0]).contains("not satisfied"));

        // Extend registers obligations.
        let mut solver = FixedSolver(SolverResult::Ambiguous);
        let mut f = FulfillmentCtx::new(&ctx, &mut solver);
        f.extend([
            trait_obligation(),
            Obligation {
                predicate: Predicate::WellFormed(Ty::UNKNOWN),
                cause: ObligationCause {
                    span: Span::DUMMY,
                    code: ObligationCauseCode::TypeConstruction,
                },
            },
            Obligation {
                predicate: Predicate::Coerce(Ty::UNKNOWN, Ty::UNKNOWN),
                cause: ObligationCause {
                    span: Span::DUMMY,
                    code: ObligationCauseCode::MatchArm,
                },
            },
            Obligation {
                predicate: Predicate::RegionOutlives(glyim_type::RegionOutlivesPredicate {
                    a: Region::Static,
                    b: Region::Static,
                }),
                cause: ObligationCause {
                    span: Span::DUMMY,
                    code: ObligationCauseCode::IfThenElse,
                },
            },
            Obligation {
                predicate: Predicate::TypeOutlives(glyim_type::TypeOutlivesPredicate {
                    ty: Ty::UNKNOWN,
                    region: Region::Static,
                }),
                cause: ObligationCause {
                    span: Span::DUMMY,
                    code: ObligationCauseCode::WellFormed,
                },
            },
        ]);
        assert!(f.process_obligations(10).is_ok());
        assert_eq!(f.into_diagnostics().len(), 1);
    }
}
