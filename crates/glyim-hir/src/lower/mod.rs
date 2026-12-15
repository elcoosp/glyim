pub(crate) mod lower_async;
pub(crate) mod lower_expr;
pub(crate) mod lower_item;
pub(crate) mod lower_pat;
pub(crate) mod lower_type;

#[cfg(test)]
pub(crate) use lower_expr::{lower_literal, lower_literal_with_diags};

use glyim_core::arena::IndexVec;
use glyim_core::def_id::LocalDefId;
use glyim_core::interner::{Interner, Name};
use glyim_diag::GlyimDiagnostic;
use glyim_span::{ByteIdx, FileId, Span, SyntaxContext};
use glyim_syntax::{SyntaxKind, SyntaxNode};
use rustc_hash::FxHashMap;

use crate::{Body, BodyId, CrateHir, Item, ItemId};

// ---------- helpers ----------

pub(crate) fn first_ident_text(node: &SyntaxNode) -> Option<String> {
    for el in node.children_with_tokens() {
        if let glyim_syntax::SyntaxElement::Token(t) = el
            && t.kind() == SyntaxKind::Ident
        {
            return Some(t.text().to_string());
        }
    }
    None
}

/// Like `first_ident_text` but descends into nested nodes (e.g. a closure
/// parameter `|n: i32|` is parsed as `Param -> PatIdent -> Ident`, so the
/// identifier is not a direct child of the `Param` node).
pub(crate) fn first_ident_text_with_depth(node: &SyntaxNode) -> Option<String> {
    for el in node.children_with_tokens() {
        match el {
            glyim_syntax::SyntaxElement::Token(t)
                if t.kind() == SyntaxKind::Ident
                    || t.kind() == SyntaxKind::KwSelf
                    || t.kind() == SyntaxKind::KwSuper
                    || t.kind() == SyntaxKind::KwCrate =>
            {
                return Some(t.text().to_string());
            }
            glyim_syntax::SyntaxElement::Node(n) => {
                if let Some(found) = first_ident_text_with_depth(&n) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn is_type_node(node: &SyntaxNode) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::PathType
            | SyntaxKind::RefType
            | SyntaxKind::RawPtrType
            | SyntaxKind::FnType
            | SyntaxKind::DynType
            | SyntaxKind::SliceType
            | SyntaxKind::ArrayType
            | SyntaxKind::TupleType
            | SyntaxKind::NeverType
            | SyntaxKind::InferType
    )
}

pub(crate) fn is_expr_node(node: &SyntaxNode) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::Block
            | SyntaxKind::BinaryExpr
            | SyntaxKind::IfExpr
            | SyntaxKind::PathExpr
            | SyntaxKind::LitExpr
            | SyntaxKind::CallExpr
            | SyntaxKind::MethodCallExpr
            | SyntaxKind::FieldExpr
            | SyntaxKind::IndexExpr
            | SyntaxKind::UnaryExpr
            | SyntaxKind::RefExpr
            | SyntaxKind::MatchExpr
            | SyntaxKind::WhileExpr
            | SyntaxKind::LoopExpr
            | SyntaxKind::ForExpr
            | SyntaxKind::AssignExpr
            | SyntaxKind::BreakExpr
            | SyntaxKind::ContinueExpr
            | SyntaxKind::ReturnExpr
            | SyntaxKind::CastExpr
            | SyntaxKind::ClosureExpr
            | SyntaxKind::ArrayExpr
            | SyntaxKind::TupleExpr
            | SyntaxKind::StructExpr
            | SyntaxKind::RangeExpr
            | SyntaxKind::AwaitExpr
            | SyntaxKind::TryExpr
            // GSX view syntax (finding F7): elements are expressions.
            | SyntaxKind::GsxElement
            | SyntaxKind::GsxSelfClosing
            | SyntaxKind::GsxFragment
    )
}
/// Returns true if `node` is one of the HIR pattern syntax kinds.
pub(crate) fn is_pat_node(node: &SyntaxNode) -> bool {
    matches!(
        node.kind(),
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

thread_local! {
    /// The `FileId` that spans produced by `node_span` should carry.
    ///
    /// Lowering a crate is a single synchronous pass, and `node_span` is
    /// called from ~84 sites that have no access to the crate's file id. A
    /// scoped thread-local set on entry to `lower_crate` keeps those call
    /// sites untouched.
    ///
    /// This previously hardcoded `FileId::from_usize(1)`, which is not the id
    /// the frontend assigns to the parsed source (that is the VFS's id for
    /// the file, typically 0). Every HIR span therefore claimed a file that
    /// did not exist in the VFS — harmless while nothing read `Span::file`,
    /// but wrong, and it silently defeated any position-based reasoning
    /// (e.g. distinguishing stdlib items from user items).
    static CURRENT_FILE_ID: std::cell::Cell<FileId> =
        const { std::cell::Cell::new(FileId::BOGUS) };
}

/// Run `f` with `node_span` producing spans for `file_id`.
pub(crate) fn with_file_id<R>(file_id: FileId, f: impl FnOnce() -> R) -> R {
    CURRENT_FILE_ID.with(|c| {
        let prev = c.replace(file_id);
        let out = f();
        c.set(prev);
        out
    })
}

pub(crate) fn node_span(node: &SyntaxNode) -> Span {
    let range = node.text_range();
    let lo = ByteIdx::from_usize(u32::from(range.start()) as usize);
    let hi = ByteIdx::from_usize(u32::from(range.end()) as usize);
    let file = CURRENT_FILE_ID.with(std::cell::Cell::get);
    Span::range(file, lo, hi, SyntaxContext::ROOT)
}

fn next_local_def_id(counter: &mut usize) -> LocalDefId {
    let id = *counter;
    *counter += 1;
    LocalDefId::from_usize(id)
}

/// Recursively walk the whole syntax tree for `ExternBlock` nodes and lower
/// each inner `fn` declaration into a top-level `FnDef` HIR item. This lets the
/// type-checker register a callable signature for `extern "C" { fn foo(); }`
/// imports regardless of where the block appears (module top level or nested
/// inside a function body). The def-map's `collect_extern_imports` registers
/// the same fns in the crate-root value namespace, so resolution by name aligns
/// the two and `check_path` can find the signature.
fn lower_extern_imports(
    node: &SyntaxNode,
    interner: &mut Interner,
    local_def_counter: &mut usize,
    item_id_counter: &mut usize,
    bodies: &mut IndexVec<BodyId, Body>,
    body_owners: &mut IndexVec<BodyId, LocalDefId>,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
    items: &mut IndexVec<ItemId, Item>,
) {
    for child in node.children() {
        if child.kind() == SyntaxKind::ExternBlock {
            // Script 671: read the enclosing block's ABI ("C" typically).
            // The inner `FnDef` node itself does not carry the ABI — it's
            // on the `ExternBlock`. Without propagating it, hoisted extern
            // fns get `abi = None`, so typeck can't identify them as extern
            // and codegen emits `__glyim_fn_N` (no body → link failure).
            let block_abi_name: Option<glyim_core::interner::Name> = {
                let mut abi_str: Option<String> = None;
                for tok in child.children_with_tokens() {
                    if let rowan::NodeOrToken::Token(t) = tok
                        && t.kind() == SyntaxKind::StringLit
                    {
                        let raw = t.text();
                        // Strip surrounding quotes.
                        abi_str = Some(raw.trim_matches('"').to_string());
                        break;
                    }
                }
                abi_str.map(|s| interner.intern(&s))
            };
            for inner in child.children() {
                if inner.kind() == SyntaxKind::FnDef {
                    if let Some(mut item) = lower_item::lower_fn_def(
                        &inner,
                        interner,
                        local_def_counter,
                        item_id_counter,
                        bodies,
                        body_owners,
                        diags,
                        struct_field_map,
                    ) {
                        // Propagate the ABI into the hoisted Fn item.
                        if let crate::ItemKind::Fn(ref mut f) = item.kind
                            && f.abi.is_none()
                        {
                            f.abi = block_abi_name;
                        }
                        items.push(item);
                    }
                }
            }
        }
        // Recurse into every child so nested-in-body `extern` blocks are found.
        lower_extern_imports(
            &child,
            interner,
            local_def_counter,
            item_id_counter,
            bodies,
            body_owners,
            diags,
            struct_field_map,
            items,
        );
    }
}

/// LANG-SYN-NESTED-FN: full-tree scan that lowers every `fn` item nested
/// inside a function body block into a top-level `CrateHir` item, mirroring
/// `lower_extern_imports` above. Nested fns are Rust-style items: they do
/// not capture the enclosing environment (a capture attempt stays an
/// unresolved name in the nested body), they may be recursive, and they
/// may call sibling nested items. Because the def-map only registers
/// module-level items, each nested fn is renamed to
/// `__glyim_nested_<enclosing_body_idx>_<seq>_<orig_name>`; the type-checker
/// parses that encoding to build the per-body nested-fn resolution map
/// (see `glyim-typeck`) and allocates the fn a fresh `LocalDefId` above
/// the def-map range, so the mangled name also keeps same-named nested fns
/// in different bodies from colliding. `lower_block_to_expr` accepts the
/// `FnDef` block child as a no-op (it has no runtime value in the
/// enclosing body), so this scan is the only place the nested body is
/// lowered — each nested `FnDef` syntax node is lowered exactly once here.
#[allow(clippy::too_many_arguments)]
fn lower_nested_fns(
    root: &SyntaxNode,
    interner: &mut Interner,
    local_def_counter: &mut usize,
    item_id_counter: &mut usize,
    bodies: &mut IndexVec<BodyId, Body>,
    body_owners: &mut IndexVec<BodyId, LocalDefId>,
    diags: &mut Vec<GlyimDiagnostic>,
    struct_field_map: &FxHashMap<Name, Vec<Name>>,
    items: &mut IndexVec<ItemId, Item>,
) {
    use glyim_span::ByteIdx;

    fn span_key(node: &SyntaxNode) -> (ByteIdx, ByteIdx) {
        let span = node_span(node);
        (span.lo(), span.hi())
    }

    // Enclosing-fn syntax span -> the `BodyId` HIR lowering assigned it.
    // Every fn body records `span = node_span(fn_node)`, so the map is
    // built from the bodies lowered so far (top-level fns, impl/trait
    // methods, module fns); nested fns register their own entry as they
    // are lowered, before the walk descends into their bodies.
    let mut fn_span_to_body: FxHashMap<(ByteIdx, ByteIdx), BodyId> = FxHashMap::default();
    for (bid, body) in bodies.iter_enumerated() {
        fn_span_to_body.insert((body.span.lo(), body.span.hi()), bid);
    }

    fn walk(
        node: &SyntaxNode,
        enclosing_fn: Option<&SyntaxNode>,
        inside_block: bool,
        interner: &mut Interner,
        local_def_counter: &mut usize,
        item_id_counter: &mut usize,
        bodies: &mut IndexVec<BodyId, Body>,
        body_owners: &mut IndexVec<BodyId, LocalDefId>,
        diags: &mut Vec<GlyimDiagnostic>,
        struct_field_map: &FxHashMap<Name, Vec<Name>>,
        items: &mut IndexVec<ItemId, Item>,
        fn_span_to_body: &mut FxHashMap<(ByteIdx, ByteIdx), BodyId>,
        seq: &mut usize,
    ) {
        for child in node.children() {
            match child.kind() {
                // Extern fns are lowered by `lower_extern_imports`; do
                // not descend (their `FnDef`s are declarations, not
                // nested items).
                SyntaxKind::ExternBlock => {}
                SyntaxKind::FnDef => {
                    if inside_block {
                        if let Some(enc) = enclosing_fn
                            && let Some(&enc_body) = fn_span_to_body.get(&span_key(enc))
                            && let Some(mut item) = lower_item::lower_fn_def(
                                &child,
                                interner,
                                local_def_counter,
                                item_id_counter,
                                bodies,
                                body_owners,
                                diags,
                                struct_field_map,
                            )
                        {
                            let orig_name = interner.resolve(item.name).to_string();
                            *seq += 1;
                            let mangled = format!(
                                "__glyim_nested_{}_{}_{}",
                                enc_body.index(),
                                *seq,
                                orig_name
                            );
                            item.name = interner.intern(&mangled);
                            if let crate::ItemKind::Fn(f) = &item.kind
                                && let Some(bid) = f.body
                            {
                                fn_span_to_body.insert(span_key(&child), bid);
                            }
                            items.push(item);
                        }
                    }
                    walk(
                        &child,
                        Some(&child),
                        false,
                        interner,
                        local_def_counter,
                        item_id_counter,
                        bodies,
                        body_owners,
                        diags,
                        struct_field_map,
                        items,
                        fn_span_to_body,
                        seq,
                    );
                }
                SyntaxKind::Block => {
                    walk(
                        &child,
                        enclosing_fn,
                        true,
                        interner,
                        local_def_counter,
                        item_id_counter,
                        bodies,
                        body_owners,
                        diags,
                        struct_field_map,
                        items,
                        fn_span_to_body,
                        seq,
                    );
                }
                _ => {
                    walk(
                        &child,
                        enclosing_fn,
                        inside_block,
                        interner,
                        local_def_counter,
                        item_id_counter,
                        bodies,
                        body_owners,
                        diags,
                        struct_field_map,
                        items,
                        fn_span_to_body,
                        seq,
                    );
                }
            }
        }
    }

    let mut seq = 0usize;
    walk(
        root,
        None,
        false,
        interner,
        local_def_counter,
        item_id_counter,
        bodies,
        body_owners,
        diags,
        struct_field_map,
        items,
        &mut fn_span_to_body,
        &mut seq,
    );
}

// ---------- entry ----------

/// Lower the parsed AST into a `CrateHir`, running the `async fn` / `.await`
/// desugar (`lower_async`) so the resulting HIR is the future state-machine
/// shape the type-checker understands. Used by the real compile pipeline
/// (`lower_crate_for_pipeline`) and by the lowering unit tests.
pub(crate) fn lower_crate(
    root: &SyntaxNode,
    interner: &mut Interner,
    diags: &mut Vec<GlyimDiagnostic>,
) -> CrateHir {
    let mut hir = lower_crate_raw(root, interner, diags);
    lower_async::desugar_async(&mut hir, diags);
    hir
}

/// Raw syntax → HIR lowering WITHOUT the `async fn` / `.await` desugar. Used by
/// `lower_crate_for_pipeline` (and thus the plan §6.1 plumbing tests, which
/// assert the `async fn` keyword lowers to `FnItem { is_async: true }` before
/// desugaring rewrites the item into a synchronous future-returning wrapper).
pub(crate) fn lower_crate_raw(
    root: &SyntaxNode,
    interner: &mut Interner,
    diags: &mut Vec<GlyimDiagnostic>,
) -> CrateHir {
    let mut items = IndexVec::new();
    let mut bodies = IndexVec::new();
    let mut body_owners = IndexVec::new();
    let mut local_def_counter = 0usize;
    let mut item_id_counter = 0usize;

    // First pass: collect all struct definitions for field ordering
    let mut struct_field_map = rustc_hash::FxHashMap::default();
    for child in root.children() {
        if child.kind() == SyntaxKind::StructDef
            && let Some((name, fields)) = lower_item::collect_struct_fields(&child, interner)
        {
            struct_field_map.insert(name, fields);
        }
    }

    // Second pass: lower all items (fn bodies can now reorder fields)
    for child in root.children() {
        match child.kind() {
            SyntaxKind::FnDef => {
                if let Some(item) = lower_item::lower_fn_def(
                    &child,
                    interner,
                    &mut local_def_counter,
                    &mut item_id_counter,
                    &mut bodies,
                    &mut body_owners,
                    diags,
                    &struct_field_map,
                ) {
                    items.push(item);
                }
            }
            SyntaxKind::StructDef => {
                if let Some(item) = lower_item::lower_struct_def(
                    &child,
                    interner,
                    &mut local_def_counter,
                    &mut item_id_counter,
                ) {
                    items.push(item);
                }
            }
            SyntaxKind::EnumDef => {
                if let Some(item) = lower_item::lower_enum_def(
                    &child,
                    interner,
                    &mut local_def_counter,
                    &mut item_id_counter,
                ) {
                    items.push(item);
                }
            }
            SyntaxKind::ImplDef => {
                if let Some(item) = lower_item::lower_impl_def(
                    &child,
                    interner,
                    &mut local_def_counter,
                    &mut item_id_counter,
                    &mut bodies,
                    &mut body_owners,
                    diags,
                    &struct_field_map,
                ) {
                    items.push(item);
                }
            }
            SyntaxKind::TraitDef => {
                if let Some(item) = lower_item::lower_trait_def(
                    &child,
                    interner,
                    &mut local_def_counter,
                    &mut item_id_counter,
                    &mut bodies,
                    &mut body_owners,
                    diags,
                    &struct_field_map,
                ) {
                    items.push(item);
                }
            }
            SyntaxKind::ExternBlock => {
                // Handled by the full-tree `lower_extern_imports` scan below,
                // which catches both top-level and nested-in-body blocks.
            }
            SyntaxKind::Module => {
                if let Some(item) = lower_item::lower_mod_def(
                    &child,
                    interner,
                    &mut local_def_counter,
                    &mut item_id_counter,
                    &mut items,
                    &mut bodies,
                    &mut body_owners,
                    diags,
                    &struct_field_map,
                ) {
                    items.push(item);
                }
            }
            SyntaxKind::StaticDef => {
                if let Some(item) = lower_item::lower_static_def(
                    &child,
                    interner,
                    &mut local_def_counter,
                    &mut item_id_counter,
                    &mut bodies,
                    &mut body_owners,
                    diags,
                    &struct_field_map,
                ) {
                    items.push(item);
                }
            }
            SyntaxKind::ConstDef => {
                if let Some(item) = lower_item::lower_const_def(
                    &child,
                    interner,
                    &mut local_def_counter,
                    &mut item_id_counter,
                    &mut bodies,
                    &mut body_owners,
                    diags,
                    &struct_field_map,
                ) {
                    items.push(item);
                }
            }
            SyntaxKind::TypeAlias => {
                if let Some(item) =
                    lower_item::lower_type_alias(&child, interner, &mut item_id_counter)
                {
                    items.push(item);
                }
            }
            // Other item kinds (Trait, Use, Extern, etc.) are not yet lowered.
            _ => {}
        }
    }

    // Full-tree scan for `extern "C" { fn name(...); }` import blocks. The
    // second-pass item walk above only visits *top-level* module children, so
    // `extern` blocks nested inside function bodies are never seen there. We
    // lower every inner `fn` of every `ExternBlock` anywhere in the tree into a
    // top-level `FnDef` item. This mirrors the def-map's `collect_extern_imports`
    // pass (which registers those fns in the crate-root value namespace), so
    // the type-checker can resolve each by `item.name` and register its
    // signature — making `extern "C" { fn foo(); }` calls callable whether the
    // block is at module top level or inside a function body.
    lower_extern_imports(
        root,
        interner,
        &mut local_def_counter,
        &mut item_id_counter,
        &mut bodies,
        &mut body_owners,
        diags,
        &struct_field_map,
        &mut items,
    );

    // LANG-SYN-NESTED-FN: `fn` items nested inside function bodies.
    // Runs after every top-level/mod/impl/trait body exists so the
    // enclosing-body span map is complete; each nested body is lowered
    // exactly once here (the enclosing body's own lowering skipped the
    // `FnDef` block child as a no-op).
    lower_nested_fns(
        root,
        interner,
        &mut local_def_counter,
        &mut item_id_counter,
        &mut bodies,
        &mut body_owners,
        diags,
        &struct_field_map,
        &mut items,
    );

    if std::env::var("GLYIM_DUMP_ITEMS").is_ok() {
        for (i, item) in items.iter_enumerated() {
            let kind = match &item.kind {
                crate::ItemKind::Fn(_) => "Fn",
                crate::ItemKind::Struct(_) => "Struct",
                crate::ItemKind::Enum(_) => "Enum",
                crate::ItemKind::Impl(_) => "Impl",
                crate::ItemKind::Trait(_) => "Trait",
                crate::ItemKind::Mod(_) => "Mod",
                crate::ItemKind::Const(_) => "Const",
                crate::ItemKind::TypeAlias(_) => "TypeAlias",
                _ => "Other",
            };
            eprintln!(
                "DBG_ITEM[{}]: kind={} name={}",
                i.index(),
                kind,
                interner.resolve(item.name)
            );
        }
    }

    CrateHir {
        items,
        bodies,
        body_owners,
        interner: interner.clone(),
    }
}
