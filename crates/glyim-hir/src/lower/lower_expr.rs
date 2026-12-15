use crate::TypeRef;
use glyim_core::interner::{Interner, Name};
use glyim_core::path::PathKind;
use glyim_core::primitives::*;
// M3.3(a): `emit_diag` pushes the diagnostic and mints an
// `ErrorGuaranteed` token (plan §6 M3.3 / §5.2 CT-5). The HIR lowerer
// emits type errors when lowering struct literals with missing fields;
// binding the token proves at the type level that the error was
// reported, so the MIR lowerer consuming this HIR cannot silently treat
// the partially-lowered struct as well-formed.
use glyim_diag::{GlyimDiagnostic, emit_diag};
use glyim_syntax::{SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
use rustc_hash::FxHashMap;

/// Checks if a syntax node kind represents a pattern.
/// This is an exhaustive match to ensure new pattern kinds are added here explicitly.
pub(crate) fn is_pattern(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::PatIdent
            | SyntaxKind::PatWild
            | SyntaxKind::PatLit
            | SyntaxKind::PatRange
            | SyntaxKind::PatTuple
            | SyntaxKind::PatStruct
            | SyntaxKind::PatOr
            | SyntaxKind::PatSlice
    )
}

use crate::{
    Body, Expr, ExprId, GsxAttrHIR, GsxAttrValue, GsxChildHIR, GsxExpr, GsxTag, Literal, MatchArm,
    Pat, Path as HirPath, PathSegment, Span,
};

use super::{
    first_ident_text_with_depth, is_expr_node, is_pat_node, is_type_node, lower_item::lower_param,
    lower_pat::lower_pat, lower_type::lower_type_ref, node_span,
};

pub(crate) fn lower_block_to_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> ExprId {
    let mut stmts = Vec::new();
    let mut pending: Option<ExprId> = None;
    let mut last_has_semi = false;

    for child in node.children() {
        match child.kind() {
            SyntaxKind::ExprStmt => {
                let has_semi = child.children_with_tokens().any(|el| {
                    matches!(el, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Semicolon)
                });
                let mut chain_base: Option<ExprId> = None;
                for inner in child.children() {
                    if !is_expr_node(&inner)
                        && inner.kind() != SyntaxKind::Block
                        && inner.kind() != SyntaxKind::MacroCall
                    {
                        continue;
                    }
                    if (inner.kind() == SyntaxKind::FieldExpr
                        || inner.kind() == SyntaxKind::MethodCallExpr)
                        && let Some(base_id) = chain_base
                    {
                        if let Some(id) = lower_field_or_method_with_receiver(
                            &inner,
                            base_id,
                            interner,
                            body,
                            diags,
                            struct_field_map,
                        ) {
                            chain_base = Some(id);
                        }
                        continue;
                    }
                    let current = lower_expr(&inner, interner, body, diags, struct_field_map);
                    if let Some(id) = current {
                        if let Some(prev) = chain_base.take() {
                            stmts.push(prev);
                        } else if let Some(prev) = pending.take() {
                            stmts.push(prev);
                        }
                        chain_base = Some(id);
                    }
                }
                if let Some(base_id) = chain_base.take() {
                    pending = Some(base_id);
                    last_has_semi = has_semi;
                }
            }
            SyntaxKind::LetStmt => {
                let mut pat_node = None;
                let mut expr_node = None;
                let mut type_node: Option<SyntaxNode> = None;
                for inner in child.children() {
                    if is_expr_node(&inner) || inner.kind() == SyntaxKind::Block {
                        expr_node = Some(inner.clone());
                    } else if is_pattern(inner.kind()) {
                        pat_node = Some(inner);
                    } else if is_type_node(&inner) {
                        type_node = Some(inner);
                    }
                }
                let mut consumed = false;
                if let (Some(pat), None) = (&pat_node, &expr_node) {
                    // Deferred initialization: `let mut x: i32;` (no `= ..`).
                    // The binding must still be introduced — dropping the
                    // statement made every later assignment/use report a
                    // spurious `unresolved name`. `Expr::Let.value` is a
                    // required `ExprId`, so synthesize an `Expr::Err`
                    // placeholder; typeck's statement lowering recognizes
                    // it (see `check_stmt.rs`) as "no initializer" and
                    // emits THIR `Stmt::Let { init: None }`, which MIR
                    // lowering already handles by allocating the local
                    // without an initializing assignment. `Err` (rather
                    // than `Missing`) because typeck's `Err` arm mints no
                    // diagnostic — a deferred `let` is valid source, not
                    // an error.
                    if let Some(pat_id) =
                        lower_pat(pat, interner, &mut body.pats, &mut body.pat_spans, diags)
                    {
                        let placeholder = body.alloc_expr(Expr::Err, node_span(&child));
                        let ty = type_node.as_ref().and_then(|n| lower_type_ref(n, interner));
                        let let_expr = Expr::Let {
                            pat: pat_id,
                            pat_span: node_span(pat),
                            value: placeholder,
                            ty,
                        };
                        let let_id = body.alloc_expr(let_expr, node_span(&child));
                        if let Some(prev) = pending.take() {
                            stmts.push(prev);
                        }
                        stmts.push(let_id);
                        pending = None;
                        last_has_semi = true;
                    }
                    consumed = true;
                } else if let (Some(pat), Some(rhs)) = (pat_node, expr_node.clone())
                    && let Some(pat_id) =
                        lower_pat(&pat, interner, &mut body.pats, &mut body.pat_spans, diags)
                {
                    let rhs_expr_id = lower_expr(&rhs, interner, body, diags, struct_field_map);
                    if let Some(rhs_id) = rhs_expr_id {
                        let ty = type_node.as_ref().and_then(|n| lower_type_ref(n, interner));
                        let let_expr = Expr::Let {
                            pat: pat_id,
                            pat_span: node_span(&pat),
                            value: rhs_id,
                            ty,
                        };
                        let let_id = body.alloc_expr(let_expr, node_span(&child));
                        if let Some(prev) = pending.take() {
                            stmts.push(prev);
                        }
                        stmts.push(let_id);
                        pending = None;
                        last_has_semi = true;
                        consumed = true;
                    } else {
                        // The pattern lowered but the RHS did not. The old
                        // code fell through to the plain-statement fallback
                        // below, which re-lowered the same failing RHS and
                        // then silently discarded the entire `let`. Every
                        // later use of the bound name was then reported as a
                        // misleading `unresolved name` (this is the exact
                        // shape of the session-3 handoff bug: `let digit:
                        // i32 = (ch as i32) - (b'0' as i32);` was dropped
                        // because `b'0'` failed to reach `lower_literal`).
                        //
                        // Do not silently swallow: emit an internal
                        // diagnostic so any future leaf-lowering regression
                        // surfaces as a compiler-bug report at the `let`
                        // site, not as a phantom unresolved name further
                        // down the block.
                        diags.push(GlyimDiagnostic::internal_error(format!(
                            "failed to lower the RHS of a `let` binding; \
                             the binding introduced here will be missing \
                             from the HIR (span {:?}). This is a compiler \
                             bug: an expression the parser produced could \
                             not be lowered.",
                            node_span(&child)
                        )));
                        consumed = true;
                    }
                }
                if !consumed {
                    if let Some(rhs) = expr_node {
                        if let Some(prev) = pending.take() {
                            stmts.push(prev);
                        }
                        let lowered = lower_expr(&rhs, interner, body, diags, struct_field_map);
                        if lowered.is_none() {
                            diags.push(GlyimDiagnostic::internal_error(format!(
                                "failed to lower a statement's RHS expression; \
                                 the statement will be missing from the HIR \
                                 (span {:?})",
                                node_span(&child)
                            )));
                        }
                        pending = lowered;
                        last_has_semi = true;
                    }
                }
            }
            SyntaxKind::FnDef => {
                // LANG-SYN-NESTED-FN: a `fn` item inside a block is a
                // Rust-style item (no captures, no runtime value in the
                // enclosing body). Its body is lowered as a separate
                // `CrateHir` item by the full-tree `lower_nested_fns`
                // scan in `lower/mod.rs` (which registers it under a
                // mangled name encoding the enclosing body), so here it
                // is simply accepted as a (no-op) block child rather
                // than tripping the unrecognized-child diagnostic.
                continue;
            }
            SyntaxKind::ExternBlock => {
                // `extern "C" { ... }` foreign-declaration blocks are
                // type-checked as foreign items but produce NO runtime value.
                // They may legitimately appear as statements inside a block
                // (e.g. FFI function declarations nested in a function body),
                // so they must be accepted as a (no-op) block child rather
                // than tripping the `unrecognized child kind` unreachable.
                continue;
            }
            other => {
                // HIR-16: parser error-recovery can leave an unrecognized
                // (often `Error`) node in a block. Emit a diagnostic and skip
                // it rather than ICE-ing the whole compilation.
                diags.push(GlyimDiagnostic::internal_error(format!(
                    "unrecognized block child kind {other:?}; node skipped"
                )));
                continue;
            }
        }
    }

    let tail = if last_has_semi {
        if let Some(last) = pending.take() {
            stmts.push(last);
        }
        None
    } else {
        pending.take()
    };

    let expr = Expr::Block { stmts, tail };
    let expr_id = body.alloc_expr(expr, node_span(node));

    // §3.5.30 piece (1b): `unsafe { ... }` — parser emits KwUnsafe as a
    // sibling token of an ordinary Block node (confirmed via
    // --emit=syntax).
    {
        let mut prev = node.prev_sibling_or_token();
        while let Some(el) = prev {
            match el {
                glyim_syntax::SyntaxElement::Token(t) => {
                    if t.kind() == SyntaxKind::KwUnsafe {
                        body.unsafe_blocks.insert(expr_id);
                        break;
                    }
                    if !t.kind().is_trivia() {
                        break;
                    }
                    prev = t.prev_sibling_or_token();
                }
                glyim_syntax::SyntaxElement::Node(_) => break,
            }
        }
    }

    expr_id
}

/// Convert a pattern into an expression (for LHS of assignment). Kept for the
/// planned assignment-desugaring tier; not yet wired into lowering.
fn lower_field_or_method_with_receiver(
    node: &SyntaxNode,
    receiver_id: ExprId,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let mut found_dot = false;
    let mut name = None;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(ref t) if t.kind() == SyntaxKind::Dot => {
                found_dot = true;
            }
            glyim_syntax::SyntaxElement::Token(ref t)
                if found_dot && t.kind() == SyntaxKind::Ident =>
            {
                name = Some(interner.intern(t.text()));
                break;
            }
            // Tuple field access: `.0`, `.1`, etc. An integer after a
            // dot is always a tuple index, never a method name.
            glyim_syntax::SyntaxElement::Token(ref t)
                if found_dot && t.kind() == SyntaxKind::IntLit =>
            {
                let field = interner.intern(t.text());
                let expr = Expr::Field {
                    receiver: receiver_id,
                    field,
                };
                let eid = body.alloc_expr(expr, node_span(node));
                return Some(eid);
            }
            _ => {}
        }
    }
    let name = name?;
    let is_method = node.children_with_tokens().any(
        |el| matches!(el, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::LParen),
    );
    if is_method {
        let mut arg_ids = Vec::new();
        for child in node.children() {
            if (is_expr_node(&child) || child.kind() == SyntaxKind::Block)
                && let Some(id) = lower_expr(&child, interner, body, diags, struct_field_map)
            {
                arg_ids.push(id);
            }
        }
        let expr = Expr::MethodCall {
            receiver: receiver_id,
            method: name,
            args: arg_ids,
            generic_args: None,
        };
        let eid = body.alloc_expr(expr, node_span(node));
        Some(eid)
    } else {
        let expr = Expr::Field {
            receiver: receiver_id,
            field: name,
        };
        let eid = body.alloc_expr(expr, node_span(node));
        Some(eid)
    }
}

