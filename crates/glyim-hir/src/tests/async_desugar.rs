//! Tests for W2-C11-§1.1: async multi-poll state-machine desugar routing.
//!
//! These tests verify the *structural* desugar decision only (the bail-out gate
//! that engages the state-machine path when `suspend_count >= 2`). They build a
//! `CrateHir` by hand (with `Expr::Await` nodes already present) and run
//! `desugar_async` directly, bypassing the source parser: the structural
//! routing decisions are pinned here in isolation, while the end-to-end
//! parser → desugar → typeck → MIR → interpreter proofs live in
//! `glyim-pipeline`'s `async_runtime` / `async_multi_await_runtime` /
//! `async_for_loop_runtime` integration tests (the source-level
//! `async fn`/`.await` lower emits `Expr::Await` since the parser gap
//! tracked in §6.1 closed).
//!
//! The multi-poll poll-body uses placeholder `i32` future/live-local field types
//! because HIR is pre-type-check (the suspended future's type is unknowable
//! without future-type inference); see module docs in `lower/lower_async.rs`.

use glyim_core::arena::IndexVec;
use glyim_core::def_id::LocalDefId;
use glyim_core::interner::Interner;
use glyim_diag::GlyimDiagnostic;
use glyim_span::Span;

use crate::{
    Body, BodyId, CrateHir, Expr, ExprId, FnItem, Item, ItemId, ItemKind, Literal, Name, Param,
    Path, PathKind, PathSegment, TypeRef, Visibility,
};

use crate::lower::lower_async::desugar_async;

/// Build a `CrateHir` with a single `async fn two(a, b)` whose body is a block
/// containing `n_awaits` `Expr::Await` statements followed by a tail path. The
/// `Expr::Await` nodes are injected directly (the source parser would drop them).
fn build_async_hir(n_awaits: usize) -> CrateHir {
    let interner = Interner::new();
    let two_name: Name = interner.intern("two");
    let a_name: Name = interner.intern("a");
    let b_name: Name = interner.intern("b");
    let x_name: Name = interner.intern("x");

    let mut exprs: IndexVec<ExprId, Expr> = IndexVec::new();
    // Helper to build a bare path expression.
    let path_expr = |_interner: &Interner, n: Name, exprs: &mut IndexVec<ExprId, Expr>| -> ExprId {
        let p = Path {
            segments: vec![PathSegment {
                name: n,
                generic_args: None,
            }],
            kind: PathKind::Plain,
        };
        exprs.push(Expr::Path(p))
    };

    let a_path = path_expr(&interner, a_name, &mut exprs);
    let b_path = path_expr(&interner, b_name, &mut exprs);
    let x_path = path_expr(&interner, x_name, &mut exprs);

    // Build `n_awaits` Await statements (each awaiting a distinct operand).
    let mut await_stmts: Vec<ExprId> = Vec::new();
    for k in 0..n_awaits {
        let operand = if k % 2 == 0 { a_path } else { b_path };
        let aw = exprs.push(Expr::Await { expr: operand });
        await_stmts.push(aw);
    }

    // Root block: first Block in the expr list is the desugar root.
    let block = exprs.push(Expr::Block {
        stmts: await_stmts,
        tail: Some(x_path),
    });
    let _ = block;

    let body = Body {
        unsafe_blocks: rustc_hash::FxHashSet::default(),
        owner: LocalDefId::from_usize(0),
        exprs: exprs.clone(),
        pats: IndexVec::new(),
        pat_spans: IndexVec::new(),
        params: Vec::new(),
        span: Span::DUMMY,
        expr_spans: {
            let mut s = IndexVec::new();
            for _ in 0..exprs.len() {
                s.push(Span::DUMMY);
            }
            s
        },
    };
    let body_id = BodyId::from_usize(0);

    let params = vec![
        Param {
            name: a_name,
            ty: None,
            span: Span::DUMMY,
        },
        Param {
            name: b_name,
            ty: None,
            span: Span::DUMMY,
        },
    ];
    let fn_item = FnItem {
        params,
        return_ty: None,
        body: Some(body_id),
        is_unsafe: false,
        is_async: true,
        is_const: false,
        generic_params: Vec::new(),
        where_clauses: Vec::new(),
        abi: None,
        attrs: Vec::new(),
    };
    let item = Item {
        id: ItemId::from_usize(0),
        name: two_name,
        kind: ItemKind::Fn(fn_item),
        visibility: Visibility::Inherited,
        span: Span::DUMMY,
    };

    let mut items: IndexVec<ItemId, Item> = IndexVec::new();
    items.push(item);
    let mut bodies: IndexVec<BodyId, Body> = IndexVec::new();
    bodies.push(body);
    let mut body_owners: IndexVec<BodyId, LocalDefId> = IndexVec::new();
    body_owners.push(LocalDefId::from_usize(0));

    CrateHir {
        items,
        bodies,
        body_owners,
        interner,
    }
}

