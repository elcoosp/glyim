//! Crate root.
// Stylistic clippy lints suppressed crate-wide (test-noise lints).

use crate::passes::LtoKind;
use glyim_codegen::{CodegenBackend, CodegenItem};
use glyim_core::TargetInfo;
use glyim_diag::{CompResult, GlyimDiagnostic};
use glyim_mir::Body;
use glyim_span::{FileId, HygieneCtx};
use glyim_type::TyCtx;
use inkwell::context::Context;
use inkwell::targets::{InitializationConfig, Target, TargetTriple};
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod abi;
mod debug;
/// CO-9a layout-parity oracle (plan M4.9): the public, reusable face that
/// compares the canonical `glyim-layout` results against the production
/// LLVM lowering measured with LLVM's own `TargetData`.
pub mod layout_oracle;
mod lower;
/// passes.
pub mod passes;
mod types;

/// `LlvmBackend`.
pub struct LlvmBackend {
    context: Context,
    target_triple: String,
    ty_ctx_handle: Option<glyim_db::TyCtxHandle>,
    target_info: TargetInfo,
    debug_info: bool,
    source_map: FxHashMap<FileId, (String, String)>,
    opt_level: u8,
    opt_for_size: bool,
    hygiene_ctx: Option<HygieneCtx>,
    /// Link-time optimization strategy requested for this compilation
    /// (Phase 10.2). `None` is the default; `Fat` merges modules inside the
    /// compiler; `Thin` is a tracked gap (linker-driver integration).
    lto: crate::passes::LtoKind,
    /// `--codegen-units` cap for the Fat-LTO partition (`None` = the
    /// pipeline default: available parallelism clamped to 1..=16). Only
    /// read on the Fat path in `generate`; the single-module path ignores
    /// it, as before.
    codegen_units: Option<usize>,
    /// Local `DefId` raw index of the crate's entry `main` function, if known.
    /// When set, codegen also emits a C-ABI `main` symbol (the OS/libc entry
    /// point) that calls the glyim `main` body (Phase: native executable
    /// output via `--emit=exec`). `None` means no entry symbol is required
    /// (library/cdylib/object-only emission).
    entry_main: Option<u32>,
    /// Local `DefId` raw index of the crate's `glyim_proc_macro_main`
    /// function, if known. When set, codegen also emits a C-convention
    /// symbol named exactly `glyim_proc_macro_main` that forwards its
    /// arguments to the glyim body, so a glyim-authored proc-macro crate
    /// compiled with `--emit=cdylib` can be `dlopen`ed by
    /// `glyim_proc_macro::load_cdylib` (which looks up that exact symbol).
    /// `None` means no proc-macro entry symbol is required.
    proc_macro_main: Option<u32>,
}

impl Default for LlvmBackend {
    fn default() -> Self {
        Self::new()
    }
}

/// Register the LLVM backends glyim emits for. `initialize_all` would pull
/// every backend the LLVM build was configured with into the link, including
/// ones the Windows release archive omits; inkwell builds the per-target
/// initializers behind its `target-*` features, so register exactly the two
/// triples glyim targets.
pub(crate) fn initialize_targets() {
    let config = InitializationConfig::default();
    Target::initialize_x86(&config);
    Target::initialize_aarch64(&config);
}

impl LlvmBackend {
    /// new.
    #[must_use]
    pub fn new() -> Self {
        initialize_targets();
        let target_info = TargetInfo::default();
        let default_ctx = glyim_type::TyCtxMut::new(glyim_core::Interner::default()).freeze();
        Self {
            context: Context::create(),
            target_triple: "x86_64-unknown-linux-gnu".to_string(),
            ty_ctx_handle: Some(Arc::new(std::sync::RwLock::new(Some(Arc::new(
                default_ctx,
            ))))),
            target_info,
            debug_info: false,
            source_map: FxHashMap::default(),
            opt_level: 0,
            opt_for_size: false,
            hygiene_ctx: None,
            lto: crate::passes::LtoKind::None,
            codegen_units: None,
            entry_main: None,
            proc_macro_main: None,
        }
    }

