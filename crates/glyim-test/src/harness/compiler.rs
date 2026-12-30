use glyim_diag::GlyimDiagnostic;
use glyim_span::FileId;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Default)]
/// `CompileOutput`.
pub struct CompileOutput {
    /// `Struct`.
    pub diagnostics: Vec<GlyimDiagnostic>,
    /// `Struct`.
    pub syntax_tree: Option<glyim_syntax::SyntaxNode>,
    /// `Struct`.
    pub def_map: Option<glyim_def_map::CrateDefMap>,
    /// `Struct`.
    pub typeck_result: Option<glyim_typeck::TypeckResult>,
    /// `Struct`.
    pub mir_bodies: Vec<Arc<glyim_mir::Body>>,
    /// `Struct`.
    pub ty_ctx: Option<Arc<glyim_type::TyCtx>>,
    /// Path to a linked executable, populated only when compilation succeeded
    /// AND the produced object file was successfully linked (Tier 7.2). `None`
    /// otherwise (e.g. a mock backend that emits no real object, or a link
    /// failure) — in which case run-pass/run-fail strategies report "no
    /// executable produced" rather than silently running nothing.
    pub executable_path: Option<PathBuf>,
    /// Owns the per-compile temp dir that holds `executable_path` (if any).
    /// Held as an `Arc<TempDir>` so `CompileOutput` stays `Clone`; the dir is
    /// removed when the last clone drops, i.e. once the fixture has finished
    /// executing. **Before this existed**, the harness wrote the object and
    /// executable directly into `std::env::temp_dir()` with no cleanup — the
    /// differential gate alone leaked 3000+ dirs / ~48 GB before disk ran
    /// out (session 15 follow-up).
    pub executable_cleanup: Option<Arc<tempfile::TempDir>>,
    /// Raw `LocalDefId` of the crate's `main`, discovered by the same
    /// `entry_main_local_id` pre-pass the CLI uses. Populated for both the
    /// real-LLVM and interpreter paths so the harness can pick `main` out of
    /// `mir_bodies` — the interpreter runner (used when no native executable
    /// is produced) needs it to know which body to drive.
    pub entry_main: Option<u32>,
    /// Emitted object file bytes when the compiler was built with
    /// [`PipelineCompiler::with_object_only`]. `None` for the normal
    /// compile-and-link path.
    pub object_bytes: Option<Vec<u8>>,
}

impl std::fmt::Debug for CompileOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompileOutput")
            .field("diagnostics", &self.diagnostics)
            .field("syntax_tree", &self.syntax_tree)
            .field("def_map", &self.def_map)
            .field("typeck_result", &self.typeck_result)
            .field("mir_bodies", &self.mir_bodies)
            .field("ty_ctx", &self.ty_ctx.as_ref().map(|_| "TyCtx"))
            .field("executable_path", &self.executable_path)
            // Presence-only: the `TempDir` has no useful Debug repr and
            // the field's whole point is lifetime management, not data.
            .field(
                "executable_cleanup",
                &self.executable_cleanup.as_ref().map(|_| "<TempDir>"),
            )
            .field("entry_main", &self.entry_main)
            .field("object_bytes", &self.object_bytes.as_ref().map(|b| b.len()))
            .finish()
    }
}

/// `TestCompiler`.
pub trait TestCompiler: Send + Sync {
    /// compile.
    ///
    /// `source_path` is the fixture's *original* path on disk. It is used to
    /// resolve external modules (`mod foo;` → `foo.g`) relative to the file
    /// that declared them: the harness may compile the source from a copy,
    /// but `mod` lookup must still see the fixture's sibling files.
    fn compile(
        &self,
        source: &str,
        source_path: &std::path::Path,
        file_id: FileId,
        flags: &[String],
    ) -> CompileOutput;
}

/// `FrontendOnlyCompiler`.
pub struct FrontendOnlyCompiler;

impl TestCompiler for FrontendOnlyCompiler {
    fn compile(
        &self,
        source: &str,
        _source_path: &std::path::Path,
        file_id: FileId,
        _flags: &[String],
    ) -> CompileOutput {
        tracing::info!(phase = "parse", file_id = file_id.to_raw());
        let result = glyim_frontend::parse_to_syntax(source, file_id);
        CompileOutput {
            diagnostics: result.diagnostics,
            syntax_tree: Some(result.root),
            def_map: None,
            typeck_result: None,
            mir_bodies: Vec::new(),
            ty_ctx: None,
            executable_path: None,
            executable_cleanup: None,
            entry_main: None,
            object_bytes: None,
        }
    }
}