/// Names of all enum items present in the HIR.
fn enum_item_names(hir: &CrateHir) -> Vec<String> {
    let mut out = Vec::new();
    for item in hir.items.iter() {
        if let ItemKind::Enum(_) = &item.kind {
            out.push(hir.interner.resolve(item.name).to_string());
        }
    }
    out
}

/// §1.1 routing: a function with exactly ONE `.await` must NOT produce a
/// state-enum-backed future (it stays on the existing single-poll path).
#[test]
fn single_await_no_state_enum() {
    let mut hir = build_async_hir(1);
    desugar_async(&mut hir, &mut Vec::new());
    let enums = enum_item_names(&hir);
    assert!(
        !enums.iter().any(|n| n.contains("State")),
        "single-await fn should not produce a *State enum; found: {enums:?}"
    );
}

/// §Phase 3 safety guard (`GLYIM_DESTUB_PLAN)`: a function with TWO `.await`s
/// must NOT be silently desugared into the broken `Poll::Pending`-hardcoded
/// skeleton (which would hang forever). The v1 resume-dispatch that splits the
/// body at each await requires post-type-check future types (the planned MIR
/// pass) and is tracked as a known gap. Until it lands, the desugarer MUST emit
/// a clear diagnostic error instead of falling through to the old skeleton.
#[test]
fn multi_await_is_rejected_with_diagnostic() {
    let mut hir = build_async_hir(2);
    let mut diags: Vec<GlyimDiagnostic> = Vec::new();
    desugar_async(&mut hir, &mut diags);
    assert!(
        !diags.is_empty(),
        "multi-await fn must be rejected with a diagnostic, not silently desugared"
    );
    assert!(
        diags.iter().any(|d| {
            let m = d.message.to_lowercase();
            m.contains("state-machine") || m.contains("v1") || m.contains("await")
        }),
        "diagnostic must mention the unsupported multi-await state-machine shape: {diags:?}"
    );
    // No `*State` enum may be produced: the function was not desugared.
    let enums = enum_item_names(&hir);
    assert!(
        !enums.iter().any(|n| n.contains("State")),
        "multi-await fn must NOT produce a *State enum (would be the broken skeleton): {enums:?}"
    );
}