pub(crate) fn lower_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    match node.kind() {
        SyntaxKind::Block => Some(lower_block_to_expr(
            node,
            interner,
            body,
            diags,
            struct_field_map,
        )),
        SyntaxKind::BinaryExpr => lower_binary_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::IfExpr => lower_if_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::PathExpr => lower_path_expr(node, interner, body),
        SyntaxKind::LitExpr => lower_lit_expr(node, interner, body, diags),
        SyntaxKind::CallExpr => lower_call_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::MethodCallExpr => {
            lower_method_call_expr(node, interner, body, diags, struct_field_map)
        }
        SyntaxKind::UnaryExpr => lower_unary_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::RefExpr => lower_ref_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::MatchExpr => lower_match_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::WhileExpr => lower_while_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::LoopExpr => lower_loop_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::ForExpr => lower_for_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::AssignExpr => lower_assign_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::BreakExpr => lower_break_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::ContinueExpr => {
            let expr = Expr::Continue;
            let eid = body.alloc_expr(expr, node_span(node));
            Some(eid)
        }
        SyntaxKind::TryExpr => {
            // `expr?` — lower the operand; the `?` is represented by the
            // `Expr::Try` wrapper. The parser produces a `TryExpr` node whose
            // single child is the operand expression.
            let operand = node
                .children()
                .find(is_expr_node)
                .and_then(|c| lower_expr(&c, interner, body, diags, struct_field_map));
            let operand = match operand {
                Some(e) => e,
                None => body.alloc_expr(Expr::Missing, node_span(node)),
            };
            let eid = body.alloc_expr(Expr::Try { expr: operand }, node_span(node));
            Some(eid)
        }
        SyntaxKind::CastExpr => lower_cast_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::FieldExpr => lower_field_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::IndexExpr => lower_index_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::ArrayExpr => lower_array_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::TupleExpr => lower_tuple_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::RangeExpr => lower_range_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::ReturnExpr => lower_return_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::ClosureExpr => {
            lower_closure_expr(node, interner, body, diags, struct_field_map)
        }
        SyntaxKind::StructExpr => lower_struct_expr(node, interner, body, diags, struct_field_map),
        SyntaxKind::GsxElement | SyntaxKind::GsxSelfClosing | SyntaxKind::GsxFragment => {
            lower_gsx_expr(node, interner, body, diags, struct_field_map)
        }
        SyntaxKind::AwaitExpr => {
            // `.await`: lower the single operand child into `Expr::Await`.
            // The async desugaring pass (`lower_async`) later rewrites the
            // surrounding `async fn` body (and these await sites) into a poll
            // loop over the `Future` trait.
            let operand = node
                .children()
                .find(is_expr_node)
                .and_then(|c| lower_expr(&c, interner, body, diags, struct_field_map));
            let operand = match operand {
                Some(e) => e,
                None => body.alloc_expr(Expr::Missing, node_span(node)),
            };
            let expr = Expr::Await { expr: operand };
            let eid = body.alloc_expr(expr, node_span(node));
            Some(eid)
        }
        // A bare `Path` node (e.g. an identifier inside a macro token tree that
        // the parser didn't wrap in `PathExpr`) is a variable/name reference.
        // Token-tree contents may be `UsePath` nodes (the inner node of a path),
        // which `lower_path_expr` also handles.
        SyntaxKind::UsePath => lower_path_expr(node, interner, body),
        // Phase 8.2 (unstub-5): a macro call (`println!(...)`, `vec![...)`, ...)
        // lowered so its *argument expressions* become real HIR nodes. This makes
        // variables used only inside a macro argument visible to consumers that
        // walk the HIR — most importantly the LSP reference graph (rename/find-
        // references), which previously lost them because the `_ =>` arm dropped
        // the whole `MacroCall`. The macro name is carried as the call's `func`
        // path so the call site is represented; typeck/codegen for builtin macros
        // is handled by the macro-expansion pass that runs before lowering in the
        // full pipeline. See docs/plans/v0.1.0/unstub-5/KNOWN_GAPS.md §8.2.
        SyntaxKind::MacroCall => {
            lower_macro_call_expr(node, interner, body, diags, struct_field_map)
        }
        _ => {
            diags.push(GlyimDiagnostic::internal_error(format!(
                "Unhandled expression kind: {:?}",
                node.kind()
            )));
            None
        }
    }
}

