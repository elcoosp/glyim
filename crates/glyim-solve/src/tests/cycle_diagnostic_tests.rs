use crate::*;
use glyim_test::test_ty_ctx;
use glyim_type::*;

#[test]
fn test_infinite_type_cycle_diagnostic() {
    // Part 1: Occurs check prevents creating infinite types via unify
    let mut ctx = test_ty_ctx();
    let mut infer = InferenceTable::new();
    let var = infer.new_ty_var(&mut ctx);
    let var_ty = ctx.mk_ty(TyKind::Infer(InferVar::Ty(var)));
    let vec_ty = ctx.mk_ty(TyKind::Slice(var_ty));
    let result = infer.unify(&mut ctx, var_ty, vec_ty, glyim_span::Span::DUMMY);
    assert!(result.is_err(), "Occurs check should reject infinite type");

    // Part 2: Self‑referential variable detected by resolve_ty_shallow
    let mut ctx2 = test_ty_ctx();
    let mut infer2 = InferenceTable::new();
    let var2 = infer2.new_ty_var(&mut ctx2);
    let var_ty2 = ctx2.mk_ty(TyKind::Infer(InferVar::Ty(var2)));
    // Manually create a self‑loop: ?T = ?T
    infer2.set_ty_var_value(var2, var_ty2);
    // CT-2 M3.4: the cycle resolves to a *token-carrying* error type —
    // the removed `Ty::ERROR` sentinel became `TyKind::Error(guar)`. The
    // error type is interned through the lookup face, so the assertion
    // uses the frozen `TyCtx` (the production face whose `intern_ty` is
    // the real interner; a bare `TyCtxMut` degrades to the tokenless
    // unknown fill by the trait default).
    let frozen2 = ctx2.freeze();
    let resolved = infer2.resolve_ty_shallow(&frozen2, var_ty2);
    assert!(
        frozen2.is_error(resolved),
        "Self‑referential variable should resolve to a token-carrying error type"
    );
    let diags = infer2.take_diagnostics();
    assert!(
        !diags.is_empty(),
        "Should have emitted diagnostic for cycle"
    );
    assert!(diags[0].message.contains("infinite type cycle"));
}
