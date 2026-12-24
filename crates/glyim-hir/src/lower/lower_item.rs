use glyim_core::arena::IndexVec;
use glyim_core::def_id::LocalDefId;
use glyim_core::interner::{Interner, Name};
use glyim_core::primitives::*;
use glyim_diag::GlyimDiagnostic;
use glyim_span::Span;
use glyim_syntax::{SyntaxKind, SyntaxNode};

/// §3.5.30: detect whether a `fn` node was declared `unsafe`. The parser
/// emits `KwUnsafe` as a *sibling* of the `FnDef` node (`parse_item` bumps
/// the keyword before `start_node`), so we walk `prev_sibling_or_token`,
/// skipping trivia, and stop at the first non-trivia token. Same technique
/// as the free-fn `is_unsafe` detection in the `ItemKind::Fn` lowering.
pub(crate) fn detect_kw_unsafe_sibling(node: &SyntaxNode) -> bool {
    let mut prev = node.prev_sibling_or_token();
    while let Some(el) = prev {
        match el {
            glyim_syntax::SyntaxElement::Token(t) => {
                if t.kind() == SyntaxKind::KwUnsafe {
                    return true;
                }
                if !t.kind().is_trivia() {
                    return false;
                }
                prev = t.prev_sibling_or_token();
            }
            glyim_syntax::SyntaxElement::Node(_) => return false,
        }
    }
    false
}

/// §3.5.30 attribute resolution, layer 2: collect `Attribute` sibling
/// nodes immediately preceding `node`. Walks backwards through trivia
/// until the first non-`Attribute`, non-trivia element.
pub(crate) fn collect_attributes(
    node: &SyntaxNode,
    interner: &mut Interner,
) -> Vec<crate::Attribute> {
    let mut attrs_rev: Vec<crate::Attribute> = Vec::new();
    let mut prev = node.prev_sibling_or_token();
    while let Some(el) = prev {
        match el {
            glyim_syntax::SyntaxElement::Node(n) => {
                if n.kind() != SyntaxKind::Attribute {
                    break;
                }
                attrs_rev.push(lower_attribute_node(&n, interner));
                prev = n.prev_sibling_or_token();
            }
            glyim_syntax::SyntaxElement::Token(t) => {
                if !t.kind().is_trivia() {
                    break;
                }
                prev = t.prev_sibling_or_token();
            }
        }
    }
    attrs_rev.reverse();
    attrs_rev
}

/// Lower one `Attribute` syntax node into a structured HIR [`Attribute`].
fn lower_attribute_node(node: &SyntaxNode, interner: &mut Interner) -> crate::Attribute {
    let mut is_inner = false;
    let mut path: Vec<crate::Name> = Vec::new();
    let mut args: Option<String> = None;
    let mut saw_hash = false;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(t) => match t.kind() {
                SyntaxKind::Hash => saw_hash = true,
                SyntaxKind::Bang if saw_hash => is_inner = true,
                _ => {}
            },
            glyim_syntax::SyntaxElement::Node(n) => match n.kind() {
                SyntaxKind::UsePath => {
                    for el2 in n.children_with_tokens() {
                        if let glyim_syntax::SyntaxElement::Token(t2) = el2 {
                            if t2.kind() == SyntaxKind::Ident {
                                path.push(interner.intern(t2.text()));
                            }
                        }
                    }
                }
                SyntaxKind::AttrList => {
                    let text = n.text().to_string();
                    let trimmed = text
                        .strip_prefix('(')
                        .and_then(|s| s.strip_suffix(')'))
                        .unwrap_or(&text)
                        .trim()
                        .to_string();
                    args = Some(trimmed);
                }
                _ => {}
            },
        }
    }
    crate::Attribute {
        path,
        args,
        is_inner,
    }
}
use rustc_hash::FxHashMap;

use crate::{
    AssociatedTy, Body, BodyId, ConstItem, EnumItem, Field, FnItem, GenericParam, GenericParamKind,
    ImplItem, ImplMethod, Item, ItemId, ItemKind, ModItem, Param, Pat, PatId, Path, StaticItem,
    StructItem, TraitItem, TraitMethod, TypeAliasItem, TypeRef, Variant, Visibility,
};

/// Collect generic type parameters from a `TypeParamList` child node (e.g. the
/// `<T, U>` of `struct S<T, U>` / `enum E<T>` / `fn f<T>`). The parser emits a
/// `TypeParamList` of `TypeParam` nodes; a type-param whose body is a bare
/// identifier exposes its name only as a *token* (not a child node), so use
/// `first_ident_text`.
pub(crate) fn collect_generic_params(
    node: &SyntaxNode,
    interner: &mut Interner,
) -> Vec<GenericParam> {
    let mut generic_params = Vec::new();
    let mut lifetime_params = Vec::new();
    let mut impl_trait_index = 0u32;
    if let Some(tp_list) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::TypeParamList)
    {
        for tp in tp_list
            .children()
            .filter(|c| c.kind() == SyntaxKind::TypeParam)
        {
            // Lifetime parameters (`<'a>`) arrive as a bare Lifetime leaf
            // inside the `TypeParam` node. Record them so later passes (the
            // HRTB lifetime-scope check) know which lifetimes the item
            // introduces. Appended after the type parameters so existing
            // `ParamTy` indices stay stable.
            let lifetime_tok = tp.children_with_tokens().find_map(|el| match el {
                glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Lifetime => {
                    Some(t)
                }
                glyim_syntax::SyntaxElement::Node(n) if n.kind() == SyntaxKind::Lifetime => {
                    n.first_token()
                }
                _ => None,
            });
            if let Some(lt) = lifetime_tok {
                lifetime_params.push(GenericParam {
                    name: interner.intern(lt.text()),
                    kind: GenericParamKind::Lifetime,
                    span: node_span(&tp),
                });
                continue;
            }
            if let Some(name_str) = first_ident_text(&tp) {
                let name = interner.intern(&name_str);
                // Capture trait bounds declared after `:`, e.g. the `MyFuture`
                // in `F: MyFuture`. The bound is a type node child of the
                // `TypeParam` (the `:` itself is a token, not a node).
                let bounds: Vec<TypeRef> = tp
                    .children()
                    .filter(is_type_node)
                    .filter_map(|b| lower_type_ref(&b, interner))
                    .collect();
                generic_params.push(GenericParam {
                    name,
                    kind: GenericParamKind::Type {
                        default: None,
                        bounds,
                    },
                    span: node_span(&tp),
                });
            }
        }
    }
    // `impl Trait` in argument position is lowered as an ordinary `Param`
    // whose `ImplTraitType` child `lower_type_ref` drops, so its bounds are
    // invisible to `register_bounds` (an `impl FnOnce()` parameter could not
    // be called: "call to non-function type"). Synthesize the anonymous
    // generic parameter `resolve_fn_sig` mints for it (`__impl_trait_N`, in
    // parameter order) carrying the declared bounds, so the Fn-trait
    // signature gets registered under the same name.
    generic_params.extend(lifetime_params);
    if let Some(param_list) = node.children().find(|c| c.kind() == SyntaxKind::ParamList) {
        for param in param_list
            .children()
            .filter(|c| c.kind() == SyntaxKind::Param)
        {
            let Some(bound) = param
                .children()
                .find(|c| c.kind() == SyntaxKind::ImplTraitType)
            else {
                continue;
            };
            let bounds: Vec<TypeRef> = bound
                .children()
                .filter(is_type_node)
                .filter_map(|b| lower_type_ref(&b, interner))
                .collect();
            generic_params.push(GenericParam {
                name: interner.intern(&format!("__impl_trait_{impl_trait_index}")),
                kind: GenericParamKind::Type {
                    default: None,
                    bounds,
                },
                span: node_span(&param),
            });
            impl_trait_index += 1;
        }
    }
    generic_params
}
use super::{
    first_ident_text, first_ident_text_with_depth, is_type_node, lower_expr::lower_block_to_expr,
    lower_expr::lower_expr, lower_type::lower_path_from_type, lower_type::lower_type_ref,
    next_local_def_id, node_span,
};

