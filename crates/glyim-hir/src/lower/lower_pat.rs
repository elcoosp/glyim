use glyim_core::arena::IndexVec;
use glyim_core::interner::Interner;
use glyim_core::path::PathKind;
use glyim_core::primitives::Mutability;
use glyim_syntax::{SyntaxKind, SyntaxNode};

use crate::{Pat, PatId, Path as HirPath, PathSegment};
use glyim_span::Span;

use super::{first_ident_text, lower_expr::lower_literal, node_span};
use glyim_diag::GlyimDiagnostic;

/// T053-PATCHED [LSP-4]: pair a pattern with its source span so the LSP
/// (rename / find-references) and diagnostics can produce an accurate
/// range instead of falling back to `Span::DUMMY`.
fn push_pat(
    pats: &mut IndexVec<PatId, Pat>,
    pat_spans: &mut IndexVec<PatId, Span>,
    node: &SyntaxNode,
    pat: Pat,
) -> PatId {
    let id = pats.push(pat);
    pat_spans.push(node_span(node));
    id
}

/// HIR-12: whether a `PatIdent` binding is introduced by `mut`.
///
/// The parser emits `mut` as a **sibling** of the `PatIdent` node inside the
/// enclosing `LetStmt` (`let mut x = ..` -> `LetStmt { KwLet, KwMut, PatIdent
/// { Ident } }`), so checking only the node's own children misses it. Scan both
/// the node's children (other shapes) and the immediately-preceding sibling
/// token, skipping trivia.
fn pat_ident_mutability(node: &glyim_syntax::SyntaxNode) -> Mutability {
    use glyim_syntax::SyntaxKind;
    let has_mut_child = node
        .children_with_tokens()
        .any(|c| c.as_token().is_some_and(|t| t.kind() == SyntaxKind::KwMut));
    let has_mut_before = {
        let mut prev = node.prev_sibling_or_token();
        let mut found = false;
        while let Some(el) = prev {
            match el {
                glyim_syntax::SyntaxElement::Token(t) if t.kind().is_trivia() => {
                    prev = t.prev_sibling_or_token();
                }
                glyim_syntax::SyntaxElement::Token(t) => {
                    found = t.kind() == SyntaxKind::KwMut;
                    break;
                }
                glyim_syntax::SyntaxElement::Node(_) => break,
            }
        }
        found
    };
    if has_mut_child || has_mut_before {
        Mutability::Mut
    } else {
        Mutability::Not
    }
}