fn lower_closure_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let mut params = Vec::new();
    let mut param_tys: Vec<Option<TypeRef>> = Vec::new();
    let mut body_expr = None;
    // T049-PATCHED [HIRX-3]: `KwMove` is a *token* kind, not a node
    // kind, so the previous `node.children()` loop never saw it and
    // `is_move` was always `false`. Every `move |..| ..` therefore
    // lowered with `is_move = false`, and typeck captured by reference
    // instead of by value. Detect the modifier through
    // `children_with_tokens`, which yields both nodes and tokens.
    let is_move = node.children_with_tokens().any(|el| {
        matches!(
            &el,
            glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwMove
        )
    });
    for child in node.children() {
        match child.kind() {
            SyntaxKind::ParamList => {
                for param_node in child.children().filter(|c| c.kind() == SyntaxKind::Param) {
                    let (param, pat_id) =
                        lower_param(&param_node, interner, &mut body.pats, &mut body.pat_spans);
                    params.push(pat_id);
                    param_tys.push(param.ty);
                }
            }
            _ if (is_expr_node(&child) || child.kind() == SyntaxKind::Block)
                && body_expr.is_none() =>
            {
                body_expr = lower_expr(&child, interner, body, diags, struct_field_map);
            }
            _ => {}
        }
    }
    let body_id = body_expr.unwrap_or_else(|| body.alloc_missing(node_span(node)));
    let expr = Expr::Closure {
        params,
        param_tys,
        body: body_id,
        is_move,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn path_as_name(node: &SyntaxNode, interner: &mut Interner) -> Option<Name> {
    let mut segments = Vec::new();
    for el in node.children_with_tokens() {
        if let glyim_syntax::SyntaxElement::Token(t) = el {
            if t.kind() == SyntaxKind::Ident {
                segments.push(interner.intern(t.text()));
            }
        } else if let glyim_syntax::SyntaxElement::Node(n) = el
            && n.kind() == SyntaxKind::UsePath
        {
            for t in n.children_with_tokens() {
                if let glyim_syntax::SyntaxElement::Token(tt) = t
                    && tt.kind() == SyntaxKind::Ident
                {
                    segments.push(interner.intern(tt.text()));
                }
            }
        }
    }
    if segments.len() == 1 {
        Some(segments[0])
    } else {
        None
    }
}
fn lower_struct_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let mut path = None;
    let mut fields = Vec::new();
    let mut spread = None;

    // First, find the path (struct name). Build the `HirPath` directly rather
    // than allocating a stray `Expr::Path`, so the struct name is not
    // independently type-checked as a value path (it is a *type*, resolved via
    // `resolve_path_type` inside the struct literal). Mirrors the segment
    // extraction in `lower_path_expr` but does not allocate an orphan expr.
    for child in node.children() {
        if (child.kind() == SyntaxKind::PathExpr || child.kind() == SyntaxKind::UsePath)
            && path.is_none()
        {
            // Same segment + turbofish logic as `lower_path_expr`: generic
            // args belong to the *preceding* segment (the parser emits the
            // type-arg nodes as siblings of the `Ident` token). The previous
            // version built every segment with `generic_args: None`, so the
            // turbofish on a struct literal (`V::<i32> { .. }`) was silently
            // dropped and the struct type's parameter stayed a fresh
            // inference var (`Adt1<<error>>` after codegen's concretization
            // failed).
            let mut segments = Vec::new();
            let mut pending_args: Vec<TypeRef> = Vec::new();
            let flush_pending = |segments: &mut Vec<PathSegment>,
                                 pending_args: &mut Vec<TypeRef>| {
                if !pending_args.is_empty()
                    && let Some(last) = segments.last_mut()
                {
                    last.generic_args = Some(std::mem::take(pending_args));
                }
            };
            for el in child.children_with_tokens() {
                match el {
                    glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Ident => {
                        flush_pending(&mut segments, &mut pending_args);
                        segments.push(PathSegment {
                            name: interner.intern(t.text()),
                            generic_args: None,
                        });
                    }
                    glyim_syntax::SyntaxElement::Node(n) if n.kind() == SyntaxKind::UsePath => {
                        for t in n.children_with_tokens() {
                            match t {
                                glyim_syntax::SyntaxElement::Token(tt)
                                    if tt.kind() == SyntaxKind::Ident =>
                                {
                                    flush_pending(&mut segments, &mut pending_args);
                                    segments.push(PathSegment {
                                        name: interner.intern(tt.text()),
                                        generic_args: None,
                                    });
                                }
                                glyim_syntax::SyntaxElement::Node(nt)
                                    if super::is_type_node(&nt) =>
                                {
                                    if let Some(ty) =
                                        super::lower_type::lower_type_ref(&nt, interner)
                                    {
                                        pending_args.push(ty);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    glyim_syntax::SyntaxElement::Node(n) if super::is_type_node(&n) => {
                        if let Some(ty) = super::lower_type::lower_type_ref(&n, interner) {
                            pending_args.push(ty);
                        }
                    }
                    _ => {}
                }
            }
            flush_pending(&mut segments, &mut pending_args);
            if !segments.is_empty() {
                path = Some(HirPath {
                    segments,
                    kind: PathKind::Plain,
                });
            }
        }
    }

    // Helper to collect fields from a list of sibling elements (nodes and
    // tokens). It must scan tokens too, because the `..base` spread syntax
    // produces a `DotDot` *token* directly under the StructExpr, not a node.
    fn collect_from_siblings(
        siblings: &[SyntaxElement],
        interner: &mut Interner,
        body: &mut Body,
        diags: &mut Vec<GlyimDiagnostic>,
        struct_field_map: &FxHashMap<Name, Vec<Name>>,
        fields: &mut Vec<(Name, ExprId)>,
        spread: &mut Option<ExprId>,
        skip_name: Option<Name>,
    ) {
        let mut i = 0;
        while i < siblings.len() {
            let element = &siblings[i];
            match element {
                SyntaxElement::Token(t) => {
                    if t.kind() == SyntaxKind::DotDot {
                        // `..base`: the following element (a PathExpr node) is the
                        // spread expression.
                        if i + 1 < siblings.len()
                            && let SyntaxElement::Node(next) = &siblings[i + 1]
                            && let Some(expr_id) =
                                lower_expr(next, interner, body, diags, struct_field_map)
                        {
                            *spread = Some(expr_id);
                            i += 2;
                            continue;
                        }
                    }
                    i += 1;
                }
                SyntaxElement::Node(node) => {
                    match node.kind() {
                        SyntaxKind::StructField => {
                            // Extract field name. Explicit fields have a direct
                            // `Ident` child (`y: expr`); shorthand fields wrap the
                            // name in `PathExpr -> UsePath -> Ident` (`x`), so a
                            // depth-aware scan is required.
                            let field_name = first_ident_text_with_depth(node).unwrap_or_default();
                            let name = interner.intern(&field_name);
                            // Check if the field has an expression inside it.
                            // Macro calls (`format!(..)`) are valid field values
                            // but `MacroCall` is not in `is_expr_node`, so include
                            // it explicitly here (it lowers via `lower_macro_call_expr`).
                            let expr_inside = node
                                .children()
                                .find(|c| is_expr_node(c) || c.kind() == SyntaxKind::MacroCall);
                            if let Some(expr_id) = expr_inside.as_ref().and_then(|n| {
                                lower_expr(n, interner, body, diags, struct_field_map)
                            }) {
                                fields.push((name, expr_id));
                                i += 1;
                                continue;
                            }
                            // Otherwise, assume the next sibling is the expression
                            if i + 1 < siblings.len()
                                && let SyntaxElement::Node(next) = &siblings[i + 1]
                                && let Some(expr_id) =
                                    lower_expr(next, interner, body, diags, struct_field_map)
                            {
                                fields.push((name, expr_id));
                                i += 2;
                                continue;
                            }
                            i += 1;
                        }
                        SyntaxKind::PathExpr => {
                            // Shorthand field: single identifier. Skip the
                            // struct-name itself (it is a *type*, not a field,
                            // and must not be lowered as a value path).
                            if let Some(name) = path_as_name(node, interner) {
                                if Some(name) != skip_name {
                                    if let Some(expr_id) =
                                        lower_expr(node, interner, body, diags, struct_field_map)
                                    {
                                        fields.push((name, expr_id));
                                    }
                                }
                            }
                            i += 1;
                        }
                        _ => {
                            i += 1;
                        }
                    }
                }
            }
        }
    }

    // Recursively collect all field nodes, but also gather sibling lists for fallback
    fn collect_fields(
        n: &SyntaxNode,
        interner: &mut Interner,
        body: &mut Body,
        diags: &mut Vec<GlyimDiagnostic>,
        struct_field_map: &FxHashMap<Name, Vec<Name>>,
        fields: &mut Vec<(Name, ExprId)>,
        spread: &mut Option<ExprId>,
        skip_name: Option<Name>,
    ) {
        match n.kind() {
            SyntaxKind::StructExpr => {
                // Sibling-based collection handles this struct's *own* fields
                // (including the `..base` spread token). The previous
                // "also recurse into children for safety" loop was harmful:
                // when a field's value is itself a struct literal (e.g.
                // `Mutex { inner: UnsafeCell::new(MutexInner { locked: ... }) }`),
                // descending into the child `StructExpr` collected the *nested*
                // struct's fields into this struct's field list — producing
                // `no field MutexInner on struct Mutex` / `no field locked on
                // struct Mutex` diagnostics, because the outer struct was
                // handed `inner, MutexInner, locked, _padding, _marker` as its
                // field set.
                let elements: Vec<SyntaxElement> = n.children_with_tokens().collect();
                collect_from_siblings(
                    &elements,
                    interner,
                    body,
                    diags,
                    struct_field_map,
                    fields,
                    spread,
                    skip_name,
                );
            }
            _ => {
                // For other nodes, just recurse
                for child in n.children() {
                    collect_fields(
                        &child,
                        interner,
                        body,
                        diags,
                        struct_field_map,
                        fields,
                        spread,
                        skip_name,
                    );
                }
            }
        }
    }

    collect_fields(
        node,
        interner,
        body,
        diags,
        struct_field_map,
        &mut fields,
        &mut spread,
        path.as_ref().and_then(super::super::Path::as_name),
    );

    // Remove any field that matches the struct name (shorthand for the struct itself)
    let path_struct = path.unwrap_or_else(|| HirPath {
        segments: vec![],
        kind: PathKind::Plain,
    });
    let struct_name = path_struct.as_name();
    if let Some(struct_name_val) = struct_name {
        fields.retain(|(name, _)| *name != struct_name_val);
    }

    let ordered_fields = if let Some(name) = struct_name {
        if let Some(def_order) = struct_field_map.get(&name) {
            let mut ordered = Vec::new();
            for field_name in def_order {
                if let Some(pos) = fields.iter().position(|(f, _)| f == field_name) {
                    ordered.push(fields[pos]);
                }
            }
            for field in &fields {
                if !def_order.contains(&field.0) {
                    ordered.push(*field);
                }
            }
            ordered
        } else {
            fields
        }
    } else {
        fields
    };

    // §3.4: a struct literal that omits a field *and* has no `..base` spread is
    // a hard error (it would otherwise generate reads of uninitialized memory).
    // List *every* missing field at once rather than just the first.
    if spread.is_none()
        && let Some(name) = struct_name
        && let Some(def_order) = struct_field_map.get(&name)
    {
        let provided: rustc_hash::FxHashSet<Name> =
            ordered_fields.iter().map(|(f, _)| *f).collect();
        let missing: Vec<&Name> = def_order
            .iter()
            .filter(|declared| !provided.contains(declared))
            .collect();
        if !missing.is_empty() {
            let missing_names: Vec<String> = missing
                .iter()
                .map(|n| interner.resolve(**n).to_string())
                .collect();
            let span = node_span(node);
            let resolved = struct_name
                .map_or_else(|| "<none>".to_string(), |n| interner.resolve(n).to_string());
            // M3.3(a): the `ErrorGuaranteed` token proves a struct-literal
            // type error was emitted; the partially-lowered struct flows
            // on but the token is the proof the user has been told. The
            // MIR lowerer will consult this proof when M3.4 lands.
            let _guaranteed = emit_diag(
                diags,
                GlyimDiagnostic::type_error(
                    span,
                    format!(
                        "missing field(s) in struct literal `{}`: {}",
                        resolved,
                        missing_names.join(", ")
                    ),
                ),
            );
            let _ = _guaranteed;
        }
    }

    let expr = Expr::Struct {
        path: path_struct,
        fields: ordered_fields,
        spread,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_binary_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let op_token = node
        .children_with_tokens()
        .filter_map(rowan::NodeOrToken::into_token)
        .find(|t| !t.kind().is_trivia() && is_bin_op_kind(t.kind()));
    if let Some(op_token) = op_token {
        let lhs_node = node
            .children_with_tokens()
            .take_while(|el| match el {
                glyim_syntax::SyntaxElement::Token(t) => t != &op_token,
                _ => true,
            })
            .filter_map(|el| el.as_node().cloned())
            .last()
            .filter(|n| is_expr_node(n) || n.kind() == SyntaxKind::Block);
        let rhs_node = node
            .children_with_tokens()
            .skip_while(|el| match el {
                glyim_syntax::SyntaxElement::Token(t) => t != &op_token,
                _ => true,
            })
            .skip(1)
            .find_map(|el| el.as_node().cloned())
            .filter(|n| is_expr_node(n) || n.kind() == SyntaxKind::Block);
        if let (Some(lhs), Some(rhs)) = (lhs_node, rhs_node) {
            let lhs_id = lower_expr(&lhs, interner, body, diags, struct_field_map)?;
            let rhs_id = lower_expr(&rhs, interner, body, diags, struct_field_map)?;
            // HIR-16: an unrecognized operator token is reported, not panicked.
            let Some(op) = lower_bin_op_token(&op_token) else {
                diags.push(GlyimDiagnostic::internal_error(format!(
                    "unrecognized binary operator token {:?}; expression skipped",
                    op_token.text()
                )));
                return None;
            };
            let expr = Expr::Binary {
                op,
                lhs: lhs_id,
                rhs: rhs_id,
            };
            let eid = body.alloc_expr(expr, node_span(node));
            return Some(eid);
        }
    }
    let expr_children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)
        .collect();
    if expr_children.len() < 2 {
        return None;
    }
    let lhs_id = lower_expr(&expr_children[0], interner, body, diags, struct_field_map)?;
    let rhs_id = lower_expr(&expr_children[1], interner, body, diags, struct_field_map)?;
    // HIR-16: no operator token at all — report and skip rather than
    // silently synthesizing an `Add` (which mis-typed the expression).
    diags.push(GlyimDiagnostic::internal_error(
        "Unrecognized binary operator token; expression skipped",
    ));
    let _ = (lhs_id, rhs_id);
    None
}

/// Whether a syntax token kind is a binary-operator token. Restricting the
/// operator search to these kinds (rather than "first non-Ident token") is
/// essential: operand paths like `self.current` begin with `KwSelf`, which is
/// NOT `Ident`, so the naive filter would mis-detect `self` as the operator
/// and drop the whole expression.
fn is_bin_op_kind(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::Plus
            | SyntaxKind::Minus
            | SyntaxKind::Star
            | SyntaxKind::Slash
            | SyntaxKind::Percent
            | SyntaxKind::Eq
            | SyntaxKind::EqEq
            | SyntaxKind::BangEq
            | SyntaxKind::Lt
            | SyntaxKind::Gt
            | SyntaxKind::LtEq
            | SyntaxKind::GtEq
            | SyntaxKind::And
            | SyntaxKind::Or
            | SyntaxKind::AndAnd
            | SyntaxKind::OrOr
            | SyntaxKind::Caret
            | SyntaxKind::Shl
            | SyntaxKind::Shr
    )
}

fn lower_bin_op_token(token: &SyntaxToken) -> Option<BinOp> {
    Some(match token.text() {
        "+" => BinOp::Add,
        "-" => BinOp::Sub,
        "*" => BinOp::Mul,
        "/" => BinOp::Div,
        "%" => BinOp::Rem,
        "==" => BinOp::Eq,
        "!=" => BinOp::Ne,
        "<" => BinOp::Lt,
        ">" => BinOp::Gt,
        "<=" => BinOp::LtEq,
        ">=" => BinOp::GtEq,
        "&&" => BinOp::And,
        "||" => BinOp::Or,

        "&" => BinOp::BitAnd,
        "|" => BinOp::BitOr,
        "^" => BinOp::BitXor,
        "<<" => BinOp::Shl,
        ">>" => BinOp::Shr,
        // HIR-16: an operator token the lowering does not recognize is a
        // parser/lowering mismatch, not a user error. Return `None` so the
        // caller can emit a diagnostic instead of panicking.
        _ => return None,
    })
}

fn lower_if_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    // IF-LET: `if let PAT = RHS { THEN } else { ELSE }` is desugared into
    //     match RHS { PAT => THEN, _ => ELSE }
    // (or `_ => ()` when there is no else). This mirrors `lower_while_expr`'s
    // `while let` handling above — the Match arm's pattern-lowering binds
    // the pattern's variables into the arm's scope, so `x` in
    // `if let Some(x) = .. { x }` resolves correctly. The wildcard arm uses
    // `Pat::Wild` (NOT `Pat::Binding { name: "_" }`): a real binding would
    // allocate a fresh local for `_` whose liveness bitset insert went past
    // the capacity computed from the *user-declared* locals — the
    // `insert at index N exceeds fixedbitset size N` ICE.
    let has_let = node.children_with_tokens().any(
        |el| matches!(&el, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwLet),
    );

    if has_let {
        let mut pat_node: Option<SyntaxNode> = None;
        let mut rhs_node: Option<SyntaxNode> = None;
        let mut then_node: Option<SyntaxNode> = None;
        let mut else_node: Option<SyntaxNode> = None;
        let mut after_eq = false;
        let mut after_else = false;
        for el in node.children_with_tokens() {
            match el {
                glyim_syntax::SyntaxElement::Token(t) => {
                    if t.kind() == SyntaxKind::Eq {
                        after_eq = true;
                    } else if t.kind() == SyntaxKind::KwElse {
                        after_else = true;
                    }
                }
                glyim_syntax::SyntaxElement::Node(n) => {
                    if after_else {
                        // The else branch is either a Block or an IfExpr
                        // (an `else if`).
                        if matches!(n.kind(), SyntaxKind::Block | SyntaxKind::IfExpr) {
                            else_node = Some(n.clone());
                        }
                    } else if n.kind() == SyntaxKind::Block {
                        if after_eq && rhs_node.is_some() {
                            then_node = Some(n.clone());
                        }
                    } else if is_pat_node(&n) && pat_node.is_none() {
                        pat_node = Some(n.clone());
                    } else if is_expr_node(&n) && after_eq && rhs_node.is_none() {
                        rhs_node = Some(n.clone());
                    }
                }
            }
        }

        let (pat_node, rhs_node, then_node) = match (pat_node, rhs_node, then_node) {
            (Some(p), Some(r), Some(t)) => (p, r, t),
            _ => return None,
        };

        let rhs_id = lower_expr(&rhs_node, interner, body, diags, struct_field_map)?;
        let pat_id = super::lower_pat::lower_pat(
            &pat_node,
            interner,
            &mut body.pats,
            &mut body.pat_spans,
            diags,
        )?;
        let then_id = lower_expr(&then_node, interner, body, diags, struct_field_map)?;

        // Else branch: user-supplied `else { .. }` / `else if ..`, else `()`.
        let else_expr_id = match else_node {
            Some(e) => lower_expr(&e, interner, body, diags, struct_field_map)?,
            None => body.alloc_expr(Expr::Tuple(Vec::new()), node_span(node)),
        };

        // Wildcard arm — `Pat::Wild`, not a binding. A binding would
        // allocate a local whose liveness bitset index exceeds the
        // capacity derived from `body.locals.len()` (the MIR builder
        // reserves MIR locals from user bindings only).
        let wild_pat = body.pats.push(Pat::Wild);
        body.pat_spans.push(node_span(node));

        let arm_then = MatchArm {
            pat: pat_id,
            guard: None,
            body: then_id,
        };
        let arm_else = MatchArm {
            pat: wild_pat,
            guard: None,
            body: else_expr_id,
        };

        let expr = Expr::Match {
            scrutinee: rhs_id,
            arms: vec![arm_then, arm_else],
        };
        let eid = body.alloc_expr(expr, node_span(node));
        return Some(eid);
    }

    // Plain `if COND { BODY } [else { .. }]`.
    let mut children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)
        .collect();
    if children.len() < 2 {
        return None;
    }
    let cond = children.remove(0);
    let then_branch = children.remove(0);
    let else_branch = children.pop();
    let cond_id = lower_expr(&cond, interner, body, diags, struct_field_map)?;
    let then_id = lower_expr(&then_branch, interner, body, diags, struct_field_map)?;
    let else_id = else_branch.and_then(|e| lower_expr(&e, interner, body, diags, struct_field_map));
    let expr = Expr::If {
        cond: cond_id,
        then_branch: then_id,
        else_branch: else_id,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_path_expr(node: &SyntaxNode, interner: &mut Interner, body: &mut Body) -> Option<ExprId> {
    // NOTE: generic args always belong to the *preceding* path segment in this
    // grammar (no per-segment turbofish like `Foo::<T>::Bar::<U>`). The type
    // nodes emitted by `parse_type_arg_list` are siblings of the `Ident`
    // tokens, so when we encounter a type node we attach the collected args to
    // the segment pushed just before it (this is what makes `Vec::<i32>::new`
    // put `<i32>` on `Vec`, not on `new`).
    let mut segments = Vec::new();
    let mut pending_args: Vec<TypeRef> = Vec::new();

    let flush_pending = |segments: &mut Vec<PathSegment>, pending_args: &mut Vec<TypeRef>| {
        if !pending_args.is_empty() {
            if let Some(last) = segments.last_mut() {
                last.generic_args = Some(std::mem::take(pending_args));
            }
        }
    };

    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(t)
                if t.kind() == SyntaxKind::Ident
                    || t.kind() == SyntaxKind::KwSelf
                    || t.kind() == SyntaxKind::KwSuper
                    || t.kind() == SyntaxKind::KwCrate =>
            {
                flush_pending(&mut segments, &mut pending_args);
                segments.push(PathSegment {
                    name: interner.intern(t.text()),
                    generic_args: None,
                });
            }
            glyim_syntax::SyntaxElement::Node(n) if n.kind() == SyntaxKind::UsePath => {
                for t in n.children_with_tokens() {
                    match t {
                        glyim_syntax::SyntaxElement::Token(tt)
                            if tt.kind() == SyntaxKind::Ident
                                || tt.kind() == SyntaxKind::KwSelf
                                || tt.kind() == SyntaxKind::KwSuper
                                || tt.kind() == SyntaxKind::KwCrate =>
                        {
                            flush_pending(&mut segments, &mut pending_args);
                            segments.push(PathSegment {
                                name: interner.intern(tt.text()),
                                generic_args: None,
                            });
                        }
                        // Turbofish type args nested *inside* the `UsePath`
                        // node (`f::<i32>`, `Vec::<T>::new`). The parser
                        // places the `PathType` node as a sibling of the
                        // `Ident` token *within* the `UsePath`, so the outer
                        // `is_type_node` branch below never sees it; without
                        // this arm the args were silently dropped and the
                        // path reached typeck with `generic_args: None`
                        // (`f::<i32>(x)` monomorphized as `f` with no
                        // substitution).
                        glyim_syntax::SyntaxElement::Node(nt) if super::is_type_node(&nt) => {
                            if let Some(ty) = super::lower_type::lower_type_ref(&nt, interner) {
                                pending_args.push(ty);
                            }
                        }
                        _ => {}
                    }
                }
            }
            // Turbofish type args are lowered with the same lower_type_ref used
            // by ordinary type positions, so `Vec::<i32>` and `Vec<i32>`
            // produce identical TypeRef::Path shapes.
            glyim_syntax::SyntaxElement::Node(n) if super::is_type_node(&n) => {
                if let Some(ty) = super::lower_type::lower_type_ref(&n, interner) {
                    pending_args.push(ty);
                }
            }
            _ => {}
        }
    }
    // Flush any trailing args (e.g. `Vec<i32>` with no further segment).
    flush_pending(&mut segments, &mut pending_args);
    if segments.is_empty() {
        return None;
    }
    let path = HirPath {
        segments,
        kind: PathKind::Plain,
    };
    let expr = Expr::Path(path);
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_lit_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
) -> Option<ExprId> {
    let lit_token = node
        .children_with_tokens()
        .filter_map(rowan::NodeOrToken::into_token)
        .find(|t| {
            t.kind().is_literal()
                || t.kind() == SyntaxKind::KwTrue
                || t.kind() == SyntaxKind::KwFalse
        })?;
    let lit = lower_literal_with_diags(&lit_token, interner, diags);
    let expr = Expr::Literal(lit);
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

pub(crate) fn lower_literal(token: &SyntaxToken, interner: &mut Interner) -> Literal {
    // No diagnostic sink available: discard overflow reports.
    let mut sink = Vec::new();
    lower_literal_with_diags(token, interner, &mut sink)
}

/// HIR-15: like [`lower_literal`], but reports literals that do not fit the
/// integer range instead of silently lowering them to `0`.
pub(crate) fn lower_literal_with_diags(
    token: &SyntaxToken,
    interner: &mut Interner,
    diags: &mut Vec<GlyimDiagnostic>,
) -> Literal {
    let text = token.text().to_string();
    match token.kind() {
        SyntaxKind::IntLit => {
            let (num_str, suffix) = split_int_literal(&text);
            let span = token_span(token);
            // `u128`-suffixed literals may exceed `i128::MAX`; they must go
            // through the unsigned parser or they would be rejected (and
            // lowered to 0) by the signed one.
            if suffix.as_deref() == Some("u128") {
                return match parse_u128_with_prefix(&num_str) {
                    Some(v) => Literal::Uint(v, Some(UintTy::U128)),
                    None => {
                        diags.push(GlyimDiagnostic::type_error(
                            span,
                            format!("integer literal is too large: `{text}`"),
                        ));
                        Literal::Uint(0, Some(UintTy::U128))
                    }
                };
            }
            let parsed = parse_int_with_prefix(&num_str);
            if let Some(suffix) = suffix {
                match suffix.as_str() {
                    "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32"
                    | "u64" | "usize" => {
                        let (value, _) = match parsed {
                            Some(pair) => pair,
                            None => {
                                diags.push(GlyimDiagnostic::type_error(
                                    span,
                                    format!("integer literal is too large: `{text}`"),
                                ));
                                (0, false)
                            }
                        };
                        return match suffix.as_str() {
                            "i8" => Literal::Int(value, Some(IntTy::I8)),
                            "i16" => Literal::Int(value, Some(IntTy::I16)),
                            "i32" => Literal::Int(value, Some(IntTy::I32)),
                            "i64" => Literal::Int(value, Some(IntTy::I64)),
                            "i128" => Literal::Int(value, Some(IntTy::I128)),
                            "isize" => Literal::Int(value, Some(IntTy::Isize)),
                            "u8" => Literal::Uint(value as u128, Some(UintTy::U8)),
                            "u16" => Literal::Uint(value as u128, Some(UintTy::U16)),
                            "u32" => Literal::Uint(value as u128, Some(UintTy::U32)),
                            "u64" => Literal::Uint(value as u128, Some(UintTy::U64)),
                            _ => Literal::Uint(value as u128, Some(UintTy::Usize)),
                        };
                    }
                    _ => {
                        // HIR-15 policy: a malformed literal must surface as a
                        // user-facing diagnostic, not as a `tracing::warn`
                        // with a silent fallback value.
                        diags.push(GlyimDiagnostic::type_error(
                            span,
                            format!("unknown integer suffix `{suffix}`: `{text}`"),
                        ));
                        return Literal::Int(parsed.map_or(0, |(v, _)| v), None);
                    }
                }
            }
            match parsed {
                Some((value, is_unsigned)) => {
                    if is_unsigned {
                        Literal::Uint(value as u128, None)
                    } else {
                        Literal::Int(value, None)
                    }
                }
                None => match parse_u128_with_prefix(&num_str) {
                    // Suffixless magnitude in `(i128::MAX, u128::MAX]`: keep
                    // the exact bits as an unsigned literal (zonk range-checks
                    // it against the inferred type).
                    Some(v) => Literal::Uint(v, None),
                    None => {
                        diags.push(GlyimDiagnostic::type_error(
                            span,
                            format!("integer literal is too large: `{text}`"),
                        ));
                        Literal::Int(0, None)
                    }
                },
            }
        }
        SyntaxKind::FloatLit => {
            let (num_str, _suffix) = split_float_literal(&text);
            if let Ok(f) = num_str.parse::<f64>() {
                return Literal::Float(f.to_bits(), FloatTy::F64);
            }
            // HIR-15 policy: report the malformed literal instead of
            // silently lowering it to `()`.
            diags.push(GlyimDiagnostic::type_error(
                token_span(token),
                format!("failed to parse float literal: `{text}`"),
            ));
            Literal::Unit
        }
        SyntaxKind::KwTrue | SyntaxKind::BoolLit if text == "true" => Literal::Bool(true),
        SyntaxKind::KwFalse | SyntaxKind::BoolLit if text == "false" => Literal::Bool(false),
        SyntaxKind::CharLit => {
            let inner = &text[1..text.len() - 1];
            if let Some(c) = parse_char_literal(inner) {
                Literal::Char(c)
            } else {
                Literal::Unit
            }
        }
        // Byte literal `b'x'` (e.g. `b'0'`, `b'\n'`). Previously fell into the
        // catch-all `_ => Literal::Unit`, so `b'0'` became `()` — poisoning
        // any expression it appeared in (`(ch as i32) - (b'0' as i32)` typed
        // as `()`, which then made the enclosing `let digit: i32 = …` fail to
        // bind, surfacing as `unresolved name \`digit\``). A byte literal is
        // a `u8` value.
        SyntaxKind::ByteLit => {
            // Text is `b'…'`; strip the `b` and the quotes, then reuse the
            // char-escape parser, and use the byte value directly.
            let after_b = &text[1..];
            let inner = if after_b.len() >= 2 {
                &after_b[1..after_b.len() - 1]
            } else {
                ""
            };
            match parse_char_literal(inner) {
                Some(c) if u8::try_from(c as u32).is_ok() => {
                    Literal::Uint(c as u128, Some(UintTy::U8))
                }
                _ => {
                    // HIR-15 policy: report the malformed literal instead of
                    // silently lowering it to `()`.
                    diags.push(GlyimDiagnostic::type_error(
                        token_span(token),
                        format!("failed to parse byte literal: `{text}`"),
                    ));
                    Literal::Unit
                }
            }
        }
        SyntaxKind::StringLit => {
            let raw = token.text().trim_start_matches('"').trim_end_matches('"');
            // Single left-to-right scan. Chained `.replace()` calls applied
            // the backslash-escape rules in the wrong order: for source
            // `"a\\nb"` (escaped backslash then `n`) the `\\n` rule matched
            // the second backslash + `n` and produced a literal newline
            // instead of `\` + `n` (HIR-14).
            let mut processed = String::with_capacity(raw.len());
            let mut chars = raw.chars();
            while let Some(ch) = chars.next() {
                if ch != '\\' {
                    processed.push(ch);
                    continue;
                }
                match chars.next() {
                    Some('n') => processed.push('\n'),
                    Some('t') => processed.push('\t'),
                    Some('r') => processed.push('\r'),
                    Some('0') => processed.push('\0'),
                    Some('\\') => processed.push('\\'),
                    Some('\'') => processed.push('\''),
                    Some('"') => processed.push('"'),
                    Some(other) => {
                        // Unknown escape: keep it verbatim.
                        processed.push('\\');
                        processed.push(other);
                    }
                    None => processed.push('\\'),
                }
            }
            Literal::String(interner.intern(&processed))
        }
        _ => Literal::Unit,
    }
}

fn split_int_literal(s: &str) -> (String, Option<String>) {
    let mut i = 0;
    let chars: Vec<char> = s.chars().collect();
    if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
        i += 1;
    }
    if i + 1 < chars.len() && chars[i] == '0' {
        let prefix = chars[i + 1];
        if prefix == 'x' || prefix == 'X' {
            i += 2;
            while i < chars.len() && (chars[i].is_ascii_hexdigit() || chars[i] == '_') {
                i += 1;
            }
        } else if prefix == 'o' || prefix == 'O' {
            i += 2;
            while i < chars.len() && (('0' <= chars[i] && chars[i] <= '7') || chars[i] == '_') {
                i += 1;
            }
        } else if prefix == 'b' || prefix == 'B' {
            i += 2;
            while i < chars.len() && (chars[i] == '0' || chars[i] == '1' || chars[i] == '_') {
                i += 1;
            }
        } else {
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                i += 1;
            }
        }
    } else {
        while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
            i += 1;
        }
    }
    let num_part = &s[..i];
    let suffix = if i < s.len() { Some(&s[i..]) } else { None };
    (
        num_part.replace('_', ""),
        suffix.map(std::string::ToString::to_string),
    )
}