/// `PipelineCompiler`.
pub struct PipelineCompiler {
    backend: Arc<dyn glyim_codegen::CodegenBackend + Send + Sync>,
    /// When true (and the `real-llvm` feature is compiled in), the compiler
    /// uses the real `LlvmBackend` and links a runnable native executable,
    /// turning run-pass fixtures into a true runtime proof. Otherwise it falls
    /// back to `MockCodegen` (no object emitted), which is the default so the
    /// harness stays hermetic on hosts without the LLVM toolchain.
    real_llvm: bool,
    /// Optional procedural-macro registry (Phase 9.2). When set, macro
    /// expansion runs this registry's `MacroKind::Proc` invocations through the
    /// loaded cdylib functions during the compile's expansion stage. `None`
    /// disables proc-macro dispatch (declarative + builtin macros still run).
    proc_registry: Option<Arc<glyim_proc_macro::Registry>>,
    /// When true, stop after emitting the object file and return its bytes in
    /// `CompileOutput::object_bytes` instead of linking a runnable executable.
    /// Used by the generated-program differential driver to batch many
    /// programs into one native binary (avoids per-program linker/exec cost).
    object_only: bool,
}

impl PipelineCompiler {
    /// new.
    pub fn new(backend: Arc<dyn glyim_codegen::CodegenBackend + Send + Sync>) -> Self {
        Self {
            backend,
            real_llvm: false,
            proc_registry: None,
            object_only: false,
        }
    }

    /// Emit only the object file (no link step) and return its bytes in
    /// [`CompileOutput::object_bytes`]. The real-LLVM path still drives the
    /// same pipeline and backend as a normal compile.
    #[must_use]
    pub fn with_object_only(mut self) -> Self {
        self.object_only = true;
        self
    }

    /// Enable the real `LlvmBackend` path: produce a real native object,
    /// link it, and execute run-pass fixtures on the host. Requires the
    /// `real-llvm` feature (which pulls in `glyim-codegen-llvm`). When the
    /// feature is absent this is a no-op and the mock backend is used.
    ///
    /// NOTE: the native async codegen path is currently broken (tracked gap —
    /// `glyim-codegen-llvm` panics in `fn_abi_of` for monomorphized
    /// `block_on<F>`/`poll` types), so enabling this on the M5 async fixtures
    /// surfaces a genuine failure rather than a green run. That is the intended
    /// strict behavior: the CI job must not pass by tolerating a codegen gap.
    #[must_use]
    pub fn with_real_llvm(mut self) -> Self {
        self.real_llvm = true;
        self
    }

    /// Like [`with_real_llvm`](Self::with_real_llvm) but only flips the flag
    /// when `enabled` is true — convenient for env-var gating without
    /// branching at every call site.
    #[must_use]
    pub fn with_real_llvm_if(mut self, enabled: bool) -> Self {
        self.real_llvm = enabled;
        self
    }

    /// Inject a procedural-macro [`Registry`](glyim_proc_macro::Registry) so
    /// proc-macro calls are expanded during compilation (Phase 9.2
    /// two-stage host compile: the registry is populated either in-process for
    /// tests or by `load_cdylib` from a compiled proc-macro crate).
    #[must_use]
    pub fn with_proc_registry(mut self, registry: Option<Arc<glyim_proc_macro::Registry>>) -> Self {
        self.proc_registry = registry;
        self
    }
}