/// Builds `async fn loop_await(n: i32) -> i32 { let mut total = 0; let mut i = 0;
/// while i < n { total = dep(i).await; i = i + 1; } total }` — the supported
/// M4/M5 loop-await shape: a single `.await` inside a `while` body with a
/// statically nameable future type (`dep`).
fn build_async_hir_while_loop_await() -> CrateHir {
    let interner = Interner::new();
    let fn_name: Name = interner.intern("loop_await");
    let n_name: Name = interner.intern("n");
    let total_name: Name = interner.intern("total");
    let i_name: Name = interner.intern("i");
    let dep_name: Name = interner.intern("dep");

    let mut exprs: IndexVec<ExprId, Expr> = IndexVec::new();
    let mut pats: IndexVec<crate::PatId, crate::Pat> = IndexVec::new();

    let path = |n: Name, exprs: &mut IndexVec<ExprId, Expr>| -> ExprId {
        exprs.push(Expr::Path(Path {
            segments: vec![PathSegment {
                name: n,
                generic_args: None,
            }],
            kind: PathKind::Plain,
        }))
    };
    let i32_ty = TypeRef::Path(Path {
        segments: vec![PathSegment {
            name: interner.intern("i32"),
            generic_args: None,
        }],
        kind: PathKind::Plain,
    });

    let zero = exprs.push(Expr::Literal(Literal::Int(0, None)));
    let total_pat = pats.push(crate::Pat::Binding {
        name: total_name,
        mutability: glyim_core::primitives::Mutability::Mut,
        subpattern: None,
    });
    let let_total = exprs.push(Expr::Let {
        pat: total_pat,
        pat_span: Span::DUMMY,
        value: zero,
        ty: None,
    });
    let i_pat = pats.push(crate::Pat::Binding {
        name: i_name,
        mutability: glyim_core::primitives::Mutability::Mut,
        subpattern: None,
    });
    let let_i = exprs.push(Expr::Let {
        pat: i_pat,
        pat_span: Span::DUMMY,
        value: zero,
        ty: None,
    });

    let i_path = path(i_name, &mut exprs);
    let n_path = path(n_name, &mut exprs);
    let cond = exprs.push(Expr::Binary {
        op: glyim_core::primitives::BinOp::Lt,
        lhs: i_path,
        rhs: n_path,
    });

    let i_path2 = path(i_name, &mut exprs);
    let dep_path = path(dep_name, &mut exprs);
    let dep_call = exprs.push(Expr::Call {
        func: dep_path,
        args: vec![i_path2],
    });
    let await_expr = exprs.push(Expr::Await { expr: dep_call });
    let total_path = path(total_name, &mut exprs);
    let assign_total = exprs.push(Expr::Assign {
        lhs: total_path,
        rhs: await_expr,
    });
    let i_path3 = path(i_name, &mut exprs);
    let one = exprs.push(Expr::Literal(Literal::Int(1, None)));
    let i_inc = exprs.push(Expr::Binary {
        op: glyim_core::primitives::BinOp::Add,
        lhs: i_path3,
        rhs: one,
    });
    let i_path4 = path(i_name, &mut exprs);
    let assign_i = exprs.push(Expr::Assign {
        lhs: i_path4,
        rhs: i_inc,
    });
    let loop_body = exprs.push(Expr::Block {
        stmts: vec![assign_total, assign_i],
        tail: None,
    });

    let while_expr = exprs.push(Expr::While {
        cond,
        body: loop_body,
    });
    let total_tail = path(total_name, &mut exprs);
    let block = exprs.push(Expr::Block {
        stmts: vec![let_total, let_i, while_expr],
        tail: Some(total_tail),
    });
    let _ = block;

    let body = Body {
        unsafe_blocks: rustc_hash::FxHashSet::default(),
        owner: LocalDefId::from_usize(0),
        exprs: exprs.clone(),
        pat_spans: {
            // T053-PATCHED [LSP-4]: tests build `pats` manually and don't
            // track spans; parallel array of DUMMY is fine for HIR tests.
            let mut s = IndexVec::new();
            for _ in 0..pats.len() {
                s.push(Span::DUMMY);
            }
            s
        },
        pats,
        params: Vec::new(),
        span: Span::DUMMY,
        expr_spans: {
            let mut s = IndexVec::new();
            for _ in 0..exprs.len() {
                s.push(Span::DUMMY);
            }
            s
        },
    };
    let body_id = BodyId::from_usize(0);

    let params = vec![Param {
        name: n_name,
        ty: Some(i32_ty.clone()),
        span: Span::DUMMY,
    }];
    let fn_item = FnItem {
        params,
        return_ty: Some(i32_ty.clone()),
        body: Some(body_id),
        is_unsafe: false,
        is_async: true,
        is_const: false,
        generic_params: Vec::new(),
        where_clauses: Vec::new(),
        abi: None,
        attrs: Vec::new(),
    };
    let item = Item {
        id: ItemId::from_usize(0),
        name: fn_name,
        kind: ItemKind::Fn(fn_item),
        visibility: Visibility::Inherited,
        span: Span::DUMMY,
    };

    let mut items: IndexVec<ItemId, Item> = IndexVec::new();
    items.push(item);
    let mut bodies: IndexVec<BodyId, Body> = IndexVec::new();
    bodies.push(body);
    let mut body_owners: IndexVec<BodyId, LocalDefId> = IndexVec::new();
    body_owners.push(LocalDefId::from_usize(0));

    CrateHir {
        items,
        bodies,
        body_owners,
        interner,
    }
}