    /// `with_db`.
    pub fn with_db(db: &glyim_db::Database) -> Self {
        initialize_targets();
        // Read the triple from the DB's crate config, not a hardcoded
        // default. Otherwise every `with_db`-constructed backend emits
        // artifacts for Linux regardless of `--target`.
        let target_triple = db.config().target_triple.clone();
        let target_info = TargetInfo::from_triple(&target_triple);
        Self {
            context: Context::create(),
            target_triple,
            ty_ctx_handle: Some(db.ty_ctx_handle()),
            target_info,
            debug_info: false,
            source_map: FxHashMap::default(),
            opt_level: 0,
            opt_for_size: false,
            hygiene_ctx: None,
            lto: crate::passes::LtoKind::None,
            codegen_units: None,
            entry_main: None,
            proc_macro_main: None,
        }
    }

    /// `with_hygiene_ctx`.
    #[must_use]
    pub fn with_hygiene_ctx(mut self, hygiene: HygieneCtx) -> Self {
        self.hygiene_ctx = Some(hygiene);
        self
    }

    /// `lower_bodies_to_module`.
    pub fn lower_bodies_to_module<'ctx>(
        &self,
        context: &'ctx Context,
        items: &[CodegenItem],
    ) -> CompResult<inkwell::module::Module<'ctx>> {
        let module = context.create_module("glyim_module");
        let triple = inkwell::targets::TargetTriple::create(&self.target_triple);
        module.set_triple(&triple);
        let ty_ctx = self
            .ty_ctx_handle
            .as_ref()
            .and_then(|h| h.read().ok().and_then(|guard| guard.clone()))
            .ok_or_else(|| vec![GlyimDiagnostic::internal_error("no TyCtx available")])?;
        let ty_ctx = ty_ctx.as_ref();
        for item in items {
            let symbol = item.symbol();
            let body = item.body();
            crate::lower::lower_body(
                context,
                &module,
                body,
                self.target_info.clone(),
                ty_ctx,
                self.debug_info,
                self.source_map.clone(),
                self.hygiene_ctx.clone(),
                self.entry_main,
                self.proc_macro_main,
                Some(symbol.as_str()),
            )?;
        }
        Ok(module)
    }

    /// `with_target`.
    #[must_use]
    pub fn with_target(mut self, target_triple: impl Into<String>) -> Self {
        let triple = target_triple.into();
        self.target_info = TargetInfo::from_triple(&triple);
        self.target_triple = triple;
        self
    }

    /// `with_ty_ctx_handle`.
    #[must_use]
    pub fn with_ty_ctx_handle(mut self, handle: glyim_db::TyCtxHandle) -> Self {
        self.ty_ctx_handle = Some(handle);
        self
    }

    /// `with_ty_ctx`.
    #[must_use]
    pub fn with_ty_ctx(mut self, ctx: TyCtx) -> Self {
        let handle = Arc::new(std::sync::RwLock::new(Some(Arc::new(ctx))));
        self.ty_ctx_handle = Some(handle);
        self
    }

    /// `with_debug_info`.
    #[must_use]
    pub fn with_debug_info(mut self, enable: bool) -> Self {
        self.debug_info = enable;
        self
    }

    /// `with_source_map`.
    #[must_use]
    pub fn with_source_map(mut self, map: FxHashMap<FileId, (String, String)>) -> Self {
        self.source_map = map;
        self
    }

    /// `with_opt_level`.
    #[must_use]
    pub fn with_opt_level(mut self, level: u8) -> Self {
        self.opt_level = level;
        self
    }

    /// `with_opt_for_size`.
    #[must_use]
    pub fn with_opt_for_size(mut self, size: bool) -> Self {
        self.opt_for_size = size;
        self
    }

    /// Request a link-time optimization strategy for this compilation
    /// (Phase 10.2). `LtoKind::None` is the default (single-module path);
    /// `Fat` partitions items into CGUs, merges the per-CGU modules inside
    /// the compiler (`passes::run_lto`), and runs the standard pipeline
    /// once over the merged module (see `generate_fat`); `Thin` emits
    /// per-CGU bitcode for the CLI's thin-link driver instead of an object
    /// here.
    #[must_use]
    pub fn with_lto(mut self, lto: crate::passes::LtoKind) -> Self {
        self.lto = lto;
        self
    }

    /// Set the `--codegen-units` cap used to partition items on the Fat
    /// path (`None` keeps the parallelism-based default). Threaded from
    /// the CLI's `--codegen-units` flag; the pipeline applies the same cap
    /// when it partitions mono items, so both layers agree.
    #[must_use]
    pub fn with_codegen_units(mut self, codegen_units: Option<usize>) -> Self {
        self.codegen_units = codegen_units;
        self
    }

    /// Declare which function (by its `LocalDefId` raw index) is the crate's
    /// entry `main`. When set, codegen emits a C-ABI `main` symbol that calls
    /// the glyim `main` body and returns 0, making the produced object linkable
    /// into a runnable executable via `--emit=exec` (Phase: native executable).
    #[must_use]
    pub fn with_entry_main(mut self, local_def_id_raw: u32) -> Self {
        self.entry_main = Some(local_def_id_raw);
        self
    }

    /// Declare which function (by its `LocalDefId` raw index) is the crate's
    /// proc-macro entry point. When set, codegen emits a C-convention
    /// `glyim_proc_macro_main` symbol that forwards all of its arguments to
    /// the glyim body (the host calls it as
    /// `extern "C" fn(*mut RegistryHolder, PmRegisterCallback)`), making the
    /// produced object linkable into a loadable proc-macro cdylib via
    /// `--emit=cdylib`.
    #[must_use]
    pub fn with_proc_macro_main(mut self, local_def_id_raw: u32) -> Self {
        self.proc_macro_main = Some(local_def_id_raw);
        self
    }

    /// Emit one merged LLVM IR text for many bodies (a single module:
    /// one header, cross-references resolved internally). This is the
    /// `--emit=llvm-ir` path — concatenating per-body modules instead
    /// produces invalid IR (repeated `source_filename` headers).
    pub fn emit_ir_for_items(&self, items: &[CodegenItem]) -> CompResult<String> {
        let context = Context::create();
        let module = self.lower_bodies_to_module(&context, items)?;
        Ok(module.print_to_string().to_string())
    }

    /// Emit Ir To String.
    pub fn emit_ir_to_string(
        &self,
        ctx: &TyCtx,
        body: &Body,
        symbol: Option<&str>,
    ) -> CompResult<String> {
        let context = Context::create();
        let module = self.lower_body_to_module_with_ctx(&context, body, ctx, symbol)?;
        Ok(module.print_to_string().to_string())
    }

    /// `emit_ir_to_string_with_handle`.
    pub fn emit_ir_to_string_with_handle(
        &self,
        body: &Body,
        symbol: Option<&str>,
    ) -> CompResult<String> {
        let context = Context::create();
        let ty_ctx = self
            .ty_ctx_handle
            .as_ref()
            .and_then(|h| h.read().ok().and_then(|guard| guard.clone()))
            .ok_or_else(|| vec![GlyimDiagnostic::internal_error("no TyCtx available")])?;
        let module = self.lower_body_to_module_with_ctx(&context, body, ty_ctx.as_ref(), symbol)?;
        Ok(module.print_to_string().to_string())
    }

    /// Lower the given MIR bodies into a single LLVM module and emit **assembly**
    /// (`.s`) to `output`, honoring the configured target triple and opt level.
    /// Mirrors [`CodegenBackend::generate`] but uses `FileType::Assembly` instead
    /// of `FileType::Object` (plan §18.3: `--emit=asm`).
    pub fn emit_assembly(&self, items: &[CodegenItem], output: &Path) -> CompResult<()> {
        let context = Context::create();
        let module = context.create_module("glyim_module");
        let triple = TargetTriple::create(&self.target_triple);
        module.set_triple(&triple);
        let ty_ctx = self
            .ty_ctx_handle
            .as_ref()
            .and_then(|h| h.read().ok().and_then(|guard| guard.clone()))
            .ok_or_else(|| vec![GlyimDiagnostic::internal_error("no TyCtx available")])?;
        let ty_ctx = ty_ctx.as_ref();
        for item in items {
            let symbol = item.symbol();
            let body = item.body();
            crate::lower::lower_body(
                &context,
                &module,
                body,
                self.target_info.clone(),
                ty_ctx,
                self.debug_info,
                self.source_map.clone(),
                self.hygiene_ctx.clone(),
                self.entry_main,
                self.proc_macro_main,
                Some(symbol.as_str()),
            )?;
        }
        let target = Target::from_triple(&triple).map_err(|e| {
            vec![GlyimDiagnostic::internal_error(format!(
                "Target error: {e}"
            ))]
        })?;
        let opt_level = match self.opt_level {
            0 => inkwell::OptimizationLevel::None,
            1 => inkwell::OptimizationLevel::Less,
            2 => inkwell::OptimizationLevel::Default,
            _ => inkwell::OptimizationLevel::Aggressive,
        };
        let target_machine = target
            .create_target_machine(
                &triple,
                "generic",
                "",
                opt_level,
                inkwell::targets::RelocMode::PIC,
                inkwell::targets::CodeModel::Default,
            )
            .ok_or_else(|| {
                vec![GlyimDiagnostic::internal_error(
                    "Failed to create target machine",
                )]
            })?;
        self.run_passes_on_module(&module, &target_machine)
            .map_err(|e| vec![GlyimDiagnostic::internal_error(e)])?;
        target_machine
            .write_to_file(&module, inkwell::targets::FileType::Assembly, output)
            .map_err(|e| {
                vec![GlyimDiagnostic::internal_error(format!(
                    "Failed to write assembly file: {e:?}"
                ))]
            })?;
        Ok(())
    }

    /// Lower a single body to an LLVM module using the provided `TyCtx`.
    pub fn lower_body_to_module_with_ctx<'ctx>(
        &self,
        context: &'ctx Context,
        body: &Body,
        ctx: &TyCtx,
        symbol: Option<&str>,
    ) -> CompResult<inkwell::module::Module<'ctx>> {
        let module = context.create_module("glyim_module");
        let triple = TargetTriple::create(&self.target_triple);
        module.set_triple(&triple);
        crate::lower::lower_body(
            context,
            &module,
            body,
            self.target_info.clone(),
            ctx,
            self.debug_info,
            self.source_map.clone(),
            self.hygiene_ctx.clone(),
            self.entry_main,
            self.proc_macro_main,
            symbol,
        )?;
        Ok(module)
    }

    /// Test-only: lower a single body to an LLVM module named `test_module`,
    /// using the backend's own `TyCtx` handle (the pre-`_with_ctx` helper the
    /// test suite drives; production paths go through `_with_ctx`).
    #[cfg(test)]
    pub(crate) fn lower_body_to_module<'ctx>(
        &self,
        context: &'ctx Context,
        body: &Body,
    ) -> CompResult<inkwell::module::Module<'ctx>> {
        let module = context.create_module("test_module");
        let triple = inkwell::targets::TargetTriple::create(&self.target_triple);
        module.set_triple(&triple);
        let ty_ctx = self
            .ty_ctx_handle
            .as_ref()
            .and_then(|h| h.read().ok().and_then(|guard| guard.clone()))
            .ok_or_else(|| vec![GlyimDiagnostic::internal_error("no TyCtx available")])?;
        let ty_ctx = ty_ctx.as_ref();
        crate::lower::lower_body(
            context,
            &module,
            body,
            self.target_info.clone(),
            ty_ctx,
            self.debug_info,
            self.source_map.clone(),
            self.hygiene_ctx.clone(),
            self.entry_main,
            self.proc_macro_main,
            None,
        )?;
        Ok(module)
    }

    /// Test-only: lower a body and return the module IR as a string.
    #[cfg(test)]
    pub(crate) fn generate_ir(&self, body: &Body) -> CompResult<String> {
        let context = Context::create();
        let module = self.lower_body_to_module(&context, body)?;
        Ok(module.print_to_string().to_string())
    }

    pub(crate) fn run_passes_on_module(
        &self,
        module: &inkwell::module::Module<'_>,
        target_machine: &inkwell::targets::TargetMachine,
    ) -> Result<(), String> {
        // Fat LTO on an already-merged single module (the assembly and
        // `generate_function` paths) merges nothing and runs the standard
        // pipeline once — that is exactly `run_lto(Fat)` with no secondary
        // modules below. The multi-CGU Fat path (partition items -> build
        // per-CGU modules -> merge) lives in `generate_fat`, reached from
        // `generate`; this helper never sees the unmerged CGUs.
        //
        // Honour the requested link-time optimization strategy (Phase 10.2).
        // `run_lto` treats `None` as running the standard pipeline once; it
        // surfaces `Thin` as an explicit tracked-gap error rather than
        // silently no-op.
        crate::passes::run_lto(
            module,
            &[],
            self.lto,
            target_machine,
            self.opt_level,
            self.opt_for_size,
        )
    }

    /// Build the target machine for `triple` at this backend's opt level
    /// (the mapping `generate` has always used inline).
    fn make_target_machine(
        &self,
        triple: &TargetTriple,
    ) -> CompResult<inkwell::targets::TargetMachine> {
        let target = Target::from_triple(triple).map_err(|e| {
            vec![GlyimDiagnostic::internal_error(format!(
                "Target error: {e}"
            ))]
        })?;
        let opt_level = match self.opt_level {
            0 => inkwell::OptimizationLevel::None,
            1 => inkwell::OptimizationLevel::Less,
            2 => inkwell::OptimizationLevel::Default,
            _ => inkwell::OptimizationLevel::Aggressive,
        };
        target
            .create_target_machine(
                triple,
                "generic",
                "",
                opt_level,
                inkwell::targets::RelocMode::PIC,
                inkwell::targets::CodeModel::Default,
            )
            .ok_or_else(|| {
                vec![GlyimDiagnostic::internal_error(
                    "Failed to create target machine",
                )]
            })
    }

    /// Fat-LTO object generation: partition `items` into CGUs (respecting
    /// `--codegen-units`), lower one LLVM module per CGU, merge them into
    /// the first via `passes::run_lto` (`LtoKind::Fat`, which also runs the
    /// standard opt pipeline once over the merged module), and emit the
    /// merged module as a relocatable object — the same output `generate`
    /// produces on the single-module path, so downstream linking (the
    /// CLI's `--emit=exec` step) is unchanged.
    fn generate_fat(&self, items: &[CodegenItem], output: &Path) -> CompResult<()> {
        let ty_ctx = self
            .ty_ctx_handle
            .as_ref()
            .and_then(|h| h.read().ok().and_then(|guard| guard.clone()))
            .ok_or_else(|| vec![GlyimDiagnostic::internal_error("no TyCtx available")])?;
        let ty_ctx = ty_ctx.as_ref();
        let triple = TargetTriple::create(&self.target_triple);
        let target_machine = self.make_target_machine(&triple)?;
        // Same default as the pipeline's `compute_max_cgus`: available
        // parallelism clamped to 1..=16.
        let max_cgus = self.codegen_units.filter(|&n| n > 0).unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map_or(1, std::num::NonZero::get)
                .clamp(1, 16)
        });
        let cgus = crate::passes::partition_items(items, max_cgus);

        let context = &self.context;
        let data_layout = target_machine.get_target_data().get_data_layout();
        let mut modules: Vec<inkwell::module::Module<'_>> = Vec::with_capacity(cgus.len().max(1));
        if cgus.is_empty() {
            // No items: one empty primary module (the merge below is then
            // a no-op plus the standard pipeline over an empty module).
            let module = context.create_module("glyim_cgu_0");
            module.set_triple(&triple);
            module.set_data_layout(&data_layout);
            modules.push(module);
        } else {
            for (i, cgu) in cgus.iter().enumerate() {
                let module = context.create_module(&format!("glyim_cgu_{i}"));
                module.set_triple(&triple);
                module.set_data_layout(&data_layout);
                for &idx in cgu {
                    let item = &items[idx];
                    crate::lower::lower_body(
                        context,
                        &module,
                        item.body(),
                        self.target_info.clone(),
                        ty_ctx,
                        self.debug_info,
                        self.source_map.clone(),
                        self.hygiene_ctx.clone(),
                        self.entry_main,
                        self.proc_macro_main,
                        Some(item.symbol().as_str()),
                    )?;
                }
                modules.push(module);
            }
        }
        let Some((primary, others)) = modules.split_first() else {
            return Err(vec![GlyimDiagnostic::internal_error(
                "fat LTO path built no primary module",
            )]);
        };
        crate::passes::run_lto(
            primary,
            others,
            LtoKind::Fat,
            &target_machine,
            self.opt_level,
            self.opt_for_size,
        )
        .map_err(|e| vec![GlyimDiagnostic::internal_error(e)])?;
        target_machine
            .write_to_file(primary, inkwell::targets::FileType::Object, output)
            .map_err(|e| {
                vec![GlyimDiagnostic::internal_error(format!(
                    "Failed to write object file: {e:?}"
                ))]
            })?;
        // Same macOS page-cache sync as `generate`: reopen read+write and
        // `sync_all` so a linker that mmaps the file cannot read zeroed
        // pages (see the long comment there).
        if let Ok(f) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(output)
        {
            let _ = f.sync_all();
        }
        Ok(())
    }

    /// Emit one `ThinLTO` bitcode file per body (per codegen unit) into
    /// `out_dir`, returning the written `.bc` paths in body order.
    ///
    /// Each CGU's bitcode carries its own module summary so `glyim-cli`'s
    /// thin-link driver (`linker::thin_lto_link`, which shells out to
    /// `llvm-lto2`) can combine them incrementally across CGUs — this is the
    /// backend half of `LtoKind::Thin`. The bitcode is intentionally emitted
    /// *unoptimized*; cross-CGU optimization happens during the thin-link, not
    /// here (this is what distinguishes `ThinLTO` from `Fat` LTO, which merges
    /// everything into one module up front). See `passes::emit_thinlto_bitcode`
    /// for the per-module writer and `KNOWN_GAPS.md` Phase 10.2 for the design.
    pub fn emit_thinlto_bitcode_files(
        &self,
        items: &[CodegenItem],
        out_dir: &Path,
    ) -> CompResult<Vec<PathBuf>> {
        let context = &self.context;
        let triple = TargetTriple::create(&self.target_triple);
        let ty_ctx = self
            .ty_ctx_handle
            .as_ref()
            .and_then(|h| h.read().ok().and_then(|guard| guard.clone()))
            .ok_or_else(|| vec![GlyimDiagnostic::internal_error("no TyCtx available")])?;
        let ty_ctx = ty_ctx.as_ref();

        let mut paths = Vec::with_capacity(items.len());
        // The bitcode writer needs a data layout on the module; LLVM 23 emits an
        // empty (0-byte) bitcode file for a content-bearing module that has no
        // layout string set. Derive it from the target so the per-module summary
        // the thin-link consumes (via `glyim-cli`'s `llvm-lto2` driver) is
        // well-formed.
        let target_machine = Target::from_triple(&triple)
            .map_err(|e| {
                vec![GlyimDiagnostic::internal_error(format!(
                    "Target error: {e}"
                ))]
            })?
            .create_target_machine(
                &triple,
                "generic",
                "",
                inkwell::OptimizationLevel::None,
                inkwell::targets::RelocMode::PIC,
                inkwell::targets::CodeModel::Default,
            )
            .ok_or_else(|| {
                vec![GlyimDiagnostic::internal_error(
                    "Failed to create target machine",
                )]
            })?;
        let data_layout = target_machine.get_target_data().get_data_layout();
        for (i, item) in items.iter().enumerate() {
            let symbol = item.symbol();
            let body = item.body();
            let module = context.create_module(&format!("glyim_cgu_{i}"));
            module.set_triple(&triple);
            module.set_data_layout(&data_layout);
            crate::lower::lower_body(
                context,
                &module,
                body,
                self.target_info.clone(),
                ty_ctx,
                self.debug_info,
                self.source_map.clone(),
                self.hygiene_ctx.clone(),
                self.entry_main,
                self.proc_macro_main,
                Some(symbol.as_str()),
            )?;
            // No optimization here: ThinLTO optimizes per-CGU during the
            // thin-link once all summaries are visible.
            let out_path = out_dir.join(format!("cgu_{i}.bc"));
            crate::passes::emit_thinlto_bitcode(&module, &target_machine, &out_path)
                .map_err(|e| vec![GlyimDiagnostic::internal_error(e)])?;
            paths.push(out_path);
        }
        Ok(paths)
    }
}

