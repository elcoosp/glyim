use glyim_core::Interner;
use glyim_core::primitives::Mutability;
use glyim_hir::{Body, CrateHir, Expr, ExprId, ItemKind, Pat};
use glyim_span::{FileId, Span};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Debug, Clone)]
/// `Reference`.
pub struct Reference {
    /// `Struct`.
    pub file_id: FileId,
    /// `Struct`.
    pub span: Span,
    /// `Struct`.
    pub is_definition: bool,
    /// `Struct`.
    pub kind: ReferenceKind,
    /// Read/write access. A reference is `Write` when it is the direct LHS of an
    /// `Expr::Assign` or the operand of a `&mut` borrow; everything else is a
    /// `Read`. Mirrors Tier 1.1's `is_mut_use` classification.
    pub access: AccessKind,
    /// The definition this reference resolves to, when name resolution
    /// succeeded (from the def map / symbol index).
    pub def_id: Option<glyim_core::def_id::DefId>,
    /// T129-PATCHED [LSP-5]: the `ItemId` of the enclosing HIR item (for
    /// locals, the function/impl-method body that owns them; for free
    /// items, the item itself). Rename uses this to filter refs to a
    /// single scope — otherwise renaming a local `x` in one function
    /// renames every `x` in every other function that shares the name.
    pub owner_item_id: Option<u32>,
    /// T129-PATCHED [LSP-5]: `true` for a top-level item's own name (its
    /// definition and every reference to it, cross-module). `false` for
    /// locals, params, fields, and variants — anything whose name is
    /// scoped to a single item. Rename filters refs by `owner_item_id`
    /// only when this is `false`; item-level names stay global.
    pub is_item_level: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// `AccessKind`.
pub enum AccessKind {
    /// `Variant`.
    Read,
    /// `Variant`.
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// `ReferenceKind`.
pub enum ReferenceKind {
    /// `Variant`.
    Call,
    /// `Variant`.
    TypeReference,
    /// `Variant`.
    FieldAccess,
    /// `Variant`.
    Constructor,
    /// `Variant`.
    Pattern,
    /// `Variant`.
    Definition,
    /// `Variant`.
    Variable,
}

/// `ReferenceGraph`.
pub struct ReferenceGraph {
    references: FxHashMap<String, Vec<Reference>>,
    function_names: FxHashSet<String>,
}

impl Default for ReferenceGraph {
    fn default() -> Self {
        Self::new()
    }
}

impl ReferenceGraph {
    /// new.
    #[must_use]
    pub fn new() -> Self {
        Self {
            references: FxHashMap::default(),
            function_names: FxHashSet::default(),
        }
    }