/// M4/M5 (plan §P2-1): an `.await` inside a `while` loop body, whose awaited
/// future type is statically nameable, must now desugar to a resumable
/// `*State` coroutine machine — NOT be rejected. This is the loop-await state
/// machine: on `Poll::Pending` the in-loop state is left in place and `poll()`
/// re-drives it on resume, so it can never spin forever.
#[test]
fn while_loop_await_desugars_to_state_machine() {
    let mut hir = build_async_hir_while_loop_await();
    let mut diags: Vec<GlyimDiagnostic> = Vec::new();
    desugar_async(&mut hir, &mut diags);
    // Supported shape: no error diagnostic expected.
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "while-loop-await should desugar cleanly; got diagnostics: {diags:?}"
    );
    // It must have produced a `*State` enum (the coroutine state machine).
    let has_state_enum = hir.items.iter().any(|it| {
        let s = hir.interner.resolve(it.name).to_string();
        s.contains("State") || s.ends_with("Future")
    });
    assert!(
        has_state_enum,
        "while-loop-await must produce a *State/*Future type; items: {:?}",
        hir.items
            .iter()
            .map(|it| hir.interner.resolve(it.name).to_string())
            .collect::<Vec<_>>()
    );
}

// --- GAP-0001 closure: `.await` inside a `for` loop over a range ---

/// Shapes a `for`-loop await test body can take.
struct ForLoopAwaitShape {
    /// `0..n` when `false`, `0..=n` when `true`; ignored when
    /// `range_iterable` is `false`.
    inclusive: bool,
    /// Range iterable (`0..n`) when `true`, a bare non-range path (`it`)
    /// when `false` (the still-unsupported shape, GAP-0006).
    range_iterable: bool,
    /// Simple `i` binding when `true`, tuple pattern `(a, b)` when `false`
    /// (still unsupported: the desugar renames a simple binding only).
    simple_pat: bool,
}

/// Builds `async fn loop_for(n: i32) -> i32 { let mut total = 0;
/// for i in 0..n { total = dep(i).await; } total }` (the GAP-0001 witness
/// shape) — or one of the still-unsupported variants when `shape` says so.
fn build_async_hir_for_loop_await(shape: ForLoopAwaitShape) -> CrateHir {
    let interner = Interner::new();
    let fn_name: Name = interner.intern("loop_for");
    let n_name: Name = interner.intern("n");
    let total_name: Name = interner.intern("total");
    let i_name: Name = interner.intern("i");
    let a_name: Name = interner.intern("a");
    let b_name: Name = interner.intern("b");
    let it_name: Name = interner.intern("it");
    let dep_name: Name = interner.intern("dep");

    let mut exprs: IndexVec<ExprId, Expr> = IndexVec::new();
    let mut pats: IndexVec<crate::PatId, crate::Pat> = IndexVec::new();

    let path = |n: Name, exprs: &mut IndexVec<ExprId, Expr>| -> ExprId {
        exprs.push(Expr::Path(Path {
            segments: vec![PathSegment {
                name: n,
                generic_args: None,
            }],
            kind: PathKind::Plain,
        }))
    };
    let i32_ty = TypeRef::Path(Path {
        segments: vec![PathSegment {
            name: interner.intern("i32"),
            generic_args: None,
        }],
        kind: PathKind::Plain,
    });

    let zero = exprs.push(Expr::Literal(Literal::Int(0, None)));
    let total_pat = pats.push(crate::Pat::Binding {
        name: total_name,
        mutability: glyim_core::primitives::Mutability::Mut,
        subpattern: None,
    });
    let let_total = exprs.push(Expr::Let {
        pat: total_pat,
        pat_span: Span::DUMMY,
        value: zero,
        ty: None,
    });

    // `for <pat> in <iterable> { total = dep(<pat var>).await; }`
    let iterable = if shape.range_iterable {
        let n_path = path(n_name, &mut exprs);
        exprs.push(Expr::Range {
            start: Some(zero),
            end: Some(n_path),
            inclusive: shape.inclusive,
        })
    } else {
        path(it_name, &mut exprs)
    };

    // The loop-body pattern: `i`, or the unsupported `(a, b)` tuple.
    let mut pat_var = i_name;
    let for_pat = if shape.simple_pat {
        pats.push(crate::Pat::Binding {
            name: i_name,
            mutability: glyim_core::primitives::Mutability::Not,
            subpattern: None,
        })
    } else {
        let a_pat = pats.push(crate::Pat::Binding {
            name: a_name,
            mutability: glyim_core::primitives::Mutability::Not,
            subpattern: None,
        });
        let b_pat = pats.push(crate::Pat::Binding {
            name: b_name,
            mutability: glyim_core::primitives::Mutability::Not,
            subpattern: None,
        });
        pat_var = a_name;
        pats.push(crate::Pat::Tuple(vec![a_pat, b_pat]))
    };

    let pat_path = path(pat_var, &mut exprs);
    let dep_path = path(dep_name, &mut exprs);
    let dep_call = exprs.push(Expr::Call {
        func: dep_path,
        args: vec![pat_path],
    });
    let await_expr = exprs.push(Expr::Await { expr: dep_call });
    let total_path = path(total_name, &mut exprs);
    let assign_total = exprs.push(Expr::Assign {
        lhs: total_path,
        rhs: await_expr,
    });
    let loop_body = exprs.push(Expr::Block {
        stmts: vec![assign_total],
        tail: None,
    });
    let for_expr = exprs.push(Expr::For {
        pat: for_pat,
        iterable,
        body: loop_body,
    });
    let total_tail = path(total_name, &mut exprs);
    let block = exprs.push(Expr::Block {
        stmts: vec![let_total, for_expr],
        tail: Some(total_tail),
    });
    let _ = block;

    let body = Body {
        unsafe_blocks: rustc_hash::FxHashSet::default(),
        owner: LocalDefId::from_usize(0),
        exprs: exprs.clone(),
        pat_spans: {
            let mut s = IndexVec::new();
            for _ in 0..pats.len() {
                s.push(Span::DUMMY);
            }
            s
        },
        pats,
        params: Vec::new(),
        span: Span::DUMMY,
        expr_spans: {
            let mut s = IndexVec::new();
            for _ in 0..exprs.len() {
                s.push(Span::DUMMY);
            }
            s
        },
    };
    let body_id = BodyId::from_usize(0);

    let params = vec![Param {
        name: n_name,
        ty: Some(i32_ty.clone()),
        span: Span::DUMMY,
    }];
    let fn_item = FnItem {
        params,
        return_ty: Some(i32_ty.clone()),
        body: Some(body_id),
        is_unsafe: false,
        is_async: true,
        is_const: false,
        generic_params: Vec::new(),
        where_clauses: Vec::new(),
        abi: None,
        attrs: Vec::new(),
    };
    let item = Item {
        id: ItemId::from_usize(0),
        name: fn_name,
        kind: ItemKind::Fn(fn_item),
        visibility: Visibility::Inherited,
        span: Span::DUMMY,
    };

    let mut items: IndexVec<ItemId, Item> = IndexVec::new();
    items.push(item);
    let mut bodies: IndexVec<BodyId, Body> = IndexVec::new();
    bodies.push(body);
    let mut body_owners: IndexVec<BodyId, LocalDefId> = IndexVec::new();
    body_owners.push(LocalDefId::from_usize(0));

    CrateHir {
        items,
        bodies,
        body_owners,
        interner,
    }
}