impl CodegenBackend for LlvmBackend {
    fn name(&self) -> &'static str {
        "llvm"
    }

    fn generate(&self, items: &[CodegenItem], output: &Path) -> CompResult<()> {
        // ThinLTO does not produce a single merged object here: per-CGU bitcode
        // emission + the thin-link are driven by `glyim-cli` via
        // `emit_thinlto_bitcode_files` + the `thin_lto_link` driver. Bailing out
        // early keeps `compile_file_with_artifacts` (which calls this) from
        // writing a redundant merged object that the thin path would overwrite.
        if self.lto == LtoKind::Thin {
            return Ok(());
        }
        // Fat LTO: partition into CGUs, lower per-CGU modules, merge them
        // in-compiler, optimize once, emit — see `generate_fat`. The
        // single-module path below is kept verbatim for `LtoKind::None`.
        if self.lto == LtoKind::Fat {
            return self.generate_fat(items, output);
        }
        let context = &self.context;
        let module = context.create_module("glyim_module");
        let triple = TargetTriple::create(&self.target_triple);
        module.set_triple(&triple);
        let ty_ctx = self
            .ty_ctx_handle
            .as_ref()
            .and_then(|h| h.read().ok().and_then(|guard| guard.clone()))
            .ok_or_else(|| vec![GlyimDiagnostic::internal_error("no TyCtx available")])?;
        let ty_ctx = ty_ctx.as_ref();
        for item in items {
            let symbol = item.symbol();
            let body = item.body();
            crate::lower::lower_body(
                context,
                &module,
                body,
                self.target_info.clone(),
                ty_ctx,
                self.debug_info,
                self.source_map.clone(),
                self.hygiene_ctx.clone(),
                self.entry_main,
                self.proc_macro_main,
                Some(symbol.as_str()),
            )?;
        }
        let target = Target::from_triple(&triple).map_err(|e| {
            vec![GlyimDiagnostic::internal_error(format!(
                "Target error: {e}"
            ))]
        })?;
        let opt_level = match self.opt_level {
            0 => inkwell::OptimizationLevel::None,
            1 => inkwell::OptimizationLevel::Less,
            2 => inkwell::OptimizationLevel::Default,
            _ => inkwell::OptimizationLevel::Aggressive,
        };
        let target_machine = target
            .create_target_machine(
                &triple,
                "generic",
                "",
                opt_level,
                inkwell::targets::RelocMode::PIC,
                inkwell::targets::CodeModel::Default,
            )
            .ok_or_else(|| {
                vec![GlyimDiagnostic::internal_error(
                    "Failed to create target machine",
                )]
            })?;
        self.run_passes_on_module(&module, &target_machine)
            .map_err(|e| vec![GlyimDiagnostic::internal_error(e)])?;
        target_machine
            .write_to_file(&module, inkwell::targets::FileType::Object, output)
            .map_err(|e| {
                vec![GlyimDiagnostic::internal_error(format!(
                    "Failed to write object file: {e:?}"
                ))]
            })?;
        // `write_to_file` (LLVM's raw_fd_ostream) writes via write(2) then
        // close(2). On macOS `close(2)` is asynchronous: the file's *length*
        // is visible to stat(2) immediately, but the page-cache contents may
        // still be pending, so a linker that mmaps the file can read zeroed
        // pages and report `ld: file is empty in <path>` even though the file
        // has bytes. Repro: `cargo run -p glyim-cli -- two_step.g ... --emit
        // exec` fails ~30% of the time; the same invocation of the built
        // binary directly fails 0/50.
        //
        // Reopen for *read+write* and `sync_all`. Opening read-only (the
        // obvious first attempt) does NOT work: fsync on a read-only fd is a
        // no-op on macOS, so the pending pages stay pending.
        if let Ok(f) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(output)
        {
            let _ = f.sync_all();
        }
        Ok(())
    }

    fn generate_function(&self, body: &Arc<Body>) -> CompResult<Vec<u8>> {
        let context = &self.context;
        let module = context.create_module("glyim_func");
        let triple = TargetTriple::create(&self.target_triple);
        module.set_triple(&triple);
        let ty_ctx = self
            .ty_ctx_handle
            .as_ref()
            .and_then(|h| h.read().ok().and_then(|guard| guard.clone()))
            .ok_or_else(|| vec![GlyimDiagnostic::internal_error("no TyCtx available")])?;
        let ty_ctx = ty_ctx.as_ref();
        crate::lower::lower_body(
            context,
            &module,
            body,
            self.target_info.clone(),
            ty_ctx,
            self.debug_info,
            self.source_map.clone(),
            self.hygiene_ctx.clone(),
            self.entry_main,
            self.proc_macro_main,
            None,
        )?;
        let target = Target::from_triple(&triple).map_err(|e| {
            vec![GlyimDiagnostic::internal_error(format!(
                "Target error: {e}"
            ))]
        })?;
        let opt_level = match self.opt_level {
            0 => inkwell::OptimizationLevel::None,
            1 => inkwell::OptimizationLevel::Less,
            2 => inkwell::OptimizationLevel::Default,
            _ => inkwell::OptimizationLevel::Aggressive,
        };
        let target_machine = target
            .create_target_machine(
                &triple,
                "generic",
                "",
                opt_level,
                inkwell::targets::RelocMode::PIC,
                inkwell::targets::CodeModel::Default,
            )
            .ok_or_else(|| {
                vec![GlyimDiagnostic::internal_error(
                    "Failed to create target machine",
                )]
            })?;
        self.run_passes_on_module(&module, &target_machine)
            .map_err(|e| vec![GlyimDiagnostic::internal_error(e)])?;
        target_machine
            .write_to_memory_buffer(&module, inkwell::targets::FileType::Object)
            .map(|buf| buf.as_slice().to_vec())
            .map_err(|e| {
                vec![GlyimDiagnostic::internal_error(format!(
                    "Failed to generate object code: {e:?}"
                ))]
            })
    }
}

#[cfg(test)]
mod tests;