impl TestCompiler for PipelineCompiler {
    fn compile(
        &self,
        source: &str,
        source_path: &std::path::Path,
        file_id: FileId,
        flags: &[String],
    ) -> CompileOutput {
        use glyim_db::{CrateConfig, Database};

        tracing::info!(phase = "full-pipeline", file_id = file_id.to_raw());

        // T143-PATCHED [HARNESS-3]: honor `// compile-flags:` directives.
        // The `flags` list is parsed by the config layer; we support the
        // small set of flag names the harness needs today. Unknown flags
        // are ignored (matching the pre-fix behaviour for the unimplemented
        // subset). `--opt-level=N` is the primary flag in use; a `-O`/`-O<N>`
        // shorthand is also accepted.
        let mut opt_level: u8 = 0;
        let mut target_triple: Option<String> = None;
        let mut lint_allow: Vec<String> = Vec::new();
        let mut lint_warn: Vec<String> = Vec::new();
        let mut lint_deny: Vec<String> = Vec::new();
        let mut proc_macro_dep_specs: Vec<String> = Vec::new();
        // `--backend`/`--emit`/`--lto` values are validated exactly like the
        // CLI (`ValidConfig::build_parts`): an invalid value is a P0001 parse
        // diagnostic at a dummy span. Valid values are ignored by the harness
        // (backend selection stays env-driven), matching prior behaviour.
        let mut backend_opt: Option<String> = None;
        let mut emit_opt: Option<String> = None;
        let mut lto_opt: Option<String> = None;
        let mut i = 0usize;
        while i < flags.len() {
            let f = &flags[i];
            if let Some(v) = f.strip_prefix("--opt-level=") {
                opt_level = v.parse().unwrap_or(0);
            } else if f == "--opt-level" && i + 1 < flags.len() {
                opt_level = flags[i + 1].parse().unwrap_or(0);
                i += 1;
            } else if let Some(v) = f.strip_prefix("-O") {
                // `-O` = 2; `-O0`..`-O3` = explicit.
                opt_level = if v.is_empty() {
                    2
                } else {
                    v.parse().unwrap_or(2)
                };
            } else if let Some(v) = f.strip_prefix("--target=") {
                target_triple = Some(v.to_string());
            } else if f == "--target" && i + 1 < flags.len() {
                target_triple = Some(flags[i + 1].clone());
                i += 1;
            } else if let Some(v) = f.strip_prefix("--proc-macro-deps=") {
                proc_macro_dep_specs.push(v.to_string());
            } else if f == "--proc-macro-deps" && i + 1 < flags.len() {
                proc_macro_dep_specs.push(flags[i + 1].clone());
                i += 1;
            } else if let Some(v) = f.strip_prefix("--backend=") {
                backend_opt = Some(v.to_string());
            } else if f == "--backend" && i + 1 < flags.len() {
                backend_opt = Some(flags[i + 1].clone());
                i += 1;
            } else if let Some(v) = f.strip_prefix("--emit=") {
                emit_opt = Some(v.to_string());
            } else if f == "--emit" && i + 1 < flags.len() {
                emit_opt = Some(flags[i + 1].clone());
                i += 1;
            } else if let Some(v) = f.strip_prefix("--lto=") {
                lto_opt = Some(v.to_string());
            } else if f == "--lto" && i + 1 < flags.len() {
                lto_opt = Some(flags[i + 1].clone());
                i += 1;
            } else if f == "-A" || f == "--allow" {
                if i + 1 < flags.len() {
                    lint_allow.push(flags[i + 1].clone());
                    i += 1;
                }
            } else if f == "-W" || f == "--warn" {
                if i + 1 < flags.len() {
                    lint_warn.push(flags[i + 1].clone());
                    i += 1;
                }
            } else if f == "-D" || f == "--deny" {
                if i + 1 < flags.len() {
                    lint_deny.push(flags[i + 1].clone());
                    i += 1;
                }
            }
            i += 1;
        }
        // Validate `--backend`/`--emit`/`--lto` values in CLI order
        // (backend, then emit, then lto) with the CLI's exact messages.
        let flag_error: Option<String> = backend_opt
            .as_deref()
            .filter(|v| !matches!(*v, "llvm" | "interp" | "bytecode"))
            .map(|v| {
                format!("invalid value for --backend: '{v}' (expected one of: llvm, interp, bytecode)")
            })
            .or_else(|| {
                emit_opt
                    .as_deref()
                    .filter(|v| {
                        !matches!(
                            *v,
                            "obj" | "exec" | "mir" | "llvm-ir" | "asm" | "cdylib" | "syntax"
                                | "stats" | "run"
                        )
                    })
                    .map(|v| {
                        format!("invalid value for --emit: '{v}' (expected one of: obj, exec, mir, llvm-ir, asm, cdylib, syntax, stats, run)")
                    })
            })
            .or_else(|| {
                lto_opt
                    .as_deref()
                    .filter(|v| !matches!(*v, "off" | "none" | "false" | "fat" | "thin"))
                    .map(|v| {
                        format!("invalid value for --lto: '{v}' (expected one of: off, fat, thin)")
                    })
            });
        if let Some(message) = flag_error {
            return CompileOutput {
                diagnostics: vec![glyim_diag::GlyimDiagnostic::parse_error(
                    glyim_diag::Span::DUMMY,
                    message,
                )],
                syntax_tree: None,
                def_map: None,
                typeck_result: None,
                mir_bodies: Vec::new(),
                ty_ctx: None,
                executable_path: None,
                executable_cleanup: None,
                entry_main: None,
                object_bytes: None,
            };
        }
        // Default to the *host* triple (mirrors the executor). The
        // differential test compiles once and links the LLVM object; a
        // hardcoded Linux triple produces an ELF that macOS's `cc` cannot
        // link, so every fixture silently fell back to the interpreter and
        // the LLVM side was never actually exercised.
        let target_triple = target_triple.unwrap_or_else(host_target_triple);

        // `--proc-macro-deps` forwarding (LANG-MACRO-PROC-DECL): fixtures
        // declare proc-macro dependency sources via
        // `//@ compile-flags: --proc-macro-deps <dep.g>` (comma-separated
        // lists allowed, mirroring the CLI). Relative paths resolve
        // against the fixture's own directory, like `mod foo;` siblings.
        // Each dep is built to a host cdylib and dlopened exactly as the
        // CLI's two-stage build does; the resulting registry (merged over
        // any constructor-injected `proc_registry`) drives expansion
        // below. The `LoadedCrate` handles and their backing temp dirs
        // MUST outlive every use of the merged registry's expand closures
        // (raw fn pointers into the dlopened libraries), so they are held
        // in locals that live until the end of this `compile()` call —
        // the same keep-alive discipline as `glyim-cli::run_with_args`.
        // Building a `.g` cdylib needs the real LLVM backend, so without
        // the `real-llvm` feature a requested dep is a loud diagnostic
        // here rather than the previous silent drop.
        let proc_macro_dep_paths = resolve_proc_macro_dep_paths(&proc_macro_dep_specs, source_path);
        let (effective_proc_registry, _proc_crates_keep_alive, _proc_tmpdirs_keep_alive) =
            match build_proc_registry_for_deps(&proc_macro_dep_paths, self.proc_registry.as_ref()) {
                Ok(parts) => parts,
                Err(e) => {
                    return CompileOutput {
                        diagnostics: vec![GlyimDiagnostic::internal_error(format!(
                            "--proc-macro-deps: {e}"
                        ))],
                        syntax_tree: None,
                        def_map: None,
                        typeck_result: None,
                        mir_bodies: Vec::new(),
                        ty_ctx: None,
                        executable_path: None,
                        executable_cleanup: None,
                        entry_main: None,
                        object_bytes: None,
                    };
                }
            };
        let _ = (&_proc_crates_keep_alive, &_proc_tmpdirs_keep_alive);

        // T140-PATCHED-HARNESS: honor `// compile-flags: --with-stdlib` by
        // prepending the assembled minimal stdlib, exactly like
        // `glyim-cli --with-stdlib` / `glyim_cli::inject_assembled_stdlib`.
        // The run-pass probe fixtures (`probe_println_*.g`,
        // `probe_string_push_str.g`) use `println`/`String`, so without
        // this they fail with "unresolved name `println`" — the harness
        // previously compiled fixtures with no stdlib in scope at all.
        let with_stdlib = flags.iter().any(|f| f.as_str() == "--with-stdlib");
        let mut combined_storage = String::new();
        let fixture_source: &str = source;
        // The injected stdlib is prepended to the fixture in one source file,
        // so every fixture span is shifted by the stdlib prefix. Annotations
        // are fixture-relative: diagnostics are rebased by LINE onto the
        // fixture before the strategies compare them (see
        // `rebase_from_stdlib_prefix`).
        let (source, stdlib_prefix_lines): (&str, usize) = if with_stdlib {
            let stdlib = glyim_lang_std::std_source_assembled_minimal();
            combined_storage.push_str(&stdlib);
            combined_storage.push('\n');
            let prefix_lines = combined_storage.matches('\n').count();
            combined_storage.push_str(fixture_source);
            combined_storage.push('\n');
            (combined_storage.as_str(), prefix_lines)
        } else {
            (fixture_source, 0)
        };

        // Each `compile()` call writes its source to a temp file that the
        // pipeline reads back. The path must be UNIQUE per call: many tests
        // run concurrently and several reuse the same `FileId` (e.g. `1`), so
        // a path derived only from `file_id` collides, causing one thread to
        // overwrite another's source and the compiler to read the wrong
        // program ("MIR body not found"). We uniquify with a process-global
        // counter combined with the pid.
        static CALL_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let call_id = CALL_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let unique_tag = format!("{}_{}", std::process::id(), call_id);

        let config = CrateConfig {
            name: format!("test_{}", file_id.to_raw()),
            // Clone: `target_triple` is still needed below to build the
            // `LlvmBackend` for the same triple (see `.with_target(&target_triple)`).
            target_triple: target_triple.clone(),
            opt_level,
        };

        let mut db = Database::new(config);
        // §3.5.30 framework: forward `-A/-W/-D <lint>`.
        {
            let mut lint_map = glyim_core::lint::LintMap::default();
            glyim_core::lint::apply_named(
                &mut lint_map,
                &lint_allow,
                glyim_core::lint::LintLevel::Allow,
            );
            glyim_core::lint::apply_named(
                &mut lint_map,
                &lint_warn,
                glyim_core::lint::LintLevel::Warn,
            );
            glyim_core::lint::apply_named(
                &mut lint_map,
                &lint_deny,
                glyim_core::lint::LintLevel::Deny,
            );
            db.set_lints(lint_map);
        }

        // Compile in memory, keyed by the fixture's *real* path. External
        // modules (`mod foo;`) then resolve relative to that path's directory
        // — a sibling `foo.g` — with no staging directory and no disk write.
        // The path is unique per fixture (it is the fixture), so concurrent
        // tests never collide.
        let path = source_path.to_path_buf();
        // Capture the id the VFS actually assigned. Parsing with the
        // *caller-supplied* `file_id` instead leaves every span pointing at a
        // file the VFS has no path for, so `include!` (which resolves a
        // relative path against `vfs.file_path(call_site.file())`) cannot find
        // its target and falls back to a cwd-relative path.
        // Keep the caller-supplied id for artifact paths (tests assert it),
        // and use the VFS-assigned id for parsing so `vfs.file_path(span.file())`
        // resolves — `include!` needs that to find a relative target.
        let caller_file_id = file_id;
        let vfs_file_id = match db.vfs().add_file_content(&path, Arc::from(source)) {
            Ok(id) => id,
            Err(err) => unreachable!("fixture sources are far below the VFS length gate: {err}"),
        };
        let file_id = vfs_file_id;

        // Phase 9.2: run macro expansion over the parsed source *before* the
        // rest of the pipeline consumes it. Declarative + builtin macros always
        // run; proc-macro calls dispatch through the injected registry (the
        // two-stage load_cdylib populates it from a compiled cdylib). The
        // expanded program is pushed back into the VFS (the pipeline reads
        // source from the VFS, not disk) so `compile_file_with_artifacts`
        // re-parses the macro-free source.
        let mut expanded_src_for_rebase: Option<String> = None;
        let initial_parse = glyim_frontend::parse_to_syntax(source, file_id);
        let mut expansion_diags: Vec<GlyimDiagnostic> = initial_parse.diagnostics.clone();
        if initial_parse.diagnostics.is_empty() {
            let mut hygiene = glyim_span::HygieneCtx::new();
            let mut expander = glyim_meta::Expander::new(&mut hygiene);
            // `include!` needs the calling file's id (to resolve a relative
            // path against its directory) and the VFS (to look that path up).
            expander.set_source_file(file_id);
            expander.set_vfs(db.vfs());
            if let Some(reg) = effective_proc_registry.as_ref() {
                expander.with_proc_registry(Some(reg.as_ref()));
            }
            let (expanded, mut diags) = expander.expand_crate(&initial_parse.root);
            expansion_diags.append(&mut diags);
            // Push the expanded program back to BOTH the VFS and the on-disk
            // file: `compile_file_with_artifacts` re-reads the source from disk
            // (via `add_file_from_disk`), so the disk copy must also reflect the
            // macro-free form for the pipeline to consume it. `expand_crate`
            // emits a whitespace-free token stream; re-serialize it with
            // separators (walking the green token stream so token boundaries
            // are preserved) so rowan reparses it faithfully (Phase 9.2).
            let expanded_src = glyim_meta::join_tokens_with_spaces(&expanded);
            expanded_src_for_rebase = Some(expanded_src.clone());
            if let Err(err) = db.vfs().add_file_content(&path, Arc::from(expanded_src)) {
                unreachable!("fixture sources are far below the VFS length gate: {err}");
            }
        }

        // Per-compile temp dir. Previously the .o and exe went straight
        // into `env::temp_dir()` and were never removed — the differential
        // gate leaked one dir per fixture per run (3000+ dirs / ~48 GB
        // before disk pressure hit). The `TempDir` is stored in
        // `CompileOutput::executable_cleanup`; when the fixture's
        // `CompileOutput` drops (i.e. after `ProgramRunner::run` returns),
        // the whole tree is removed.
        let workdir = Arc::new(
            match tempfile::Builder::new().prefix("glyim_test_").tempdir() {
                Ok(dir) => dir,
                Err(err) => unreachable!("cannot create per-compile temp dir: {err}"),
            },
        );
        let output_path = workdir.path().join(format!(
            "glyim_test_{}_{}.o",
            unique_tag,
            caller_file_id.to_raw()
        ));
        let ty_ctx = db.get_ty_ctx();
        let exe_path = output_path.with_extension("");

        // Discover `main`'s LocalDefId the same way the CLI does. Used by the
        // LLVM backend for the C-ABI entry symbol and by the interpreter
        // fallback to select which body to run. The lookup parses + expands
        // the crate, so resolve it once and share the result.
        let entry_main = glyim_pipeline::Pipeline::entry_main_local_id_with_proc_registry(
            &mut db,
            &path,
            effective_proc_registry.as_deref(),
        );

        // Choose the backend. By default (and when the `real-llvm` feature is
        // not compiled in) we use the injected `MockCodegen`, which emits no
        // object so run-pass fixtures cannot link — keeping the harness
        // hermetic on hosts without the LLVM toolchain. When `real_llvm` is
        // enabled *and* the feature is present, we drive the real
        // `LlvmBackend`, targeting `x86_64-unknown-linux-gnu` and emitting a
        // C-ABI `main` entry symbol so the produced object links into a
        // runnable ELF. The `entry_main` local id is discovered via a
        // lightweight parse+def-map pre-pass (mirroring `glyip`).
        //
        // NOTE: `LlvmBackend` owns an `inkwell::Context`, which is `!Sync`, so
        // it cannot live inside the `Arc<dyn ... + Sync>` shared across the
        // rayon worker threads. We therefore construct it as a *local* value
        // per `compile()` call and pass `&backend` (a `&dyn CodegenBackend`)
        // straight into the pipeline — each worker thread gets its own backend,
        // which is exactly what LLVM requires.
        #[cfg(feature = "real-llvm")]
        let real_backend_local: Option<glyim_codegen_llvm::LlvmBackend> = if self.real_llvm {
            let mut real =
                glyim_codegen_llvm::LlvmBackend::with_db(&db).with_target(&target_triple);
            if let Some(main_id) = entry_main {
                real = real.with_entry_main(main_id);
            }
            Some(real)
        } else {
            None
        };
        #[cfg(feature = "real-llvm")]
        let backend: &dyn glyim_codegen::CodegenBackend = match &real_backend_local {
            Some(real) => real,
            None => &*self.backend,
        };
        #[cfg(not(feature = "real-llvm"))]
        let backend: &dyn glyim_codegen::CodegenBackend = &*self.backend;

        // Thread the fixture's parsed `--opt-level` (see the `CrateConfig`
        // above) into the pipeline so the MIR pass plan honors it too —
        // previously the level reached the LLVM backend and the evidence
        // report while the MIR optimizer ran the same full pipeline at
        // every level.
        match glyim_pipeline::Pipeline::compile_file_with_artifacts(
            &mut db,
            &path,
            backend,
            &output_path,
            None,
            None,
            opt_level,
            None,
        ) {
            Ok(artifacts) => {
                // Tier 7.2: link the produced object file into a real executable
                // so run-pass/run-fail strategies can actually execute it. The
                // linker is only invoked when codegen produced a real object
                // (the production LLVM backend does; a mock backend that emits
                // nothing will fail to link and we fall back to `None`).
                // Link with the `glyim-runtime` static library, mirroring
                // the CLI's `--emit=exec` path. Without it the produced
                // object has undefined `_glyim_panic` / `_glyim_stdout_write`
                // / `_glyim_alloc` symbols and `cc` fails — the harness
                // previously called `invoke_linker` (which doesn't add the
                // runtime lib) and silently `.ok()`-swallowed the error, so
                // every stdlib-using fixture appeared as "interp-only".
                #[cfg(feature = "real-llvm")]
                let mut object_bytes: Option<Vec<u8>> = None;
                #[cfg(not(feature = "real-llvm"))]
                let object_bytes: Option<Vec<u8>> = None;
                let executable_path = {
                    #[cfg(feature = "real-llvm")]
                    {
                        if self.object_only {
                            object_bytes = std::fs::read(&output_path).ok();
                            None
                        } else {
                            match glyim_cli::linker::find_runtime_staticlib() {
                                Some(runtime_lib) => {
                                    let mut link_args = glyim_cli::linker::LinkArgs::default();
                                    link_args.objects.push(runtime_lib);
                                    glyim_cli::linker::link_with_args(
                                        &output_path,
                                        &exe_path,
                                        &link_args,
                                        None,
                                        Some(&target_triple),
                                    )
                                    .ok()
                                    .map(|()| exe_path.clone())
                                }
                                None => {
                                    // No runtime staticlib → cannot link an executable.
                                    // Leave `executable_path` as `None`; the differential
                                    // test records the fixture as "interp-only".
                                    None
                                }
                            }
                        }
                    }
                    #[cfg(not(feature = "real-llvm"))]
                    {
                        // No real LLVM backend in this build configuration: the
                        // mock codegen path emits no object file to link, so
                        // there is no executable to return (the differential
                        // records the fixture as "interp-only"). `exe_path` is
                        // otherwise unused on this path.
                        let _ = &exe_path;
                        None
                    }
                };
                // §3.5.30 item 4: merge pipeline warnings (e.g. the
                // unsafe-fn-call warning emitted by typeck) into the
                // CompileOutput.diagnostics list so compile-pass fixtures
                // can assert on them. `artifacts.warnings` is the pipeline's
                // aggregate of all non-error diagnostics from successful
                // phases; before this merge they were silently dropped.
                let mut all_diagnostics = expansion_diags;
                all_diagnostics.extend(artifacts.warnings.iter().cloned());
                rebase_from_stdlib_prefix(
                    &mut all_diagnostics,
                    fixture_source,
                    expanded_src_for_rebase.as_deref().unwrap_or(source),
                    stdlib_prefix_lines,
                );
                CompileOutput {
                    diagnostics: all_diagnostics,
                    syntax_tree: None,
                    def_map: Some(artifacts.def_map),
                    typeck_result: Some(artifacts.typeck_result),
                    // `CompileArtifacts.mir_bodies` carries the mangled LLVM
                    // symbol alongside each body for codegen's benefit. The
                    // interpreter runner downstream only cares about the body,
                    // so strip the symbol here.
                    mir_bodies: artifacts
                        .mir_bodies
                        .into_iter()
                        .map(|(_sym, b)| b)
                        .collect(),
                    ty_ctx: Some(artifacts.ty_ctx),
                    executable_path,
                    executable_cleanup: Some(workdir),
                    entry_main,
                    object_bytes,
                }
            }
            Err(mut diags) => {
                expansion_diags.append(&mut diags);
                rebase_from_stdlib_prefix(
                    &mut expansion_diags,
                    fixture_source,
                    expanded_src_for_rebase.as_deref().unwrap_or(source),
                    stdlib_prefix_lines,
                );
                CompileOutput {
                    diagnostics: expansion_diags,
                    syntax_tree: None,
                    def_map: None,
                    typeck_result: None,
                    mir_bodies: Vec::new(),
                    ty_ctx,
                    executable_path: None,
                    // The `workdir` still drops at end-of-scope — this
                    // branch has no exe for the caller, so nothing outlives
                    // the compile call anyway. Explicit `None` documents
                    // that contract.
                    executable_cleanup: None,
                    entry_main,
                    object_bytes: None,
                }
            }
        }
    }
}

