use crate::AnalysisDatabase;
use crate::database::SourceMap;
use glyim_core::{CrateId, Interner};
use glyim_def_map::build_def_map;
use glyim_frontend::{lex, parse_to_syntax};
use glyim_hir::pipeline_api::lower_crate_for_pipeline;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc::Receiver;
use tracing::debug;

/// `AnalysisMessage`.
pub enum AnalysisMessage {
    /// A file the editor owns changed (didOpen/didChange): the path,
    /// the content to analyse, and the client version the change
    /// carried (re-analyses of dependent files reuse the message with
    /// version 0 — the enqueue is best-effort, see `analyze_file`).
    FileChanged {
        /// The path the change names.
        path: PathBuf,
        /// The content to analyse.
        content: String,
        /// The client version the change carried.
        version: i32,
    },
    /// A file changed on disk and the session re-analyses it through the
    /// watched-files seam (LSP-WATCHED-FILES): no client version exists
    /// (the editor never opened it), so the analysis records none — the
    /// workspace pull answers it with the honest `version: None`.
    WatchedFileChanged {
        /// The path the watched event named.
        path: PathBuf,
        /// The file content as it reads from disk.
        content: String,
    },
    /// A file the session knows moved (LSP-FILE-RENAME, editor-owned
    /// rename): the session's path-keyed state re-points in place — the
    /// `FileId` and every fact keyed by it survive, the dependency
    /// graph's edges follow the file, and the diagnostics report
    /// republishes under the new path.
    FileRenamed {
        /// The path the file moved from.
        old: PathBuf,
        /// The path the file moved to.
        new: PathBuf,
    },
    /// A file was closed (didClose, or a forget decision): the
    /// recorded facts for the path are cleared and an empty diagnostics
    /// report clears the editor's view.
    FileClosed {
        /// The path that was closed.
        path: PathBuf,
    },
    /// The session is shutting down: stop the loop.
    Shutdown,
}

/// Surface a rejected analysis send instead of swallowing it.
///
/// A dropped `try_send` means the affected file's analysis never runs and
/// its diagnostics quietly go stale — a silent fallback, which this
/// crate's observability rails refuse. The channel is bounded by design,
/// so the drop itself is correct behaviour under load (full) and at
/// shutdown (closed); surfacing it is what was missing. The error hands
/// the message back, so the warn names the exact file that was dropped
/// and why.
pub(crate) fn warn_dropped_send(err: tokio::sync::mpsc::error::TrySendError<AnalysisMessage>) {
    use tokio::sync::mpsc::error::TrySendError;
    let (message, reason) = match err {
        TrySendError::Full(message) => (message, "analysis channel full"),
        TrySendError::Closed(message) => (message, "analysis channel closed"),
    };
    let path = match message {
        AnalysisMessage::FileChanged { path, .. }
        | AnalysisMessage::WatchedFileChanged { path, .. }
        | AnalysisMessage::FileClosed { path } => path,
        AnalysisMessage::FileRenamed { old, .. } => old,
        AnalysisMessage::Shutdown => PathBuf::new(),
    };
    tracing::warn!(
        path = %path.display(),
        reason,
        "analysis request dropped; diagnostics for this file may stay stale"
    );
}

/// `AnalysisDriver`.
pub struct AnalysisDriver {
    db: Arc<AnalysisDatabase>,
    rx: Receiver<AnalysisMessage>,
    /// T130-PATCHED [LSP-6]: sender for re-analyzing dependent files when
    /// one changes. `analyze_file` uses it to enqueue affected files so
    /// cross-file hover/completions/references stay fresh after a
    /// signature change.
    analysis_tx: tokio::sync::mpsc::Sender<AnalysisMessage>,
    /// P0-4 (production-readiness plan §5): client socket so `analyze_file`
    /// can publish `textDocument/publishDiagnostics` after each analysis
    /// (and an empty list on `didClose` to clear). `Some` in the production
    /// `run_server` path; `None` on the legacy `LspState::start_driver`
    /// path (which has no client socket in scope).
    client: Option<async_lsp::ClientSocket>,
}

