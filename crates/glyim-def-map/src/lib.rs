//! Module graph and lightweight definition map.
// Stylistic clippy lints suppressed crate-wide (test-noise lints).

use glyim_core::arena::IndexVec;
use glyim_core::def_id::{CrateId, LocalDefId, SYNTHETIC_STATIC_BASE, StaticDefId, VariantIdx};
use glyim_core::interner::{Interner, Name};
use glyim_core::path::{Path, PathKind, PathSegment};
use glyim_core::primitives::Visibility;
use glyim_diag::GlyimDiagnostic;
use glyim_span::{ByteIdx, FileId, Span, SyntaxContext};
use glyim_syntax::{SyntaxElement, SyntaxKind, SyntaxNode};
use indexmap::IndexMap;
use rustc_hash::FxHashMap;

glyim_core::define_idx!(ModuleId);

#[derive(Clone, Debug)]
/// `CrateDefMap`.
pub struct CrateDefMap {
    /// `Struct`.
    pub root: ModuleId,
    /// `Struct`.
    pub modules: IndexVec<ModuleId, ModuleData>,
    /// `Struct`.
    pub krate: CrateId,
    /// `Struct`.
    pub interner: Interner,
    /// Reverse map from a variant's value-namespace `LocalDefId` to the
    /// enclosing enum's `LocalDefId` and the variant's index. Populated while
    /// declaring enum items so value paths like `Enum::Variant` / `Variant`
    /// resolve to a concrete `(AdtId, VariantIdx)`.
    pub variant_map: FxHashMap<LocalDefId, (LocalDefId, VariantIdx)>,
    /// One past the highest `LocalDefId` the def-map assigned. Impl-method
    /// bodies (checked later by typeck) must allocate ids *above* this so
    /// they cannot collide with the def-map's ids — an impl method that got
    /// id 51 previously overwrote `io::copy`'s `FnSig` (also id 51),
    pub max_local_def_id: usize,
    /// T124-PATCHED [PIPE-4]: maps every `LocalDefId` to its declaring
    /// module. Consumed by mono-collection to populate
    /// `MonoItemData::source_module` so `partition()` can produce multiple
    /// CGUs (and eventually parallel codegen). Previously discarded by
    /// `build_def_map`, forcing `source_module = 0` and a single CGU.
    pub def_to_module: FxHashMap<LocalDefId, ModuleId>,
}

/// Allocator for synthetic `StaticDefId`s (compiler-minted statics with no
/// user `static` item, e.g. GSX blueprint statics in
/// `glyim-lower::gsx_blueprint`).
///
/// This mirrors the synthetic-FnDefId precedent exactly in shape:
/// glyim-core reserves the top of the ID space ([`SYNTHETIC_STATIC_BASE`])
/// and the allocator state lives with the *consumer*, allocated monotonic
/// from that base — just as `TyCtxMut::next_builtin_fn_id` lives in
/// glyim-type, not in this crate. `CrateDefMap` itself deliberately holds
/// no mint state: it is immutable once [`build_def_map`] returns (its user
/// counter is build-local), so the owner of a compilation (the wiring
/// layer that will attach minted statics) holds one allocator for the
/// compilation's duration and hands it to minting call sites.
///
/// The disjointness invariant: user `StaticDefId`s are `LocalDefId`
/// indices allocated upward from 0 (here in `build_def_map`; typeck
/// re-seeds above `max_local_def_id`, also upward), while synthetic IDs
/// start at [`SYNTHETIC_STATIC_BASE`] — they meet only after ~4 billion
/// user items, the same practical invariant as `SYNTHETIC_FN_BASE`.
/// Two hard stops back it up: [`Self::mint_synthetic_static`] returns
/// `None` at the top of the space (no panic, no wrap into user range),
/// and `build_def_map` diagnoses a user counter that reaches the base.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyntheticStaticAllocator {
    /// Index of the next synthetic static within the reserved range
    /// (see [`StaticDefId::synthetic_from_index`]); never exceeds the
    /// range capacity, so `mint` fails with `None` instead of wrapping.
    next_index: u32,
}

impl SyntheticStaticAllocator {
    /// A fresh allocator whose first mint is
    /// `StaticDefId::synthetic_from_index(0)`.
    #[must_use]
    pub const fn new() -> Self {
        Self { next_index: 0 }
    }

    /// Mint the next synthetic static ID, monotonic within the reserved
    /// range. Returns `None` once the range is exhausted (never panics,
    /// never wraps into the user range).
    pub fn mint_synthetic_static(&mut self) -> Option<StaticDefId> {
        let id = StaticDefId::synthetic_from_index(self.next_index)?;
        // `next_index` was in-range for this mint, so the increment stays
        // within the range capacity; the checked add keeps this
        // panic-free even if that invariant is ever broken.
        self.next_index = self.next_index.checked_add(1)?;
        Some(id)
    }

    /// How many synthetic statics this allocator has minted so far.
    #[must_use]
    pub const fn minted(&self) -> u32 {
        self.next_index
    }

    /// How many synthetic statics remain before exhaustion.
    #[must_use]
    pub const fn remaining(&self) -> u32 {
        // The reserved range is `SYNTHETIC_STATIC_BASE..=u32::MAX`.
        let capacity = u32::MAX - SYNTHETIC_STATIC_BASE + 1;
        capacity.saturating_sub(self.next_index)
    }
}

#[derive(Clone, Debug)]
/// `ModuleData`.
pub struct ModuleData {
    /// `Struct`.
    pub parent: Option<ModuleId>,
    #[doc = "field"]
    pub children: Vec<(Name, ModuleId)>,
    /// `Struct`.
    pub scope: ItemScope,
    /// `Struct`.
    pub origin: ModuleOrigin,
    /// `Struct`.
    pub span: Span,
    /// Every module has a unique `LocalDefId` so it can be referred to by `use` paths
    pub def_id: LocalDefId,
    /// Visibility of the module itself (`pub mod` or private)
    pub visibility: Visibility,
}

impl ModuleData {
    /// resolve.
    #[must_use]
    pub fn resolve(&self, name: Name) -> Option<(LocalDefId, Visibility)> {
        self.scope.resolve(name)
    }
}

#[derive(Clone, Debug)]
/// `ModuleOrigin`.
pub enum ModuleOrigin {
    /// `Variant`.
    File {
        /// `file_id` field.
        file_id: FileId,
    },
    /// `Variant`.
    Inline {
        /// span field.
        span: Span,
    },
    /// `Variant`.
    CrateRoot,
}

#[derive(Clone, Debug, Default)]
/// `ItemScope`.
pub struct ItemScope {
    #[doc = "field"]
    pub types: IndexMap<Name, (LocalDefId, Visibility, Span)>,
    #[doc = "field"]
    pub values: IndexMap<Name, (LocalDefId, Visibility, Span)>,
    #[doc = "field"]
    pub macros: IndexMap<Name, (LocalDefId, Visibility, Span)>,
}