/// GAP-0001 closure: the witness shape — a single `.await` inside a `for`
/// body over a half-open range — must desugar to the same resumable
/// `*State` coroutine machine the `while` shape produces, with the loop
/// variable carried as a state field so it survives a `Poll::Pending`.
#[test]
fn for_loop_await_desugars_to_state_machine() {
    let mut hir = build_async_hir_for_loop_await(ForLoopAwaitShape {
        inclusive: false,
        range_iterable: true,
        simple_pat: true,
    });
    let mut diags: Vec<GlyimDiagnostic> = Vec::new();
    desugar_async(&mut hir, &mut diags);
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "for-loop-over-range await must desugar cleanly; got diagnostics: {diags:?}"
    );
    let enums = enum_item_names(&hir);
    assert!(
        enums.iter().any(|n| n.contains("loop_for")),
        "for-loop-await must produce its coroutine state machine; enums: {enums:?}"
    );
}

/// GAP-0001 closure: the inclusive form (`0..=n`) is the same supported
/// shape — the machine's loop step compares with `<=` instead of `<`.
#[test]
fn for_loop_await_inclusive_range_desugars() {
    let mut hir = build_async_hir_for_loop_await(ForLoopAwaitShape {
        inclusive: true,
        range_iterable: true,
        simple_pat: true,
    });
    let mut diags: Vec<GlyimDiagnostic> = Vec::new();
    desugar_async(&mut hir, &mut diags);
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "for-loop-over-inclusive-range await must desugar cleanly; got: {diags:?}"
    );
}