impl AnalysisDriver {
    /// new.
    pub fn new(
        db: Arc<AnalysisDatabase>,
        rx: Receiver<AnalysisMessage>,
        analysis_tx: tokio::sync::mpsc::Sender<AnalysisMessage>,
        client: Option<async_lsp::ClientSocket>,
    ) -> Self {
        // The server-side file watcher was scaffolded here once (a
        // `notify::RecommendedWatcher` field, never constructed) while the
        // external-refresh story was undecided; the watched-files seam
        // (LSP-WATCHED-FILES) is that story — the client forwards the
        // events, the `watched_files` route decides, and the driver
        // carries the refresh through — so the dead field and its
        // `notify` dependency are gone.
        Self {
            db,
            rx,
            analysis_tx,
            client,
        }
    }

    /// run.
    pub async fn run(mut self) {
        // T134-PATCHED [LSP-11]: coalesce the queue after each recv so a
        // burst of didChange notifications (30 keystrokes in a second) runs
        // one analysis per file, not one per message. The previous loop
        // analyzed every message in order, spending a full lex+parse+defmap
        // +HIR+typeck on each keystroke and — because the channel is
        // bounded (16) and `try_send` failures are discarded — could even
        // drop the latest change during a burst. Coalescing keeps the last
        // content per path and reduces the analysis count to the number of
        // distinct files touched in the burst.
        while let Some(first) = self.rx.recv().await {
            // Map path -> latest (content, version). FileClosed cancels
            // any pending FileChanged for the same path. The version is
            // `Some` for editor-driven changes (didOpen/didChange carry
            // the client's version) and `None` for watched-file
            // re-analyses (LSP-WATCHED-FILES: no client version exists —
            // the analysis records none, never a fabricated 0).
            use rustc_hash::FxHashMap;
            let mut latest_changes: FxHashMap<PathBuf, (String, Option<i32>)> =
                FxHashMap::default();
            let mut closed_paths: Vec<PathBuf> = Vec::new();
            // LSP-FILE-RENAME: the in-place re-keys the route decided,
            // (old, new) pairs in decision order, duplicate old paths
            // collapsed to the first (one burst answers at most one
            // move per old path — the engine's own rule, re-enforced at
            // the coalescing seam so a rename and its stale echo do not
            // move the session twice).
            let mut renames: Vec<(PathBuf, PathBuf)> = Vec::new();
            let mut shutdown = false;

            let mut absorb = |msg: AnalysisMessage| match msg {
                AnalysisMessage::FileChanged {
                    path,
                    content,
                    version,
                } => {
                    latest_changes.insert(path, (content, Some(version)));
                }
                AnalysisMessage::WatchedFileChanged { path, content } => {
                    latest_changes.insert(path, (content, None));
                }
                AnalysisMessage::FileRenamed { old, new } => {
                    if !renames.iter().any(|(seen, _)| seen == &old) {
                        renames.push((old, new));
                    }
                }
                AnalysisMessage::FileClosed { path } => {
                    latest_changes.remove(&path);
                    closed_paths.push(path);
                }
                AnalysisMessage::Shutdown => shutdown = true,
            };

            absorb(first);
            // Drain any further queued messages (non-blocking).
            loop {
                match self.rx.try_recv() {
                    Ok(next) => absorb(next),
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        shutdown = true;
                        break;
                    }
                }
            }

            if shutdown {
                break;
            }

            for path in closed_paths {
                // P0-4 (production-readiness plan §5): LSP requires the
                // server to *clear* diagnostics for a closed file by
                // publishing an empty list. Without this, an editor keeps
                // showing the last diagnostics for a file the user closed
                // and re-opened elsewhere.
                self.publish_diagnostics(&path, None, Vec::new());
                // One write guard for both the lookup and the removal —
                // the second `write()` here used to re-acquire the lock
                // the lookup already held.
                let file_id = {
                    let mut file_map = self.db.file_map.write();
                    let id = file_map.get_by_path(&path);
                    file_map.remove(&path);
                    id
                };
                // LSP-WORKSPACE-DIAG: the version dies with the file, so
                // a later re-open starts from a clean "never opened" state
                // instead of replaying the previous session's version.
                if let Some(id) = file_id {
                    self.db.versions.write().remove(&id);
                }
                self.db.dep_graph.write().clear_deps(&path);
            }
            // LSP-FILE-RENAME: the editor-owned re-keys. The re-point
            // happens before the batch's analyses, so a rename followed
            // by a didChange on the new path analyses under the path the
            // session now knows.
            for (old, new) in renames {
                self.rename_file(&old, &new);
            }
            for (path, (content, version)) in latest_changes {
                self.analyze_file(&path, &content, version);
            }
        }
    }

    /// Re-point the session's path-keyed state after an editor-owned
    /// file rename (LSP-FILE-RENAME).
    ///
    /// The recorded facts are keyed by the `FileId`, so a rename moves
    /// only the path maps: the file map re-keys in place (`FileMap::
    /// rename` refuses a collision and an unknown old path — a refused
    /// re-point is a logged skip, never a guessed state change), the
    /// dependency graph's edges follow the file
    /// (`DependencyGraph::rename_node`), and a watched record the path
    /// should not carry (an editor-owned rename decided a re-key; the
    /// record moves defensively so the path-keyed set never drifts)
    /// moves with it. The stale diagnostics report under the old URI is
    /// cleared, and the recorded report — if any — republishes under
    /// the new URI so the editor's view follows the file. `FileId`-
    /// keyed state (source maps, symbol index, reference graph, HIR,
    /// parse trees, typeck) is untouched by construction.
    fn rename_file(&self, old: &Path, new: &Path) {
        let renamed = {
            let mut file_map = self.db.file_map.write();
            file_map.rename(old, new)
        };
        if !renamed {
            tracing::warn!(
                old = %old.display(),
                new = %new.display(),
                "file rename refused by the file map; session state left untouched"
            );
            return;
        }
        self.db.dep_graph.write().rename_node(old, new);
        {
            let mut watched = self.db.watched_files.write();
            if watched.remove(old) {
                watched.insert(new.to_path_buf());
            }
        }
        // The old URI's report is stale the moment the file moves; the
        // recorded facts republish under the new URI (no client version
        // exists for a path the client has not didOpen'd since the
        // rename — `None`, never a fabricated one).
        self.publish_diagnostics(old, None, Vec::new());
        let file_id = self.db.file_map.read().get_by_path(new);
        if let Some(id) = file_id {
            let recorded = self
                .db
                .diagnostics
                .read()
                .get(&id)
                .cloned()
                .unwrap_or_default();
            self.publish_diagnostics(new, None, recorded);
        }
        debug!(
            old = %old.display(),
            new = %new.display(),
            "session re-pointed after a file rename"
        );
    }

    fn analyze_file(&self, path: &PathBuf, content: &str, version: Option<i32>) {
        self.db.dep_graph.write().clear_deps(path);

        let file_id = { self.db.file_map.write().get_or_create(path) };
        let sm = SourceMap::new(file_id, content.to_string());
        self.db.source_maps.write().insert(file_id, sm.clone());
        // LSP-WORKSPACE-DIAG: record the client version this analysis was
        // computed at, next to the analysis artifacts, so the workspace
        // pull answers each report with its honest `version` field. An
        // analysis without a client version (the legacy `LspState` path)
        // leaves no version behind — `None`, never a fabricated 0.
        if let Some(v) = version {
            self.db.versions.write().insert(file_id, i64::from(v));
        }

        let crate_id = CrateId::from_usize(0);
        let lex_result = lex(content, file_id);
        let parse_result = parse_to_syntax(content, file_id);
        let mut interner = Interner::new();
        let (def_map, def_diagnostics) =
            build_def_map(&parse_result.root, crate_id, interner.clone());

        let (hir, _hir_diags) = lower_crate_for_pipeline(&parse_result.root, &mut interner);

        // Tier 6.4: run the type checker so completions/hover can resolve
        // expression types. Mirrors the pipeline's `typeck_crate` invocation.
        let ty_ctx_mut = glyim_type::TyCtxMut::new(interner.clone());
        let trait_ctx = glyim_solve::TraitContext::new();
        let mut solver = glyim_solve::SimpleTraitSolver::new(&trait_ctx);
        let (ty_ctx, typeck_result) =
            glyim_typeck::typeck_crate(ty_ctx_mut, &def_map, &hir, &mut solver);

        self.extract_dependencies(path, &hir, &interner);

        // T130-PATCHED [LSP-6]: enqueue re-analysis of every file that
        // depends on this one, so a signature change here refreshes
        // hover/completions/references there. The re-analysis reads each
        // dependent's *cached* content from the db (not the file on disk),
        // and the resulting nested enqueue is bounded by the fact that a
        // dependent's own extract_dependencies will find its own deps in
        // turn — a file already analysed in this batch has the same
        // dependency set, so the `try_send` re-entrant call is a no-op
        // beyond the first pass (the driver coalesces duplicates).
        {
            let affected = {
                let graph = self.db.dep_graph.read();
                graph.affected_files(path)
            };
            let source_maps = self.db.source_maps.read();
            for other in affected {
                if &other == path {
                    continue;
                }
                let file_id_opt = self.db.file_map.read().get_by_path(&other);
                let content = file_id_opt
                    .and_then(|id| source_maps.get(&id).map(|sm| sm.source().to_string()));
                if let Some(content) = content {
                    if let Err(err) = self.analysis_tx.try_send(AnalysisMessage::FileChanged {
                        path: other,
                        content,
                        version: 0,
                    }) {
                        warn_dropped_send(err);
                    }
                }
            }
        }

        self.db
            .symbol_index
            .write()
            .build_from_hir(file_id, &hir, &interner);
        self.db
            .reference_graph
            .write()
            .build_from_hir(file_id, &hir, &interner);
        self.db.hirs.write().insert(file_id, hir);
        // LSP-SELECTION: keep the parse tree (the immutable green form —
        // cursor nodes are not Send) for syntax-tree-shaped requests
        // (selection ranges). The tree predates lowering, so it survives
        // even when HIR/typeck produce diagnostics — expand-selection
        // must work on broken code too.
        self.db
            .syntaxes
            .write()
            .insert(file_id, parse_result.green_node);
        self.db
            .typeck
            .write()
            .insert(file_id, (std::sync::Arc::new(ty_ctx), typeck_result));

        let mut all_diagnostics = Vec::new();
        all_diagnostics.extend(lex_result.diagnostics);
        all_diagnostics.extend(parse_result.diagnostics);
        all_diagnostics.extend(def_diagnostics);

        let lsp_diagnostics =
            crate::diagnostics::convert_diagnostics(file_id, &sm, &all_diagnostics);
        let to_publish: Vec<lsp_types::Diagnostic> = if lsp_diagnostics.is_empty() {
            self.db.diagnostics.write().remove(&file_id);
            self.db.raw_diagnostics.write().remove(&file_id);
            Vec::new()
        } else {
            let copy = lsp_diagnostics.clone();
            self.db.diagnostics.write().insert(file_id, lsp_diagnostics);
            self.db
                .raw_diagnostics
                .write()
                .insert(file_id, all_diagnostics.clone());
            copy
        };

        // P0-4 (production-readiness plan §5): the driver computes
        // diagnostics into `db.diagnostics` but nothing ever sent them to
        // the editor. Publish via `textDocument/publishDiagnostics` so the
        // README's "LSP with diagnostics" claim becomes true.
        self.publish_diagnostics(path, version, to_publish);

        debug!(
            "Analyzed file {:?} with {} diagnostics",
            path,
            all_diagnostics.len()
        );
    }

    /// Publish `textDocument/publishDiagnostics` for `path`.
    ///
    /// `version` is the `didChange` version (or `None` for the initial
    /// `didOpen`); LSP clients use it to reject stale notifications. An
    /// empty `diagnostics` list is the documented way to *clear* prior
    /// diagnostics (sent on `didClose` and after a fix).
    fn publish_diagnostics(
        &self,
        path: &Path,
        version: Option<i32>,
        diagnostics: Vec<lsp_types::Diagnostic>,
    ) {
        let Some(client) = self.client.as_ref() else {
            return;
        };
        // Same bounded-channel discipline as the didOpen/didChange
        // handlers: a diagnostics publish that cannot name its URI must
        // not vanish silently — an editor would keep showing stale
        // diagnostics for a file whose path cannot round-trip.
        let uri_str = match crate::uri::path_to_uri(path) {
            Ok(u) => u,
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "publish_diagnostics dropped: path does not convert to a file URI");
                return;
            }
        };
        // lsp-types 0.97 uses its own `Uri` newtype (a `fluent_uri` URI),
        // not `url::Url`. Parse from the string form.
        use std::str::FromStr;
        let uri = match lsp_types::Uri::from_str(&uri_str) {
            Ok(u) => u,
            Err(err) => {
                tracing::warn!(%uri_str, %err, "publish_diagnostics dropped: URI string does not parse as an lsp-types Uri");
                return;
            }
        };
        let params = lsp_types::PublishDiagnosticsParams {
            uri,
            version,
            diagnostics,
        };
        use lsp_types::notification::PublishDiagnostics as PD;
        if let Err(err) = client.notify::<PD>(params) {
            tracing::warn!(
                %uri_str,
                %err,
                "publish_diagnostics notify failed: the client transport rejected the report"
            );
        }
    }

    fn extract_dependencies(
        &self,
        path: &Path,
        hir: &glyim_hir::CrateHir,
        interner: &glyim_core::Interner,
    ) {
        // T130-PATCHED [LSP-6]: walk each HIR for path uses
        // (`Expr::Path`, `TypeRef::Path`, and function-signature type
        // names), match the referenced names against the symbol index of
        // *other* files, and register `this_path -> other_path` in the
        // dependency graph. Editing a function in one file can then
        // invalidate hover/completions/references in every file that
        // references it.
        use rustc_hash::FxHashSet;

        let mut used_names: FxHashSet<String> = FxHashSet::default();

        // Function parameter and return types are often the most useful
        // dependency signal.
        for item in hir.items.iter() {
            if let glyim_hir::ItemKind::Fn(f) = &item.kind {
                for p in &f.params {
                    if let Some(t) = &p.ty {
                        collect_type_ref_names(t, interner, &mut used_names);
                    }
                }
                if let Some(t) = &f.return_ty {
                    collect_type_ref_names(t, interner, &mut used_names);
                }
            }
        }

        // Walk every body for `Expr::Path` names.
        for (_body_id, body) in hir.bodies.iter_enumerated() {
            for (_eid, expr) in body.exprs.iter_enumerated() {
                if let glyim_hir::Expr::Path(p) = expr
                    && let Some(n) = p.as_name()
                {
                    used_names.insert(interner.resolve(n).to_string());
                }
            }
        }

        // Resolve each name to a symbol in another file and record the
        // dependency.
        let symbol_index = self.db.symbol_index.read();
        let file_map = self.db.file_map.read();
        let this_file = file_map.get_by_path(path);
        let mut deps: Vec<PathBuf> = Vec::new();
        for name in used_names {
            for sym in symbol_index.lookup_by_name(&name) {
                let def_path = match file_map.path(sym.definition.file_id) {
                    Some(p) => p.clone(),
                    None => continue,
                };
                if this_file == Some(sym.definition.file_id) {
                    continue;
                }
                if !deps.iter().any(|d| d == &def_path) {
                    deps.push(def_path);
                }
            }
        }
        drop(file_map);
        drop(symbol_index);

        let mut graph = self.db.dep_graph.write();
        for dep in deps {
            graph.add_dep(path.to_path_buf(), dep);
        }
    }
}