pub(crate) fn lower_pat(
    node: &SyntaxNode,
    interner: &mut Interner,
    pats: &mut IndexVec<PatId, Pat>,
    pat_spans: &mut IndexVec<PatId, Span>,
    diags: &mut Vec<GlyimDiagnostic>,
) -> Option<PatId> {
    match node.kind() {
        SyntaxKind::PatIdent => {
            let name_text = first_ident_text(node).unwrap_or_else(|| "_".to_string());
            let name = interner.intern(&name_text);
            if name_text.starts_with(|c: char| c.is_uppercase()) {
                // T175-PATCHED [HIRX-6]: keep the uppercase heuristic as a
                // fast path (matching Rust's "single-segment path" shape),
                // but the typeck check_pat::Pat::Path arm now has a
                // resolution fallback for the case where the name does
                // not correspond to a real variant or const — see
                // check_pat.rs. This preserves the common case while
                // allowing `let A = x;` to bind a variable.
                let path = HirPath {
                    segments: vec![PathSegment {
                        name,
                        generic_args: None,
                    }],
                    kind: PathKind::Plain,
                };
                Some(push_pat(pats, pat_spans, node, Pat::Path(path)))
            } else {
                let subpat = node
                    .children()
                    .find(|c| {
                        matches!(
                            c.kind(),
                            SyntaxKind::PatIdent
                                | SyntaxKind::PatWild
                                | SyntaxKind::PatLit
                                | SyntaxKind::PatTuple
                                | SyntaxKind::PatStruct
                                | SyntaxKind::PatOr
                                | SyntaxKind::PatRange
                                | SyntaxKind::PatSlice
                        )
                    })
                    .and_then(|n| lower_pat(&n, interner, pats, pat_spans, diags));
                // `ref x` / `ref mut x` — scan the node's tokens for
                // `KwRef` (a sibling in the parser's output, like `KwMut`)
                // and produce a `RefBinding` so typeck binds a reference.
                // `ref x` / `ref mut x`: the parser bumps `ref` (and
                // optionally `mut`) as tokens *before* the `PatIdent`
                // node, so they appear as preceding siblings. Scan
                // backwards past trivia AND past a `KwMut` — for
                // `ref mut x` the nearest sibling is `mut`, with `ref`
                // just behind it.
                let has_ref = {
                    let in_children = node
                        .children_with_tokens()
                        .any(|c| c.as_token().is_some_and(|t| t.kind() == SyntaxKind::KwRef));
                    let before = {
                        let mut prev = node.prev_sibling_or_token();
                        let mut found = false;
                        let mut skipped_mut = false;
                        while let Some(el) = prev {
                            match el {
                                glyim_syntax::SyntaxElement::Token(t) if t.kind().is_trivia() => {
                                    prev = t.prev_sibling_or_token();
                                }
                                glyim_syntax::SyntaxElement::Token(t)
                                    if t.kind() == SyntaxKind::KwMut && !skipped_mut =>
                                {
                                    skipped_mut = true;
                                    prev = t.prev_sibling_or_token();
                                }
                                glyim_syntax::SyntaxElement::Token(t) => {
                                    found = t.kind() == SyntaxKind::KwRef;
                                    break;
                                }
                                glyim_syntax::SyntaxElement::Node(_) => break,
                            }
                        }
                        found
                    };
                    in_children || before
                };
                let by_mut = pat_ident_mutability(node);
                let pat = if has_ref {
                    Pat::RefBinding {
                        name,
                        mutability: Mutability::Not,
                        ref_mutability: by_mut,
                        subpattern: subpat,
                    }
                } else {
                    Pat::Binding {
                        name,
                        mutability: by_mut,
                        subpattern: subpat,
                    }
                };
                Some(push_pat(pats, pat_spans, node, pat))
            }
        }
        SyntaxKind::PatWild => Some(push_pat(pats, pat_spans, node, Pat::Wild)),
        SyntaxKind::PatLit => {
            // PatLit wraps a single literal token (simple literal pattern)
            let lit_token = node
                .children_with_tokens()
                .filter_map(rowan::NodeOrToken::into_token)
                .find(|t| {
                    t.kind().is_literal()
                        || t.kind() == SyntaxKind::KwTrue
                        || t.kind() == SyntaxKind::KwFalse
                })?;
            let lit = lower_literal(&lit_token, interner);
            Some(push_pat(pats, pat_spans, node, Pat::Literal(lit)))
        }
        SyntaxKind::PatRange => {
            // PatRange contains: start_literal_token, DotDot/DotDotEq, end PatLit node
            let mut start = None;
            let mut end = None;
            let mut inclusive = false;
            let mut after_dot = false;

            for child in node.children_with_tokens() {
                match child {
                    glyim_syntax::SyntaxElement::Token(t) if t.kind().is_literal() => {
                        let lit = lower_literal(&t, interner);
                        if after_dot {
                            end = Some(lit);
                        } else {
                            start = Some(lit);
                        }
                    }
                    glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::DotDotEq => {
                        inclusive = true;
                        after_dot = true;
                    }
                    glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::DotDot => {
                        inclusive = false;
                        after_dot = true;
                    }
                    glyim_syntax::SyntaxElement::Node(n) => {
                        if let Some(pat_id) = lower_pat(&n, interner, pats, pat_spans, diags)
                            && let Pat::Literal(lit) = &pats[pat_id]
                        {
                            if after_dot {
                                end = Some(lit.clone());
                            } else {
                                start = Some(lit.clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
            Some(push_pat(
                pats,
                pat_spans,
                node,
                Pat::Range {
                    start,
                    end,
                    inclusive,
                },
            ))
        }
        SyntaxKind::PatOr => {
            let mut flat = Vec::new();
            for child in node.children() {
                if let Some(pat_id) = lower_pat(&child, interner, pats, pat_spans, diags) {
                    if let Pat::Or(inner) = &pats[pat_id] {
                        flat.extend(inner.iter().copied());
                    } else {
                        flat.push(pat_id);
                    }
                }
            }
            Some(push_pat(pats, pat_spans, node, Pat::Or(flat)))
        }
        SyntaxKind::PatSlice => {
            // `[a, b]` exact; `[a, .., c]` / `[a, ..rest, c]`: the parser
            // wraps a rest binding in a `RestPat` node and leaves a bare
            // `..` as a token. Elements before the rest are the prefix,
            // after it the suffix.
            let mut prefix = Vec::new();
            let mut rest: Option<PatId> = None;
            let mut rest_seen = false;
            let mut suffix = Vec::new();
            for el in node.children_with_tokens() {
                match el {
                    // The `..` token precedes any `RestPat` node, so it
                    // only marks the position; the binding (if written)
                    // arrives as the following node.
                    rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::DotDot => {
                        rest_seen = true;
                    }
                    rowan::NodeOrToken::Node(n) if n.kind() == SyntaxKind::RestPat => {
                        rest_seen = true;
                        if rest.is_none() {
                            rest = n
                                .children()
                                .find_map(|c| lower_pat(&c, interner, pats, pat_spans, diags));
                        }
                    }
                    rowan::NodeOrToken::Node(n) => {
                        if let Some(pat_id) = lower_pat(&n, interner, pats, pat_spans, diags) {
                            if rest_seen {
                                suffix.push(pat_id);
                            } else {
                                prefix.push(pat_id);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if rest_seen && rest.is_none() {
                // Bare `..`: the middle is ignored. A wild keeps every
                // consumer's "there is a rest" handling uniform.
                rest = Some(push_pat(pats, pat_spans, node, Pat::Wild));
            }
            Some(push_pat(
                pats,
                pat_spans,
                node,
                Pat::Slice {
                    prefix,
                    rest,
                    suffix,
                },
            ))
        }
        SyntaxKind::PatTuple => {
            let mut elems = Vec::new();
            for child in node.children() {
                if let Some(pat_id) = lower_pat(&child, interner, pats, pat_spans, diags) {
                    elems.push(pat_id);
                }
            }
            Some(push_pat(pats, pat_spans, node, Pat::Tuple(elems)))
        }
        SyntaxKind::PatStruct => {
            let mut path = None;
            let mut fields = Vec::new();
            let mut rest = false;
            // `P { x: a, y: b }`: the outer loop below walks the PatStruct's
            // direct children, which include BOTH the field-ident nodes
            // (`x`, `y`) AND the sub-pattern ident nodes (`a`, `b`). A
            // sub-pattern consumed via `x: a` must not then be re-visited
            // as if it were a shorthand field — that produced spurious
            // extra fields (`a`, `b`), so typeck reported "no field `a`".
            // Record every node used as a sub-pattern and skip it.
            let mut consumed: rustc_hash::FxHashSet<(u32, u32)> = rustc_hash::FxHashSet::default();

            for child in node.children_with_tokens() {
                match &child {
                    glyim_syntax::SyntaxElement::Node(n) if n.kind() == SyntaxKind::UsePath => {
                        let mut segments = Vec::new();
                        for el in n.children_with_tokens() {
                            if let glyim_syntax::SyntaxElement::Token(t) = el
                                && t.kind() == SyntaxKind::Ident
                            {
                                segments.push(PathSegment {
                                    name: interner.intern(t.text()),
                                    generic_args: None,
                                });
                            }
                        }
                        if !segments.is_empty() {
                            path = Some(HirPath {
                                segments,
                                kind: PathKind::Plain,
                            });
                        }
                    }
                    glyim_syntax::SyntaxElement::Node(n) if n.kind() == SyntaxKind::PatTuple => {
                        for el in n.children_with_tokens() {
                            if let glyim_syntax::SyntaxElement::Node(sub_n) = el
                                && matches!(
                                    sub_n.kind(),
                                    SyntaxKind::PatIdent
                                        | SyntaxKind::PatWild
                                        | SyntaxKind::PatLit
                                        | SyntaxKind::PatTuple
                                        | SyntaxKind::PatStruct
                                        | SyntaxKind::PatOr
                                        | SyntaxKind::UsePath
                                        | SyntaxKind::PatRange
                                        | SyntaxKind::PatSlice
                                )
                                && let Some(pat_id) =
                                    lower_pat(&sub_n, interner, pats, pat_spans, diags)
                            {
                                let field_name = {
                                    let s = sub_n.text().to_string();
                                    interner.intern(s.trim())
                                };
                                fields.push((field_name, pat_id));
                            }
                        }
                    }
                    glyim_syntax::SyntaxElement::Node(n) if n.kind() == SyntaxKind::PatIdent => {
                        let r = n.text_range();
                        let (s, e) = (u32::from(r.start()), u32::from(r.end()));
                        if consumed.iter().any(|(cs, ce)| *cs <= s && e <= *ce) {
                            continue;
                        }
                        let field_name_text = first_ident_text(n).unwrap_or_default();
                        let name = interner.intern(&field_name_text);
                        let mut has_colon = false;
                        let mut subpattern_node = None;
                        let siblings: Vec<glyim_syntax::SyntaxElement> =
                            node.children_with_tokens().collect();
                        for (i, el) in siblings.iter().enumerate() {
                            if let glyim_syntax::SyntaxElement::Node(sn) = el
                                && *sn == *n
                            {
                                for sibling in siblings.iter().skip(i + 1) {
                                    match sibling {
                                        glyim_syntax::SyntaxElement::Token(t)
                                            if t.kind() == SyntaxKind::Colon =>
                                        {
                                            has_colon = true;
                                        }
                                        glyim_syntax::SyntaxElement::Token(t)
                                            if t.kind().is_trivia()
                                                || t.kind() == SyntaxKind::KwRef
                                                || t.kind() == SyntaxKind::KwMut =>
                                        {
                                            continue;
                                        }
                                        glyim_syntax::SyntaxElement::Node(pn)
                                            if matches!(
                                                pn.kind(),
                                                SyntaxKind::PatIdent
                                                    | SyntaxKind::PatWild
                                                    | SyntaxKind::PatLit
                                                    | SyntaxKind::PatTuple
                                                    | SyntaxKind::PatStruct
                                                    | SyntaxKind::PatOr
                                                    | SyntaxKind::PatRange
                                                    | SyntaxKind::PatSlice
                                                    | SyntaxKind::PatRef
                                            ) =>
                                        {
                                            if has_colon {
                                                subpattern_node = Some(pn.clone());
                                            }
                                            break;
                                        }
                                        _ => break,
                                    }
                                }
                                break;
                            }
                        }
                        if has_colon {
                            if let Some(sub_n) = subpattern_node
                                && let Some(pat_id) =
                                    lower_pat(&sub_n, interner, pats, pat_spans, diags)
                            {
                                let sr = sub_n.text_range();
                                consumed.insert((u32::from(sr.start()), u32::from(sr.end())));
                                fields.push((name, pat_id));
                            }
                        } else {
                            // T174-PATCHED [HIRX-5]: query mutability on the
                            // *field's own* PatIdent node, not on the
                            // enclosing PatStruct. `pat_ident_mutability`
                            // scans a node's own children and its
                            // immediately-preceding sibling, so calling it
                            // on the whole struct reported `mut` for every
                            // shorthand binding whenever any *other* field
                            // carried `mut` (or when the outer `let mut x
                            // = ...` preceded the struct pattern).
                            let binding_id = push_pat(
                                pats,
                                pat_spans,
                                n,
                                Pat::Binding {
                                    name,
                                    mutability: pat_ident_mutability(n),
                                    subpattern: None,
                                },
                            );
                            fields.push((name, binding_id));
                        }
                    }
                    glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::DotDot => {
                        rest = true;
                    }
                    _ => {}
                }
            }

            let path = path?;
            Some(push_pat(
                pats,
                pat_spans,
                node,
                Pat::Struct { path, fields, rest },
            ))
        }
        SyntaxKind::UsePath => {
            let mut segments = Vec::new();
            for el in node.children_with_tokens() {
                if let glyim_syntax::SyntaxElement::Token(t) = el
                    && t.kind() == SyntaxKind::Ident
                {
                    segments.push(PathSegment {
                        name: interner.intern(t.text()),
                        generic_args: None,
                    });
                }
            }
            if segments.is_empty() {
                return None;
            }
            let path = HirPath {
                segments,
                kind: PathKind::Plain,
            };
            Some(push_pat(pats, pat_spans, node, Pat::Path(path)))
        }
        SyntaxKind::PathExpr => {
            let mut segments = Vec::new();
            for el in node.children_with_tokens() {
                if let glyim_syntax::SyntaxElement::Token(t) = el
                    && t.kind() == SyntaxKind::Ident
                {
                    segments.push(PathSegment {
                        name: interner.intern(t.text()),
                        generic_args: None,
                    });
                }
            }
            if segments.is_empty() {
                return None;
            }
            let path = HirPath {
                segments,
                kind: PathKind::Plain,
            };
            Some(push_pat(pats, pat_spans, node, Pat::Path(path)))
        }
        SyntaxKind::PatRef => {
            // `ref x` / `ref mut x`. The parser wraps them in a `PatRef`
            // node containing the `KwRef` token (plus optional `KwMut`)
            // followed by the inner `PatIdent`. Lower the inner pattern,
            // then — when it is a plain binding — rebuild it as a
            // `RefBinding` so typeck/LIR know to bind a reference.
            let ref_mutability = if node
                .children_with_tokens()
                .any(|el| el.as_token().is_some_and(|t| t.kind() == SyntaxKind::KwMut))
            {
                Mutability::Mut
            } else {
                Mutability::Not
            };
            let inner = node.children().find(|ch| {
                matches!(
                    ch.kind(),
                    SyntaxKind::PatIdent
                        | SyntaxKind::PatWild
                        | SyntaxKind::PatLit
                        | SyntaxKind::PatTuple
                        | SyntaxKind::PatStruct
                        | SyntaxKind::PatOr
                        | SyntaxKind::PatRange
                        | SyntaxKind::PatSlice
                        | SyntaxKind::PatRef
                )
            });
            let inner = inner?;
            let inner_id = lower_pat(&inner, interner, pats, pat_spans, diags)?;
            let rebound = match pats[inner_id].clone() {
                Pat::Binding {
                    name, subpattern, ..
                } => Some(Pat::RefBinding {
                    name,
                    mutability: Mutability::Not,
                    ref_mutability,
                    subpattern,
                }),
                // `ref` on a non-binding inner pattern (`ref (a, b)`):
                // fall back to the inner pattern as-lowered.
                _ => None,
            };
            match rebound {
                Some(rb) => {
                    pats[inner_id] = rb;
                    Some(inner_id)
                }
                None => Some(inner_id),
            }
        }
        _ => {
            diags.push(GlyimDiagnostic::internal_error(format!(
                "unhandled pattern kind: {:?}",
                node.kind()
            )));
            None
        }
    }
}