/// `--with-stdlib` compiles `stdlib + "\n" + fixture` as one file (mirroring
/// `glyim_cli::inject_assembled_stdlib`), and macro expansion then
/// re-serializes the token stream, so diagnostic byte offsets are in
/// expanded-text coordinates while fixture annotations are written against
/// the fixture alone. Token re-serialization preserves line structure, so
/// translate by LINE: a diagnostic's line in the compiled text minus the
/// stdlib prefix line count is its fixture line; anchor the span at that
/// line's start in the fixture.
fn rebase_from_stdlib_prefix(
    diagnostics: &mut [glyim_diag::GlyimDiagnostic],
    fixture_source: &str,
    compiled_source: &str,
    prefix_lines: usize,
) {
    if prefix_lines == 0 {
        return;
    }
    // The fixture's first line in compiled coordinates: total compiled
    // newlines minus the fixture's own newline count (token
    // re-serialization preserves the fixture's line structure, while the
    // stdlib portion may lose lines to macro expansion).
    let fixture_newlines = fixture_source.matches('\n').count();
    // (The combined source also appends one trailing newline after the
    // fixture, which the expanded text retains.)
    let fixture_start_line = compiled_source
        .matches('\n')
        .count()
        .saturating_sub(fixture_newlines + 1);
    // Byte offset of the start of each fixture line.
    let mut line_starts: Vec<usize> = vec![0];
    for (i, b) in fixture_source.bytes().enumerate() {
        if b == b'\n' {
            line_starts.push(i + 1);
        }
    }
    let rebase = |span: &mut glyim_span::Span| {
        let lo = span.lo().to_usize().min(compiled_source.len());
        let compiled_line = compiled_source[..lo].matches('\n').count();
        let fixture_line = compiled_line.saturating_sub(fixture_start_line);
        let new_lo = line_starts
            .get(fixture_line)
            .copied()
            .unwrap_or(fixture_source.len());
        let max_len = (fixture_source.len() - new_lo) as u32;
        let new_len = span.len().min(max_len);
        if let Ok(new) = glyim_span::Span::new(
            span.file(),
            glyim_span::ByteIdx::from_usize(new_lo),
            new_len,
            span.ctx(),
        ) {
            *span = new;
        }
    };
    for d in diagnostics {
        rebase(&mut d.span.primary);
        for (span, _label) in &mut d.span.secondary {
            rebase(span);
        }
        for sub in &mut d.sub_diagnostics {
            if let Some(ms) = &mut sub.span {
                rebase(&mut ms.primary);
                for (span, _label) in &mut ms.secondary {
                    rebase(span);
                }
            }
        }
        for suggestion in &mut d.suggestions {
            for (span, _replacement) in &mut suggestion.replacements {
                rebase(span);
            }
        }
    }
}