/// A `for` loop whose iterable is NOT a range desugars too (GAP-0006
/// non-range half closed): the loop is normalized to the iterator
/// protocol (`__it.into_iter()`, `match __it.next() { .. }`) and the
/// machine re-drives it across `Poll::Pending`.
#[test]
fn for_loop_over_nonrange_iterable_desugars() {
    let mut hir = build_async_hir_for_loop_await(ForLoopAwaitShape {
        inclusive: false,
        range_iterable: false,
        simple_pat: true,
    });
    let mut diags: Vec<GlyimDiagnostic> = Vec::new();
    desugar_async(&mut hir, &mut diags);
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "for-over-non-range await must desugar cleanly; got: {diags:?}"
    );
    let enums = enum_item_names(&hir);
    assert!(
        enums.iter().any(|n| n.contains("State")),
        "non-range for-await must produce its coroutine state machine; enums: {enums:?}"
    );
}

/// A `for` loop with a destructuring pattern (not a simple binding) stays
/// on the async-v2 diagnostic: the machine carries the iterator state under
/// a synthetic name and cannot rename every pattern binding yet.
#[test]
fn for_loop_with_tuple_pattern_is_rejected() {
    let mut hir = build_async_hir_for_loop_await(ForLoopAwaitShape {
        inclusive: false,
        range_iterable: true,
        simple_pat: false,
    });
    let mut diags: Vec<GlyimDiagnostic> = Vec::new();
    desugar_async(&mut hir, &mut diags);
    assert!(
        diags.iter().any(|d| d.is_error()),
        "for-over-range with tuple pattern must be rejected with a diagnostic: {diags:?}"
    );
}

/// GAP-0001 closure: the desugared machine carries the loop variable
/// across suspension — the state enum's suspended variant must hold a
/// synthetic iterator field (prefixed `__for`) alongside the user's
/// loop locals, so `poll()` can resume mid-iteration.
#[test]
fn for_loop_state_carries_iterator_field() {
    let mut hir = build_async_hir_for_loop_await(ForLoopAwaitShape {
        inclusive: false,
        range_iterable: true,
        simple_pat: true,
    });
    let mut diags: Vec<GlyimDiagnostic> = Vec::new();
    desugar_async(&mut hir, &mut diags);
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "desugar must succeed; got: {diags:?}"
    );
    // The generated state enum must carry a synthetic `__for`-prefixed
    // field on one of its variants.
    let mut found_iter_field = false;
    for item in hir.items.iter() {
        if let ItemKind::Enum(enum_item) = &item.kind {
            for variant in &enum_item.variants {
                if variant
                    .fields
                    .iter()
                    .any(|f| hir.interner.resolve(f.name).starts_with("__for"))
                {
                    found_iter_field = true;
                }
            }
        }
    }
    assert!(
        found_iter_field,
        "state machine must carry a synthetic __for* iterator field; items: {:?}",
        hir.items
            .iter()
            .map(|it| hir.interner.resolve(it.name).to_string())
            .collect::<Vec<_>>()
    );
}

// --- GAP-0006 `loop`-shape closure: `.await` inside an unbounded `loop` body ---

