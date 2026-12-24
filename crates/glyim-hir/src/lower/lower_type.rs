use glyim_core::interner::Interner;
use glyim_core::path::PathKind;
use glyim_core::primitives::Mutability;
use glyim_syntax::{SyntaxKind, SyntaxNode};

use crate::{ConstRef, Literal, Path as HirPath, PathSegment, TypeRef};

use super::is_type_node;

pub(crate) fn lower_type_ref(node: &SyntaxNode, interner: &mut Interner) -> Option<TypeRef> {
    match node.kind() {
        SyntaxKind::PathType => {
            // Parenthesized `Fn`-trait bound: `FnOnce(A) -> B`,
            // `FnMut(A) -> B`, `Fn(A) -> B`. The parser emits a `PathType`
            // containing `UsePath(<FnTrait>)`, a `GenericArgList(A)` holding
            // the parenthesized parameter types, an `Arrow`, and a trailing
            // `PathType(B)` for the return. `lower_path_from_type` alone
            // treats `B` as a generic *argument* of the trait — `FnOnce<i32>`
            // — silently dropping the arrow shape. Special-case it here into
            // `TypeRef::Fn { params, ret }`, matching how a bare
            // `fn(A) -> B` type node already lowers.
            if node
                .children_with_tokens()
                .any(|el| el.kind() == SyntaxKind::Arrow)
            {
                let mut params = Vec::new();
                let mut ret = None;
                let mut after_arrow = false;
                for child in node.children_with_tokens() {
                    match child.kind() {
                        SyntaxKind::Arrow => after_arrow = true,
                        SyntaxKind::GenericArgList => {
                            if let Some(n) = child.as_node() {
                                for inner in n.children() {
                                    if is_type_node(&inner) {
                                        if let Some(t) = lower_type_ref(&inner, interner) {
                                            params.push(t);
                                        }
                                    }
                                }
                            }
                        }
                        _ => {
                            if let Some(n) = child.as_node()
                                && is_type_node(n)
                            {
                                if after_arrow {
                                    ret = lower_type_ref(n, interner).map(Box::new);
                                } else {
                                    params.push(
                                        lower_type_ref(n, interner).unwrap_or(TypeRef::Error),
                                    );
                                }
                            }
                        }
                    }
                }
                return Some(TypeRef::Fn { params, ret });
            }
            let path = lower_path_from_type(node, interner)?;
            Some(TypeRef::Path(path))
        }
        SyntaxKind::RefType => {
            let inner_node = node.children().find(is_type_node)?;
            let inner = lower_type_ref(&inner_node, interner)?;
            let mutability = if node.children_with_tokens().any(|c| {
                matches!(&c, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwMut)
            }) { Mutability::Mut } else { Mutability::Not };
            let lifetime = node.children_with_tokens().find_map(|c| match c {
                glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Lifetime => {
                    Some(interner.intern(t.text()))
                }
                glyim_syntax::SyntaxElement::Node(n) if n.kind() == SyntaxKind::Lifetime => {
                    n.first_token().map(|t| interner.intern(t.text()))
                }
                _ => None,
            });
            Some(TypeRef::Ref {
                inner: Box::new(inner),
                mutability,
                lifetime,
            })
        }
        SyntaxKind::ForType => {
            let mut lifetimes = Vec::new();
            for child in node.children_with_tokens() {
                if let Some(tok) = child.as_token() {
                    if tok.kind() == SyntaxKind::Lifetime {
                        lifetimes.push(interner.intern(tok.text()));
                    }
                } else if let Some(n) = child.as_node() {
                    if n.kind() == SyntaxKind::Lifetime {
                        if let Some(tok) = n.first_token() {
                            lifetimes.push(interner.intern(tok.text()));
                        }
                    }
                }
            }
            let inner = node
                .children()
                .find(is_type_node)
                .and_then(|n| lower_type_ref(&n, interner))?;
            Some(TypeRef::For {
                lifetimes,
                inner: Box::new(inner),
            })
        }
        SyntaxKind::RawPtrType => {
            // `*const T` / `*mut T`. The `mut` keyword governs the mutability
            // of the pointee (not the pointer binding).
            let inner_node = node.children().find(is_type_node)?;
            let inner = lower_type_ref(&inner_node, interner)?;
            let mutability = if node.children_with_tokens().any(|c| {
                matches!(&c, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwMut)
            }) { Mutability::Mut } else { Mutability::Not };
            Some(TypeRef::RawPtr {
                inner: Box::new(inner),
                mutability,
            })
        }
        SyntaxKind::FnType => {
            let mut params = Vec::new();
            let mut ret = None;
            let mut after_arrow = false;
            for child in node.children_with_tokens() {
                if child.kind() == SyntaxKind::Arrow {
                    after_arrow = true;
                    continue;
                }
                if let Some(n) = child.as_node() {
                    if is_type_node(n) {
                        if let Some(ty) = lower_type_ref(n, interner) {
                            if after_arrow {
                                ret = Some(Box::new(ty));
                            } else {
                                params.push(ty);
                            }
                        }
                    }
                }
            }
            Some(TypeRef::Fn { params, ret })
        }
        SyntaxKind::SliceType => {
            let inner = node
                .children()
                .find(is_type_node)
                .and_then(|n| lower_type_ref(&n, interner))?;
            Some(TypeRef::Slice(Box::new(inner)))
        }
        SyntaxKind::ArrayType => {
            let mut inner = None;
            let mut len = None;
            for child in node.children() {
                if is_type_node(&child) {
                    inner = lower_type_ref(&child, interner);
                } else if child.kind() == SyntaxKind::LitExpr {
                    let text = child
                        .first_token()
                        .map(|t| t.text().to_string())
                        .unwrap_or_default();
                    if let Ok(n) = text.parse::<u128>() {
                        len = Some(ConstRef::Literal(Literal::Uint(n, None)));
                    } else if let Ok(n) = text.parse::<i128>() {
                        len = Some(ConstRef::Literal(Literal::Int(n, None)));
                    } else {
                        len = Some(ConstRef::Error);
                    }
                }
            }
            let inner = inner?;
            Some(TypeRef::Array {
                inner: Box::new(inner),
                len: len.unwrap_or(ConstRef::Error),
            })
        }
        SyntaxKind::TupleType => {
            let mut elems = Vec::new();
            for child in node.children().filter(is_type_node) {
                if let Some(ty) = lower_type_ref(&child, interner) {
                    elems.push(ty);
                }
            }
            Some(TypeRef::Tuple(elems))
        }
        SyntaxKind::NeverType => Some(TypeRef::Never),
        SyntaxKind::InferType => Some(TypeRef::Infer),
        SyntaxKind::DynType => {
            let inner = node.children().find(is_type_node);
            let inner_ref = if let Some(ty_node) = inner {
                lower_type_ref(&ty_node, interner)
            } else {
                let path = lower_path_from_type(node, interner)?;
                Some(TypeRef::Path(path))
            };
            inner_ref.map(|r| TypeRef::Dyn(Box::new(r)))
        }
        _ => {
            // Unhandled syntax node kind: this function runs on partially
            // recovered trees where an unexpected node kind is a recoverable
            // parse artefact, not a fatal invariant violation. Return `None`
            // so callers fall back to their error-recovery path rather than
            // panicking the compiler.
            None
        }
    }
}

pub(crate) fn lower_path_from_type(node: &SyntaxNode, interner: &mut Interner) -> Option<HirPath> {
    // NOTE: generic args belong to the *preceding* path segment; type nodes
    // emitted by parse_type_arg_list are siblings of the Ident tokens.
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
                    if let glyim_syntax::SyntaxElement::Token(tt) = t
                        && (tt.kind() == SyntaxKind::Ident
                            || tt.kind() == SyntaxKind::KwSelf
                            || tt.kind() == SyntaxKind::KwSuper
                            || tt.kind() == SyntaxKind::KwCrate)
                    {
                        flush_pending(&mut segments, &mut pending_args);
                        segments.push(PathSegment {
                            name: interner.intern(tt.text()),
                            generic_args: None,
                        });
                    }
                }
            }
            glyim_syntax::SyntaxElement::Node(n) if super::is_type_node(&n) => {
                if let Some(ty) = lower_type_ref(&n, interner) {
                    pending_args.push(ty);
                }
            }
            _ => {}
        }
    }
    flush_pending(&mut segments, &mut pending_args);
    if segments.is_empty() {
        None
    } else {
        Some(HirPath {
            segments,
            kind: PathKind::Plain,
        })
    }
}