/// Resolve `--proc-macro-deps` flag values to on-disk dep paths. Each flag
/// value is a comma-separated list (the CLI spelling); relative entries
/// resolve against the fixture's directory (`source_path.parent()`), the
/// same base `mod foo;` sibling lookup uses, so a fixture can name its
/// sibling dep file by bare filename.
fn resolve_proc_macro_dep_paths(specs: &[String], source_path: &std::path::Path) -> Vec<PathBuf> {
    let base = source_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new(""));
    let mut out = Vec::new();
    for spec in specs {
        for part in spec.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let path = PathBuf::from(part);
            out.push(if path.is_absolute() {
                path
            } else {
                base.join(path)
            });
        }
    }
    out
}

/// Build the effective proc-macro registry for one compile: the
/// `--proc-macro-deps` file-built registry merged over the
/// constructor-injected one (file deps first, so a fixture dep shadows an
/// in-process registration of the same macro name). Returns the registry
/// plus the keep-alive handles (`LoadedCrate`s and their backing temp
/// dirs) that must outlive every expansion through it.
fn build_proc_registry_for_deps(
    deps: &[PathBuf],
    existing: Option<&Arc<glyim_proc_macro::Registry>>,
) -> Result<
    (
        Option<Arc<glyim_proc_macro::Registry>>,
        Vec<glyim_proc_macro::LoadedCrate>,
        Vec<tempfile::TempDir>,
    ),
    String,