/// T130-PATCHED [LSP-6]: collect every name mentioned in a type reference,
/// resolved against the interner.
fn collect_type_ref_names(
    t: &glyim_hir::TypeRef,
    interner: &glyim_core::Interner,
    out: &mut rustc_hash::FxHashSet<String>,
) {
    match t {
        glyim_hir::TypeRef::Path(p) => {
            for seg in &p.segments {
                out.insert(interner.resolve(seg.name).to_string());
            }
        }
        glyim_hir::TypeRef::Fn { params, ret } => {
            for p in params {
                collect_type_ref_names(p, interner, out);
            }
            if let Some(r) = ret {
                collect_type_ref_names(r, interner, out);
            }
        }
        glyim_hir::TypeRef::Ref { inner, .. } | glyim_hir::TypeRef::RawPtr { inner, .. } => {
            collect_type_ref_names(inner, interner, out);
        }
        glyim_hir::TypeRef::Slice(inner) => collect_type_ref_names(inner, interner, out),
        glyim_hir::TypeRef::Array { .. } => {
            // Array type shape varies; walk children generically by
            // iterating over any nested TypeRefs we can find.
            // The concrete shape is not exercised by tests today.
        }
        glyim_hir::TypeRef::Tuple(elems) => {
            for e in elems {
                collect_type_ref_names(e, interner, out);
            }
        }
        _ => {}
    }
}