impl ItemScope {
    /// resolve.
    #[must_use]
    pub fn resolve(&self, name: Name) -> Option<(LocalDefId, Visibility)> {
        if let Some((id, vis, _)) = self.types.get(&name) {
            return Some((*id, vis.clone()));
        }
        if let Some((id, vis, _)) = self.values.get(&name) {
            return Some((*id, vis.clone()));
        }
        None
    }

    /// declare.
    pub fn declare(
        &mut self,
        name: Name,
        id: LocalDefId,
        vis: Visibility,
        span: Span,
        ns: Namespace,
    ) {
        let entry = (id, vis, span);
        match ns {
            Namespace::Types => {
                self.types.insert(name, entry);
            }
            Namespace::Values => {
                self.values.insert(name, entry);
            }
            Namespace::Macros => {
                self.macros.insert(name, entry);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// `Namespace`.
pub enum Namespace {
    /// `Variant`.
    Types,
    /// `Variant`.
    Values,
    /// `Variant`.
    Macros,
}

#[derive(Clone, Debug, Default)]
/// `PerNs`.
pub struct PerNs {
    #[doc = "field"]
    pub types: Option<(LocalDefId, Visibility)>,
    #[doc = "field"]
    pub values: Option<(LocalDefId, Visibility)>,
    #[doc = "field"]
    pub macros: Option<(LocalDefId, Visibility)>,
}

impl PerNs {
    /// `is_none`.
    #[must_use]
    pub fn is_none(&self) -> bool {
        self.types.is_none() && self.values.is_none() && self.macros.is_none()
    }
    /// `from_types`.
    #[must_use]
    pub fn from_types(id: LocalDefId, vis: Visibility) -> Self {
        Self {
            types: Some((id, vis)),
            values: None,
            macros: None,
        }
    }
}

/// `Resolver`.
pub struct Resolver<'a> {
    modules: &'a IndexVec<ModuleId, ModuleData>,
    root: ModuleId,
    module: ModuleId,
}

impl<'a> Resolver<'a> {
    /// new.
    #[must_use]
    pub fn new(
        modules: &'a IndexVec<ModuleId, ModuleData>,
        root: ModuleId,
        module: ModuleId,
    ) -> Self {
        Self {
            modules,
            root,
            module,
        }
    }

    /// `resolve_path`.
    #[must_use]
    pub fn resolve_path(&self, path: &Path) -> PerNs {
        let mut current_module = self.module;
        let start_idx = match path.kind {
            PathKind::Plain => 0,
            PathKind::SelfPath => 0,
            PathKind::Super(n) => {
                let mut module = current_module;
                for _ in 0..n {
                    if let Some(parent) = self.modules[module].parent {
                        module = parent;
                    } else {
                        break;
                    }
                }
                current_module = module;
                0
            }
            PathKind::Crate => {
                current_module = self.root;
                0
            }
        };

        for (i, segment) in path.segments.iter().enumerate().skip(start_idx) {
            let module_data = &self.modules[current_module];
            if i == path.segments.len() - 1 {
                // Final segment: search the current module *and its ancestors*
                // (walking up the `parent` chain) so that a bare name referenced
                // inside a nested `mod` block resolves to an item declared in
                // that same module without requiring a crate-wide `pub use`
                // re-export (Rust's lexical scoping for paths). Only the final
                // segment is subject to this upward search; intermediate
                // segments are pure module navigation.
                let mut search_mod = current_module;
                loop {
                    let scope = &self.modules[search_mod].scope;
                    let mut result = PerNs::default();
                    if let Some((tid, tvis, _)) = scope.types.get(&segment.name) {
                        result.types = Some((*tid, tvis.clone()));
                    }
                    if let Some((vid, vvis, _)) = scope.values.get(&segment.name) {
                        result.values = Some((*vid, vvis.clone()));
                    }
                    if result.types.is_some() || result.values.is_some() {
                        return result;
                    }
                    match self.modules[search_mod].parent {
                        Some(parent) => search_mod = parent,
                        None => break,
                    }
                }
                return PerNs::default();
            } else if let Some((_, child_id)) = module_data
                .children
                .iter()
                .find(|(n, _)| *n == segment.name)
            {
                current_module = *child_id;
            } else if path.kind == PathKind::Plain && i == start_idx {
                let mut ancestor = self.modules[current_module].parent;
                let mut found = None;
                while let Some(parent) = ancestor {
                    if let Some((_, child_id)) = self.modules[parent]
                        .children
                        .iter()
                        .find(|(n, _)| *n == segment.name)
                    {
                        found = Some(*child_id);
                        break;
                    }
                    ancestor = self.modules[parent].parent;
                }
                match found {
                    Some(id) => current_module = id,
                    None => return PerNs::default(),
                }
            } else {
                return PerNs::default();
            }
        }
        PerNs::default()
    }

    /// `def_map`.
    #[must_use]
    pub fn def_map(&self) -> &IndexVec<ModuleId, ModuleData> {
        self.modules
    }

    /// `Module`.
    #[must_use]
    pub fn module(&self) -> ModuleId {
        self.module
    }
}

/// Helper to resolve a path that ends at a module, returning the `ModuleId`.
fn resolve_module_path_for_modules(
    modules: &IndexVec<ModuleId, ModuleData>,
    start_module: ModuleId,
    path: &Path,
) -> Option<ModuleId> {
    let mut current_module = start_module;
    let start_idx = match path.kind {
        PathKind::Plain => 0,
        PathKind::SelfPath => 0,
        PathKind::Super(n) => {
            let mut module = current_module;
            for _ in 0..n {
                {
                    let parent = modules[module].parent?;
                    module = parent;
                }
            }
            current_module = module;
            0
        }
        PathKind::Crate => {
            current_module = modules[start_module].parent.unwrap_or(start_module);
            while let Some(parent) = modules[current_module].parent {
                current_module = parent;
            }
            0
        }
    };

    for (i, segment) in path.segments.iter().skip(start_idx).enumerate() {
        let module_data = &modules[current_module];
        if let Some((_, child_id)) = module_data
            .children
            .iter()
            .find(|(n, _)| *n == segment.name)
        {
            current_module = *child_id;
        } else if path.kind == PathKind::Plain && i == 0 {
            let mut ancestor = modules[current_module].parent;
            let mut found = None;
            while let Some(parent) = ancestor {
                if let Some((_, child_id)) = modules[parent]
                    .children
                    .iter()
                    .find(|(n, _)| *n == segment.name)
                {
                    found = Some(*child_id);
                    break;
                }
                ancestor = modules[parent].parent;
            }
            {
                let id = found?;
                current_module = id;
            }
        } else {
            return None;
        }
    }
    Some(current_module)
}

fn import_all_public_for_modules(
    source: ModuleId,
    target: ModuleId,
    modules: &mut IndexVec<ModuleId, ModuleData>,
) {
    let source_scope = modules[source].scope.clone();

    for (name, (id, vis, span)) in source_scope.types {
        if vis == Visibility::Public {
            modules[target]
                .scope
                .declare(name, id, vis, span, Namespace::Types);
        }
    }
    for (name, (id, vis, span)) in source_scope.values {
        if vis == Visibility::Public {
            modules[target]
                .scope
                .declare(name, id, vis, span, Namespace::Values);
        }
    }
}

/// Extracts an alias from a `use foo as bar;` declaration.
/// Returns `Some(Name)` for `as bar`, `Some(_)` for `as _`, and `None` if no alias is present.
fn extract_alias_from_use_tree(node: &SyntaxNode, interner: &Interner) -> Option<Name> {
    let mut found_as = false;
    for elem in node.children_with_tokens() {
        if let Some(token) = elem.as_token() {
            if token.kind() == SyntaxKind::KwAs {
                found_as = true;
            } else if found_as && token.kind() == SyntaxKind::Ident {
                return Some(interner.intern(token.text()));
            }
        }
    }
    None
}

/// Extract a `Path` from a syntax node (`UseTree` or `PathExpr`).
fn extract_path_from_syntax(node: &SyntaxNode, interner: &Interner) -> Option<Path> {
    let mut segments: Vec<PathSegment> = Vec::new();
    let mut kind = PathKind::Plain;
    let mut super_count = 0u32;

    fn visit(
        n: &SyntaxNode,
        segments: &mut Vec<PathSegment>,
        kind: &mut PathKind,
        super_count: &mut u32,
        interner: &Interner,
    ) {
        if n.kind() == SyntaxKind::PathExpr {
            for child in n.children() {
                visit(&child, segments, kind, super_count, interner);
            }
            return;
        }

        for elem in n.children_with_tokens() {
            if let Some(token) = elem.as_token() {
                match token.kind() {
                    SyntaxKind::KwCrate => *kind = PathKind::Crate,
                    SyntaxKind::KwSelf => *kind = PathKind::SelfPath,
                    SyntaxKind::KwSuper => {
                        *super_count += 1;
                        *kind = PathKind::Super(*super_count);
                    }
                    SyntaxKind::Ident => {
                        let name = interner.intern(token.text());
                        segments.push(PathSegment {
                            name,
                            generic_args: None,
                        });
                    }
                    // Non-path tokens (punctuation, whitespace, etc.) are silently
                    // skipped — only identifiers and keywords contribute to the path.
                    _ => {}
                }
            } else if let Some(child_node) = elem.as_node() {
                visit(child_node, segments, kind, super_count, interner);
            }
        }
    }

    visit(node, &mut segments, &mut kind, &mut super_count, interner);

    if segments.is_empty() && super_count > 0 {
        return Some(Path {
            segments,
            kind: PathKind::Super(super_count),
        });
    }
    if segments.is_empty() && kind == PathKind::Crate {
        return Some(Path {
            segments,
            kind: PathKind::Crate,
        });
    }

    if segments.is_empty() {
        None
    } else {
        Some(Path { segments, kind })
    }
}

#[tracing::instrument(skip(root))]
/// `build_def_map`.
pub fn build_def_map(
    root: &SyntaxNode,
    krate: CrateId,
    mut interner: Interner,
) -> (CrateDefMap, Vec<GlyimDiagnostic>) {
    let mut diagnostics = Vec::new();
    let mut modules: IndexVec<ModuleId, ModuleData> = IndexVec::new();
    let mut def_counter: usize = 1;
    let mut def_to_module: FxHashMap<LocalDefId, ModuleId> = FxHashMap::default();
    // Plan §4.1: collect `use` declarations during the structural pass instead
    // of resolving them inline, so import resolution can run as a fixed-point
    // loop afterward (required for cross-module globs and import cycles).
    let mut use_decls: Vec<(SyntaxNode, ModuleId, Visibility)> = Vec::new();
    let mut variant_map: FxHashMap<LocalDefId, (LocalDefId, VariantIdx)> = FxHashMap::default();

    let root_module = modules.push(ModuleData {
        parent: None,
        children: Vec::new(),
        scope: ItemScope::default(),
        origin: ModuleOrigin::CrateRoot,
        span: Span::DUMMY,
        def_id: LocalDefId::from_usize(0), // root gets id 0
        visibility: Visibility::Public,    // root is always public
    });
    def_to_module.insert(LocalDefId::from_usize(0), root_module);

    collect_items(
        root,
        root_module,
        &mut modules,
        &mut diagnostics,
        &interner,
        &mut def_counter,
        &mut def_to_module,
        &mut use_decls,
        &mut variant_map,
    );

    // FFI import declarations: `extern "C" { fn name(...); }` blocks may appear
    // at module top level OR nested inside function bodies. Their inner `fn`s
    // are foreign (C-linkage) symbols that must resolve as callables from
    // anywhere in the crate. The structural `collect_items` pass only walks
    // top-level module children, so nested-in-body blocks never reach it. We
    // therefore scan the *entire* syntax tree for `ExternBlock` nodes and
    // register each inner `fn` in the crate-root value namespace (FFI has
    // global linkage). The downstream type-checker resolves each lowered fn
    // item by `item.name` through the def-map (see `typeck_crate`), so this
    // registration is what makes `extern "C" { fn foo(); }` calls resolve.
    collect_extern_imports(
        root,
        root_module,
        &mut modules,
        &mut diagnostics,
        &mut interner,
        &mut def_counter,
        &mut def_to_module,
    );

    // Plan §4.1: fixed-point import resolution. Re-run every pending `use`
    // declaration until a full pass makes no progress (resolves no new name).
    // `declare` is idempotent (IndexMap insert), so re-processing settled
    // imports is a no-op. Cross-module globs / cycles can only be resolved once
    // all modules and their public items are present, which the structural pass
    // guarantees before this loop runs.
    // T173-PATCHED [DM-5]: track which use-decls are already settled and
    // skip them on subsequent passes. Previously every pass re-processed
    // *all* `use` declarations, and each glob re-cloned the entire source
    // scope — the work repeated until the total scope count stabilized,
    // which is O(passes × globs × scope_size) of pure churn.
    let mut prev_count = scope_entry_count(&modules);
    let mut settled: Vec<bool> = vec![false; use_decls.len()];
    loop {
        let mut any_progress = false;
        for (i, (node, module, vis)) in use_decls.iter().enumerate() {
            if settled[i] {
                continue;
            }
            let before = scope_entry_count(&modules);
            process_use_decl(node, *module, &mut modules, &interner, vis.clone());
            let after = scope_entry_count(&modules);
            if after == before {
                settled[i] = true;
            } else {
                any_progress = true;
            }
        }
        let new_count = scope_entry_count(&modules);
        if new_count == prev_count || !any_progress {
            break;
        }
        prev_count = new_count;
        // Guard against non-terminating resolution in pathological inputs.
        // No single item owns this failure; point at the first module span
        // that has one, otherwise fall back to the dummy.
        if prev_count > modules.len() * 1024 {
            let span = modules
                .iter()
                .find_map(|m| (!m.span.is_dummy()).then_some(m.span))
                .unwrap_or(Span::DUMMY);
            diagnostics.push(GlyimDiagnostic::parse_error(
                span,
                "import resolution did not reach a fixed point".to_string(),
            ));
            break;
        }
    }

    validate_import_visibility(&modules, &def_to_module, &interner, &mut diagnostics);

    // Reserve the synthetic-static range (see `SYNTHETIC_STATIC_BASE`):
    // user `LocalDefId`s are allocated upward from 0, so reaching the
    // base would put user ids inside the range `SyntheticStaticAllocator`
    // mints from (and, via `max_local_def_id`, seed typeck's upward
    // allocator there too). Practically unreachable (~4 billion items),
    // but turn the collision into a diagnostic instead of silently
    // aliasing a user item with a future synthetic static.
    if def_counter >= SYNTHETIC_STATIC_BASE as usize {
        diagnostics.push(GlyimDiagnostic::parse_error(
            Span::DUMMY,
            "definition id space exhausted: user definition counter reached the reserved synthetic-static range"
                .to_string(),
        ));
    }

    let def_map = CrateDefMap {
        root: root_module,
        modules,
        krate,
        interner,
        variant_map,
        max_local_def_id: def_counter,
        // T124-PATCHED [PIPE-4]: hand the def-id-to-module map through
        // to the pipeline for mono-collection.
        def_to_module,
    };
    (def_map, diagnostics)
}

/// Total number of declarations across all module scopes (used by the §4.1
/// fixed-point import-resolution loop to detect when a pass makes no progress).
fn scope_entry_count(modules: &IndexVec<ModuleId, ModuleData>) -> usize {
    modules
        .iter()
        .map(|m| m.scope.types.len() + m.scope.values.len() + m.scope.macros.len())
        .sum()
}

fn process_use_decl(
    node: &SyntaxNode,
    parent_module: ModuleId,
    modules: &mut IndexVec<ModuleId, ModuleData>,
    interner: &Interner,
    use_vis: Visibility,
) {
    let use_tree = match node.children().find(|n| n.kind() == SyntaxKind::UseTree) {
        Some(t) => t,
        None => return,
    };
    process_use_tree(&use_tree, parent_module, modules, interner, use_vis);
}

fn process_use_tree(
    node: &SyntaxNode,
    parent_module: ModuleId,
    modules: &mut IndexVec<ModuleId, ModuleData>,
    interner: &Interner,
    use_vis: Visibility,
) {
    // Check all children (nodes and tokens) for special markers
    let has_glob = node
        .children_with_tokens()
        .any(|e| e.kind() == SyntaxKind::Star);
    let has_nested = node
        .children_with_tokens()
        .any(|e| e.kind() == SyntaxKind::LBrace);
    let use_path_node = node.children().find(|n| n.kind() == SyntaxKind::UsePath);

    // Handle glob import: use std::io::*;
    if has_glob {
        if let Some(path_node) = use_path_node {
            let path = extract_path_from_syntax(&path_node, interner);
            if let Some(p) = path
                && let Some(mod_id) = resolve_module_path_for_modules(modules, parent_module, &p)
            {
                import_all_public_for_modules(mod_id, parent_module, modules);
            }
        }
        return;
    }

    // Handle nested import: use std::io::{Read, Write};
    if has_nested {
        if let Some(path_node) = use_path_node {
            let path = extract_path_from_syntax(&path_node, interner);

            // Get the base module for the path before the braces
            let base_module = if let Some(p) = path {
                resolve_module_path_for_modules(modules, parent_module, &p)
            } else {
                None
            };

            // Process each item inside the braces
            for child in node.children() {
                if child.kind() == SyntaxKind::UseTree {
                    let inner_use_path = child.children().find(|n| n.kind() == SyntaxKind::UsePath);
                    if let Some(inner_path_node) = inner_use_path {
                        let inner_path = extract_path_from_syntax(&inner_path_node, interner);

                        // T080-PATCHED [DM-3]: accept multi-segment inner
                        // paths too (`use a::{b::c}`), not only single-
                        // segment ones. The previous guard required
                        // `inner_p.segments.len() == 1` and silently
                        // dropped every deeper path. The submodule-name
                        // check below still only makes sense for a
                        // single-segment path, but the resolver call
                        // already handles arbitrary-depth paths.
                        if let (Some(base_mod), Some(inner_p)) = (base_module, inner_path) {
                            let last_segment = inner_p
                                .segments
                                .last()
                                .map_or_else(|| interner.intern("_"), |s| s.name);
                            let inner_alias = extract_alias_from_use_tree(&child, interner);
                            let bind_name = inner_alias.unwrap_or(last_segment);

                            // Handle submodule import — only relevant when
                            // the path is a single segment (the module's
                            // own name). Deeper paths resolve through the
                            // resolver below.
                            if inner_p.segments.len() == 1
                                && let Some(child_mod_id) = modules[base_mod]
                                    .children
                                    .iter()
                                    .find(|(n, _)| *n == last_segment)
                                    .map(|(_, id)| *id)
                            {
                                let module_data = &modules[child_mod_id];
                                let def_id = module_data.def_id;
                                modules[parent_module].scope.declare(
                                    bind_name,
                                    def_id,
                                    use_vis.clone(),
                                    node_span(&child),
                                    Namespace::Types,
                                );
                            }

                            // Resolve the inner path (of any depth)
                            // relative to the base module.
                            let resolver =
                                Resolver::new(modules, ModuleId::from_usize(0), base_mod);
                            let per_ns = resolver.resolve_path(&inner_p);

                            if let Some((id, _)) = per_ns.types {
                                modules[parent_module].scope.declare(
                                    bind_name,
                                    id,
                                    use_vis.clone(),
                                    node_span(&child),
                                    Namespace::Types,
                                );
                            }
                            if let Some((id, _)) = per_ns.values {
                                modules[parent_module].scope.declare(
                                    bind_name,
                                    id,
                                    use_vis.clone(),
                                    node_span(&child),
                                    Namespace::Values,
                                );
                            }
                        }
                    }
                }
            }
        }
        return;
    }

    // Simple path: use foo::bar;
    if let Some(path_node) = use_path_node {
        let path = extract_path_from_syntax(&path_node, interner);
        if let Some(path) = path {
            let alias = extract_alias_from_use_tree(node, interner);

            // NEW: Handle module import (e.g. `use std::io;` where `io` is a module)
            if let Some(mod_id) = resolve_module_path_for_modules(modules, parent_module, &path) {
                let module_data = &modules[mod_id];
                let def_id = module_data.def_id;
                let name = alias.or_else(|| path.segments.last().map(|s| s.name));
                if let Some(name) = name {
                    modules[parent_module].scope.declare(
                        name,
                        def_id,
                        use_vis.clone(),
                        node_span(node),
                        Namespace::Types,
                    );
                }
            }

            // Existing type/value resolution (unchanged)
            let resolver = Resolver::new(modules, ModuleId::from_usize(0), parent_module);
            let per_ns = resolver.resolve_path(&path);

            let name = alias.or_else(|| path.segments.last().map(|s| s.name));

            if let Some(name) = name {
                if let Some((id, _)) = per_ns.types {
                    modules[parent_module].scope.declare(
                        name,
                        id,
                        use_vis.clone(),
                        node_span(node),
                        Namespace::Types,
                    );
                }
                if let Some((id, _)) = per_ns.values {
                    modules[parent_module].scope.declare(
                        name,
                        id,
                        use_vis.clone(),
                        node_span(node),
                        Namespace::Values,
                    );
                }
                if let Some((id, _)) = per_ns.macros {
                    modules[parent_module].scope.declare(
                        name,
                        id,
                        use_vis.clone(),
                        node_span(node),
                        Namespace::Macros,
                    );
                }
            }
        }
    }
}

/// Collect items from a syntax node (`SourceFile` or Module node) into the given module.
/// For a Module node, the node itself is the container; its children (nodes only) are the items.
fn collect_items(
    node: &SyntaxNode,
    parent_module: ModuleId,
    modules: &mut IndexVec<ModuleId, ModuleData>,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    interner: &Interner,
    def_counter: &mut usize,
    def_to_module: &mut FxHashMap<LocalDefId, ModuleId>,
    use_decls: &mut Vec<(SyntaxNode, ModuleId, Visibility)>,
    variant_map: &mut FxHashMap<LocalDefId, (LocalDefId, VariantIdx)>,
) {
    for child in node.children() {
        match child.kind() {
            // Inline module: `mod name { ... }`
            SyntaxKind::Module => {
                let name_str = extract_module_name(&child);
                let name = interner.intern(&name_str);
                let span = node_span(&child);
                let vis = visibility_of_node(&child, interner);
                let is_dup = modules[parent_module]
                    .children
                    .iter()
                    .any(|(n, _)| *n == name);
                if is_dup {
                    diagnostics.push(GlyimDiagnostic::parse_error(
                        span,
                        format!("duplicate module `{}`", interner.resolve(name)),
                    ));
                } else {
                    let child_module = modules.push(ModuleData {
                        parent: Some(parent_module),
                        children: Vec::new(),
                        scope: ItemScope::default(),
                        origin: ModuleOrigin::Inline { span },
                        span,
                        def_id: LocalDefId::from_usize(*def_counter),
                        visibility: vis.clone(),
                    });
                    *def_counter += 1;
                    modules[parent_module].children.push((name, child_module));

                    // Modules are resolvable in the type namespace of their parent.
                    let child_def_id = modules[child_module].def_id;
                    modules[parent_module].scope.declare(
                        name,
                        child_def_id,
                        vis,
                        span,
                        Namespace::Types,
                    );
                    def_to_module.insert(child_def_id, parent_module);

                    // Recurse into the module node itself. Its children (nodes) are the items inside.
                    collect_items(
                        &child,
                        child_module,
                        modules,
                        diagnostics,
                        interner,
                        def_counter,
                        def_to_module,
                        use_decls,
                        variant_map,
                    );
                }
            }

            // Enum: declare the enum type in the *type* namespace (so `Color`
            // resolves as an ADT). Additionally create a synthetic module
            // named after the enum that holds its variants in the *value*
            // namespace, so `Color::Red` resolves `Color` as a module-like
            // scope and descends into it to find `Red`. Record a reverse map
            // from each variant's value `LocalDefId` to
            // `(enum_local, VariantIdx)` for `check_path`.
            SyntaxKind::EnumDef => {
                // T081-PATCHED [DM-4]: emit a duplicate-definition
                // diagnostic if the name is already declared in the
                // types namespace (matching the FnDef/StructDef arm).
                // Previously the second EnumDef silently overwrote
                // the first in `scope.types`, so `enum Color { Red }
                // enum Color { Blue }` orphaned `Red`'s variants and
                // left two same-named child modules in `children`.
                {
                    let name_str_dup = extract_ident(&child);
                    let name_dup = interner.intern(&name_str_dup);
                    if modules[parent_module].scope.types.contains_key(&name_dup)
                        || modules[parent_module]
                            .children
                            .iter()
                            .any(|(n, _)| *n == name_dup)
                    {
                        diagnostics.push(GlyimDiagnostic::parse_error(
                            node_span(&child),
                            format!("duplicate definition of `{}`", interner.resolve(name_dup)),
                        ));
                        continue;
                    }
                }
                let name_str = extract_ident(&child);
                let name = interner.intern(&name_str);
                let vis = visibility_of_node(&child, interner);
                let span = node_span(&child);
                let enum_local = LocalDefId::from_usize(*def_counter);
                *def_counter += 1;
                modules[parent_module].scope.declare(
                    name,
                    enum_local,
                    vis.clone(),
                    span,
                    Namespace::Types,
                );
                // The enum *type* is defined in `parent_module` (so an
                // `Inherited` enum is accessible from its own module).
                def_to_module.insert(enum_local, parent_module);

                // Synthetic module for the enum's variants, holding them in
                // the value namespace so `Color::Red` resolves `Color` as a
                // module-like scope. Uses its own fresh def id (distinct from
                // `enum_local`, which identifies the type / ADT).
                let enum_mod_local = LocalDefId::from_usize(*def_counter);
                *def_counter += 1;
                let enum_module = modules.push(ModuleData {
                    parent: Some(parent_module),
                    children: Vec::new(),
                    scope: ItemScope::default(),
                    origin: ModuleOrigin::Inline { span },
                    span,
                    def_id: enum_mod_local,
                    visibility: vis.clone(),
                });
                modules[parent_module].children.push((name, enum_module));
                def_to_module.insert(enum_mod_local, enum_module);

                // Variants live inside a `VariantList` child node, not
                // directly under `EnumDef`.
                let mut variant_idx: usize = 0;
                for vlist in child.children() {
                    if vlist.kind() != SyntaxKind::VariantList {
                        continue;
                    }
                    for vchild in vlist.children() {
                        if vchild.kind() != SyntaxKind::EnumVariant {
                            continue;
                        }
                        let vname_str = extract_ident(&vchild);
                        let vname = interner.intern(&vname_str);
                        let vvis = visibility_of_node(&vchild, interner);
                        let vspan = node_span(&vchild);
                        let vlocal = LocalDefId::from_usize(*def_counter);
                        *def_counter += 1;
                        modules[enum_module].scope.declare(
                            vname,
                            vlocal,
                            vvis,
                            vspan,
                            Namespace::Values,
                        );
                        variant_map
                            .insert(vlocal, (enum_local, VariantIdx::from_usize(variant_idx)));
                        variant_idx += 1;
                    }
                }
            }

            // Items that go into the namespace
            SyntaxKind::FnDef
            | SyntaxKind::StructDef
            | SyntaxKind::TraitDef
            | SyntaxKind::ImplDef
            | SyntaxKind::TypeAlias
            | SyntaxKind::ConstDef
            | SyntaxKind::StaticDef
            | SyntaxKind::ExternBlock => {
                if let Some(ns) = namespace_for_kind(child.kind()) {
                    let name_str = extract_ident(&child);
                    let name = interner.intern(&name_str);
                    let vis = visibility_of_node(&child, interner);
                    let id = LocalDefId::from_usize(*def_counter);
                    *def_counter += 1;
                    let span = node_span(&child);
                    def_to_module.insert(id, parent_module);

                    let scope = &mut modules[parent_module].scope;
                    let existing = match ns {
                        Namespace::Types => scope.types.contains_key(&name),
                        Namespace::Values => scope.values.contains_key(&name),
                        Namespace::Macros => scope.macros.contains_key(&name),
                    };
                    if existing {
                        diagnostics.push(GlyimDiagnostic::parse_error(
                            span,
                            format!("duplicate definition of `{}`", interner.resolve(name)),
                        ));
                    } else {
                        scope.declare(name, id, vis, span, ns);
                    }
                }
            }

            SyntaxKind::UseDecl => {
                // Plan §4.1: defer resolution to the fixed-point loop in
                // `build_def_map` instead of resolving inline here. The syntax
                // node is an Rc-backed handle and is safe to clone for later
                // re-processing.
                let vis = visibility_of_node(&child, interner);
                use_decls.push((child.clone(), parent_module, vis));
            }

            // Other syntax kinds (comments, expressions inside blocks, etc.) are
            // not item declarations and do not contribute to the def map.
            _ => {}
        }
    }
}

/// Extract the name of an inline module from its `Module` node as a String.
fn extract_module_name(module_node: &SyntaxNode) -> String {
    for child in module_node.children_with_tokens() {
        if let Some(token) = child.as_token()
            && token.kind() == SyntaxKind::Ident
        {
            return token.text().to_string();
        }
    }
    "__unnamed_module".to_string()
}

/// Extract the name of an item (e.g., function, struct) from its syntax node.
/// For `ImplDef`, we generate a synthetic unique name because impls have no inherent name.
/// For `ExternBlock` (used for `extern crate`), handle `as` aliasing.
fn extract_ident(node: &SyntaxNode) -> String {
    if node.kind() == SyntaxKind::ImplDef {
        let offset = u32::from(node.text_range().start());
        return format!("__impl_{offset}");
    }
    if node.kind() == SyntaxKind::ExternBlock {
        let mut found_as = false;
        let mut last_ident = None;
        for child in node.children_with_tokens() {
            if let Some(token) = child.as_token() {
                if token.kind() == SyntaxKind::KwAs {
                    found_as = true;
                } else if token.kind() == SyntaxKind::Ident {
                    let text = token.text().to_string();
                    last_ident = Some(text.clone());
                    if found_as {
                        // `last_ident` was just assigned from `text`, so
                        // return it directly instead of `.unwrap()`-ing the
                        // Option we just populated (micro-debt: eliminate the
                        // bare panic path on a provably-`Some` value).
                        return text;
                    }
                }
            }
        }
        if let Some(name) = last_ident {
            return name;
        }
    }
    for child in node.children_with_tokens() {
        if let Some(token) = child.as_token()
            && token.kind() == SyntaxKind::Ident
        {
            return token.text().to_string();
        }
    }
    let offset = u32::from(node.text_range().start());
    format!("__{:?}_anonymous_{}", node.kind(), offset)
}

/// Determine the namespace for a given syntax kind.
fn namespace_for_kind(kind: SyntaxKind) -> Option<Namespace> {
    match kind {
        SyntaxKind::FnDef | SyntaxKind::ConstDef | SyntaxKind::StaticDef => Some(Namespace::Values),
        SyntaxKind::StructDef
        | SyntaxKind::EnumDef
        | SyntaxKind::TraitDef
        | SyntaxKind::ImplDef
        | SyntaxKind::TypeAlias
        | SyntaxKind::ExternBlock => Some(Namespace::Types),
        _ => None,
    }
}

/// Walk the *entire* syntax tree for `extern "C" { fn name(...); }` import
/// blocks and register each inner `fn` in the crate-root value namespace as a
/// `FnDef`. FFI imports have C-linkage (global), so they are callable from any
/// module. Registration happens regardless of where the block appears (module
/// top level or nested inside a function body), which the structural
/// `collect_items` pass cannot do because it only walks top-level module
/// children. The HIR lowering already lowers these inner `fn`s into `FnDef`
/// items (see `lower/mod.rs`'s `ExternBlock` arm), and the type-checker
/// resolves each such item by `item.name` through the def-map — so this
/// declaration is what makes `extern "C" { fn foo(); }` calls resolve to a
/// callable with a registered signature.
fn collect_extern_imports(
    node: &SyntaxNode,
    root_module: ModuleId,
    modules: &mut IndexVec<ModuleId, ModuleData>,
    diagnostics: &mut Vec<GlyimDiagnostic>,
    interner: &mut Interner,
    def_counter: &mut usize,
    def_to_module: &mut FxHashMap<LocalDefId, ModuleId>,
) {
    for child in node.children() {
        if child.kind() == SyntaxKind::ExternBlock {
            for inner in child.children() {
                if inner.kind() == SyntaxKind::FnDef {
                    let name_str = extract_ident(&inner);
                    let name = interner.intern(&name_str);
                    let id = LocalDefId::from_usize(*def_counter);
                    *def_counter += 1;
                    let span = node_span(&inner);
                    def_to_module.insert(id, root_module);
                    let scope = &mut modules[root_module].scope;
                    // FFI imports have C-linkage (global): the same symbol may be
                    // bound by `extern "C"` blocks in several modules (e.g.
                    // `glyim_thread_unpark` is used by both the `future` and
                    // `thread` stdlib modules). That is valid, so re-declarations
                    // never collide — simply keep the first binding and skip the
                    // rest rather than emitting a hard "duplicate definition"
                    // error (which would abort def-map construction and hide every
                    // downstream type error).
                    if !scope.values.contains_key(&name) {
                        scope.declare(name, id, Visibility::Public, span, Namespace::Values);
                    }
                }
            }
        }
        // Recurse into every child so nested-in-body `extern` blocks are found.
        collect_extern_imports(
            &child,
            root_module,
            modules,
            diagnostics,
            interner,
            def_counter,
            def_to_module,
        );
    }
}

/// Extract visibility by looking for a `Visibility` node among the node's preceding siblings.
/// Supports `pub`, `pub(crate)`, `pub(super)`, `pub(self)`, and `pub(in path)`.
fn visibility_of_node(node: &SyntaxNode, interner: &Interner) -> Visibility {
    let mut prev = node.prev_sibling_or_token();
    while let Some(sibling) = prev {
        match sibling {
            SyntaxElement::Token(token) => {
                if token.kind() == SyntaxKind::KwPub {
                    return Visibility::Public;
                }
                if token.kind().is_trivia()
                    || token.kind() == SyntaxKind::Comma
                    || token.kind() == SyntaxKind::Semicolon
                {
                    prev = token.prev_sibling_or_token();
                    continue;
                }
                break;
            }
            SyntaxElement::Node(n) => {
                if n.kind() == SyntaxKind::Visibility {
                    let is_pub = n
                        .children_with_tokens()
                        .any(|e| e.kind() == SyntaxKind::KwPub);

                    if is_pub {
                        let has_paren = n
                            .children_with_tokens()
                            .any(|e| e.kind() == SyntaxKind::LParen);

                        if !has_paren {
                            return Visibility::Public;
                        }

                        let has_crate = n
                            .children_with_tokens()
                            .any(|e| e.kind() == SyntaxKind::KwCrate);
                        let has_super = n
                            .children_with_tokens()
                            .any(|e| e.kind() == SyntaxKind::KwSuper);
                        let has_self = n
                            .children_with_tokens()
                            .any(|e| e.kind() == SyntaxKind::KwSelf);

                        if has_crate {
                            return Visibility::PubCrate;
                        } else if has_super {
                            return Visibility::PubSuper;
                        } else if has_self {
                            return Visibility::Inherited;
                        }
                        // pub(in path)
                        let mut path_segments = Vec::new();
                        for child in n.children() {
                            if child.kind() == SyntaxKind::UsePath {
                                for p_child in child.children_with_tokens() {
                                    if let Some(tok) = p_child.as_token()
                                        && tok.kind() == SyntaxKind::Ident
                                    {
                                        path_segments.push(interner.intern(tok.text()));
                                    }
                                }
                            }
                        }
                        if !path_segments.is_empty() {
                            return Visibility::PubIn(path_segments);
                        }
                    }
                }
                break;
            }
        }
    }
    Visibility::Inherited
}
/// Create a `Span` from a syntax node's text range.
fn node_span(node: &SyntaxNode) -> Span {
    let range = node.text_range();
    let lo = ByteIdx::from_usize(u32::from(range.start()) as usize);
    let hi = ByteIdx::from_usize(u32::from(range.end()) as usize);
    Span::range(FileId::BOGUS, lo, hi, SyntaxContext::ROOT)
}

/// Check whether an item with the given visibility, defined in `defining_module`,
/// is accessible from `from_module` within the given `CrateDefMap`.
///
/// # Visibility rules
///
/// - `Visibility::Public`: always accessible from any module.
/// - `Visibility::Inherited`: accessible from the defining module and all of its
///   descendant modules (children, grandchildren, etc.).
/// - `Visibility::Module(id)`: accessible from the module with `ModuleId == id`
///   and all of its descendants.
///
/// # Preconditions
///
/// - `defining_module` must be a valid index into `def_map.modules`.
/// - `from_module` must be a valid index into `def_map.modules`.
pub(crate) fn is_accessible_from(
    vis: Visibility,
    defining_module: ModuleId,
    from_module: ModuleId,
    modules: &IndexVec<ModuleId, ModuleData>,
) -> bool {
    match vis {
        Visibility::Public => true,
        Visibility::PubCrate => {
            // Accessible from anywhere in the same crate.
            // Since def-map is per-crate, this is always true.
            true
        }
        Visibility::PubSuper => {
            // Accessible from the parent module of the defining module and its descendants.
            if let Some(parent) = modules[defining_module].parent {
                from_module == parent || is_descendant_of(from_module, parent, modules)
            } else {
                // If defining_module is the root, pub(super) is equivalent to pub(crate) or private.
                true
            }
        }
        Visibility::PubIn(path) => {
            // Resolve the path relative to the defining module's parent (as per Rust rules)
            let start_module = modules[defining_module].parent.unwrap_or(defining_module);
            if let Some(target_mod) = resolve_module_path_for_modules(
                modules,
                start_module,
                &glyim_core::path::Path {
                    segments: path
                        .iter()
                        .map(|n| glyim_core::path::PathSegment {
                            name: *n,
                            generic_args: None,
                        })
                        .collect(),
                    kind: glyim_core::path::PathKind::Plain,
                },
            ) {
                from_module == target_mod || is_descendant_of(from_module, target_mod, modules)
            } else {
                false
            }
        }
        Visibility::Inherited => is_descendant_of(from_module, defining_module, modules),
    }
}

/// Returns `true` if `module` is a descendant of (or equal to) `ancestor`.
///
/// Walks the parent chain from `module` upward; if `ancestor` is encountered,
/// the module is a descendant.
fn is_descendant_of(
    module: ModuleId,
    ancestor: ModuleId,
    modules: &IndexVec<ModuleId, ModuleData>,
) -> bool {
    let mut current = module;
    loop {
        if current == ancestor {
            return true;
        }
        match modules[current].parent {
            Some(parent) => current = parent,
            None => return false,
        }
    }
}

/// Look up the *declared* visibility of `def_id` in its defining module's own
/// scope. Entries created by a `use` import store the *binding's* visibility
/// (e.g. `Inherited` for a plain `use`), which is not the accessibility of the
/// target item itself — to validate an import we must consult the visibility
/// the item was declared with in its defining module.
///
/// Returns `None` when `def_id` is not found in `defining_mod`'s scope (e.g.
/// enum variants in synthetic modules); callers fall back to the stored entry
/// visibility in that case.
fn declared_visibility_of(
    modules: &IndexVec<ModuleId, ModuleData>,
    defining_mod: ModuleId,
    def_id: LocalDefId,
) -> Option<Visibility> {
    let scope = &modules[defining_mod].scope;
    scope
        .types
        .values()
        .chain(scope.values.values())
        .chain(scope.macros.values())
        .find(|(id, _, _)| *id == def_id)
        .map(|(_, vis, _)| vis.clone())
}

/// Validate that items in each module's scope are accessible from that module.
/// Items imported via `use` that are not accessible will generate a diagnostic.
/// Directly declared items always pass because the defining module equals the
/// current module, and `is_accessible_from` treats same-module access as valid.
fn validate_import_visibility(
    modules: &IndexVec<ModuleId, ModuleData>,
    def_to_module: &FxHashMap<LocalDefId, ModuleId>,
    interner: &Interner,
    diagnostics: &mut Vec<GlyimDiagnostic>,
) {
    for module_idx in 0..modules.len() {
        let module_id = ModuleId::from_usize(module_idx);
        let scope = &modules[module_id].scope;

        // Check type namespace items
        for (name, (def_id, vis, span)) in &scope.types {
            if let Some(&defining_mod) = def_to_module.get(def_id) {
                // A plain `use` binding stores `Visibility::Inherited`, which
                // is NOT the accessibility of the imported item. For entries
                // whose target lives in a *different* module, validate against
                // the target's declared visibility instead; otherwise a legal
                // `use io::Read` from a sibling module (`fs`) is flagged as
                // private simply because `fs` is not a descendant of `io`.
                let effective_vis = if defining_mod == module_id {
                    vis.clone()
                } else {
                    declared_visibility_of(modules, defining_mod, *def_id)
                        .unwrap_or_else(|| vis.clone())
                };
                if !is_accessible_from(effective_vis, defining_mod, module_id, modules) {
                    diagnostics.push(GlyimDiagnostic::parse_error(
                        *span,
                        format!(
                            "`{}` is private and not accessible from this module",
                            interner.resolve(*name)
                        ),
                    ));
                }
            }
        }

        // Check value namespace items
        for (name, (def_id, vis, span)) in &scope.values {
            if let Some(&defining_mod) = def_to_module.get(def_id) {
                let effective_vis = if defining_mod == module_id {
                    vis.clone()
                } else {
                    declared_visibility_of(modules, defining_mod, *def_id)
                        .unwrap_or_else(|| vis.clone())
                };
                if !is_accessible_from(effective_vis, defining_mod, module_id, modules) {
                    diagnostics.push(GlyimDiagnostic::parse_error(
                        *span,
                        format!(
                            "`{}` is private and not accessible from this module",
                            interner.resolve(*name)
                        ),
                    ));
                }
            }
        }

        // Check macro namespace items
        for (name, (def_id, vis, span)) in &scope.macros {
            if let Some(&defining_mod) = def_to_module.get(def_id) {
                let effective_vis = if defining_mod == module_id {
                    vis.clone()
                } else {
                    declared_visibility_of(modules, defining_mod, *def_id)
                        .unwrap_or_else(|| vis.clone())
                };
                if !is_accessible_from(effective_vis, defining_mod, module_id, modules) {
                    diagnostics.push(GlyimDiagnostic::parse_error(
                        *span,
                        format!(
                            "macro `{}` is private and not accessible from this module",
                            interner.resolve(*name)
                        ),
                    ));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Plan §22.6: `insert_use` — the missing def-map mutation API for auto-import.
//
// Given a source file and an import path (e.g. `rustc_hash::FxHashMap`),
// return edited source that adds the `use` statement. Existing top-level `use`
// lines are reused: the new path is appended to the contiguous `use` block at
// the top of the file (deduplicated), otherwise a new `use <path>;` line is
// inserted at the top (after any leading shebang / license comments).
// ---------------------------------------------------------------------------

/// Parse the import path out of a top-level `use` statement line.
/// Handles `use a::b;`, `pub use a::b;`, and `use a::{b, c};` (returns the
/// group head `a::{b, c}` so dedup against the exact same group works).
fn use_line_path(trimmed: &str) -> Option<String> {
    let rest = trimmed
        .strip_prefix("pub use ")
        .or_else(|| trimmed.strip_prefix("use "))?;
    let without_semi = rest.strip_suffix(';').unwrap_or(rest).trim();
    if without_semi.is_empty() {
        None
    } else {
        Some(without_semi.to_string())
    }
}

/// Leaf names of a group path `head::{a, b}` (trimmed, `as` aliases dropped
/// to their source name); `None` for a plain path.
fn group_leaf_names(path: &str) -> Option<Vec<String>> {
    let open = path.find("::{")?;
    let close = path.rfind('}')?;
    if close <= open {
        return None;
    }
    Some(
        path[open + 3..close]
            .split(',')
            .map(|part| {
                let part = part.trim();
                part.split_whitespace().next().unwrap_or(part).to_string()
            })
            .filter(|part| !part.is_empty())
            .collect(),
    )
}

/// Plan §22.6 auto-import: compute where to insert a `use <import_path>;`
/// statement into `source` and what to insert, returning the byte offset at which
/// to place the insertion and the exact text (newline-terminated) to insert.
/// Reuses the existing top-level `use` block when present. Returns `None` when
/// the path is already imported (idempotent).
#[must_use]
pub fn insert_use_edit(source: &str, import_path: &str) -> Option<(usize, String)> {
    let lines: Vec<&str> = source.lines().collect();

    // Collect indices of top-level (non-indented) `use`/`pub use` lines.
    let mut use_lines: Vec<usize> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if (trimmed.starts_with("use ") || trimmed.starts_with("pub use "))
            && !line.starts_with(' ')
            && !line.starts_with('\t')
        {
            use_lines.push(i);
        }
    }

    // Idempotency: already imported (exact path, ignoring `pub`)?
    for &i in &use_lines {
        if let Some(p) = use_line_path(lines[i].trim_start()) {
            if p == import_path {
                return None;
            }
        }
    }

    // Group dedup: `use a::{X, Y}` already brings `X`/`Y` into scope, so
    // requesting the same leaf names under a different head
    // (`use b::{X, Y}`) would only re-import the same names and shadow /
    // clash. Treat a group request as satisfied when every requested leaf
    // is already imported by some existing top-level group (or plain use).
    if let Some(requested) = group_leaf_names(import_path) {
        let mut imported: Vec<String> = Vec::new();
        for &i in &use_lines {
            if let Some(p) = use_line_path(lines[i].trim_start()) {
                if let Some(leaves) = group_leaf_names(&p) {
                    imported.extend(leaves);
                } else {
                    // A plain (non-group) path contributes its last segment.
                    imported.push(p.rsplit("::").next().unwrap_or(&p).to_string());
                }
            }
        }
        if !requested.is_empty() && requested.iter().all(|leaf| imported.contains(leaf)) {
            return None;
        }
    }

    // The text to insert: a newline-terminated `use` line.
    let new_text = format!("use {import_path};\n");

    if use_lines.is_empty() {
        // No existing use block: insert at the top, after any leading shebang.
        let mut insert_line = 0usize;
        if let Some(first) = lines.first() {
            if first.starts_with("#!") {
                insert_line = 1;
            }
        }
        // Byte offset of the start of `insert_line`.
        let offset = lines
            .iter()
            .take(insert_line)
            .map(|l| l.len() + 1) // +1 for the '\n'
            .sum();
        Some((offset, new_text))
    } else {
        // Append after the last existing `use` line (newline-terminated already).
        // The `else` is reached only when `use_lines` is non-empty, so `last()`
        // is `Some`; `unwrap_or` makes that contract explicit instead of a bare
        // `.unwrap()` panic path (micro-debt eradication).
        let last_use = *use_lines.last().unwrap_or(&0);
        let offset = lines.iter().take(last_use + 1).map(|l| l.len() + 1).sum();
        Some((offset, new_text))
    }
}

/// Insert a `use <import_path>;` statement into `source`, reusing the existing
/// top-level `use` block when one is present. Idempotent: returns `source`
/// unchanged when the path is already imported.
#[must_use]
pub fn insert_use(source: &str, import_path: &str) -> String {
    let Some((offset, new_text)) = insert_use_edit(source, import_path) else {
        return source.to_string();
    };
    let mut out = String::with_capacity(source.len() + new_text.len());
    out.push_str(&source[..offset]);
    out.push_str(&new_text);
    out.push_str(&source[offset..]);
    out
}

#[cfg(test)]
mod tests;