> {
    build_proc_registry_for_deps_inner(deps, existing)
}

#[cfg(feature = "real-llvm")]
fn build_proc_registry_for_deps_inner(
    deps: &[PathBuf],
    existing: Option<&Arc<glyim_proc_macro::Registry>>,
) -> Result<
    (
        Option<Arc<glyim_proc_macro::Registry>>,
        Vec<glyim_proc_macro::LoadedCrate>,
        Vec<tempfile::TempDir>,
    ),
    String,
> {
    if deps.is_empty() {
        return Ok((existing.cloned(), Vec::new(), Vec::new()));
    }
    let (mut merged, loaded, tmpdirs) = glyim_cli::build_proc_macro_dependencies(deps)?;
    if let Some(existing) = existing {
        merged.merge(existing);
    }
    Ok((Some(Arc::new(merged)), loaded, tmpdirs))
}

#[cfg(not(feature = "real-llvm"))]
fn build_proc_registry_for_deps_inner(
    deps: &[PathBuf],
    existing: Option<&Arc<glyim_proc_macro::Registry>>,
) -> Result<
    (
        Option<Arc<glyim_proc_macro::Registry>>,
        Vec<glyim_proc_macro::LoadedCrate>,
        Vec<tempfile::TempDir>,
    ),
    String,