/// Builds `async fn loop_await(n: i32) -> i32 { let mut total = 0; loop {
/// total = dep(total).await; if total >= n { break total; } } }` — the
/// GAP-0006 `loop`-shape body: a single `.await` inside an unbounded `loop`
/// whose exit is a depth-0 `break v`, with a statically nameable future type
/// (`dep`).
fn build_async_hir_loop_await() -> CrateHir {
    let interner = Interner::new();
    let fn_name: Name = interner.intern("loop_await");
    let n_name: Name = interner.intern("n");
    let total_name: Name = interner.intern("total");
    let dep_name: Name = interner.intern("dep");

    let mut exprs: IndexVec<ExprId, Expr> = IndexVec::new();
    let mut pats: IndexVec<crate::PatId, crate::Pat> = IndexVec::new();

    let path = |n: Name, exprs: &mut IndexVec<ExprId, Expr>| -> ExprId {
        exprs.push(Expr::Path(Path {
            segments: vec![PathSegment {
                name: n,
                generic_args: None,
            }],
            kind: PathKind::Plain,
        }))
    };
    let i32_ty = TypeRef::Path(Path {
        segments: vec![PathSegment {
            name: interner.intern("i32"),
            generic_args: None,
        }],
        kind: PathKind::Plain,
    });

    let zero = exprs.push(Expr::Literal(Literal::Int(0, None)));
    let total_pat = pats.push(crate::Pat::Binding {
        name: total_name,
        mutability: glyim_core::primitives::Mutability::Mut,
        subpattern: None,
    });
    let let_total = exprs.push(Expr::Let {
        pat: total_pat,
        pat_span: Span::DUMMY,
        value: zero,
        ty: None,
    });

    let total_path = path(total_name, &mut exprs);
    let dep_path = path(dep_name, &mut exprs);
    let dep_call = exprs.push(Expr::Call {
        func: dep_path,
        args: vec![total_path],
    });
    let await_expr = exprs.push(Expr::Await { expr: dep_call });
    let total_path2 = path(total_name, &mut exprs);
    let assign_total = exprs.push(Expr::Assign {
        lhs: total_path2,
        rhs: await_expr,
    });

    let n_path = path(n_name, &mut exprs);
    let total_path3 = path(total_name, &mut exprs);
    let guard = exprs.push(Expr::Binary {
        op: glyim_core::primitives::BinOp::LtEq,
        lhs: n_path,
        rhs: total_path3,
    });
    let break_value = path(total_name, &mut exprs);
    let brk = exprs.push(Expr::Break {
        value: Some(break_value),
    });
    let if_branch = exprs.push(Expr::Block {
        stmts: vec![brk],
        tail: None,
    });
    let guard_if = exprs.push(Expr::If {
        cond: guard,
        then_branch: if_branch,
        else_branch: None,
    });
    let loop_body = exprs.push(Expr::Block {
        stmts: vec![assign_total, guard_if],
        tail: None,
    });

    let loop_expr = exprs.push(Expr::Loop { body: loop_body });
    let _ = loop_expr;

    let block = exprs.push(Expr::Block {
        stmts: vec![let_total, loop_expr],
        tail: None,
    });
    let _ = block;

    let body = Body {
        unsafe_blocks: rustc_hash::FxHashSet::default(),
        owner: LocalDefId::from_usize(0),
        exprs: exprs.clone(),
        pat_spans: {
            // T053-PATCHED [LSP-4]: tests build `pats` manually and don't
            // track spans; parallel array of DUMMY is fine for HIR tests.
            let mut s = IndexVec::new();
            for _ in 0..pats.len() {
                s.push(Span::DUMMY);
            }
            s
        },
        pats,
        params: Vec::new(),
        span: Span::DUMMY,
        expr_spans: {
            let mut s = IndexVec::new();
            for _ in 0..exprs.len() {
                s.push(Span::DUMMY);
            }
            s
        },
    };
    let body_id = BodyId::from_usize(0);

    let params = vec![Param {
        name: n_name,
        ty: Some(i32_ty.clone()),
        span: Span::DUMMY,
    }];
    let fn_item = FnItem {
        params,
        return_ty: Some(i32_ty.clone()),
        body: Some(body_id),
        is_unsafe: false,
        is_async: true,
        is_const: false,
        generic_params: Vec::new(),
        where_clauses: Vec::new(),
        abi: None,
        attrs: Vec::new(),
    };
    let item = Item {
        id: ItemId::from_usize(0),
        name: fn_name,
        kind: ItemKind::Fn(fn_item),
        visibility: Visibility::Inherited,
        span: Span::DUMMY,
    };

    let mut items: IndexVec<ItemId, Item> = IndexVec::new();
    items.push(item);
    let mut bodies: IndexVec<BodyId, Body> = IndexVec::new();
    bodies.push(body);
    let mut body_owners: IndexVec<BodyId, LocalDefId> = IndexVec::new();
    body_owners.push(LocalDefId::from_usize(0));

    CrateHir {
        items,
        bodies,
        body_owners,
        interner,
    }
}

/// GAP-0006 `loop`-shape closure: an `.await` inside an unbounded `loop`
/// body (exit via depth-0 `break v`) must desugar to the same resumable
/// `*State` coroutine machine the `while` and `for`-over-range shapes
/// produce — NOT be rejected with the async-v2 diagnostic. The desugar
/// normalizes `loop { .. }` into the `while true { .. }` shape the machine
/// already re-drives, so `poll()` suspends mid-iteration and resumes.
#[test]
fn loop_body_await_desugars_to_state_machine() {
    let mut hir = build_async_hir_loop_await();
    let mut diags: Vec<GlyimDiagnostic> = Vec::new();
    desugar_async(&mut hir, &mut diags);
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "loop-body-await should desugar cleanly; got diagnostics: {diags:?}"
    );
    let enums = enum_item_names(&hir);
    assert!(
        enums.iter().any(|n| n.contains("loop_await")),
        "loop-body-await must produce its coroutine state machine; enums: {enums:?}"
    );
}