/// Span of a single token (rowan `text_range`), mirroring `node_span`.
fn token_span(token: &SyntaxToken) -> Span {
    let range = token.text_range();
    Span::range(
        glyim_span::FileId::from_usize(1),
        glyim_span::ByteIdx::from_usize(u32::from(range.start()) as usize),
        glyim_span::ByteIdx::from_usize(u32::from(range.end()) as usize),
        glyim_span::SyntaxContext::ROOT,
    )
}

/// Split an integer literal body into `(radix, digits)` (leading `+` dropped).
fn radix_and_digits(s: &str) -> (u32, &str) {
    let s = s.trim_start_matches('+');
    if let Some(d) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (16, d)
    } else if let Some(d) = s.strip_prefix("0o").or_else(|| s.strip_prefix("0O")) {
        (8, d)
    } else if let Some(d) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        (2, d)
    } else {
        (10, s)
    }
}

/// Parse an integer literal body as `i128`; `None` when it does not fit
/// (the caller reports HIR-15 diagnostics / tries the `u128` parser).
fn parse_int_with_prefix(s: &str) -> Option<(i128, bool)> {
    let (radix, digits) = radix_and_digits(s);
    let unsigned = digits.starts_with('-');
    // Try `i128` first; large-but-valid unsigned literals (`u64::MAX`, …) fall
    // back to `u128`, which `i128::try_from` narrows when it fits.
    let parsed: Option<i128> = i128::from_str_radix(digits, radix).ok().or_else(|| {
        u128::from_str_radix(digits, radix)
            .ok()
            .and_then(|u| i128::try_from(u).ok())
    });
    parsed.map(|v| (v, unsigned))
}