> {
    if deps.is_empty() {
        return Ok((existing.cloned(), Vec::new(), Vec::new()));
    }
    // Loud, not silent: building a `.g` proc-macro cdylib needs the real
    // LLVM backend (the CLI hardcodes `--backend=llvm` for the dep build),
    // which this hermetic harness build deliberately does not link. The
    // fixture-level gate for this is `//@ needs-llvm`; reaching here means
    // the feature/env pair is inconsistent, and the fixture must fail
    // with this explanation instead of dropping the deps on the floor.
    let names: Vec<String> = deps.iter().map(|d| d.display().to_string()).collect();
    Err(format!(
        "--proc-macro-deps requires the `real-llvm` feature of glyim-test \
         (building a .g proc-macro cdylib needs the LLVM backend); requested: {}",
        names.join(",")
    ))
}

/// Best-effort Rust target triple for the host, mirroring
/// `executor::host_target_triple`. Kept local so `compiler.rs` doesn't have
/// to `pub use` it.
fn host_target_triple() -> String {
    let arch = std::env::consts::ARCH;
    let os = std::env::consts::OS;
    match (arch, os) {
        ("x86_64", "macos") => "x86_64-apple-darwin".to_string(),
        ("aarch64", "macos") => "aarch64-apple-darwin".to_string(),
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu".to_string(),
        ("aarch64", "linux") => "aarch64-unknown-linux-gnu".to_string(),
        ("x86_64", "windows") => "x86_64-pc-windows-msvc".to_string(),
        ("aarch64", "windows") => "aarch64-pc-windows-msvc".to_string(),
        _ => format!("{arch}-{os}"),
    }
}