    /// `build_from_hir`.
    pub fn build_from_hir(&mut self, file_id: FileId, hir: &CrateHir, interner: &Interner) {
        // T051-PATCHED [LSP-2]: only drop refs that belong to *this* file.
        // The previous `retain(|_, refs| refs.iter().all(|r| r.file_id != file_id))`
        // dropped the whole entry (including refs from OTHER files) as soon
        // as one entry pointed at the rebuilt file, so cross-file rename /
        // find-references silently lost occurrences in every other file.
        for refs in self.references.values_mut() {
            refs.retain(|r| r.file_id != file_id);
        }
        self.references.retain(|_, refs| !refs.is_empty());

        for item in hir.items.iter() {
            if let ItemKind::Fn(_) = &item.kind {
                let name = interner.resolve(item.name).to_string();
                self.function_names.insert(name);
            }
        }

        let mut seen = FxHashSet::default();
        let function_names = &self.function_names;

        // T129-PATCHED [LSP-5]: the reference graph records which HIR
        // `ItemId` owns each reference. Rename uses this to filter refs
        // to a single scope — without it, renaming a local `x` in one
        // function renames every `x` in every other function.
        // Implemented as a Cell so the closure can read it while the
        // outer loop mutates it, avoiding a cascade through the 11
        // `add_ref` call sites.
        let current_owner: std::cell::Cell<Option<u32>> = std::cell::Cell::new(None);

        let mut add_ref =
            |name: &str, span: Span, is_def: bool, kind: ReferenceKind, access: AccessKind| {
                let key = (
                    name.to_string(),
                    file_id,
                    span.lo().to_usize(),
                    span.hi().to_usize(),
                    kind,
                    access,
                );
                if seen.insert(key) {
                    self.references
                        .entry(name.to_string())
                        .or_default()
                        .push(Reference {
                            file_id,
                            span,
                            is_definition: is_def,
                            kind,
                            access,
                            def_id: None,
                            owner_item_id: current_owner.get(),
                            // Set true only by the outer item loop below;
                            // the inner add_ref calls all default to false.
                            is_item_level: false,
                        });
                }
            };

        for item in hir.items.iter() {
            current_owner.set(Some(item.id.to_raw()));
            let name = interner.resolve(item.name).to_string();
            add_ref(
                &name,
                item.span,
                true,
                ReferenceKind::Definition,
                AccessKind::Read,
            );

            if let ItemKind::Fn(fn_item) = &item.kind {
                for param in &fn_item.params {
                    let param_name = interner.resolve(param.name).to_string();
                    add_ref(
                        &param_name,
                        param.span,
                        true,
                        ReferenceKind::Definition,
                        AccessKind::Read,
                    );
                }
            }
            if let ItemKind::Struct(struct_item) = &item.kind {
                for field in &struct_item.fields {
                    let field_name = interner.resolve(field.name).to_string();
                    add_ref(
                        &field_name,
                        field.span,
                        true,
                        ReferenceKind::Definition,
                        AccessKind::Read,
                    );
                }
            }
            if let ItemKind::Enum(enum_item) = &item.kind {
                for variant in &enum_item.variants {
                    let variant_name = interner.resolve(variant.name).to_string();
                    add_ref(
                        &variant_name,
                        variant.span,
                        true,
                        ReferenceKind::Definition,
                        AccessKind::Read,
                    );
                }
            }
        }
        fn walk_pattern(
            pat_id: glyim_hir::PatId,
            body: &Body,
            interner: &Interner,
            add_ref: &mut impl FnMut(&str, Span, bool, ReferenceKind, AccessKind),
            access: AccessKind,
        ) {
            let pat = &body.pats[pat_id];
            // T053-PATCHED [LSP-4]: prefer the real pattern span when the
            // lowering recorded one. Synthesized patterns (async desugar)
            // still come back as `Span::DUMMY`; callers skip those.
            let pat_span = body.pat_spans.get(pat_id).copied().unwrap_or(Span::DUMMY);
            match pat {
                Pat::Binding { name, .. } => {
                    let name_str = interner.resolve(*name).to_string();
                    add_ref(&name_str, pat_span, true, ReferenceKind::Definition, access);
                }
                Pat::Struct { fields, .. } => {
                    for (_, pat_id) in fields {
                        walk_pattern(*pat_id, body, interner, add_ref, access);
                    }
                }
                Pat::Tuple(pats) | Pat::Or(pats) => {
                    for p in pats {
                        walk_pattern(*p, body, interner, add_ref, access);
                    }
                }
                _ => {}
            }
        }

        fn extract_path_name(expr_id: ExprId, body: &Body, interner: &Interner) -> Option<String> {
            let expr = &body.exprs[expr_id];
            match expr {
                Expr::Path(path) => path
                    .as_name()
                    .map(|name| interner.resolve(name).to_string()),
                Expr::Ref { expr, .. } => extract_path_name(*expr, body, interner),
                Expr::Unary { expr, .. } => extract_path_name(*expr, body, interner),
                Expr::Field { receiver, .. } => extract_path_name(*receiver, body, interner),
                _ => None,
            }
        }

        fn walk_expr(
            expr_id: ExprId,
            body: &Body,
            interner: &Interner,
            _file_id: FileId,
            add_ref: &mut impl FnMut(&str, Span, bool, ReferenceKind, AccessKind),
            function_names: &FxHashSet<String>,
            in_call_func: bool,
            access: AccessKind,
        ) {
            let expr = &body.exprs[expr_id];
            let span = body.expr_spans.get(expr_id).copied().unwrap_or(Span::DUMMY);

            match expr {
                Expr::Path(path) => {
                    if let Some(name) = path.as_name() {
                        let name_str = interner.resolve(name).to_string();
                        if !in_call_func && !function_names.contains(&name_str) {
                            add_ref(&name_str, span, false, ReferenceKind::Variable, access);
                        }
                    }
                }
                Expr::Call { func, args } => {
                    if let Some(name) = extract_path_name(*func, body, interner) {
                        add_ref(&name, span, false, ReferenceKind::Call, AccessKind::Read);
                    }
                    walk_expr(
                        *func,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        true,
                        AccessKind::Read,
                    );
                    for arg in args {
                        walk_expr(
                            *arg,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                }
                Expr::MethodCall {
                    receiver,
                    method,
                    args,
                    ..
                } => {
                    walk_expr(
                        *receiver,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                    let method_str = interner.resolve(*method).to_string();
                    add_ref(
                        &method_str,
                        span,
                        false,
                        ReferenceKind::Call,
                        AccessKind::Read,
                    );
                    for arg in args {
                        walk_expr(
                            *arg,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                }
                Expr::Field { receiver, field } => {
                    walk_expr(
                        *receiver,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                    let field_str = interner.resolve(*field).to_string();
                    add_ref(
                        &field_str,
                        span,
                        false,
                        ReferenceKind::FieldAccess,
                        AccessKind::Read,
                    );
                }
                Expr::Binary { lhs, rhs, .. } => {
                    walk_expr(
                        *lhs,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                    walk_expr(
                        *rhs,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Unary { expr, .. } => {
                    walk_expr(
                        *expr,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Block { stmts, tail } => {
                    for stmt in stmts {
                        walk_expr(
                            *stmt,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                    if let Some(tail_expr) = tail {
                        walk_expr(
                            *tail_expr,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                }
                Expr::If {
                    cond,
                    then_branch,
                    else_branch,
                } => {
                    walk_expr(
                        *cond,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                    walk_expr(
                        *then_branch,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                    if let Some(else_expr) = else_branch {
                        walk_expr(
                            *else_expr,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                }
                Expr::Match { scrutinee, arms } => {
                    walk_expr(
                        *scrutinee,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                    for arm in arms {
                        walk_pattern(arm.pat, body, interner, add_ref, AccessKind::Read);
                        if let Some(guard) = arm.guard {
                            walk_expr(
                                guard,
                                body,
                                interner,
                                _file_id,
                                add_ref,
                                function_names,
                                false,
                                AccessKind::Read,
                            );
                        }
                        walk_expr(
                            arm.body,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                }
                Expr::Return { value: Some(val) } => {
                    walk_expr(
                        *val,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Return { value: None } => {}
                Expr::Break { value: Some(val) } => {
                    walk_expr(
                        *val,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Break { value: None } => {}
                Expr::Let {
                    pat,
                    pat_span,
                    value,
                    ..
                } => {
                    // The pattern of a `let` introduces a *write* to the bound
                    // variable (mirrors the `Expr::Assign` LHS write tracking).
                    // INF-13: use the PATTERN's own span, not the whole `let`
                    // statement's — otherwise a rename of the bound name
                    // rewrote the entire `let x = <init>;` line.
                    if let Pat::Binding { name, .. } = &body.pats[*pat] {
                        let name_str = interner.resolve(*name).to_string();
                        // INF-13: use the PATTERN's span, not the whole `let`
                        // statement's (`span`), so a rename edits only the
                        // identifier and does not clobber the initializer.
                        add_ref(
                            &name_str,
                            *pat_span,
                            true,
                            ReferenceKind::Variable,
                            AccessKind::Write,
                        );
                    }
                    // Walk the initializer only (not the pattern to avoid
                    // duplicate uses of the bound name).
                    walk_expr(
                        *value,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Assign { lhs, rhs } => {
                    if let Expr::Path(path) = &body.exprs[*lhs]
                        && let Some(name) = path.as_name()
                    {
                        let name_str = interner.resolve(name).to_string();
                        // T052-PATCHED [LSP-3]: use the LHS expression's own
                        // span (and, when available, its path segment span)
                        // instead of the enclosing Assign's span. The outer
                        // span covered the whole `x = 5;` statement, so a
                        // rename generated an edit that rewrote the entire
                        // assignment (`z;`) and destroyed the initializer.
                        let lhs_span = body.expr_spans.get(*lhs).copied().unwrap_or(span);
                        add_ref(
                            &name_str,
                            lhs_span,
                            true,
                            ReferenceKind::Variable,
                            AccessKind::Write,
                        );
                    }
                    // Walk RHS only (not LHS to avoid duplicate use)
                    walk_expr(
                        *rhs,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Loop { body: loop_body } => {
                    walk_expr(
                        *loop_body,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::While {
                    cond,
                    body: loop_body,
                } => {
                    walk_expr(
                        *cond,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                    walk_expr(
                        *loop_body,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::For {
                    pat,
                    iterable,
                    body: loop_body,
                } => {
                    walk_pattern(*pat, body, interner, add_ref, AccessKind::Read);
                    walk_expr(
                        *iterable,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                    walk_expr(
                        *loop_body,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Struct { fields, spread, .. } => {
                    for (_, field_expr) in fields {
                        walk_expr(
                            *field_expr,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                    if let Some(spread_expr) = spread {
                        walk_expr(
                            *spread_expr,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                }
                Expr::Array(elems) | Expr::Tuple(elems) => {
                    for elem in elems {
                        walk_expr(
                            *elem,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                }
                Expr::Closure {
                    params,
                    param_tys: _,
                    body: closure_body,
                    is_move: _,
                } => {
                    for param in params {
                        walk_pattern(*param, body, interner, add_ref, AccessKind::Read);
                    }
                    walk_expr(
                        *closure_body,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Index { base, index } => {
                    walk_expr(
                        *base,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                    walk_expr(
                        *index,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Range { start, end, .. } => {
                    if let Some(start_expr) = start {
                        walk_expr(
                            *start_expr,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                    if let Some(end_expr) = end {
                        walk_expr(
                            *end_expr,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                }
                Expr::Cast { expr, .. } => {
                    walk_expr(
                        *expr,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                Expr::Ref { expr, mutability } => {
                    // A `&mut x` borrow is a write to `x` (mirrors Tier 1.1's
                    // is_mut_use classification); `&x` is a read borrow.
                    let operand_access = if *mutability == Mutability::Mut {
                        AccessKind::Write
                    } else {
                        AccessKind::Read
                    };
                    walk_expr(
                        *expr,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        operand_access,
                    );
                }
                // These variants carry no sub-expressions to recurse into, so a
                // no-op traversal is the correct (exhaustive) handling. Listing
                // them explicitly — instead of a `_ => {}` wildcard — means a
                // future `Expr` variant that DOES carry children will be a
                // compile error here, forcing a real traversal to be written
                // (Phase 8.1, unstub-5).
                Expr::Missing | Expr::Literal(_) | Expr::Continue | Expr::Err => {}
                Expr::Await { expr } | Expr::Try { expr } => {
                    walk_expr(
                        *expr,
                        body,
                        interner,
                        _file_id,
                        add_ref,
                        function_names,
                        false,
                        AccessKind::Read,
                    );
                }
                // GSX view expressions (finding F7): holes are body-owned
                // ExprIds — traverse them so go-to-definition/rename reach
                // into attribute values and block children.
                Expr::Gsx(g) => {
                    for hole in collect_gsx_holes(g) {
                        walk_expr(
                            hole,
                            body,
                            interner,
                            _file_id,
                            add_ref,
                            function_names,
                            false,
                            AccessKind::Read,
                        );
                    }
                }
            }
        }

        // LSP-CALL-HIERARCHY: map each body to the item that owns it, so
        // the body walk below can attribute its references to the
        // enclosing item. `current_owner` used to keep the item loop's
        // LAST value for the whole body walk — every body-owned reference
        // (local bindings, call sites, field accesses) carried the final
        // item's `ItemId`, so T129 scope-owner filtering (rename,
        // document highlight) grouped by the wrong scope on any file with
        // more than one item, and the call-hierarchy caller join resolved
        // every caller to the last function in the file. Fn items, trait
        // default methods, and impl methods all carry bodies.
        let mut body_owners: FxHashMap<u32, u32> = FxHashMap::default();
        for item in hir.items.iter() {
            let owner = item.id.to_raw();
            match &item.kind {
                ItemKind::Fn(f) => {
                    if let Some(body) = f.body {
                        body_owners.insert(body.to_raw(), owner);
                    }
                }
                ItemKind::Trait(t) => {
                    for m in &t.methods {
                        if let Some(body) = m.default_body {
                            body_owners.insert(body.to_raw(), owner);
                        }
                    }
                }
                ItemKind::Impl(i) => {
                    for m in &i.methods {
                        if let Some(body) = m.body {
                            body_owners.insert(body.to_raw(), owner);
                        }
                    }
                }
                _ => {}
            }
        }

        for (body_id, body) in hir.bodies.iter_enumerated() {
            current_owner.set(body_owners.get(&body_id.to_raw()).copied());
            for param in &body.params {
                walk_pattern(*param, body, interner, &mut add_ref, AccessKind::Read);
            }
            for (expr_id, _) in body.exprs.iter_enumerated() {
                walk_expr(
                    expr_id,
                    body,
                    interner,
                    file_id,
                    &mut add_ref,
                    function_names,
                    false,
                    AccessKind::Read,
                );
            }
        }

        // T129-PATCHED [LSP-5]: the `add_ref` closure's mutable borrow of
        // `self.references` ends at its last use above (NLL), so the
        // post-pass can mutate `self.references` directly — no explicit
        // `drop` needed (`drop` on a closure is a no-op).

        // T129-PATCHED [LSP-5]: post-pass to mark item-level definitions.
        // Any `is_definition=true` ref whose span matches a HIR item's own
        // span is the item's own name — item-level (cross-module visible).
        // Everything else (locals, params, fields, variants) is scoped.
        for item in hir.items.iter() {
            let name = interner.resolve(item.name).to_string();
            if let Some(refs) = self.references.get_mut(&name) {
                for r in refs.iter_mut() {
                    if r.is_definition
                        && r.file_id == file_id
                        && r.span.lo() == item.span.lo()
                        && r.span.hi() == item.span.hi()
                    {
                        r.is_item_level = true;
                    }
                }
            }
        }
    }

    /// `find_references`.
    #[must_use]
    pub fn find_references(&self, symbol_name: &str) -> &[Reference] {
        self.references
            .get(symbol_name)
            .map(std::vec::Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether `name` is a function-item name recorded by the graph (only
    /// `ItemKind::Fn` items register here — impl methods and trait default
    /// methods do not). The call-hierarchy source (LSP-CALL-HIERARCHY)
    /// gates its targets on this: struct/enum items are recorded in the
    /// same store, but a call hierarchy is function-shaped, and answering
    /// one for a struct would be a lie.
    #[must_use]
    pub fn is_function_name(&self, name: &str) -> bool {
        self.function_names.contains(name)
    }

    /// Iterate every recorded reference together with the symbol name it
    /// is keyed under (the value rows do not carry the key themselves).
    /// The call-hierarchy engine (LSP-CALL-HIERARCHY) needs the
    /// owner-keyed (`item_definition_by_owner`) and extent-keyed
    /// (`item_definition_at`) joins that the name-keyed `find_references`
    /// cannot answer without the key.
    pub fn iter_with_names(&self) -> impl Iterator<Item = (&str, &Reference)> {
        self.references
            .iter()
            .flat_map(|(name, refs)| refs.iter().map(move |r| (name.as_str(), r)))
    }

    /// Every symbol name that has at least one recorded reference (definition
    /// or use). Since every `Reference` is either a `Read` or a `Write`
    /// (see `AccessKind`), a name absent from this set has no reads and no
    /// writes anywhere in the indexed HIR — i.e. it is unused. Used by the
    /// unused-import code action (Tier 6.5) to replace the old text-substring
    /// heuristic, which false-positived on shadowed names and false-negatived
    /// on names that appear only inside strings/comments.
    #[must_use]
    pub fn used_symbols(&self) -> FxHashSet<String> {
        self.references.keys().cloned().collect()
    }

    #[doc(hidden)]
    pub fn insert_test_reference(&mut self, name: &str, reference: Reference) {
        self.references
            .entry(name.to_string())
            .or_default()
            .push(reference);
    }
}

/// Collect every hole `ExprId` in a GSX element tree (attrs + block
/// children, nested elements included).
fn collect_gsx_holes(g: &glyim_hir::GsxExpr) -> Vec<ExprId> {
    let mut out = Vec::new();
    fn push_tree(g: &glyim_hir::GsxExpr, out: &mut Vec<ExprId>) {
        for attr in &g.attrs {
            match attr {
                glyim_hir::GsxAttrHIR::Spread(e) => out.push(*e),
                glyim_hir::GsxAttrHIR::Plain { value, .. }
                | glyim_hir::GsxAttrHIR::Directive { value, .. } => {
                    if let glyim_hir::GsxAttrValue::Expr(e) = value {
                        out.push(*e);
                    }
                }
            }
        }
        fn push_children(children: &[glyim_hir::GsxChildHIR], out: &mut Vec<ExprId>) {
            for child in children {
                match child {
                    glyim_hir::GsxChildHIR::Expr(e) => out.push(*e),
                    glyim_hir::GsxChildHIR::Node(nested) => push_tree(nested, out),
                    glyim_hir::GsxChildHIR::Text(_) => {}
                    glyim_hir::GsxChildHIR::For {
                        iter, key, body, ..
                    } => {
                        out.push(*iter);
                        if let Some(k) = key {
                            out.push(*k);
                        }
                        push_children(body, out);
                    }
                }
            }
        }
        push_children(&g.children, out);
    }
    push_tree(g, &mut out);
    out
}