/// Parse an integer literal body as `u128`; `None` when it does not fit.
fn parse_u128_with_prefix(s: &str) -> Option<u128> {
    let (radix, digits) = radix_and_digits(s);
    u128::from_str_radix(digits, radix).ok()
}

fn split_float_literal(s: &str) -> (String, Option<String>) {
    let mut digits_end = s.len();
    for (i, ch) in s.char_indices() {
        if !(ch.is_ascii_digit() || ch == '.' || ch == 'e' || ch == 'E' || ch == '+' || ch == '-') {
            digits_end = i;
            break;
        }
    }
    let num_part = &s[..digits_end];
    let suffix = if digits_end < s.len() {
        Some(&s[digits_end..])
    } else {
        None
    };
    (
        num_part.to_string(),
        suffix.map(std::string::ToString::to_string),
    )
}

fn parse_char_literal(s: &str) -> Option<char> {
    if s.len() == 1 {
        return s.chars().next();
    }
    if let Some(stripped) = s.strip_prefix('\\') {
        match stripped {
            "n" => Some('\n'),
            "r" => Some('\r'),
            "t" => Some('\t'),
            // Script 350: null byte — used by stdlib's \`impl Default for
            // char { fn default() -> Self { '\0' } }\`. Missing this escape
            // made \`parse_char_literal\` return None, which lowered the
            // literal to \`Literal::Unit\` and produced
            // "mismatched types: () vs char".
            "0" => Some('\0'),
            "\\" => Some('\\'),
            "'" => Some('\''),
            "\"" => Some('\"'),
            _ => None,
        }
    } else {
        None
    }
}