#[cfg(test)]
mod proc_macro_dep_tests {
    use super::resolve_proc_macro_dep_paths;
    use std::path::PathBuf;

    #[test]
    fn proc_macro_dep_paths_resolve_relative_to_fixture() {
        let got = resolve_proc_macro_dep_paths(
            &[
                "dep.g".to_string(),
                "a.g, b.g".to_string(),
                "/abs/c.g".to_string(),
                String::new(),
            ],
            std::path::Path::new("/fixtures/main.g"),
        );
        assert_eq!(
            got,
            vec![
                PathBuf::from("/fixtures/dep.g"),
                PathBuf::from("/fixtures/a.g"),
                PathBuf::from("/fixtures/b.g"),
                PathBuf::from("/abs/c.g"),
            ]
        );
    }

    /// End-to-end `--proc-macro-deps` forwarding through the harness
    /// compiler on the GAM (mock-codegen / MIR-interpreter) path: the
    /// dep `.g` is built to a host cdylib via the CLI two-stage build,
    /// dlopened, and its `mk` macro expands `mk!(x)` to `42` before
    /// typeck — so the compile is error-free only if the flag reached
    /// the expander (without it, `mk` is an unresolved name).
    #[cfg(all(feature = "real-llvm", not(windows)))]
    #[test]
    fn proc_macro_dep_flag_expands_through_pipeline() {
        const DEP_SRC: &str = r#"struct PmStr {
    ptr: *const u8,
    len: u32,
}

struct PmToken {
    kind: u16,
    text: PmStr,
}

struct PmTokenStream {
    ptr: *mut PmToken,
    len: u32,
    cap: u32,
}

type PmMacroFn = extern "C" fn(*mut PmTokenStream, *mut PmTokenStream);
type PmRegisterFn = extern "C" fn(*mut u8, *const u8, PmMacroFn);

fn mk_expand(_input: *mut PmTokenStream, output: *mut PmTokenStream) -> () {
    extern "C" {
        fn malloc(size: usize) -> *mut u8;
    }
    unsafe {
        let buf = malloc(24) as *mut PmToken;
        let text = "42";
        (*buf).kind = 50;
        (*buf).text.ptr = text.as_ptr();
        (*buf).text.len = 2;
        (*output).ptr = buf;
        (*output).len = 1;
        (*output).cap = 1;
    }
}

#[no_mangle]
pub fn glyim_proc_macro_main(reg: *mut u8, cb: PmRegisterFn) -> () {
    let name = "mk";
    unsafe {
        cb(reg, name.as_ptr(), mk_expand);
    }
}
"#;
        let dir = tempfile::tempdir().expect("tempdir");
        let dep_path = dir.path().join("dep.g");
        std::fs::write(&dep_path, DEP_SRC).expect("write dep source");

        use super::{PipelineCompiler, TestCompiler};
        let compiler = PipelineCompiler::new(std::sync::Arc::new(crate::mock::MockCodegen::new()));
        let out = compiler.compile(
            "fn main() -> i32 { mk!(x) }",
            &dir.path().join("main.g"),
            glyim_span::FileId::from_usize(1),
            &[
                "--proc-macro-deps".to_string(),
                dep_path.to_string_lossy().into_owned(),
            ],
        );
        assert!(
            out.diagnostics.iter().all(|d| !d.is_error()),
            "proc-macro dep expansion should compile error-free: {:?}",
            out.diagnostics
        );
        assert!(
            out.entry_main.is_some(),
            "expanded main must be discovered by the harness pre-pass"
        );
        assert!(
            !out.mir_bodies.is_empty(),
            "expanded main must produce MIR bodies for the interpreter"
        );
    }
}