/// Collect every `where` predicate on `node` into HIR `WhereClause`s.
///
/// The parser emits `WhereClause -> WherePredicate{ PathType ':' Bound{ PathType } (+ Bound)* }`
/// but lowering previously discarded the entire `WhereClause` node (every
/// item constructor passed `Vec::new()`), so the bound table never saw them
/// and trait-method dispatch on `where`-bound params failed.
pub(crate) fn collect_where_clauses(
    node: &SyntaxNode,
    interner: &mut Interner,
) -> Vec<crate::where_clause::WhereClause> {
    let Some(wc) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::WhereClause)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for pred in wc
        .children()
        .filter(|c| c.kind() == SyntaxKind::WherePredicate)
    {
        // The predicate's self type is the first type-node child; the
        // bounds are `Bound` nodes that each wrap a type node.
        let mut self_ty: Option<TypeRef> = None;
        let mut bounds: Vec<crate::where_clause::TraitBound> = Vec::new();
        for child in pred.children() {
            match child.kind() {
                SyntaxKind::Bound => {
                    if let Some(tn) = child.children().find(is_type_node) {
                        let mut bounded = lower_type_ref(&tn, interner);
                        let mut lifetimer_binder = Vec::new();
                        let mut inner_tn = tn.clone();
                        if let Some(TypeRef::For { lifetimes, inner }) = bounded {
                            lifetimer_binder = lifetimes;
                            bounded = Some(*inner);
                            if let Some(n) = tn.children().find(is_type_node) {
                                inner_tn = n;
                            }
                        }
                        match bounded {
                            Some(TypeRef::Path(path)) => {
                                bounds.push(crate::where_clause::TraitBound {
                                    trait_path: path,
                                    lifetimes: lifetimer_binder,
                                    span: node_span(&child),
                                    fn_shape: None,
                                });
                            }
                            Some(f @ TypeRef::Fn { .. }) => {
                                // Preserve a parenthesized Fn shape; also
                                // recover its trait path (`Fn`/`FnMut`/`FnOnce`)
                                // from the type node so the bound still names
                                // the trait.
                                if let Some(path) = lower_path_from_type(&inner_tn, interner) {
                                    bounds.push(crate::where_clause::TraitBound {
                                        trait_path: path,
                                        lifetimes: lifetimer_binder,
                                        span: node_span(&child),
                                        fn_shape: Some(f),
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ if is_type_node(&child) && self_ty.is_none() => {
                    self_ty = lower_type_ref(&child, interner);
                }
                _ => {}
            }
        }
        if let Some(ty) = self_ty {
            out.push(crate::where_clause::WhereClause {
                ty,
                bounds,
                span: node_span(&pred),
            });
        }
    }
    out
}

pub(crate) fn collect_struct_fields(
    node: &SyntaxNode,
    interner: &mut Interner,
) -> Option<(Name, Vec<Name>)> {
    let name_str = first_ident_text(node)?;
    let name = interner.intern(&name_str);
    let mut fields = Vec::new();
    let tokens: Vec<_> = node.children_with_tokens().collect();
    let mut i = 0;
    while i < tokens.len() {
        if let glyim_syntax::SyntaxElement::Token(t) = &tokens[i]
            && t.kind() == SyntaxKind::Ident
            && i + 2 < tokens.len()
            && let glyim_syntax::SyntaxElement::Token(col) = &tokens[i + 1]
            && col.kind() == SyntaxKind::Colon
        {
            fields.push(interner.intern(t.text()));
            i += 3;
            continue;
        }
        i += 1;
    }
    Some((name, fields))
}

pub(crate) fn lower_fn_def(
    node: &SyntaxNode,
    interner: &mut Interner,
    local_def_counter: &mut usize,
    item_id_counter: &mut usize,
    bodies: &mut IndexVec<BodyId, Body>,
    body_owners: &mut IndexVec<BodyId, LocalDefId>,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<Item> {
    let name_str = first_ident_text(node)?;
    let name = interner.intern(&name_str);

    let mut params = Vec::new();
    let mut return_ty = None;
    let owner = next_local_def_id(local_def_counter);
    let mut body_params = Vec::new();

    // Temporary pats storage for parameters (will be moved into body if present)
    let mut temp_pats = IndexVec::new();
    let mut temp_pat_spans: IndexVec<PatId, Span> = IndexVec::new();

    // Collect parameters
    for child in node.children() {
        if child.kind() == SyntaxKind::ParamList {
            for param_node in child.children().filter(|c| c.kind() == SyntaxKind::Param) {
                let (p, pat_id) =
                    lower_param(&param_node, interner, &mut temp_pats, &mut temp_pat_spans);
                params.push(p);
                body_params.push(pat_id);
            }
        }
    }

    // Collect generic type parameters (plan §9.A): the parser emits a
    // `TypeParamList` of `TypeParam` nodes for `fn f<T, U>(...)`. Previously
    // this was hardcoded to `Vec::new()`, so a generic parameter name like `T`
    // never reached typeck and resolved as `unresolved type T`. A `TypeParam`
    // whose body is a bare identifier exposes that name only as a *token*
    // (not a child node), so use `first_ident_text`, which scans
    // `children_with_tokens`.
    let mut generic_params = Vec::new();
    if let Some(tp_list) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::TypeParamList)
    {
        for tp in tp_list
            .children()
            .filter(|c| c.kind() == SyntaxKind::TypeParam)
        {
            let lifetime_tok = tp.children_with_tokens().find_map(|el| match el {
                glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Lifetime => {
                    Some(t)
                }
                glyim_syntax::SyntaxElement::Node(n) if n.kind() == SyntaxKind::Lifetime => {
                    n.first_token()
                }
                _ => None,
            });
            if let Some(lt) = lifetime_tok {
                generic_params.push(crate::GenericParam {
                    name: interner.intern(lt.text()),
                    kind: crate::GenericParamKind::Lifetime,
                    span: node_span(&tp),
                });
                continue;
            }
            if let Some(name_str) = first_ident_text(&tp) {
                let name = interner.intern(&name_str);
                let bounds: Vec<TypeRef> = tp
                    .children()
                    .filter(is_type_node)
                    .filter_map(|b| lower_type_ref(&b, interner))
                    .collect();
                generic_params.push(crate::GenericParam {
                    name,
                    kind: crate::GenericParamKind::Type {
                        default: None,
                        bounds,
                    },
                    span: node_span(&tp),
                });
            }
        }
    }

    // `impl Trait` parameters: synthesize the anonymous generic params
    // (`__impl_trait_N`, in parameter order) carrying their bounds, mirroring
    // `collect_generic_params`, so `register_bounds` records e.g. the
    // `FnOnce` signature of an `impl FnOnce()` parameter.
    {
        let mut impl_trait_index = 0u32;
        if let Some(param_list) = node.children().find(|c| c.kind() == SyntaxKind::ParamList) {
            for param in param_list
                .children()
                .filter(|c| c.kind() == SyntaxKind::Param)
            {
                let Some(bound) = param
                    .children()
                    .find(|c| c.kind() == SyntaxKind::ImplTraitType)
                else {
                    continue;
                };
                let bounds: Vec<TypeRef> = bound
                    .children()
                    .filter(is_type_node)
                    .filter_map(|b| lower_type_ref(&b, interner))
                    .collect();
                generic_params.push(crate::GenericParam {
                    name: interner.intern(&format!("__impl_trait_{impl_trait_index}")),
                    kind: crate::GenericParamKind::Type {
                        default: None,
                        bounds,
                    },
                    span: node_span(&param),
                });
                impl_trait_index += 1;
            }
        }
    }

    // Parse return type
    let mut arrow_seen = false;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Arrow => {
                arrow_seen = true;
            }
            glyim_syntax::SyntaxElement::Node(n) if arrow_seen && is_type_node(&n) => {
                return_ty = lower_type_ref(&n, interner);
                arrow_seen = false;
            }
            _ => {}
        }
    }

    // Body or foreign
    let body_id = if let Some(block_node) = node.children().find(|c| c.kind() == SyntaxKind::Block)
    {
        tracing::debug!("Found Block node in FnDef, lowering to expr");
        let mut body = Body {
            unsafe_blocks: rustc_hash::FxHashSet::default(),
            owner,
            exprs: IndexVec::new(),
            pats: temp_pats,
            pat_spans: temp_pat_spans,
            params: body_params,
            span: node_span(node),
            expr_spans: IndexVec::new(),
        };
        lower_block_to_expr(&block_node, interner, &mut body, diags, struct_field_map);
        let bid = bodies.push(body);
        body_owners.push(owner);
        Some(bid)
    } else {
        tracing::debug!("FnDef without Block node treated as foreign function");
        None
    };

    let id = ItemId::from_usize(*item_id_counter);
    *item_id_counter += 1;

    // Plan §6.1: detect `const fn` / `async fn` modifiers (the parser embeds
    // the leading modifier keyword token inside the FnDef node, before `fn`).
    let mut is_const = false;
    let mut is_async = false;
    // §3.5.25: `unsafe fn` is different — `parse_item` calls `self.bump()`
    // on `KwUnsafe` *before* `self.start_node(SyntaxKind::FnDef)`, so the
    // keyword is a **sibling** of the FnDef node, not a child. Iterating
    // `node.children_with_tokens()` never sees it. Before this fix,
    // `is_unsafe` was hardcoded `false` on every FnItem — a field that lied.
    // No downstream consumer reads it today (grep: only construction sites
    // and tests), so the bug was latent; populating it correctly makes the
    // field trustworthy for a future `unsafe` audit.
    //
    // Walk `prev_sibling_or_token`, skipping trivia, and stop at the first
    // non-trivia token. Precedent for this walk: `lower_pat.rs:41`, which
    // uses `prev_sibling_or_token` for pattern modifiers.
    let mut is_unsafe = false;
    {
        let mut prev = node.prev_sibling_or_token();
        while let Some(el) = prev {
            match el {
                glyim_syntax::SyntaxElement::Token(t) => {
                    if t.kind() == SyntaxKind::KwUnsafe {
                        is_unsafe = true;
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
    let mut abi: Option<Name> = None;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(t) => match t.kind() {
                SyntaxKind::KwFn => break,
                SyntaxKind::KwConst => is_const = true,
                SyntaxKind::KwAsync => is_async = true,
                SyntaxKind::KwExtern => {
                    // An `extern "C"` fn. The ABI string literal (if any) is a
                    // sibling token inside the FnDef node (unstub-5 Phase 4).
                    if let Some(next) = node
                        .children_with_tokens()
                        .find(|c| c.kind() == SyntaxKind::StringLit)
                        && let glyim_syntax::SyntaxElement::Token(st) = next
                    {
                        // Strip the surrounding quotes from the string
                        // literal so the ABI name is `C`, not `"C"`.
                        let text = st.text();
                        let trimmed = text
                            .strip_prefix('"')
                            .and_then(|t| t.strip_suffix('"'))
                            .unwrap_or(text);
                        abi = Some(interner.intern(trimmed));
                    }
                    if abi.is_none() {
                        // Bare `extern fn` defaults to the C ABI.
                        abi = Some(interner.intern("C"));
                    }
                }
                _ => {}
            },
            glyim_syntax::SyntaxElement::Node(_) => {}
        }
    }

    Some(Item {
        id,
        name,
        kind: ItemKind::Fn(FnItem {
            params,
            return_ty,
            body: body_id,
            is_unsafe,
            is_async,
            is_const,
            generic_params,
            where_clauses: collect_where_clauses(node, interner),
            abi,
            attrs: collect_attributes(node, interner),
        }),
        visibility: Visibility::Inherited,
        span: node_span(node),
    })
}
pub(crate) fn lower_param(
    node: &SyntaxNode,
    interner: &mut Interner,
    pats: &mut IndexVec<PatId, Pat>,
    pat_spans: &mut IndexVec<PatId, Span>,
) -> (Param, PatId) {
    let name_text = first_ident_text_with_depth(node).unwrap_or_else(|| "_".to_string());
    let name = interner.intern(&name_text);
    let ty = node
        .children()
        .find(is_type_node)
        .and_then(|n| lower_type_ref(&n, interner))
        .map(|t| {
            // `&mut self` parses as `Param { And, KwMut, RefType(self) }` —
            // the `mut` token is a SIBLING of `RefType`, not a child, so
            // `lower_type_ref`'s `RefType` arm (which scans *its own*
            // children for `KwMut`) produced `Ref { mutability: Not }`.
            // That typed every `&mut self` receiver as `&Self`, so
            // `self.x = ..` / `self.field_method(..)` reported
            // "mismatched mutability: Not vs Mut".
            if let TypeRef::Ref {
                inner,
                mutability,
                lifetime,
            } = t
            {
                let has_mut = node.children_with_tokens().any(|c| {
                    matches!(&c, glyim_syntax::SyntaxElement::Token(t)
                        if t.kind() == SyntaxKind::KwMut)
                });
                TypeRef::Ref {
                    inner,
                    mutability: if has_mut { Mutability::Mut } else { mutability },
                    lifetime,
                }
            } else {
                t
            }
        });
    let pat = if name_text == "_" {
        Pat::Wild
    } else {
        let mutability = if node.children_with_tokens().any(
            |c| matches!(&c, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwMut),
        ) {
            Mutability::Mut
        } else {
            Mutability::Not
        };
        Pat::Binding {
            name,
            mutability,
            subpattern: None,
        }
    };
    let pat_id = pats.push(pat);
    // T053-PATCHED [LSP-4]: record the source span for this parameter
    // pattern so LSP rename can edit the real range.
    pat_spans.push(crate::lower::node_span(node));
    (
        Param {
            name,
            ty,
            span: node_span(node),
        },
        pat_id,
    )
}

pub(crate) fn lower_struct_def(
    node: &SyntaxNode,
    interner: &mut Interner,
    _local_def_counter: &mut usize,
    item_id_counter: &mut usize,
) -> Option<Item> {
    let name_str = first_ident_text(node)?;
    let name = interner.intern(&name_str);
    let mut fields = Vec::new();
    let kind;
    // Skip trivia tokens (whitespace/comments): the frontend now emits them
    // into the tree so byte offsets match the source, so the
    // [Ident, Colon, TypeNode] field pattern is no longer contiguous.
    let tokens: Vec<_> = node
        .children_with_tokens()
        .filter(|el| !el.kind().is_trivia())
        .collect();
    let mut i = 0;
    let mut has_fields = false;
    while i < tokens.len() {
        if let glyim_syntax::SyntaxElement::Token(t) = &tokens[i]
            && t.kind() == SyntaxKind::Ident
            && i + 2 < tokens.len()
            && let glyim_syntax::SyntaxElement::Token(col) = &tokens[i + 1]
            && col.kind() == SyntaxKind::Colon
            && let glyim_syntax::SyntaxElement::Node(ty) = &tokens[i + 2]
            && is_type_node(ty)
        {
            let fname = interner.intern(t.text());
            // T085-PATCHED [HIRX-4]: recover from a failed type lower
            // instead of aborting the whole struct item. Previously
            // `?` returned `None` and the entire `ItemKind::Struct`
            // disappeared from the HIR, turning one bad field into a
            // cascade of misleading "unresolved name" errors.
            let fty = lower_type_ref(ty, interner).unwrap_or(TypeRef::Error);
            fields.push(Field {
                name: fname,
                ty: fty,
                span: node_span(node),
            });
            has_fields = true;
            i += 3;
            continue;
        }
        i += 1;
    }
    if has_fields {
        kind = StructKind::Record;
    } else {
        let mut tuple_types = Vec::new();
        for child in node.children() {
            if child.kind() == SyntaxKind::TupleType {
                for ty_node in child.children().filter(is_type_node) {
                    if let Some(fty) = lower_type_ref(&ty_node, interner) {
                        tuple_types.push(fty);
                    }
                }
            }
        }
        if tuple_types.is_empty() {
            kind = StructKind::Unit;
        } else {
            for fty in tuple_types {
                fields.push(Field {
                    name: interner.intern(""),
                    ty: fty,
                    span: node_span(node),
                });
            }
            kind = StructKind::Tuple;
        }
    }
    let id = ItemId::from_usize(*item_id_counter);
    *item_id_counter += 1;
    Some(Item {
        id,
        name,
        kind: ItemKind::Struct(StructItem {
            fields,
            kind,
            generic_params: collect_generic_params(node, interner),
            where_clauses: collect_where_clauses(node, interner),
        }),
        visibility: Visibility::Inherited,
        span: node_span(node),
    })
}

pub(crate) fn lower_enum_def(
    node: &SyntaxNode,
    interner: &mut Interner,
    _local_def_counter: &mut usize,
    item_id_counter: &mut usize,
) -> Option<Item> {
    let name_str = first_ident_text(node)?;
    let name = interner.intern(&name_str);
    let mut variants = Vec::new();
    if let Some(variant_list) = node
        .children()
        .find(|c| c.kind() == SyntaxKind::VariantList)
    {
        for vnode in variant_list
            .children()
            .filter(|c| c.kind() == SyntaxKind::EnumVariant)
        {
            if let Some(variant) = lower_variant(&vnode, interner) {
                variants.push(variant);
            }
        }
    }
    let id = ItemId::from_usize(*item_id_counter);
    *item_id_counter += 1;
    Some(Item {
        id,
        name,
        kind: ItemKind::Enum(EnumItem {
            variants,
            generic_params: collect_generic_params(node, interner),
            where_clauses: collect_where_clauses(node, interner),
        }),
        visibility: Visibility::Inherited,
        span: node_span(node),
    })
}

pub(crate) fn lower_variant(node: &SyntaxNode, interner: &mut Interner) -> Option<Variant> {
    let vname_str = first_ident_text(node)?;
    let vname = interner.intern(&vname_str);
    let mut fields = Vec::new();

    let mut in_paren = false;
    let mut has_tuple = false;
    for child in node.children_with_tokens() {
        match child {
            glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::LParen => {
                in_paren = true;
            }
            glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::RParen => {
                in_paren = false;
            }
            glyim_syntax::SyntaxElement::Node(n) if in_paren && is_type_node(&n) => {
                let fty = lower_type_ref(&n, interner)?;
                fields.push(Field {
                    name: interner.intern(""),
                    ty: fty,
                    span: node_span(node),
                });
                has_tuple = true;
            }
            _ => {}
        }
    }
    let mut has_record = false;
    for child in node.children() {
        if child.kind() == SyntaxKind::FieldList {
            for fnode in child
                .children()
                .filter(|c| c.kind() == SyntaxKind::StructField)
            {
                let fname_str = first_ident_text(&fnode).unwrap_or_default();
                let fname = interner.intern(&fname_str);
                // T085-PATCHED [HIRX-4]: same recovery as above.
                let fty = fnode
                    .children()
                    .find(is_type_node)
                    .and_then(|n| lower_type_ref(&n, interner))
                    .unwrap_or(TypeRef::Error);
                fields.push(Field {
                    name: fname,
                    ty: fty,
                    span: node_span(node),
                });
                has_record = true;
            }
        }
    }
    let kind = if has_record {
        StructKind::Record
    } else if has_tuple {
        StructKind::Tuple
    } else {
        StructKind::Unit
    };
    Some(Variant {
        name: vname,
        fields,
        kind,
        span: node_span(node),
    })
}

/// Lower an `impl` block into `ItemKind::Impl`. Inherent impls
/// (`impl Foo {}`) and trait impls (`impl Trait for Foo {}`) are both
/// supported; each method is lowered to an `ImplMethod` with its own body
/// (mirroring `lower_fn_def` body lowering) so the type checker and LSP can
/// resolve method receiver types (Tier 6.4).
pub(crate) fn lower_impl_def(
    node: &SyntaxNode,
    interner: &mut Interner,
    local_def_counter: &mut usize,
    item_id_counter: &mut usize,
    bodies: &mut IndexVec<BodyId, Body>,
    body_owners: &mut IndexVec<BodyId, LocalDefId>,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<Item> {
    let mut self_ty: Option<TypeRef> = None;
    let mut trait_ref: Option<Path> = None;
    // `for` is emitted as a *token* (not a node) by the parser for
    // `impl Trait for Self`. When present, the first type node before `for`
    // is the trait and the first type node after `for` is `Self`. When absent
    // (a plain `impl Foo`), the lone type node is `Self`.
    let saw_for_token = node.children_with_tokens().any(
        |el| matches!(el, glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwFor),
    );
    if saw_for_token {
        let mut saw_for = false;
        for el in node.children_with_tokens() {
            match el {
                glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwFor => {
                    saw_for = true;
                }
                glyim_syntax::SyntaxElement::Node(child) if is_type_node(&child) => {
                    if saw_for {
                        // After `for`: this is the `Self` type.
                        if self_ty.is_none() {
                            self_ty = lower_type_ref(&child, interner);
                        }
                    } else if trait_ref.is_none() {
                        // Before `for`: this is the trait.
                        // T085-PATCHED [HIRX-4]: recover from a failed
                        // lower instead of aborting the whole impl
                        // item (which silently dropped every method
                        // and left callers with "no method" errors).
                        match lower_type_ref(&child, interner) {
                            Some(TypeRef::Path(p)) => trait_ref = Some(p),
                            Some(_) => {} // non-path trait shape: ignore
                            None => {
                                // Leave `trait_ref` unset; the impl is
                                // still lowered and downstream passes
                                // emit a targeted error for the missing
                                // trait path.
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    } else if let Some(child) = node.children().find(is_type_node) {
        self_ty = lower_type_ref(&child, interner);
    }
    let self_ty = self_ty?;

    let mut methods = Vec::new();
    for method_node in node.children().filter(|c| c.kind() == SyntaxKind::FnDef) {
        let mname_str = first_ident_text(&method_node)?;
        let mname = interner.intern(&mname_str);

        let owner = next_local_def_id(local_def_counter);
        let mut params = Vec::new();
        let mut body_params = Vec::new();
        let mut temp_pats = IndexVec::new();
        let _temp_pat_spans: IndexVec<PatId, Span> = IndexVec::new();
        let mut temp_pat_spans: IndexVec<PatId, Span> = IndexVec::new();
        for child in method_node.children() {
            if child.kind() == SyntaxKind::ParamList {
                for param_node in child.children().filter(|c| c.kind() == SyntaxKind::Param) {
                    let (p, pat_id) =
                        lower_param(&param_node, interner, &mut temp_pats, &mut temp_pat_spans);
                    params.push(p);
                    body_params.push(pat_id);
                }
            }
        }

        let mut return_ty = None;
        let mut arrow_seen = false;
        for el in method_node.children_with_tokens() {
            match el {
                glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Arrow => {
                    arrow_seen = true;
                }
                glyim_syntax::SyntaxElement::Node(n) if arrow_seen && is_type_node(&n) => {
                    return_ty = lower_type_ref(&n, interner);
                    arrow_seen = false;
                }
                _ => {}
            }
        }

        let body_id = if let Some(block_node) = method_node
            .children()
            .find(|c| c.kind() == SyntaxKind::Block)
        {
            let mut body = Body {
                unsafe_blocks: rustc_hash::FxHashSet::default(),
                owner,
                exprs: IndexVec::new(),
                pats: temp_pats,
                pat_spans: temp_pat_spans,
                params: body_params,
                span: node_span(&method_node),
                expr_spans: IndexVec::new(),
            };
            lower_block_to_expr(&block_node, interner, &mut body, diags, struct_field_map);
            let bid = bodies.push(body);
            body_owners.push(owner);
            Some(bid)
        } else {
            None
        };

        let method_is_unsafe = detect_kw_unsafe_sibling(&method_node);
        methods.push(ImplMethod {
            name: mname,
            body: body_id,
            params,
            generic_params: collect_generic_params(&method_node, interner),
            return_ty,
            is_unsafe: method_is_unsafe,
            attrs: collect_attributes(&method_node, interner),
            where_clauses: collect_where_clauses(&method_node, interner),
        });
    }

    // Derive a diagnostic name for the impl from its self type.
    let name = match &self_ty {
        TypeRef::Path(p) => p
            .segments
            .last()
            .map_or_else(|| interner.intern("impl"), |s| s.name),
        _ => interner.intern("impl"),
    };

    // Capture associated-type definitions (`type Output = i32;`) from the impl
    // body so projection (`Self::Output` / `F::Output`) has something to
    // resolve against. The parser emits a `TypeAlias` node with an `Ident`
    // (name) and a `Type` (the `=` RHS).
    let mut associated_types = Vec::new();
    for ta_node in node
        .children()
        .filter(|c| c.kind() == SyntaxKind::TypeAlias)
    {
        let name_str = first_ident_text(&ta_node);
        let Some(name_str) = name_str else { continue };
        let name = interner.intern(&name_str);
        // The defining type is the first type node child (the RHS after `=`).
        let ty = ta_node
            .children()
            .find(is_type_node)
            .and_then(|t| lower_type_ref(&t, interner));
        associated_types.push(AssociatedTy {
            name,
            bounds: Vec::new(),
            default: ty,
        });
    }

    if std::env::var("GLYIM_DUMP_IMPL_SPANS").is_ok() {
        let r = node.text_range();
        let self_ty_str = match &self_ty {
            TypeRef::Path(p) => p
                .segments
                .iter()
                .map(|s| interner.resolve(s.name).to_string())
                .collect::<Vec<_>>()
                .join("::"),
            TypeRef::Slice(inner) => {
                let i = match &**inner {
                    TypeRef::Path(p) => p
                        .segments
                        .iter()
                        .map(|s| interner.resolve(s.name).to_string())
                        .collect::<Vec<_>>()
                        .join("::"),
                    _ => "?".into(),
                };
                format!("[{i}]")
            }
            other => format!("{other:?}"),
        };
        eprintln!(
            "DBG_IMPL_SPAN: name={} self_ty_str=`{}` lo={} hi={}",
            interner.resolve(name),
            self_ty_str,
            u32::from(r.start()),
            u32::from(r.end())
        );
    }
    let id = ItemId::from_usize(*item_id_counter);
    *item_id_counter += 1;
    Some(Item {
        id,
        name,
        kind: ItemKind::Impl(ImplItem {
            trait_ref,
            self_ty,
            methods,
            generic_params: collect_generic_params(node, interner),
            where_clauses: collect_where_clauses(node, interner),
            associated_types,
        }),
        visibility: Visibility::Inherited,
        span: node_span(node),
    })
}

/// Lower a `trait Name { fn method(...) -> ...; ... }` item into
/// `ItemKind::Trait`. Mirrors `lower_impl_def` for method extraction; the trait
/// body's `fn`s become `TraitMethod` entries (with optional default bodies),
/// which typeck registers so trait paths resolve and default-method bodies are
/// reachable.
pub(crate) fn lower_trait_def(
    node: &SyntaxNode,
    interner: &mut Interner,
    local_def_counter: &mut usize,
    item_id_counter: &mut usize,
    bodies: &mut IndexVec<BodyId, Body>,
    body_owners: &mut IndexVec<BodyId, LocalDefId>,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<Item> {
    let name_str = first_ident_text(node)?;
    let name = interner.intern(&name_str);

    let mut methods = Vec::new();
    for method_node in node.children().filter(|c| c.kind() == SyntaxKind::FnDef) {
        let mname_str = first_ident_text(&method_node)?;
        let mname = interner.intern(&mname_str);

        let owner = next_local_def_id(local_def_counter);
        let mut params = Vec::new();
        let mut body_params = Vec::new();
        let mut temp_pats = IndexVec::new();
        let _temp_pat_spans: IndexVec<PatId, Span> = IndexVec::new();
        let mut temp_pat_spans: IndexVec<PatId, Span> = IndexVec::new();
        for child in method_node.children() {
            if child.kind() == SyntaxKind::ParamList {
                for param_node in child.children().filter(|c| c.kind() == SyntaxKind::Param) {
                    let (p, pat_id) =
                        lower_param(&param_node, interner, &mut temp_pats, &mut temp_pat_spans);
                    params.push(p);
                    body_params.push(pat_id);
                }
            }
        }

        let mut return_ty = None;
        let mut arrow_seen = false;
        for el in method_node.children_with_tokens() {
            match el {
                glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Arrow => {
                    arrow_seen = true;
                }
                glyim_syntax::SyntaxElement::Node(n) if arrow_seen && is_type_node(&n) => {
                    return_ty = lower_type_ref(&n, interner);
                    arrow_seen = false;
                }
                _ => {}
            }
        }

        let default_body = if let Some(block_node) = method_node
            .children()
            .find(|c| c.kind() == SyntaxKind::Block)
        {
            let mut body = Body {
                unsafe_blocks: rustc_hash::FxHashSet::default(),
                owner,
                exprs: IndexVec::new(),
                pats: temp_pats,
                pat_spans: temp_pat_spans,
                params: body_params,
                span: node_span(&method_node),
                expr_spans: IndexVec::new(),
            };
            lower_block_to_expr(&block_node, interner, &mut body, diags, struct_field_map);
            let bid = bodies.push(body);
            body_owners.push(owner);
            Some(bid)
        } else {
            None
        };

        let trait_method_is_unsafe = detect_kw_unsafe_sibling(&method_node);
        methods.push(TraitMethod {
            name: mname,
            params,
            return_ty,
            default_body,
            // T178-PATCHED [TCK-28]: capture the method's declared
            // generic parameters so typeck can populate MethodDef and
            // the object-safety check sees them.
            generic_params: collect_generic_params(&method_node, interner),
            is_unsafe: trait_method_is_unsafe,
            attrs: collect_attributes(&method_node, interner),
        });
    }

    // Plan unstub-5 P5: capture the trait's associated-type declarations
    // (`type Output;`) so `TraitDef` knows the trait carries them. The parser
    // emits a `TypeAlias` node; the trait form has no RHS (`default = None`),
    // while an impl's `type Output = i32;` (lowered by `lower_impl_def`) does.
    let mut associated_types = Vec::new();
    for ta_node in node
        .children()
        .filter(|c| c.kind() == SyntaxKind::TypeAlias)
    {
        let name_str = first_ident_text(&ta_node);
        let Some(name_str) = name_str else { continue };
        let name = interner.intern(&name_str);
        let ty = ta_node
            .children()
            .find(is_type_node)
            .and_then(|t| lower_type_ref(&t, interner));
        associated_types.push(AssociatedTy {
            name,
            bounds: Vec::new(),
            default: ty,
        });
    }

    let id = ItemId::from_usize(*item_id_counter);
    *item_id_counter += 1;
    Some(Item {
        id,
        name,
        kind: ItemKind::Trait(TraitItem {
            associated_types,
            methods,
            // T176-PATCHED [HIRX-7]: propagate the trait's declared generic
            // parameters. Previously hardcoded to `Vec::new()`, so a
            // generic trait like `trait Wrapper<T> { fn get(&self) -> T; }`
            // had no `T` to bind — every method signature in the trait
            // body failed to resolve `T`, and every `impl Wrapper<X> for Y`
            // could not be matched against the trait's declared shape.
            generic_params: collect_generic_params(node, interner),
            where_clauses: collect_where_clauses(node, interner),
        }),
        visibility: Visibility::Inherited,
        span: node_span(node),
    })
}

/// Lower a `const NAME: TYPE = EXPR;` item into `ItemKind::Const`.
///
/// The type annotation is lowered to a `TypeRef` (used by typeck to register
/// the constant's value type for value-namespace path resolution), and the
/// initializer expression is lowered into a `Body` so the constant can be
/// evaluated later (const value materialization is a follow-up).
pub(crate) fn lower_const_def(
    node: &SyntaxNode,
    interner: &mut Interner,
    local_def_counter: &mut usize,
    item_id_counter: &mut usize,
    bodies: &mut IndexVec<BodyId, Body>,
    body_owners: &mut IndexVec<BodyId, LocalDefId>,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<Item> {
    let name_str = first_ident_text(node)?;
    let name = interner.intern(&name_str);
    let owner = next_local_def_id(local_def_counter);

    // Type annotation: `const X: TYPE = ...`. The type node follows a `:`.
    let mut ty: Option<TypeRef> = None;
    let mut saw_colon = false;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Colon => {
                saw_colon = true;
            }
            glyim_syntax::SyntaxElement::Node(n) if saw_colon && is_type_node(&n) => {
                ty = lower_type_ref(&n, interner);
                break;
            }
            _ => {}
        }
    }
    let ty = ty?;

    // Const initializer: `const X: TYPE = EXPR;`. Find the `=` token, then
    // the expression node immediately following it, and lower that expression
    // into a fresh `Body` so the constant can be const-evaluated later (Part C:
    // const value materialization).
    let mut init_node: Option<SyntaxNode> = None;
    let mut saw_eq = false;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Eq => {
                saw_eq = true;
            }
            glyim_syntax::SyntaxElement::Node(n) if saw_eq && !is_type_node(&n) => {
                init_node = Some(n);
                break;
            }
            _ => {}
        }
    }
    let mut root_expr: Option<crate::ExprId> = None;
    let body_id: Option<BodyId> = if let Some(init) = init_node {
        let mut body = Body {
            unsafe_blocks: rustc_hash::FxHashSet::default(),
            owner,
            exprs: IndexVec::new(),
            pats: IndexVec::new(),
            pat_spans: IndexVec::new(),
            params: Vec::new(),
            span: node_span(node),
            expr_spans: IndexVec::new(),
        };
        root_expr = lower_expr(&init, interner, &mut body, diags, struct_field_map);
        let bid = bodies.push(body);
        body_owners.push(owner);
        Some(bid)
    } else {
        None
    };

    let id = ItemId::from_usize(*item_id_counter);
    *item_id_counter += 1;
    Some(Item {
        id,
        name,
        kind: ItemKind::Const(ConstItem {
            ty,
            body: body_id,
            root_expr,
        }),
        visibility: Visibility::Inherited,
        span: node_span(node),
    })
}

/// T177-PATCHED [HIRX-8]: lower a `static NAME: TYPE = EXPR;` item into
/// `ItemKind::Static`. Previously `StaticDef` was not lowered at all — the
/// item-walk's `_ => {}` arm silently discarded it, and any use of the
/// static later in the program failed with an unresolved-name error.
/// (Def-map declared the static in the values namespace, so the mismatch
/// was visible across phases.)
pub(crate) fn lower_static_def(
    node: &SyntaxNode,
    interner: &mut Interner,
    local_def_counter: &mut usize,
    item_id_counter: &mut usize,
    bodies: &mut IndexVec<BodyId, Body>,
    body_owners: &mut IndexVec<BodyId, LocalDefId>,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<Item> {
    let name_str = first_ident_text(node)?;
    let name = interner.intern(&name_str);
    let owner = next_local_def_id(local_def_counter);

    // `is_mut`: the parser puts a `KwMut` token as a direct child of the
    // StaticDef (`static mut X: T = ...;`).
    let is_mut = node.children_with_tokens().any(|el| {
        matches!(
            &el,
            glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::KwMut
        )
    });

    // Type annotation: `static X: TYPE = ...`. Type node follows a `:`.
    let mut ty: Option<TypeRef> = None;
    let mut saw_colon = false;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Colon => {
                saw_colon = true;
            }
            glyim_syntax::SyntaxElement::Node(n) if saw_colon && is_type_node(&n) => {
                ty = lower_type_ref(&n, interner);
                break;
            }
            _ => {}
        }
    }
    let ty = ty?;

    // Initializer: `static X: TYPE = EXPR;`. Find the `=` token, then the
    // first non-type expr node.
    let mut init_node: Option<SyntaxNode> = None;
    let mut saw_eq = false;
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(t) if t.kind() == SyntaxKind::Eq => {
                saw_eq = true;
            }
            glyim_syntax::SyntaxElement::Node(n) if saw_eq && !is_type_node(&n) => {
                init_node = Some(n);
                break;
            }
            _ => {}
        }
    }
    let (body_id, root_expr_id): (Option<BodyId>, Option<crate::ExprId>) =
        if let Some(init) = init_node {
            let mut body = Body {
                unsafe_blocks: rustc_hash::FxHashSet::default(),
                owner,
                exprs: IndexVec::new(),
                pats: IndexVec::new(),
                pat_spans: IndexVec::new(),
                params: Vec::new(),
                span: node_span(node),
                expr_spans: IndexVec::new(),
            };
            let root = lower_expr(&init, interner, &mut body, diags, struct_field_map);
            let bid = bodies.push(body);
            body_owners.push(owner);
            (Some(bid), root)
        } else {
            (None, None)
        };

    let id = ItemId::from_usize(*item_id_counter);
    *item_id_counter += 1;
    Some(Item {
        id,
        name,
        kind: ItemKind::Static(StaticItem {
            ty,
            body: body_id,
            root_expr: root_expr_id,
            is_mut,
        }),
        visibility: Visibility::Inherited,
        span: node_span(node),
    })
}

/// Lower an inline `mod name { ... }` block into `ItemKind::Mod`.
///
/// The module's inner items are lowered by the same per-item lower functions
/// used at the crate root, and pushed into the shared `items`/`bodies`
/// collections so that they participate in type checking in source order
/// (which keeps their `LocalDefId`s aligned with the def-map that the
/// value-namespace path resolver walks). The returned `ModItem` records the
/// `ItemId`s of its children so the module structure is preserved for later
/// passes (privacy, path resolution).
pub(crate) fn lower_mod_def(
    node: &SyntaxNode,
    interner: &mut Interner,
    local_def_counter: &mut usize,
    item_id_counter: &mut usize,
    items: &mut IndexVec<ItemId, Item>,
    bodies: &mut IndexVec<BodyId, Body>,
    body_owners: &mut IndexVec<BodyId, LocalDefId>,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
) -> Option<Item> {
    let name_str = first_ident_text(node)?;
    let name = interner.intern(&name_str);

    let mut children = Vec::new();
    for child in node.children() {
        match child.kind() {
            SyntaxKind::FnDef => {
                if let Some(item) = lower_fn_def(
                    &child,
                    interner,
                    local_def_counter,
                    item_id_counter,
                    bodies,
                    body_owners,
                    diags,
                    struct_field_map,
                ) {
                    children.push(item.id);
                    items.push(item);
                }
            }
            SyntaxKind::StructDef => {
                if let Some(item) =
                    lower_struct_def(&child, interner, local_def_counter, item_id_counter)
                {
                    children.push(item.id);
                    items.push(item);
                }
            }
            SyntaxKind::EnumDef => {
                if let Some(item) =
                    lower_enum_def(&child, interner, local_def_counter, item_id_counter)
                {
                    children.push(item.id);
                    items.push(item);
                }
            }
            SyntaxKind::ImplDef => {
                if let Some(item) = lower_impl_def(
                    &child,
                    interner,
                    local_def_counter,
                    item_id_counter,
                    bodies,
                    body_owners,
                    diags,
                    struct_field_map,
                ) {
                    children.push(item.id);
                    items.push(item);
                }
            }
            SyntaxKind::TraitDef => {
                if let Some(item) = lower_trait_def(
                    &child,
                    interner,
                    local_def_counter,
                    item_id_counter,
                    bodies,
                    body_owners,
                    diags,
                    struct_field_map,
                ) {
                    children.push(item.id);
                    items.push(item);
                }
            }
            SyntaxKind::Module => {
                if let Some(item) = lower_mod_def(
                    &child,
                    interner,
                    local_def_counter,
                    item_id_counter,
                    items,
                    bodies,
                    body_owners,
                    diags,
                    struct_field_map,
                ) {
                    children.push(item.id);
                    items.push(item);
                }
            }
            SyntaxKind::ConstDef => {
                if let Some(item) = lower_const_def(
                    &child,
                    interner,
                    local_def_counter,
                    item_id_counter,
                    bodies,
                    body_owners,
                    diags,
                    struct_field_map,
                ) {
                    children.push(item.id);
                    items.push(item);
                }
            }
            SyntaxKind::StaticDef => {
                if let Some(item) = lower_static_def(
                    &child,
                    interner,
                    local_def_counter,
                    item_id_counter,
                    bodies,
                    body_owners,
                    diags,
                    struct_field_map,
                ) {
                    children.push(item.id);
                    items.push(item);
                }
            }
            SyntaxKind::TypeAlias => {
                if let Some(item) = lower_type_alias(&child, interner, item_id_counter) {
                    children.push(item.id);
                    items.push(item);
                }
            }
            _ => {}
        }
    }

    let id = ItemId::from_usize(*item_id_counter);
    *item_id_counter += 1;
    Some(Item {
        id,
        name,
        kind: ItemKind::Mod(ModItem { children }),
        visibility: Visibility::Inherited,
        span: node_span(node),
    })
}

/// Lower a top-level `type Name<..> = RHS;` type alias into
/// `ItemKind::TypeAlias` so the pipeline can register it for expansion during
/// type resolution (e.g. `type Result<T> = Result<T, Error>` → 1-arg
/// `Result<usize>` expands to `Result<usize, Error>`). stdlib-completion.
pub(crate) fn lower_type_alias(
    node: &SyntaxNode,
    interner: &mut Interner,
    item_id_counter: &mut usize,
) -> Option<Item> {
    let name_str = first_ident_text(node)?;
    let name = interner.intern(&name_str);
    let generic_params = collect_generic_params(node, interner);
    let ty = node
        .children()
        .find(is_type_node)
        .and_then(|t| lower_type_ref(&t, interner));
    let id = ItemId::from_usize(*item_id_counter);
    *item_id_counter += 1;
    Some(Item {
        id,
        name,
        kind: ItemKind::TypeAlias(TypeAliasItem {
            ty,
            generic_params,
            where_clauses: collect_where_clauses(node, interner),
        }),
        visibility: Visibility::Inherited,
        span: node_span(node),
    })
}
