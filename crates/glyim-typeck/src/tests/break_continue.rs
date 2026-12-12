use super::common::*;
use glyim_core::def_id::{CrateId, DefId, LocalDefId};
use glyim_hir::*;
use glyim_solve::InferenceTable;
use glyim_type::{Ty, TyKind};

#[test]
fn break_and_continue_inside_loop() {
    let exprs = vec![
        Expr::Break { value: None },
        Expr::Continue,
        Expr::Block {
            stmts: vec![ExprId::from_usize(0), ExprId::from_usize(1)],
            tail: None,
        },
        Expr::Loop {
            body: ExprId::from_usize(2),
        },
    ];

    let (hir, body_id) = make_single_body_hir(exprs);
    let thir_body = typeck_single_body(&hir, body_id);
    assert_eq!(thir_body.stmts.len(), 4);
}

#[test]
fn loop_break_value_types_the_loop() {
    // GAP-0007: `loop { break 0 }` must type as the break value's type,
    // not `!`. The hardcoded NEVER made glyim-lower allocate the loop
    // result place as never-typed, and LLVM codegen then stored the
    // i32 break value through a null slot (native segfault while the
    // interpreter, which ignores place types, ran correctly).
    let exprs = vec![
        Expr::Literal(Literal::Int(0, None)),
        Expr::Break {
            value: Some(ExprId::from_usize(0)),
        },
        Expr::Block {
            stmts: vec![ExprId::from_usize(1)],
            tail: None,
        },
        Expr::Loop {
            body: ExprId::from_usize(2),
        },
    ];
    let (hir, body_id) = make_single_body_hir(exprs);
    let mut ctx = make_ty_ctx();
    let mut infer = InferenceTable::new();
    let (thir_body, diags) = check_function_body(
        &mut ctx,
        &mut infer,
        &empty_def_map(),
        &hir,
        body_id,
        DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(0)),
        Ty::UNIT,
        &[],
    );
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
    let stmt = &thir_body.stmts[3];
    let expr = match stmt {
        crate::thir::Stmt::Expr { expr, .. } => expr,
        other => panic!("expected Expr statement, got {other:?}"),
    };
    // The THIR loop ty is a fresh inference variable bound by unifying
    // with each break operand; the pipeline zonks it afterwards. Resolve
    // it through the inference table here (the same resolution zonk
    // applies) and assert it lands on the break value's integer type.
    let resolved = infer.resolve_ty_shallow(&ctx, expr.ty);
    assert!(
        matches!(ctx.ty_kind(resolved), TyKind::Int(_)),
        "loop with `break 0` must type as an integer, got {:?}",
        ctx.ty_kind(resolved)
    );
}

#[test]
fn loop_without_break_stays_never() {
    let exprs = vec![
        Expr::Continue,
        Expr::Block {
            stmts: vec![ExprId::from_usize(0)],
            tail: None,
        },
        Expr::Loop {
            body: ExprId::from_usize(1),
        },
    ];
    let (hir, body_id) = make_single_body_hir(exprs);
    let thir_body = typeck_single_body(&hir, body_id);
    let stmt = &thir_body.stmts[2];
    let expr = match stmt {
        crate::thir::Stmt::Expr { expr, .. } => expr,
        other => panic!("expected Expr statement, got {other:?}"),
    };
    assert_eq!(expr.ty, Ty::NEVER, "breakless loop keeps the never type");
}