fn lower_call_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| is_expr_node(c) || c.kind() == SyntaxKind::PathExpr)
        .collect();
    let func = children.first()?.clone();
    let args: Vec<SyntaxNode> = children.into_iter().skip(1).collect();
    let func_id = lower_expr(&func, interner, body, diags, struct_field_map)?;
    let mut arg_ids = Vec::new();
    for arg in args {
        if let Some(id) = lower_expr(&arg, interner, body, diags, struct_field_map) {
            arg_ids.push(id);
        }
    }
    let expr = Expr::Call {
        func: func_id,
        args: arg_ids,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

/// Lower a `MacroCall` (`println!(..)`, `vec![..]`, user `macro_rules!`) so its
/// *argument expressions* become real HIR nodes. Phase 8.2 (unstub-5): variables
/// used only inside a macro argument were previously invisible to HIR consumers
/// (the `_ =>` arm in `lower_expr` dropped the whole node). We now emit an
/// `Expr::Call` whose `func` is the macro's name path and whose `args` are the
/// lowered argument expressions, so the reference graph (rename / find-references)
/// can see them.
///
/// Note: this is the *pre-expansion* representation. In the full codegen pipeline
/// the macro-expansion pass (`glyim_meta::expand_crate`) runs before HIR lowering,
/// so builtin/declarative macro calls are rewritten into ordinary code and never
/// reach this path. This handler exists for the LSP analysis path (which walks the
/// unexpanded HIR) and as a safe fallback that preserves macro-call arguments
/// instead of discarding them.
fn lower_macro_call_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    // The macro name is the first child (a `PathExpr` holding the macro
    // identifier, e.g. `println` in `println!(..)`). The identifier is nested
    // inside `UsePath`, so search descendants for the first `Ident` token.
    fn first_ident_deep(node: &SyntaxNode) -> Option<String> {
        for el in node.children_with_tokens() {
            match el {
                glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Ident => {
                    return Some(t.text().to_string());
                }
                glyim_syntax::SyntaxElement::Node(n) => {
                    if let Some(s) = first_ident_deep(&n) {
                        return Some(s);
                    }
                }
                _ => {}
            }
        }
        None
    }
    let macro_name = node
        .children()
        .next()
        .and_then(|c| first_ident_deep(&c))
        .map(|s| interner.intern(&s));
    let macro_name = macro_name?;

    // The arguments live in the *second* `TokenTree` child (the first holds the
    // macro path). Token trees nest arbitrarily and their leaves are raw tokens
    // (the parser does not build `PathExpr`/`UsePath` nodes inside them), so we
    // collect every `Ident` token *and* every expression node that appears
    // anywhere beneath the args token tree. Variable idents become `Expr::Path`
    // nodes; nested expressions (e.g. another macro call) are lowered normally.
    // This is what makes variables used only inside macro arguments visible to
    // HIR consumers such as the reference graph (rename / find-references).
    fn collect_arg_elements(node: &SyntaxNode, out: &mut Vec<glyim_syntax::SyntaxElement>) {
        for el in node.children_with_tokens() {
            match &el {
                glyim_syntax::SyntaxElement::Node(n) => {
                    if is_expr_node(n) || n.kind() == SyntaxKind::UsePath {
                        // Owned expression node: lower it as a whole (its own
                        // idents are handled inside `lower_expr`), so do not
                        // descend into it.
                        out.push(el.clone());
                    } else {
                        collect_arg_elements(n, out);
                    }
                }
                glyim_syntax::SyntaxElement::Token(t) => {
                    if t.kind() == SyntaxKind::Ident {
                        out.push(el.clone());
                    }
                }
            }
        }
    }
    let mut arg_elements: Vec<glyim_syntax::SyntaxElement> = Vec::new();
    if let Some(args_tree) = node.children().nth(1) {
        collect_arg_elements(&args_tree, &mut arg_elements);
    }
    let mut arg_ids = Vec::new();
    for el in arg_elements {
        match el {
            glyim_syntax::SyntaxElement::Node(n) => {
                if let Some(id) = lower_expr(&n, interner, body, diags, struct_field_map) {
                    arg_ids.push(id);
                }
            }
            glyim_syntax::SyntaxElement::Token(t) => {
                let name = interner.intern(t.text());
                let path = HirPath::from_single(name);
                arg_ids.push(body.alloc_expr(Expr::Path(path), node_span(node)));
            }
        }
    }

    let func_path = HirPath::from_single(macro_name);
    let func_id = body.alloc_expr(Expr::Path(func_path), node_span(node));
    let expr = Expr::Call {
        func: func_id,
        args: arg_ids,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_method_call_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    // Find the receiver: any expression node, not just PathExpr.
    // This supports tuple field access like `(1, 2).0` where the
    // receiver is a TupleExpr, as well as chained field access like
    // `a.b.c` where the inner receiver is another FieldExpr.
    let receiver = node
        .children()
        .find(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)?;
    let receiver_id = lower_expr(&receiver, interner, body, diags, struct_field_map)?;
    let mut found_dot = false;
    let mut method_name = None;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(ref t) if t.kind() == SyntaxKind::Dot => {
                found_dot = true;
            }
            glyim_syntax::SyntaxElement::Token(ref t)
                if found_dot && t.kind() == SyntaxKind::Ident =>
            {
                method_name = Some(interner.intern(t.text()));
                break;
            }
            _ => {}
        }
    }
    let method = method_name?;
    // Collect explicit arguments only. The receiver is lowered separately into
    // `receiver_id` and must NOT be duplicated into `args` — downstream
    // (glyim-typeck) treats `receiver` and `args` as disjoint (it builds
    // `thir::Call { func: recv_expr, args }`), so including the receiver here
    // would feed it as a leading explicit argument and corrupt the call's
    // argument list. Skip the receiver node itself.
    let mut arg_ids = Vec::new();
    for child in node.children() {
        if child == receiver {
            continue;
        }
        // NOTE: do NOT filter out `PathExpr` children here. An earlier guard
        // (`child.kind() != SyntaxKind::PathExpr`) was meant to avoid
        // duplicating the receiver, but the `child == receiver` check above
        // already excludes it. The extra filter dropped every method argument
        // that was itself a path/variable (`o.set(n)`, `v.push(x)`), leaving
        // the call one argument short and ICEing codegen with
        // "argument count mismatch". The receiver is the *first* expr child;
        // identity comparison against it is the correct exclusion.
        if (is_expr_node(&child) || child.kind() == SyntaxKind::Block)
            && let Some(id) = lower_expr(&child, interner, body, diags, struct_field_map)
        {
            arg_ids.push(id);
        }
    }
    // Turbofish type arguments (`x.parse::<i32>()`): `parse_type_arg_list`
    // emits the argument *type nodes directly* as children of the
    // `MethodCallExpr` (it does NOT wrap them in a `GenericArgList`, unlike
    // the type-position path in `ty.rs`). Collect every direct type-node
    // child; the only type nodes a method-call expression can contain are its
    // turbofish arguments.
    let generic_args = {
        let collected: Vec<TypeRef> = node
            .children()
            .filter(is_type_node)
            .filter_map(|c| super::lower_type::lower_type_ref(&c, interner))
            .collect();
        if collected.is_empty() {
            None
        } else {
            Some(collected)
        }
    };

    let expr = Expr::MethodCall {
        receiver: receiver_id,
        method,
        args: arg_ids,
        generic_args,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_unary_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let op_token = node
        .children_with_tokens()
        .filter_map(rowan::NodeOrToken::into_token)
        .find(|t| {
            matches!(
                t.kind(),
                SyntaxKind::Bang | SyntaxKind::Minus | SyntaxKind::Star | SyntaxKind::And
            )
        })?;
    let inner = node
        .children()
        .find(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)?;
    let expr_id = lower_expr(&inner, interner, body, diags, struct_field_map)?;
    if op_token.kind() == SyntaxKind::And {
        // `&x` (immutable borrow) vs `&mut x` (mutable borrow). Detect the
        // `mut` keyword so `&mut x` lowers to a `Mut` reference; otherwise the
        // `&mut` case would always be recorded as immutable (and the dedicated
        // `lower_ref_expr` mutability detection would be bypassed).
        let is_mut = node
            .children_with_tokens()
            .any(|c| matches!(&c, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwMut));
        let expr = Expr::Ref {
            expr: expr_id,
            mutability: if is_mut {
                Mutability::Mut
            } else {
                Mutability::Not
            },
        };
        let eid = body.alloc_expr(expr, node_span(node));
        return Some(eid);
    }
    let op = match op_token.kind() {
        SyntaxKind::Bang => UnOp::Not,
        SyntaxKind::Minus => UnOp::Neg,
        SyntaxKind::Star => UnOp::Deref,
        _ => return None,
    };
    if op == UnOp::Neg {
        // Fold negation into an integer literal so the most negative
        // value of a signed type is expressible: its magnitude is one
        // past `i128::MAX`, so it parses as a `Uint` and the interpreter
        // has no `Neg` on unsigned values (`-2^127` used to panic, and
        // `-2^127-1` panicked instead of erroring).
        match &body.exprs[expr_id] {
            Expr::Literal(Literal::Uint(mag, suffix)) => {
                let mag = *mag;
                let suffix = *suffix;
                if let Some(u) = suffix {
                    // `-5u8` etc.: negation of an explicitly unsigned
                    // literal is a type error (it previously reached the
                    // interpreter and panicked there).
                    diags.push(GlyimDiagnostic::type_error(
                        node_span(node),
                        format!("cannot apply unary operator `-` to type `{}`", u.name()),
                    ));
                    let eid =
                        body.alloc_expr(Expr::Literal(Literal::Int(0, None)), node_span(node));
                    return Some(eid);
                }
                if mag <= 1u128 << 127 {
                    // `mag == 2^127` is exactly `i128::MIN`.
                    let value = (mag as i128).wrapping_neg();
                    let eid =
                        body.alloc_expr(Expr::Literal(Literal::Int(value, None)), node_span(node));
                    return Some(eid);
                }
                diags.push(GlyimDiagnostic::type_error(
                    node_span(node),
                    "integer literal is too large: negated magnitude exceeds i128::MIN".to_string(),
                ));
                let eid = body.alloc_expr(Expr::Literal(Literal::Int(0, None)), node_span(node));
                return Some(eid);
            }
            Expr::Literal(Literal::Int(value, suffix)) => {
                let value = *value;
                let suffix = *suffix;
                if let Some(neg) = value.checked_neg() {
                    let eid =
                        body.alloc_expr(Expr::Literal(Literal::Int(neg, suffix)), node_span(node));
                    return Some(eid);
                }
            }
            _ => {}
        }
    }
    let expr = Expr::Unary { op, expr: expr_id };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_ref_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let inner = node
        .children()
        .find(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)?;
    let expr_id = lower_expr(&inner, interner, body, diags, struct_field_map)?;
    let mutability = if node.children_with_tokens().any(
        |c| matches!(&c, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwMut),
    ) {
        Mutability::Mut
    } else {
        Mutability::Not
    };
    let expr = Expr::Ref {
        expr: expr_id,
        mutability,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}
fn lower_match_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let scrutinee = node
        .children()
        .find(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)?;
    let scrutinee_id = lower_expr(&scrutinee, interner, body, diags, struct_field_map)?;
    let mut arms = Vec::new();
    if let Some(arm_list) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::MatchArmList)
    {
        for arm_node in arm_list
            .children()
            .filter(|c| c.kind() == SyntaxKind::MatchArm)
        {
            let mut pat_id = None;
            let mut guard = None;
            let mut body_id = None;
            let mut prev_expr: Option<ExprId> = None;
            for part in arm_node.children() {
                match part.kind() {
                    SyntaxKind::PatIdent
                    | SyntaxKind::PatWild
                    | SyntaxKind::PatLit
                    | SyntaxKind::PatRange  // <--- ADDED
                    | SyntaxKind::PatTuple
                    | SyntaxKind::PatStruct
                    | SyntaxKind::PatOr
                    | SyntaxKind::PatSlice
                    | SyntaxKind::UsePath => {
                        pat_id = lower_pat(&part, interner, &mut body.pats, &mut body.pat_spans, diags);
                    }
                    _ if is_expr_node(&part) => {
                        // In a match arm, the structure is:
                        //   <pat> [if <guard-expr>] => <body-expr>
                        // The first expression node after the pattern is the
                        // guard (when `if` is present); everything after the
                        // `=>` is the body. Since the parser represents the arm
                        // as pattern + expr-node(s), the LAST expr node is the
                        // body and (if there are two) the first is the guard.
                        let eid = lower_expr(&part, interner, body, diags, struct_field_map);
                        if let Some(eid) = eid {
                            if body_id.is_some() {
                                // Already have a body; this can't be a guard.
                                // Defensive: keep the last as body.
                                body_id = Some(eid);
                            } else if let Some(prev) = prev_expr {
                                // Second expr node -> body; first was the guard.
                                guard = Some(prev);
                                body_id = Some(eid);
                            } else {
                                // First expr node: tentatively a guard, but may
                                // turn out to be the body if no second appears.
                                prev_expr = Some(eid);
                            }
                        }
                    }
                    _ => {}
                }
            }
            // If only one expr node was seen, it is the body (no guard).
            if body_id.is_none() {
                body_id = prev_expr.take();
                guard = None;
            }
            if let (Some(pat), Some(body_id_val)) = (pat_id, body_id) {
                arms.push(MatchArm {
                    pat,
                    guard,
                    body: body_id_val,
                });
            } else {
                // The arm could not be assembled: either its pattern or its
                // body failed to lower (the `?`-free leaf-lowering of an
                // inner node returned `None`). Silently skipping the arm
                // makes the surrounding `match` non-exhaustive at the
                // typeck stage and produces a misleading diagnostic far
                // from the real failure. Report it here instead.
                diags.push(GlyimDiagnostic::internal_error(format!(
                    "failed to lower a match arm: pattern={}, body={} \
                     (span {:?})",
                    pat_id.is_some(),
                    body_id.is_some(),
                    node_span(&arm_node),
                )));
            }
        }
    }
    let expr = Expr::Match {
        scrutinee: scrutinee_id,
        arms,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_while_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    // Script 118: distinguish `while let PAT = EXPR { BODY }` from plain
    // `while COND { BODY }`. The parser emits `KwLet` as a token child of
    // the WhileExpr node for the let form (see `parse_while_expr`); plain
    // while has no such token. We must handle the let form separately:
    // the pattern binds variables into the body's scope, and the condition
    // is a *pattern match*, not a boolean expression.
    let has_let = node.children_with_tokens().any(
        |el| matches!(&el, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwLet),
    );

    if has_let {
        // `while let PAT = RHS { BODY }` desugars to:
        //     loop {
        //         match RHS {
        //             PAT => BODY,
        //             _   => break,
        //         }
        //     }
        // We build this directly in HIR. The pattern's bindings are
        // introduced by the Match arm's pattern-lowering, so `item` in
        // `while let Some(item) = ... { ... item ... }` resolves correctly.
        let mut pat_node: Option<SyntaxNode> = None;
        let mut rhs_node: Option<SyntaxNode> = None;
        let mut block_node: Option<SyntaxNode> = None;

        let mut after_eq = false;
        for el in node.children_with_tokens() {
            match el {
                glyim_syntax::SyntaxElement::Token(t) => {
                    if t.kind() == SyntaxKind::Eq {
                        after_eq = true;
                    }
                }
                glyim_syntax::SyntaxElement::Node(n) => {
                    if n.kind() == SyntaxKind::Block {
                        block_node = Some(n.clone());
                    } else if is_pat_node(&n) && pat_node.is_none() {
                        pat_node = Some(n.clone());
                    } else if is_expr_node(&n) && after_eq && rhs_node.is_none() {
                        rhs_node = Some(n.clone());
                    }
                }
            }
        }

        let (pat_node, rhs_node, block_node) = match (pat_node, rhs_node, block_node) {
            (Some(p), Some(r), Some(b)) => (p, r, b),
            _ => return None,
        };

        // Lower the RHS expression.
        let rhs_id = lower_expr(&rhs_node, interner, body, diags, struct_field_map)?;
        // Lower the pattern via the same helper the match arm uses.
        let pat_id = super::lower_pat::lower_pat(
            &pat_node,
            interner,
            &mut body.pats,
            &mut body.pat_spans,
            diags,
        )?;
        // Lower the body block.
        let body_id = lower_expr(&block_node, interner, body, diags, struct_field_map)?;

        // Build `break` (no value).
        let break_id = body.alloc_expr(Expr::Break { value: None }, node_span(node));
        // Wildcard pattern for the "no match" arm.
        let wild_pat = body.pats.push(Pat::Wild);

        // Build the two arms.
        let match_arm_ok = MatchArm {
            pat: pat_id,
            guard: None,
            body: body_id,
        };
        let match_arm_break = MatchArm {
            pat: wild_pat,
            guard: None,
            body: break_id,
        };

        // Build the match.
        let match_id = body.alloc_expr(
            Expr::Match {
                scrutinee: rhs_id,
                arms: vec![match_arm_ok, match_arm_break],
            },
            node_span(node),
        );

        // Wrap in loop.
        let loop_id = body.alloc_expr(Expr::Loop { body: match_id }, node_span(node));
        return Some(loop_id);
    }

    // Plain while: existing behavior.
    let mut children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)
        .collect();
    if children.len() < 2 {
        return None;
    }
    let cond = children.remove(0);
    let body_expr = children.remove(0);
    let cond_id = lower_expr(&cond, interner, body, diags, struct_field_map)?;
    let body_id = lower_expr(&body_expr, interner, body, diags, struct_field_map)?;
    let expr = Expr::While {
        cond: cond_id,
        body: body_id,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_loop_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let body_node = node.children().find(|c| c.kind() == SyntaxKind::Block)?;
    let body_id = lower_expr(&body_node, interner, body, diags, struct_field_map)?;
    let expr = Expr::Loop { body: body_id };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_for_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let mut children = node.children();
    let pat_node = children.find(|c| {
        matches!(
            c.kind(),
            SyntaxKind::PatIdent
                | SyntaxKind::PatWild
                | SyntaxKind::PatLit       // <--- ADDED
                | SyntaxKind::PatRange     // <--- ADDED
                | SyntaxKind::PatTuple
                | SyntaxKind::PatStruct
                | SyntaxKind::PatOr        // <--- ADDED
                | SyntaxKind::PatSlice // <--- ADDED
        )
    })?;
    let iterable_node = children.find(|c| is_expr_node(c) || c.kind() == SyntaxKind::RangeExpr)?;
    let body_node = children.find(|c| c.kind() == SyntaxKind::Block)?;
    let pat_id = lower_pat(
        &pat_node,
        interner,
        &mut body.pats,
        &mut body.pat_spans,
        diags,
    )?;
    let iterable_id = lower_expr(&iterable_node, interner, body, diags, struct_field_map)?;
    let body_id = lower_expr(&body_node, interner, body, diags, struct_field_map)?;
    let expr = Expr::For {
        pat: pat_id,
        iterable: iterable_id,
        body: body_id,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}
fn lower_assign_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let mut children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| is_expr_node(c) || c.kind() == SyntaxKind::PathExpr)
        .collect();
    if children.len() < 2 {
        return None;
    }
    let lhs = children.remove(0);
    let rhs = children.remove(0);
    let lhs_id = lower_expr(&lhs, interner, body, diags, struct_field_map)?;
    let rhs_id = lower_expr(&rhs, interner, body, diags, struct_field_map)?;

    // A compound assignment (`+=`, `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`,
    // `<<=`, `>>=`) desugars to `lhs = lhs <op> rhs`. The parser emits the
    // operator token as a direct child of `AssignExpr`; the old code ignored
    // it entirely, so `i += 1` lowered to `i = 1` (dropping the add), which
    // made `while i < 1000 { i += 1; }` loop forever and segfault programs
    // reading the result. Find the operator token and synthesize the binary
    // op for the RHS.
    let op_token = node
        .children_with_tokens()
        .filter_map(rowan::NodeOrToken::into_token)
        .find(|t| {
            matches!(
                t.kind(),
                SyntaxKind::PlusEq
                    | SyntaxKind::MinusEq
                    | SyntaxKind::StarEq
                    | SyntaxKind::SlashEq
                    | SyntaxKind::PercentEq
                    | SyntaxKind::AndEq
                    | SyntaxKind::OrEq
                    | SyntaxKind::CaretEq
                    | SyntaxKind::ShlEq
                    | SyntaxKind::ShrEq
            )
        });
    let rhs_id = match op_token {
        Some(tok) => {
            let bin_op = match tok.kind() {
                SyntaxKind::PlusEq => BinOp::Add,
                SyntaxKind::MinusEq => BinOp::Sub,
                SyntaxKind::StarEq => BinOp::Mul,
                SyntaxKind::SlashEq => BinOp::Div,
                SyntaxKind::PercentEq => BinOp::Rem,
                SyntaxKind::AndEq => BinOp::BitAnd,
                SyntaxKind::OrEq => BinOp::BitOr,
                SyntaxKind::CaretEq => BinOp::BitXor,
                SyntaxKind::ShlEq => BinOp::Shl,
                SyntaxKind::ShrEq => BinOp::Shr,
                _ => unreachable!(),
            };
            let bin = Expr::Binary {
                op: bin_op,
                lhs: lhs_id,
                rhs: rhs_id,
            };
            body.alloc_expr(bin, node_span(node))
        }
        None => rhs_id,
    };

    let expr = Expr::Assign {
        lhs: lhs_id,
        rhs: rhs_id,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_return_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let value = node
        .children()
        .find(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)
        .and_then(|n| lower_expr(&n, interner, body, diags, struct_field_map));
    let expr = Expr::Return { value };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_break_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let value = node
        .children()
        .find(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)
        .and_then(|n| lower_expr(&n, interner, body, diags, struct_field_map));
    let expr = Expr::Break { value };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_cast_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let mut expr_node = None;
    let mut type_node = None;
    for child in node.children() {
        if is_expr_node(&child) && expr_node.is_none() {
            expr_node = Some(child);
        } else if is_type_node(&child) {
            type_node = Some(child);
        }
    }
    let expr_id = lower_expr(&expr_node?, interner, body, diags, struct_field_map)?;
    let ty = lower_type_ref(&type_node?, interner)?;
    let expr = Expr::Cast { expr: expr_id, ty };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_field_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    // Find the receiver: any expression node, not just PathExpr.
    // This supports tuple field access like `(1, 2).0` where the
    // receiver is a TupleExpr, as well as chained field access like
    // `a.b.c` where the inner receiver is another FieldExpr.
    let receiver = node
        .children()
        .find(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)?;
    let receiver_id = lower_expr(&receiver, interner, body, diags, struct_field_map)?;
    let mut found_dot = false;
    let mut field_name = None;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(ref t) if t.kind() == SyntaxKind::Dot => {
                found_dot = true;
            }
            glyim_syntax::SyntaxElement::Token(ref t)
                if found_dot && t.kind() == SyntaxKind::Ident =>
            {
                field_name = Some(interner.intern(t.text()));
                break;
            }
            // Tuple field access: `.0`, `.1`, etc. The integer literal
            // is interned as a string name (e.g., "0", "1") so that
            // typeck can distinguish tuple indices from struct fields
            // based on the receiver's type.
            glyim_syntax::SyntaxElement::Token(ref t)
                if found_dot && t.kind() == SyntaxKind::IntLit =>
            {
                field_name = Some(interner.intern(t.text()));
                break;
            }
            _ => {}
        }
    }
    let field = field_name?;
    let expr = Expr::Field {
        receiver: receiver_id,
        field,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_index_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let mut children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| is_expr_node(c) || c.kind() == SyntaxKind::Block)
        .collect();
    if children.len() < 2 {
        return None;
    }
    let base = children.remove(0);
    let index = children.remove(0);
    let base_id = lower_expr(&base, interner, body, diags, struct_field_map)?;
    let index_id = lower_expr(&index, interner, body, diags, struct_field_map)?;
    let expr = Expr::Index {
        base: base_id,
        index: index_id,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_array_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    // Repeat form: `[elem; N]` (e.g. `[0u8; 4096]`). The parser records the
    // `;` as a direct token child of `ArrayExpr`; without this branch the
    // count expression was treated as a second element, so `[0u8; 4096]`
    // lowered to a 2-element array `[0u8, 4096]` and every stdlib
    // `let mut tmp = [0u8; 4096];` failed against its `[u8; 4096]` slot with
    // `mismatched array lengths`. Expand in place: all N slots share the
    // element's `ExprId`; the type-checker's per-expr cache makes the
    // repeated check O(1).
    if node
        .children_with_tokens()
        .any(|e| e.kind() == SyntaxKind::Semicolon)
    {
        let exprs: Vec<_> = node.children().filter(is_expr_node).collect();
        if exprs.len() != 2 {
            diags.push(GlyimDiagnostic::parse_error(
                node_span(node),
                "malformed array-repeat expression: expected `[elem; count]`",
            ));
            return None;
        }
        let elem_id = lower_expr(&exprs[0], interner, body, diags, struct_field_map)?;
        // The count is the second child — a `LitExpr` wrapping an `IntLit`
        // token. Grab the literal text and parse the plain digit prefix so
        // suffixes (`4096usize`) and underscores don't trip the parse.
        let count_text = exprs[1]
            .descendants_with_tokens()
            .find(|e| e.kind() == SyntaxKind::IntLit)
            .and_then(rowan::NodeOrToken::into_token)
            .map(|t| t.text().to_string());
        let count = count_text.and_then(|s| {
            let numeric: String = s
                .trim()
                .replace('_', "")
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            numeric.parse::<u32>().ok()
        });
        let n = match count {
            Some(c) if c <= 1_000_000 => c as usize,
            _ => {
                diags.push(GlyimDiagnostic::parse_error(
                    node_span(node),
                    "array-repeat count must be a plain integer literal",
                ));
                return None;
            }
        };
        let elems = vec![elem_id; n];
        let expr = Expr::Array(elems);
        let eid = body.alloc_expr(expr, node_span(node));
        return Some(eid);
    }
    let mut elems = Vec::new();
    for child in node.children().filter(is_expr_node) {
        if let Some(id) = lower_expr(&child, interner, body, diags, struct_field_map) {
            elems.push(id);
        }
    }
    let expr = Expr::Array(elems);
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_tuple_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let mut elems = Vec::new();
    for child in node.children().filter(is_expr_node) {
        if let Some(id) = lower_expr(&child, interner, body, diags, struct_field_map) {
            elems.push(id);
        }
    }
    let expr = Expr::Tuple(elems);
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

fn lower_range_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let children: Vec<SyntaxNode> = node
        .children()
        .filter(|c| is_expr_node(c) || c.kind() == SyntaxKind::LitExpr)
        .collect();
    // T086-PATCHED [HIRX-9]: `..end` / `..=end` (open-start range)
    // produces a `RangeExpr` whose *only* expression child is the end
    // operand. The previous code assigned `children[0]` to `start` and
    // `children[1]` to `end`, so `..5` lowered to `5..` — start and
    // end were swapped for every open-start range. Detect the leading
    // `..` / `..=` token and, if present, treat the single child as
    // the *end* and leave `start` as `None`.
    let leading_dotdot = node
        .children_with_tokens()
        .next()
        .is_some_and(|el| matches!(el.kind(), SyntaxKind::DotDot | SyntaxKind::DotDotEq));
    let (start, end) = if leading_dotdot {
        let end = children
            .first()
            .and_then(|n| lower_expr(n, interner, body, diags, struct_field_map));
        (None, end)
    } else {
        let start = children
            .first()
            .and_then(|n| lower_expr(n, interner, body, diags, struct_field_map));
        let end = children
            .get(1)
            .and_then(|n| lower_expr(n, interner, body, diags, struct_field_map));
        (start, end)
    };
    let inclusive = node.children_with_tokens().any(
        |c| matches!(&c, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::DotDotEq),
    );
    let expr = Expr::Range {
        start,
        end,
        inclusive,
    };
    let eid = body.alloc_expr(expr, node_span(node));
    Some(eid)
}

/// GSX view syntax lowering (GSX-in-Glyim §4.1, finding F7): the element
/// structure is preserved as `Expr::Gsx` — attributes carrying literal
/// values intern their text, dynamic values lower into body hole
/// expressions, children keep text/block/node shape. Nothing here desugars
/// to calls; the `glyim-gsx` stage consumes this node later.
fn lower_gsx_expr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let open = node
        .children()
        .find(|n| n.kind() == SyntaxKind::GsxOpenTag)
        .or_else(|| node.children().find(|n| n.kind() == SyntaxKind::GsxOpenTag));
    // Fragments have no open tag.
    if node.kind() == SyntaxKind::GsxFragment {
        let mut children = Vec::new();
        collect_gsx_children(node, interner, body, diags, struct_field_map, &mut children);
        let gsx = GsxExpr {
            tag: GsxTag::Component(Vec::new()), // fragments: empty path
            attrs: Vec::new(),
            children,
            self_closing: false,
        };
        let eid = body.alloc_expr(Expr::Gsx(Box::new(gsx)), node_span(node));
        return Some(eid);
    }
    let Some(open) = open else {
        diags.push(GlyimDiagnostic::parse_error(
            node_span(node),
            "internal: GSX element without an open tag",
        ));
        return None;
    };

    // Tag classification (§3.2).
    let tag = classify_gsx_tag(&open, interner);

    // Attributes.
    let mut attrs = Vec::new();
    for a in open.children() {
        match a.kind() {
            SyntaxKind::GsxAttr => {
                if let Some(attr) =
                    lower_gsx_attr(&a, interner, body, diags, struct_field_map, false)
                {
                    attrs.push(attr);
                }
            }
            SyntaxKind::GsxDirectiveAttr => {
                if let Some(attr) =
                    lower_gsx_attr(&a, interner, body, diags, struct_field_map, true)
                {
                    attrs.push(attr);
                }
            }
            SyntaxKind::GsxSpread => {
                // `{..expr}` — mirror `glyim-gsx` ast.rs extraction of the
                // inner expression node.
                let spread = a
                    .children()
                    .find(is_expr_node)
                    .and_then(|inner| lower_expr(&inner, interner, body, diags, struct_field_map));
                match spread {
                    Some(eid) => attrs.push(GsxAttrHIR::Spread(eid)),
                    None => {
                        diags.push(GlyimDiagnostic::parse_error(
                            node_span(&a),
                            "spread attributes in GSX are not supported yet (gsx-stage)",
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    // Children (elements only; self-closing has none).
    let mut children = Vec::new();
    if node.kind() == SyntaxKind::GsxElement {
        collect_gsx_children(node, interner, body, diags, struct_field_map, &mut children);
    }

    let gsx = GsxExpr {
        tag,
        attrs,
        children,
        self_closing: node.kind() == SyntaxKind::GsxSelfClosing,
    };
    let eid = body.alloc_expr(Expr::Gsx(Box::new(gsx)), node_span(node));
    Some(eid)
}

/// §3.2 tag classification: intrinsic / dialect / component path.
fn classify_gsx_tag(open: &SyntaxNode, interner: &mut Interner) -> GsxTag {
    // Tag-name tokens: the Ident/Colon/ColonColon run before the first attr.
    let mut segs: Vec<Name> = Vec::new();
    let mut seps: Vec<&str> = Vec::new();
    for t in open.children_with_tokens() {
        let Some(tok) = t.into_token() else { continue };
        match tok.kind() {
            SyntaxKind::Lt => {}
            SyntaxKind::Ident if segs.len() == seps.len() => {
                segs.push(interner.intern(tok.text()));
            }
            SyntaxKind::Ident => break, // attribute territory begins
            SyntaxKind::Colon => {
                // Could be a dialect namespace (`web:canvas`) — decide by
                // what follows: another Ident (single-colon dialect form)
                // or `=`/attr (not part of the tag).
                seps.push(":");
            }
            SyntaxKind::ColonColon => seps.push("::"),
            _ => break,
        }
    }
    if segs.is_empty() {
        return GsxTag::Component(Vec::new());
    }
    if segs.len() == 2 && seps.first() == Some(&":") {
        return GsxTag::Dialect(segs[0], segs[1]);
    }
    if segs.len() == 1 && seps.is_empty() {
        let head = segs[0];
        // Uppercase head = component (§3.2).
        let name = interner.resolve(head);
        if name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
            return GsxTag::Component(segs);
        }
        return GsxTag::Intrinsic(head);
    }
    GsxTag::Component(segs)
}

/// One attribute: lit / bare / hole; directives keep ns:name.
fn lower_gsx_attr(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
    directive: bool,
) -> Option<GsxAttrHIR> {
    // Name tokens: leading Ident (`-`-joined idents merged, aria-label).
    let mut ns: Option<Name> = None;
    let mut sub: Option<Name> = None;
    let mut saw_colon = false;
    let mut hyphen_parts: Vec<String> = Vec::new();
    let tokens = node
        .children_with_tokens()
        .filter_map(rowan::NodeOrToken::into_token)
        .filter(|t| !t.kind().is_trivia());
    let mut value_kind = None;
    for t in tokens {
        match t.kind() {
            SyntaxKind::Ident | SyntaxKind::KwType | SyntaxKind::KwSelf
                if !saw_colon && hyphen_parts.is_empty() =>
            {
                hyphen_parts.push(t.text().to_string());
            }
            SyntaxKind::Minus if !hyphen_parts.is_empty() => {
                // hyphenated name continues; the next Ident appends.
            }
            SyntaxKind::Ident | SyntaxKind::KwType if hyphen_parts.len() == 1 && !saw_colon => {
                // aria-label shape: Minus then Ident.
                hyphen_parts.push(t.text().to_string());
            }
            SyntaxKind::Colon if ns.is_none() && directive => {
                saw_colon = true;
                ns = Some(interner.intern(&hyphen_parts.join("")));
                hyphen_parts.clear();
            }
            SyntaxKind::Ident if saw_colon && sub.is_none() => {
                sub = Some(interner.intern(t.text()));
            }
            SyntaxKind::Eq => {}
            SyntaxKind::StringLit => {
                let raw = t.text().to_string();
                let inner = raw
                    .strip_prefix('"')
                    .and_then(|x| x.strip_suffix('"'))
                    .unwrap_or(&raw);
                value_kind = Some(GsxAttrValue::Lit(
                    interner.intern(&process_attr_string(inner)),
                ));
            }
            SyntaxKind::LBrace => {
                if let Some(expr_node) = node.children().find(is_expr_node) {
                    // Shorthand `{name}` = `name={name}` (§3.2): no name
                    // tokens precede the brace, so the attribute name is
                    // the hole identifier itself (plain path only).
                    if !directive && hyphen_parts.is_empty() && !saw_colon {
                        let text = expr_node.text().to_string();
                        let trimmed = text.trim();
                        if !trimmed.is_empty()
                            && trimmed.chars().all(|c| c.is_alphanumeric() || c == '_')
                        {
                            hyphen_parts.push(trimmed.to_string());
                        }
                    }
                    let eid = lower_expr(&expr_node, interner, body, diags, struct_field_map)
                        .unwrap_or_else(|| body.alloc_missing(node_span(&expr_node)));
                    value_kind = Some(GsxAttrValue::Expr(eid));
                }
                break;
            }
            SyntaxKind::DotDot => {}
            _ => break,
        }
    }
    let value = value_kind.unwrap_or(GsxAttrValue::Bare);
    if directive {
        let ns = ns.or_else(|| {
            sub.is_none()
                .then_some(interner.intern(&hyphen_parts.join("")))
        })?;
        let sub = sub?;
        Some(GsxAttrHIR::Directive {
            ns,
            name: sub,
            value,
        })
    } else {
        Some(GsxAttrHIR::Plain {
            name: interner.intern(&hyphen_parts.join("-")),
            value,
        })
    }
}

/// Attribute string bodies do not carry interpolation (§3.2: values are
/// literals or brace exprs) — pass escapes through.
fn process_attr_string(inner: &str) -> String {
    inner.to_string()
}

/// Children: text literals, block children (holes), nested elements.
fn collect_gsx_children(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
    out: &mut Vec<GsxChildHIR>,
) {
    for c in node.children() {
        match c.kind() {
            SyntaxKind::GsxTextLit => {
                push_gsx_text_children(&c, interner, body, diags, struct_field_map, out);
            }
            SyntaxKind::GsxBlockChild => {
                // Keyed-iteration region (`{for pat in iter by key { … }}`):
                // a `ForExpr` whose body block holds GSX children.
                if let Some(for_node) = c.children().find(|n| n.kind() == SyntaxKind::ForExpr)
                    && let Some(child) =
                        try_lower_gsx_for(&for_node, interner, body, diags, struct_field_map)
                {
                    out.push(child);
                } else if let Some(expr_node) = c.children().find(is_expr_node) {
                    let eid = lower_expr(&expr_node, interner, body, diags, struct_field_map)
                        .unwrap_or_else(|| body.alloc_missing(node_span(&expr_node)));
                    out.push(GsxChildHIR::Expr(eid));
                }
            }
            SyntaxKind::GsxElement | SyntaxKind::GsxSelfClosing | SyntaxKind::GsxFragment => {
                if let Some(eid) = lower_gsx_expr(&c, interner, body, diags, struct_field_map) {
                    // Peel the Expr::Gsx back out to nest structurally.
                    if let Expr::Gsx(g) = &body.exprs[eid] {
                        out.push(GsxChildHIR::Node(g.clone()));
                    }
                }
            }
            SyntaxKind::ExprStmt => {
                collect_gsx_children(&c, interner, body, diags, struct_field_map, out);
            }
            _ => {}
        }
    }
}

/// Lower a GSX keyed-iteration region (`{for pat in iter by key { body }}`)
/// inside a block child. Returns `None` when the `ForExpr` is an ordinary
/// statement loop (body block holds no GSX children), so the caller falls
/// through to the ordinary expression path.
fn try_lower_gsx_for(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<GsxChildHIR> {
    let block_node = node.children().find(|c| c.kind() == SyntaxKind::Block)?;
    let body_is_gsx = block_node.descendants().any(|c| {
        matches!(
            c.kind(),
            SyntaxKind::GsxElement
                | SyntaxKind::GsxSelfClosing
                | SyntaxKind::GsxFragment
                | SyntaxKind::GsxTextLit
                | SyntaxKind::GsxBlockChild
        )
    });
    if !body_is_gsx {
        return None;
    }
    let mut children = node.children();
    let pat_node = children.find(|c| {
        matches!(
            c.kind(),
            SyntaxKind::PatIdent
                | SyntaxKind::PatWild
                | SyntaxKind::PatLit
                | SyntaxKind::PatRange
                | SyntaxKind::PatTuple
                | SyntaxKind::PatStruct
                | SyntaxKind::PatOr
                | SyntaxKind::PatSlice
        )
    })?;
    let iter_node = children.find(|c| {
        (is_expr_node(c) || c.kind() == SyntaxKind::RangeExpr) && c.kind() != SyntaxKind::GsxForBy
    })?;
    let key_node = node
        .children()
        .find(|c| c.kind() == SyntaxKind::GsxForBy)
        .and_then(|b| b.children().find(is_expr_node));
    let pat_id = lower_pat(
        &pat_node,
        interner,
        &mut body.pats,
        &mut body.pat_spans,
        diags,
    )?;
    let iter_id = lower_expr(&iter_node, interner, body, diags, struct_field_map)?;
    let key_id = match key_node {
        Some(k) => Some(lower_expr(&k, interner, body, diags, struct_field_map)?),
        None => None,
    };
    let mut body_children = Vec::new();
    collect_gsx_children(
        &block_node,
        interner,
        body,
        diags,
        struct_field_map,
        &mut body_children,
    );
    Some(GsxChildHIR::For {
        pat: pat_id,
        iter: iter_id,
        key: key_id,
        body: body_children,
    })
}

/// One piece of a split GSX text literal: a static run (raw, pre-unescape)
/// or a `{expr}` hole (source snippet + byte index of `{` in the raw inner).
enum GsxTextPiece {
    Static(String),
    Hole(String, usize),
}

/// Split a raw GSX text-literal inner on `{expr}` holes, honoring nested
/// braces, string literals and `\{` escapes (mirrors the `glyim-gsx`
/// splitter). Returns `None` on an unterminated hole (caller keeps the
/// verbatim single-text behavior).
fn split_gsx_text_pieces(inner: &str) -> Option<Vec<GsxTextPiece>> {
    let mut pieces = Vec::new();
    let mut run = String::new();
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            run.push(b as char);
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' {
            run.push('\\');
            escaped = true;
            i += 1;
            continue;
        }
        if b != b'{' {
            // Push one full UTF-8 char (byte-wise push would corrupt
            // multi-byte sequences when reassembled as String).
            let ch_len = utf8_len(b);
            run.push_str(&inner[i..i + ch_len]);
            i += ch_len;
            continue;
        }
        // Hole: find the matching close brace (nesting + string aware).
        let brace_idx = i;
        let mut depth = 1usize;
        let mut j = i + 1;
        let mut in_str = false;
        while j < bytes.len() {
            let c = bytes[j];
            if in_str {
                if c == b'\\' {
                    j += 1;
                } else if c == b'"' {
                    in_str = false;
                }
            } else if c == b'"' {
                in_str = true;
            } else if c == b'{' {
                depth += 1;
            } else if c == b'}' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            j += 1;
        }
        if depth != 0 {
            return None;
        }
        if !run.is_empty() {
            pieces.push(GsxTextPiece::Static(std::mem::take(&mut run)));
        }
        pieces.push(GsxTextPiece::Hole(
            inner[brace_idx + 1..j].to_string(),
            brace_idx,
        ));
        i = j + 1;
    }
    if !run.is_empty() {
        pieces.push(GsxTextPiece::Static(run));
    }
    Some(pieces)
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >= 0xF0 {
        4
    } else if first >= 0xE0 {
        3
    } else {
        2
    }
}

/// Lower one text-literal interpolation hole: parse the snippet through
/// the frontend (wrapped in a dummy let), lower the expression into the
/// current body, then remap the freshly allocated spans back onto the
/// original file positions. Returns `None` when the snippet does not
/// parse (caller keeps the verbatim behavior).
fn lower_gsx_text_hole(
    src: &str,
    brace_idx: usize,
    token_span: Span,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<ExprId> {
    let wrapped = format!("fn __g() {{ let _h = {src}; }}");
    let parsed = glyim_frontend::parse_to_syntax(&wrapped, token_span.file());
    if !parsed.diagnostics.is_empty() {
        return None;
    }
    let expr_node = parsed
        .root
        .descendants()
        .find(|n| n.kind() == SyntaxKind::LetStmt)
        .and_then(|l| l.children().find(is_expr_node))?;
    let snippet_lo = node_span(&expr_node).lo().to_usize();
    // Original hole-expression start: token lo + opening quote + brace + 1.
    let orig_lo = token_span.lo().to_usize() + 1 + brace_idx + 1;
    let delta = orig_lo as i64 - snippet_lo as i64;
    let exprs_before = body.exprs.len();
    let pats_before = body.pats.len();
    let eid = lower_expr(&expr_node, interner, body, diags, struct_field_map)?;
    let remap = |span: &mut Span| {
        if span.is_dummy() {
            return;
        }
        let lo = span.lo().to_usize() as i64 + delta;
        if lo < 0 {
            return;
        }
        let lo = lo as usize;
        let hi = lo + span.len() as usize;
        if hi > u32::MAX as usize {
            return;
        }
        if let Ok(new) = Span::new(
            token_span.file(),
            glyim_span::ByteIdx::from_usize(lo),
            (hi - lo) as u32,
            span.ctx(),
        ) {
            *span = new;
        }
    };
    for idx in exprs_before..body.exprs.len() {
        remap(&mut body.expr_spans[ExprId::from_usize(idx)]);
    }
    for idx in pats_before..body.pats.len() {
        remap(&mut body.pat_spans[crate::PatId::from_usize(idx)]);
    }
    Some(eid)
}

/// Push GSX text-literal children: split interpolation holes into
/// checked `Expr` children (like block holes); any failure keeps the
/// whole literal as one verbatim `Text` child (the downstream stage
/// hand-off then applies exactly as before).
fn push_gsx_text_children(
    node: &SyntaxNode,
    interner: &mut Interner,
    body: &mut Body,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
    out: &mut Vec<GsxChildHIR>,
) {
    let raw = node.text().to_string();
    let inner = raw
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(&raw);
    if !inner.contains('{') {
        out.push(GsxChildHIR::Text(
            interner.intern(&unescape_gsx_text(inner)),
        ));
        return;
    }
    let Some(pieces) = split_gsx_text_pieces(inner) else {
        out.push(GsxChildHIR::Text(
            interner.intern(&unescape_gsx_text(inner)),
        ));
        return;
    };
    let token_span = node_span(node);
    let mut tmp: Vec<GsxChildHIR> = Vec::new();
    for piece in pieces {
        match piece {
            GsxTextPiece::Static(run) => {
                if !run.is_empty() {
                    tmp.push(GsxChildHIR::Text(interner.intern(&unescape_gsx_text(&run))));
                }
            }
            GsxTextPiece::Hole(src, brace_idx) => {
                if src.trim().is_empty() {
                    out.push(GsxChildHIR::Text(
                        interner.intern(&unescape_gsx_text(inner)),
                    ));
                    return;
                }
                match lower_gsx_text_hole(
                    &src,
                    brace_idx,
                    token_span,
                    interner,
                    body,
                    diags,
                    struct_field_map,
                ) {
                    Some(eid) => tmp.push(GsxChildHIR::Expr(eid)),
                    None => {
                        out.push(GsxChildHIR::Text(
                            interner.intern(&unescape_gsx_text(inner)),
                        ));
                        return;
                    }
                }
            }
        }
    }
    out.extend(tmp);
}

/// Text interpolation holes stay verbatim (§3.2); escapes resolve like
/// ordinary string literals.
fn unescape_gsx_text(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('0') => out.push('\0'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}
