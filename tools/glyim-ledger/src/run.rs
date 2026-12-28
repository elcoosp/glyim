//! `ledger run` — the evidence producer for the ledger's own faces
//! (plan §3.7).
//!
//! `TOOL-LEDGER-GAPS` and `TOOL-LEDGER-REGISTRY` stayed at L0 because the
//! only evidence producer in the tree is the `glyim-test` fixture harness,
//! which executes Glyim fixtures and therefore cannot exercise the ledger
//! CLI itself. This face closes that loop: it executes the committed
//! scenario fixtures under `tests/scenarios/` against temporary registry
//! trees (copies — the real registry is never mutated), asserts each
//! scenario behaved as expected, and emits one `glyim.evidence/1` record
//! per scenario in the exact harness record shape
//! (`crates/glyim-test/src/harness/evidence.rs`).
//!
//! Scenario kinds are small typed descriptors in [`SCENARIOS`] (no DSL);
//! each committed scenario directory also carries a `manifest.json`
//! naming the same facts, and the runner refuses a manifest that disagrees
//! with its descriptor. Record semantics mirror the harness conventions:
//! a `compile-fail` scenario whose malformed tree is correctly rejected
//! still records `outcome = "passed"` — the fixture loop succeeded.
//!
//! The `cargo-test` scenarios extend the same record shape to features
//! whose only executed tests are Rust tests (the `.g`-fixture harness
//! cannot exercise e.g. the real CLI binary or the LSP server). Each such
//! scenario actually runs the named `cargo test` invocation(s) and only
//! records `passed` when cargo succeeds *and* every named test ran to
//! `ok` (a filter matching zero tests is a failure, not a pass). The
//! record's `fixture` is the primary Rust source file the scenario
//! evidences (repo-relative, real SHA-256, exactly like a `.g` fixture),
//! `mode` is the conservative analogue of what the tests assert
//! (`compile-pass` unless the tests literally run a program —
//! `run-pass`/`run-fail` — expect rejection — `compile-fail` — or are
//! snapshot corpus tests — `ui`), and `backend`/`declared_backends` name
//! the backend the named tests actually drive (`llvm` for the CLI
//! codegen-link tests, `gam` for interpreter/test-harness/LSP tests,
//! `bytecode` for the bytecode VM tests). No `.g`-fixture backend
//! semantics are claimed beyond what those tests execute.
//! `test_emit_cdylib_produces_shared_library` is deliberately not named:
//! it is `#[cfg(target_os = "linux")]`, so naming it would make the
//! producer fail on macOS/Windows hosts where it compiles to nothing.

use std::path::{Path, PathBuf};

use ledger_schema::Backend;

use crate::LedgerCliError;
use crate::compute::{EVIDENCE_WIRE_SCHEMA, EvidenceOutcome, LedgerEvidence};
use crate::evidence::{FileFixtureFingerprint, FixtureFingerprint};

/// Schema tag of the `run` text summary is not versioned separately: the
/// emitted records themselves carry `glyim.evidence/1`.
pub const RUN_SCHEMA: &str = "glyim.ledger-run/1";

/// Environment variable naming a comma-separated list of scenario names to
/// run (all scenarios when unset). The RG-19 platform-matrix CI jobs set it
/// to the scenarios whose features the fixture slice does not cover.
pub const RUN_FILTER_ENV: &str = "GLYIM_LEDGER_RUN_FILTER";

/// Whether `name` is selected by a [`RUN_FILTER_ENV`] value.
fn scenario_selected(name: &str, filter: &str) -> bool {
    filter
        .split(',')
        .map(str::trim)
        .any(|selected| selected == name)
}

/// Result of a full `ledger run` pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    /// The emitted evidence records, in descriptor order.
    pub records: Vec<crate::compute::LedgerEvidence>,
    /// The file the JSONL records were written to (`None` = stdout face).
    pub out: Option<PathBuf>,
    /// Bytes emitted (canonical lines plus one newline each).
    pub bytes: u64,
}

/// Runs every committed scenario and emits `glyim.evidence/1` records.
///
/// `root` is the project root used to locate the committed scenarios
/// (`<root>/tools/glyim-ledger/tests/scenarios`, falling back to this
/// crate's own `tests/scenarios`). When `out` is `Some`, the JSONL records
/// are written there (parent directories are created); when `None`, the
/// caller renders them to stdout via [`format_run_jsonl`].
///
/// # Errors
///
/// [`LedgerCliError::RunScenario`] when a scenario's behaviour contradicts
/// its descriptor (a pass tree that fails `check`, a fail tree that is
/// accepted, a lifecycle step that errors) or its manifest disagrees;
/// [`LedgerCliError::RunWrite`] when the output file cannot be written.
/// Nothing is written when a scenario fails.
pub fn run_scenarios(root: &Path, out: Option<&Path>) -> Result<RunOutcome, LedgerCliError> {
    let base = scenario_root(root).ok_or_else(|| LedgerCliError::RunScenario {
        scenario: "<scenarios>".to_string(),
        detail: format!(
            "no committed scenario directory at {} or {}",
            root.join("tools/glyim-ledger/tests/scenarios").display(),
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/scenarios")
                .display()
        ),
    })?;
    let filter = std::env::var(RUN_FILTER_ENV).ok();
    let mut records = Vec::with_capacity(SCENARIOS.len());
    for scenario in &SCENARIOS {
        if let Some(filter) = filter.as_deref()
            && !scenario_selected(scenario.name, filter)
        {
            continue;
        }
        let record = execute_scenario(&base, root, scenario).map_err(|detail| {
            LedgerCliError::RunScenario {
                scenario: scenario.name.to_string(),
                detail,
            }
        })?;
        records.push(record);
    }
    if records.is_empty() {
        return Err(LedgerCliError::RunScenario {
            scenario: "<scenarios>".to_string(),
            detail: format!(
                "{RUN_FILTER_ENV}={:?} selected no scenario",
                filter.unwrap_or_default()
            ),
        });
    }
    let body = format_run_jsonl(&records);
    let bytes = body.len() as u64;
    if let Some(path) = out {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|err| LedgerCliError::RunWrite {
                    path: path.display().to_string(),
                    detail: format!("cannot create the output directory: {err}"),
                })?;
            }
        }
        std::fs::write(path, &body).map_err(|err| LedgerCliError::RunWrite {
            path: path.display().to_string(),
            detail: err.to_string(),
        })?;
    }
    Ok(RunOutcome {
        records,
        out: out.map(Path::to_path_buf),
        bytes,
    })
}

// -- scenario descriptors ------------------------------------------------------

/// What one scenario executes against its temporary tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScenarioKind {
    /// `check` and the gaps audit pass (the audit shows the witnessed gap).
    GapsCheckPass,
    /// `check` rejects the tree with the expected diagnostic code.
    GapsCheckFail(&'static str),
    /// The gap lifecycle on a temp tree: open → witness → render-gaps
    /// --check → retire.
    GapsLifecycle,
    /// `check` passes with the inventory fully claimed/ignored.
    RegistryCheckPass,
    /// `check` rejects the tree with the expected diagnostic code (an
    /// unmapped inventory item).
    RegistryCheckFail(&'static str),
    /// `status` + `inventory` + `next` succeed over the temp tree.
    RegistryRunPass,
    /// Real `cargo test` invocation(s) for a feature the `.g`-fixture
    /// harness cannot evidence; see [`CargoInvocation`].
    CargoTest,
    /// Like [`CargoTest`](Self::CargoTest), but the tests run with the
    /// `glyim-test/real-llvm` feature and `GLYIM_TEST_REAL_LLVM=1` so the
    /// fixture harness compiles and links through the real LLVM backend.
    CargoTestRealLlvm,
}

impl ScenarioKind {
    /// The `kind` spelling the scenario's `manifest.json` carries.
    fn as_str(self) -> &'static str {
        match self {
            Self::GapsCheckPass => "gaps-check-pass",
            Self::GapsCheckFail(_) => "gaps-check-fail",
            Self::GapsLifecycle => "gaps-lifecycle",
            Self::RegistryCheckPass => "registry-check-pass",
            Self::RegistryCheckFail(_) => "registry-check-fail",
            Self::RegistryRunPass => "registry-run-pass",
            Self::CargoTest => "cargo-test",
            Self::CargoTestRealLlvm => "cargo-test-real-llvm",
        }
    }

    /// Whether the scenario executes `cargo test` invocations (the primary
    /// fixture is a repo-relative source rather than a scenario tree).
    fn is_cargo(self) -> bool {
        matches!(self, Self::CargoTest | Self::CargoTestRealLlvm)
    }
}

/// One `cargo test` invocation a [`ScenarioKind::CargoTest`] scenario
/// executes (in the repo root) and asserts on.
#[derive(Debug, Clone, Copy)]
struct CargoInvocation {
    /// Package passed to `cargo test -p`.
    package: &'static str,
    /// Integration-test target (`cargo test --test <name>`); `None`
    /// selects the library unit tests (`cargo test --lib`).
    test_target: Option<&'static str>,
    /// Test-name filters after `--` (substring OR, libtest semantics).
    /// Empty runs the whole target.
    filters: &'static [&'static str],
    /// Minimum passed count the invocation must report (guards a
    /// filter that matched fewer tests than the scenario claims — a
    /// single substring filter such as `code_action` must still prove
    /// several tests ran).
    min_passed: usize,
}

/// One committed scenario: the typed descriptor the runner executes (the
/// on-disk `manifest.json` must agree with it field-for-field).
#[derive(Debug, Clone, Copy)]
struct Scenario {
    /// Scenario directory name under `tests/scenarios/` (also the record
    /// `name`).
    name: &'static str,
    /// What to execute.
    kind: ScenarioKind,
    /// Canonical evidence mode.
    mode: &'static str,
    /// Real registry feature IDs the record tags.
    features: &'static [&'static str],
    /// Primary fixture file: relative to the scenario's `tree/` for the
    /// ledger-tree scenarios, repo-relative for `cargo-test` scenarios
    /// (the Rust source file the scenario evidences; its real digest is
    /// the record's `fixture_sha256`).
    primary: &'static str,
    /// Backend the record claims — the backend the executed tests
    /// actually drive (see the module docs).
    backend: Backend,
    /// Backend IDs the record declares (must contain `backend`).
    declared_backends: &'static [&'static str],
    /// Cargo invocations for `cargo-test` scenarios; `None` otherwise.
    cargo: Option<&'static [CargoInvocation]>,
}

/// `cargo test` invocations for the `cargo-test` scenarios, one static
/// table per scenario (descriptor order = execution order).
const CLI_EMIT_INVOCATIONS: &[CargoInvocation] = &[
    CargoInvocation {
        package: "glyim-cli",
        test_target: Some("emit_modes"),
        filters: &[
            "all_emit_modes_succeed_on_hello_world",
            "llvm_ir_output_looks_like_llvm_ir",
            "asm_output_looks_like_assembly",
        ],
        min_passed: 3,
    },
    CargoInvocation {
        package: "glyim-cli",
        test_target: None,
        filters: &[
            "test_emit_mir_flag",
            "test_emit_llvm_ir_flag",
            "test_emit_asm_produces_assembly_file",
            "test_emit_obj_cross_aarch64_linux",
        ],
        min_passed: 4,
    },
];

const CLI_BACKEND_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: None,
    filters: &[
        "test_backend_bytecode_flag",
        "test_emit_run_rejects_bytecode_backend",
        "test_backend_interp_rejects_codegen_emit_kinds",
        "test_backend_interp_with_run_mode_executes",
    ],
    min_passed: 4,
}];

const CLI_LTO_CGU_INVOCATIONS: &[CargoInvocation] = &[
    CargoInvocation {
        package: "glyim-cli",
        test_target: None,
        filters: &[
            "test_lto_fat_multi_cgu_links_and_runs",
            "test_lto_thin_is_no_longer_a_tracked_gap",
            "test_lto_invalid_value_rejected",
        ],
        min_passed: 3,
    },
    CargoInvocation {
        package: "glyim-cli",
        test_target: Some("thin_lto_e2e"),
        filters: &["thin_lto_multi_cgu_produces_runnable_binary"],
        min_passed: 1,
    },
];

const CLI_DEBUG_INFO_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: None,
    filters: &["test_emit_obj_debug_info_sections"],
    min_passed: 1,
}];

const CLI_OPT_BISECT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: None,
    filters: &["test_emit_run_opt_bisect_limit_preserves_program_behavior"],
    min_passed: 1,
}];

const CLI_DIAG_JSON_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("diag_json"),
    filters: &["error_format_json_emits_parseable_json_diagnostics"],
    min_passed: 1,
}];

/// One substring filter (`code_action`) runs the whole module's tests;
/// `min_passed` proves the module still carries several of them.
const LSP_CODE_ACTIONS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["code_action"],
    min_passed: 5,
}];

const LSP_CODE_ACTIONS_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "code_actions_none_for_clean_document",
        "code_actions_none_for_unknown_document",
    ],
    min_passed: 2,
}];

const LSP_CALL_HIERARCHY_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["call_hierarchy"],
    min_passed: 5,
}];

const LSP_DOCUMENT_COLOR_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["document_color"],
    min_passed: 5,
}];

const LSP_CODE_LENS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["code_lens"],
    min_passed: 3,
}];

const LSP_DOCUMENT_LINK_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["document_link"],
    min_passed: 3,
}];

const LSP_DOCUMENT_HIGHLIGHT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["document_highlight"],
    min_passed: 3,
}];

const LSP_IMPLEMENTATION_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["implementation"],
    min_passed: 3,
}];

const LSP_MONIKER_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["moniker"],
    min_passed: 5,
}];

const LSP_ON_TYPE_FORMAT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["on_type_formatting"],
    min_passed: 5,
}];

const LSP_RANGE_FORMAT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["range_formatting"],
    min_passed: 3,
}];

const LSP_SEMANTIC_TOKENS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["semantic_tokens"],
    min_passed: 5,
}];

const LSP_SIGNATURE_HELP_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["signature_help"],
    min_passed: 3,
}];

const LSP_TYPE_HIERARCHY_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["type_hierarchy"],
    min_passed: 3,
}];

const LSP_WATCHED_FILES_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["watched_files"],
    min_passed: 3,
}];

const LSP_WILL_SAVE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["will_save"],
    min_passed: 3,
}];

const LSP_FILE_RENAME_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["file_rename"],
    min_passed: 3,
}];

const LSP_PULL_DIAG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["pull_diagnostics"],
    min_passed: 3,
}];

const LSP_INLINE_VALUE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["inline_value"],
    min_passed: 3,
}];

/// End-to-end LSP request execution through the built router (LSP L3):
/// initialize, didOpen, and real request dispatches against a live driver.
const LSP_END_TO_END_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["end_to_end_tests"],
    min_passed: 5,
}];

/// Native LLVM run-pass evidence for the LSP tooling features: the router
/// capability sweep plus a fixture the harness compiles, links and runs
/// through the real LLVM backend (`glyim-test/real-llvm` +
/// `GLYIM_TEST_REAL_LLVM=1`). The diagnostic, log-file and related-document
/// tests close the three LSP features the sweep does not route.
const LSP_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "capability_sweep_answers_through_the_router",
        "native_llvm_run_through_the_harness",
        "diagnostics_are_emitted_on_change",
        "file_log_writes_bytes_through_the_make_writer_seam",
        "pull_diagnostics_fans_out_related_documents_over_the_dependency_graph",
    ],
    min_passed: 5,
}];

/// Capability ↔ handler conformance pins across the LSP feature set.
const LSP_CONFORMANCE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["conformance"],
    min_passed: 35,
}];

const LSP_CALL_HIERARCHY_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["prepare_none"],
    min_passed: 2,
}];

const LSP_CODE_LENS_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_none"],
    min_passed: 2,
}];

const LSP_DOCUMENT_COLOR_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_none"],
    min_passed: 2,
}];

const LSP_DOCUMENT_HIGHLIGHT_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["none"],
    min_passed: 2,
}];

const LSP_DOCUMENT_LINK_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_none"],
    min_passed: 1,
}];

const LSP_IMPLEMENTATION_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["none"],
    min_passed: 2,
}];

const LSP_MONIKER_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_null"],
    min_passed: 1,
}];

const LSP_ON_TYPE_FORMAT_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_none"],
    min_passed: 3,
}];

const LSP_PULL_DIAG_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["none_for_an_unknown_document"],
    min_passed: 1,
}];

const LSP_RANGE_FORMAT_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_none"],
    min_passed: 2,
}];

const LSP_SEMANTIC_TOKENS_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_null"],
    min_passed: 2,
}];

const LSP_SIGNATURE_HELP_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["none_"],
    min_passed: 2,
}];

const LSP_TYPE_HIERARCHY_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_none"],
    min_passed: 1,
}];

const LSP_WATCHED_FILES_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["no_decisions"],
    min_passed: 1,
}];

const LSP_WILL_SAVE_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_null"],
    min_passed: 1,
}];

const LSP_FILE_RENAME_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["unknown_old_path"],
    min_passed: 1,
}];

const LSP_INLINE_VALUE_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["answers_null"],
    min_passed: 2,
}];

const LSP_COMPLETION_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "test_provide_completions",
        "completion_provides_struct_fields",
        "completion_generic_function_emits_snippet_with_type_params",
        "test_auto_import_offers_symbol_from_other_file",
    ],
    min_passed: 4,
}];

const LSP_COMPLETION_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["s12_dot_completion_filters_by_receiver_type"],
    min_passed: 1,
}];

const LSP_DECLARATION_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "imported_name_declares_the_use_statement",
        "local_item_declares_itself",
        "aliased_import_declares_the_alias",
    ],
    min_passed: 3,
}];

const LSP_DECLARATION_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "unknown_name_answers_null",
        "unopened_document_answers_null",
        "glob_import_and_spanless_locals_answer_null",
    ],
    min_passed: 10,
}];

const LSP_DIAG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "test_convert_diagnostics",
        "diagnostics_are_emitted_on_change",
        "converts_glyim_diagnostics_with_mapped_positions",
    ],
    min_passed: 3,
}];

const LSP_DIAG_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "clean_source_converts_to_no_diagnostics",
        "s11_t02_changing_file_updates_diagnostics_incrementally",
    ],
    min_passed: 2,
}];

const LSP_EXEC_CMD_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "executing_the_resolved_lens_answers_the_promised_references",
        "the_resolve_argument_shape_parses",
    ],
    min_passed: 2,
}];

const LSP_EXEC_CMD_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "unknown_commands_are_rejected",
        "malformed_arguments_and_unjoinable_echoes_are_rejected",
    ],
    min_passed: 2,
}];

const LSP_FILE_CREATE_DELETE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "the_created_files_map_to_facts",
        "the_deleted_files_map_to_facts",
        "a_client_created_unknown_file_reanalyses",
    ],
    min_passed: 3,
}];

const LSP_FILE_CREATE_DELETE_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["the_editor_owned_documents_are_skipped"],
    min_passed: 1,
}];

const LSP_FOLDING_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["test_folding_ranges_for_braces"],
    min_passed: 2,
}];

const LSP_FOLDING_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "folding_none_for_unknown_document",
        "folding_none_for_brace_free_source",
    ],
    min_passed: 2,
}];

const LSP_FORMAT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["test_format_document"],
    min_passed: 2,
}];

const LSP_FORMAT_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "format_document_already_formatted_answers_none",
        "format_document_unknown_document_answers_none",
    ],
    min_passed: 2,
}];

const LSP_GOTO_DEF_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "goto_definition_returns_location",
        "test_goto_definition_on_method_jumps_to_impl",
        "goto_definition_reports_exact_token_extents",
    ],
    min_passed: 3,
}];

const LSP_GOTO_DEF_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "goto_definition_none_for_unknown_document",
        "goto_definition_none_off_any_identifier",
        "goto_definition_none_for_unrecorded_name",
    ],
    min_passed: 3,
}];

const LSP_GOTO_TYPE_DEF_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "type_definition_jumps_from_a_value_to_its_struct",
        "type_definition_works_from_the_constructor_too",
    ],
    min_passed: 2,
}];

const LSP_GOTO_TYPE_DEF_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "type_definition_none_for_primitives",
        "type_definition_none_for_unknown_document",
    ],
    min_passed: 2,
}];

const LSP_HOVER_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "test_provide_hover",
        "hover_shows_type_signature_and_doc",
        "hover_includes_definition_preview",
    ],
    min_passed: 3,
}];

const LSP_HOVER_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "hover_none_for_unknown_document",
        "hover_none_off_any_symbol",
    ],
    min_passed: 2,
}];

const LSP_INLAY_HINT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "unannotated_bindings_get_type_hints",
        "requested_range_restricts_hints",
    ],
    min_passed: 2,
}];

const LSP_INLAY_HINT_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "unopened_document_answers_null",
        "file_without_bindings_answers_null",
        "annotated_bindings_get_no_hint_on_their_line",
    ],
    min_passed: 9,
}];

const LSP_LINKED_EDIT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["item_level_symbol_links_definition_and_call"],
    min_passed: 1,
}];

const LSP_LINKED_EDIT_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["none_off_symbol", "none_for_unknown_document"],
    min_passed: 7,
}];

const LSP_LOG_FILE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "file_log_writes_bytes_through_the_make_writer_seam",
        "install_global_emits_parseable_json_lines",
    ],
    min_passed: 2,
}];

const LSP_LOG_FILE_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["unopenable_log_file_is_a_named_error"],
    min_passed: 1,
}];

const LSP_REFERENCES_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["find_references_returns_locations"],
    min_passed: 1,
}];

const LSP_REFERENCES_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "find_references_none_for_unknown_document",
        "find_references_none_off_any_recorded_symbol",
    ],
    min_passed: 2,
}];

const LSP_RELATED_DIAG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "pull_diagnostics_fans_out_related_documents_over_the_dependency_graph",
        "pull_diagnostics_related_documents_are_transitive_over_dependents",
    ],
    min_passed: 2,
}];

const LSP_RELATED_DIAG_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "pull_diagnostics_omits_related_documents_without_dependents",
        "related_reports_answer_empty_without_dependents",
    ],
    min_passed: 2,
}];

const LSP_RENAME_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "test_rename_symbol",
        "test_rename_let_binding_edits_only_the_identifier",
    ],
    min_passed: 3,
}];

const LSP_RENAME_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "unknown_identifier_is_not_renameable",
        "prepare_rename_none_for_ungraphed_identifier",
        "test_rename_text_fallback_target_only_in_string_is_none",
    ],
    min_passed: 3,
}];

const LSP_SELECTION_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "selection_ranges_starts_at_the_token_extent",
        "selection_ranges_chain_walks_ancestors_to_the_file_root",
    ],
    min_passed: 2,
}];

const LSP_SELECTION_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "selection_ranges_none_for_unknown_document",
        "selection_ranges_none_for_empty_position_list",
    ],
    min_passed: 2,
}];

const LSP_SYMBOLS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "document_symbols_returns_hierarchy",
        "workspace_symbols_fuzzy_search",
    ],
    min_passed: 2,
}];

const LSP_SYMBOLS_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["test_workspace_symbols_empty_query_returns_none_or_all"],
    min_passed: 1,
}];

const LSP_WORKSPACE_DIAG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["workspace_diagnostics_answers_one_report_per_analysed_file"],
    min_passed: 1,
}];

const LSP_WORKSPACE_DIAG_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["workspace_diagnostics_reports_none_for_a_never_versioned_file"],
    min_passed: 1,
}];

const LSP_WORKSPACE_FOLDERS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &[
        "the_seed_records_the_client_folder_set_in_order",
        "a_change_event_re_derives_the_recorded_set",
    ],
    min_passed: 2,
}];

const LSP_WORKSPACE_FOLDERS_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-lsp",
    test_target: None,
    filters: &["a_non_file_uri_folder_converts_to_none"],
    min_passed: 1,
}];

const LEDGER_CHECK_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &[
        "check_passes_on_a_valid_registry_with_witness_debt",
        "check_passes_with_registered_mir_variants",
    ],
    min_passed: 2,
}];

const LEDGER_CHECK_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &[
        "check_fails_on_duplicate_feature_ids",
        "check_fails_loudly_without_a_ledger_directory",
    ],
    min_passed: 2,
}];

const LEDGER_SCHEMA_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &[
        "write_schema_pretty_prints_to_a_file",
        "schema_defaults_to_stdout",
        "schema_takes_optional_output_path",
    ],
    min_passed: 3,
}];

const LEDGER_SCHEMA_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &["write_schema_reports_write_failures"],
    min_passed: 1,
}];

const LEDGER_TAXONOMY_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &["check_passes_on_a_valid_registry_with_witness_debt"],
    min_passed: 1,
}];

const LEDGER_TAXONOMY_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &["check_reports_unknown_taxonomy_areas"],
    min_passed: 1,
}];

const LEDGER_NEXT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &[
        "queue_is_deterministic_byte_for_byte",
        "lane_filter_keeps_rank_and_reports_the_total",
    ],
    min_passed: 2,
}];

const LEDGER_NEXT_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &[
        "next_rejects_an_unknown_lane_with_help",
        "next_rejects_a_non_numeric_limit_with_help",
    ],
    min_passed: 2,
}];

const LEDGER_EXPLAIN_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &[
        "explain_finds_a_feature_with_requires_and_dependants",
        "explain_why_matches_the_next_queue_word_for_word",
    ],
    min_passed: 2,
}];

const LEDGER_EXPLAIN_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &[
        "explain_requires_an_id",
        "unknown_ids_yield_a_not_found_outcome_with_diagnostics_ok",
    ],
    min_passed: 2,
}];

const LEDGER_COMPUTE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &["run_compute_end_to_end_green"],
    min_passed: 1,
}];

const LEDGER_COMPUTE_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &[
        "run_compute_rejects_foreign_schema_tag",
        "run_compute_reports_unknown_feature_and_invalid_records",
    ],
    min_passed: 2,
}];

const LEDGER_STATUS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &["status_check_passes_when_the_committed_document_matches"],
    min_passed: 1,
}];

const LEDGER_STATUS_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-ledger",
    test_target: None,
    filters: &[
        "status_check_fails_on_drift_and_reports_the_remedy",
        "status_check_fails_on_a_missing_committed_document",
    ],
    min_passed: 2,
}];

const CLI_TARGET_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: None,
    filters: &[
        "test_linker_flags_clang_driver_emits_target",
        "test_linker_flags_for_target_smoke",
    ],
    min_passed: 2,
}];

const CLI_TARGET_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: None,
    filters: &[
        "test_linker_flags_for_unknown_target_errors",
        "test_linker_flags_raw_ld_rejects_macho",
    ],
    min_passed: 2,
}];

const GLYIP_BUILD_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["build"],
    min_passed: 5,
}];

const GLYIP_DEP_GIT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["dep_git"],
    min_passed: 5,
}];

const GLYIP_DEP_PATH_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["dep_resolution"],
    min_passed: 5,
}];

const GLYIP_DEP_SEMVER_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["dep_semver"],
    min_passed: 5,
}];

const GLYIP_LOCKFILE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["lockfile"],
    min_passed: 5,
}];

const GLYIP_MANIFEST_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["config"],
    min_passed: 5,
}];

const GLYIP_NEW_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["new_project"],
    min_passed: 3,
}];

const GLYIP_REGISTRY_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["crate_index_io"],
    min_passed: 5,
}];

const GLYIP_RUN_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["run_cmd"],
    min_passed: 3,
}];

const GLYIP_TEST_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["test_cmd"],
    min_passed: 3,
}];

const BENCH_CORPUS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["corpus::"],
    min_passed: 3,
}];

const BENCH_ALLOC_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["alloc::tests"],
    min_passed: 2,
}];

const BENCH_RUNNER_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["runner::tests"],
    min_passed: 3,
}];

const BENCH_CLI_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["cli::tests"],
    min_passed: 5,
}];

const BENCH_STATS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["stats::tests"],
    min_passed: 2,
}];

const BENCH_CORPUS_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["corpus_dir_tests"],
    min_passed: 3,
}];

const BENCH_RUNNER_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["runner::tests"],
    min_passed: 2,
}];

const BENCH_CLI_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["rejects"],
    min_passed: 2,
}];

const BENCH_MATRIX_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["matrix_"],
    min_passed: 3,
}];

const GLYIP_DEP_PATH_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &[
        "detect_dependency_cycle",
        "download_crate_without_registry_fails",
    ],
    min_passed: 2,
}];

const GLYIP_DEP_GIT_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &[
        "conflict_error_names_both_requesters",
        "semver_conflict_between_dependents_is_detected",
    ],
    min_passed: 2,
}];

const GLYIP_DEP_SEMVER_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["resolve_unknown_crate_is_not_found"],
    min_passed: 1,
}];

const GLYIP_LOCKFILE_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &[
        "validate_lockfile_detects_missing_and_mismatched",
        "lockfile_conflict_display",
    ],
    min_passed: 2,
}];

const GLYIP_MANIFEST_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &[
        "parse_invalid_toml",
        "config_parse_error_display",
        "config_validation_error_display",
    ],
    min_passed: 2,
}];

const GLYIP_BUILD_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["build_fails_without_config", "build_failed_display"],
    min_passed: 2,
}];

const GLYIP_NEW_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["new_rejects_existing_directory"],
    min_passed: 1,
}];

const GLYIP_REGISTRY_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["crate_index_load_handles_invalid_json"],
    min_passed: 1,
}];

const CLI_DEBUG_INFO_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("cli_flag_companions"),
    filters: &[
        "debug_info_malformed_program_compile_fail",
        "debug_info_flag_rejects_value",
    ],
    min_passed: 2,
}];

const CLI_OPT_LEVEL_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("cli_flag_companions"),
    filters: &["opt_level_obj_compile_pass"],
    min_passed: 1,
}];

const CLI_OPT_LEVEL_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("cli_flag_companions"),
    filters: &[
        "opt_level_malformed_program_compile_fail",
        "opt_level_invalid_value_rejected",
    ],
    min_passed: 2,
}];

const TEST_COMPILE_PASS_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: None,
    filters: &["compile_pass_strategy_rejects_error_diagnostics"],
    min_passed: 1,
}];

const TEST_PROP_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: None,
    filters: &[
        "test_check_ty_property_failure",
        "test_unification_different_types_fail",
    ],
    min_passed: 2,
}];

const TEST_SNAPSHOT_COMPILE_PASS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-frontend",
    test_target: None,
    filters: &["test_where_clause_"],
    min_passed: 4,
}];

const TEST_SNAPSHOT_COMPILE_FAIL_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: None,
    filters: &["ui_unreadable_expected_snapshot_is_a_typed_failure"],
    min_passed: 1,
}];

const BENCH_ALLOC_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["failed_allocation_is_not_counted"],
    min_passed: 1,
}];

const GLYIP_RUN_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["run_requires_project"],
    min_passed: 1,
}];

const GLYIP_TEST_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["test_requires_project"],
    min_passed: 1,
}];

/// GAM run-pass evidence for `glyip test`: the discovered test bodies run
/// through the in-process MIR interpreter and report pass/fail.
const GLYIP_TEST_RUN_PASS_GAM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["test_cmd_test_executes_tests"],
    min_passed: 1,
}];

/// LLVM run-pass evidence for `glyip test --compiled`: the test file is
/// compiled through the LLVM backend, linked into a native executable, and
/// run as an isolated subprocess.
const GLYIP_TEST_RUN_PASS_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["compile_and_run_compiled_runs_real_binary"],
    min_passed: 1,
}];

/// GAM run-pass evidence for the CLI tooling flags: each test runs a real
/// program through `--emit=run` (the in-process interpreter) and asserts
/// the program's exit code.
const CLI_TOOLING_RUN_PASS_GAM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("tooling_run_pass"),
    filters: &[
        "emit_run_mode_executes_program",
        "backend_interp_run_executes_program",
        "opt_level_run_executes_program",
        "debug_info_run_executes_program",
        "target_run_executes_program",
    ],
    min_passed: 5,
}];

/// LLVM run-pass evidence for the CLI tooling flags: each test compiles
/// with `--emit=exec --backend=llvm`, executes the produced native binary
/// and asserts the same exit code.
const CLI_TOOLING_RUN_PASS_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("tooling_run_pass"),
    filters: &[
        "emit_exec_mode_links_and_runs_native_program",
        "backend_llvm_exec_runs_native_program",
        "opt_level_exec_runs_native_program",
        "debug_info_exec_runs_native_program",
        "target_exec_runs_native_program",
    ],
    min_passed: 5,
}];

/// LLVM run-pass evidence for `glyip build`: the default backend compiles
/// and links a native executable, which the test then executes.
const GLYIP_BUILD_RUN_PASS_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["build_produces_runnable_native_binary"],
    min_passed: 1,
}];

/// LLVM run-pass evidence for `glyip new`: the generated template project
/// builds through the real LLVM backend and its binary runs.
const GLYIP_NEW_RUN_PASS_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["new_template_builds_and_runs_natively"],
    min_passed: 1,
}];

/// LLVM run-pass evidence for `glyip run`: the default backend builds the
/// project natively and executes the produced binary.
const GLYIP_RUN_RUN_PASS_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["run_with_project"],
    min_passed: 1,
}];

/// LLVM run-pass evidence for the dependency/manifest surface: a project
/// declaring a path dependency (with a semver constraint) resolves it into
/// `Glyip.lock`, builds natively and executes the produced binary.
const GLYIP_DEPS_RUN_PASS_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &[
        "path_dependency_project_builds_and_runs_natively",
        "semver_constrained_path_dependency_resolves_and_runs",
    ],
    min_passed: 2,
}];

/// LLVM run-pass evidence for the run-fail fixture mode: every run-fail
/// fixture compiles through the real LLVM backend, links natively, runs
/// and exits with its declared non-zero code.
const TEST_RUN_FAIL_RUN_PASS_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: Some("run_fail_corpus"),
    filters: &[],
    min_passed: 1,
}];

const BC_EMIT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bytecode-vm",
    test_target: None,
    filters: &[
        "image_round_trips_hand_assembled_module",
        "encode_is_deterministic",
        "decode_rejects_bad_magic",
        "golden_pinned_listing",
    ],
    min_passed: 4,
}];

const BC_VM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bytecode-vm",
    test_target: None,
    filters: &[
        "run_arithmetic_expression",
        "decoded_module_executes_cross_function_calls",
        "decoded_blockless_pair_executes_call_across_functions",
    ],
    min_passed: 3,
}];

/// Whole-target corpus invocations (no filters): the target's own test
/// functions drive the corpus internally.
const TEST_PROP_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: Some("metamorphic"),
    filters: &[],
    min_passed: 2,
}];

const TEST_SNAPSHOT_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: Some("ui_corpus"),
    filters: &[],
    min_passed: 1,
}];

const TEST_NO_ICE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: Some("no_ice_corpus"),
    filters: &[],
    min_passed: 1,
}];

const TEST_RUN_FAIL_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: Some("run_fail_corpus"),
    filters: &[],
    min_passed: 1,
}];

// TOOL-TEST-MOCKS: the phase doubles live in `glyim-test`'s library tests.
// compile-pass runs the phase/mock doubles over valid inputs; compile-fail
// runs the panic-contract tests that prove a double never fabricates an
// unregistered answer; run-pass compiles a program through `MockCodegen`
// and executes the produced MIR in the interpreter (gam).
const TEST_MOCKS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: None,
    filters: &[
        "tests::mock_tests::",
        "tests::phase_tests::",
        "mock::lower_ctx::tests::",
        "mock::solver::tests::",
    ],
    min_passed: 25,
}];

const TEST_MOCKS_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: None,
    filters: &[
        "panics_when_unregistered",
        "test_mock_solver_default_ambiguous",
    ],
    min_passed: 3,
}];

const TEST_MOCKS_RUN_PASS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: None,
    filters: &["test_mock_codegen_pipeline_runs_program_via_interpreter"],
    min_passed: 1,
}];

// TOOL-METRICS-RATCHET: the M0.6 lexical metrics ratchet in
// `tools/glyim-metrics`. compile-pass runs the acceptance half of the
// `Ratchet` contract plus the scan gold tests; compile-fail runs the
// regression-detection half; run-pass drives the real binary end to end
// through `tests/ratchet_cli.rs`.
const METRICS_RATCHET_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-metrics",
    test_target: None,
    filters: &[
        "ratchet_accepts_improvements_and_equal_values",
        "ratchet_allows_workspace_members_to_grow_or_shrink",
        "scan_tree_measures_a_synthetic_workspace",
        "metrics_json_round_trips",
    ],
    min_passed: 4,
}];

const METRICS_RATCHET_NEG_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-metrics",
    test_target: None,
    filters: &[
        "ratchet_flags_lower_is_better_regression",
        "ratchet_flags_higher_is_better_regression",
        "ratchet_flags_every_new_lower_is_better_metric",
        "from_json_rejects_the_old_seven_key_shape",
    ],
    min_passed: 4,
}];

const METRICS_RATCHET_CLI_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-metrics",
    test_target: Some("ratchet_cli"),
    filters: &["cli_"],
    min_passed: 5,
}];

// -- L1/L2 companions for features stuck at L0 on a single rung --------------
//
// The ladder is prefix-strict (`ledger/policy.toml`: L1 = compile-pass,
// L2 = compile-pass + compile-fail, L3 = run-pass/gam, L4 = run-pass/llvm),
// so a lone run-pass or compile-fail record earns no level. The scenarios
// below add the missing honest companions:
//
// * `bc-vm-compile-pass` runs the image encode/decode round-trip tests in
//   `image.rs` — they assert a valid image is *accepted* (`decode_module`
//   succeeds) without executing it. `bc-vm-compile-fail` runs the
//   `decode_rejects_*` tests — malformed images must be rejected.
//   (`bc-vm` proper stays run-pass: it executes decoded modules.)
// * `cli-lto-cgu-compile-pass` / `cli-opt-bisect-compile-pass` run the
//   `--emit=obj` tests in `cli_flag_companions.rs`: the flag is threaded
//   through a plain compile (object written, never run) — the conservative
//   analogue of what they assert. Their compile-*fail* companions are
//   malformed programs rejected under the same flags, plus, for LTO, the
//   pre-existing `test_lto_invalid_value_rejected` (an invalid `--lto`
//   value is rejected by flag validation — documented here because it is a
//   CLI-argument rejection, not a program rejection; it is the closest
//   honest analogue for the `--lto` flag itself).
//   `test_lto_thin_is_no_longer_a_tracked_gap` is deliberately *not* reused
//   as compile-pass evidence: it accepts success *or* a named failure, so
//   it asserts neither.
// * `cli-diag-json-compile-pass` runs the new valid-program test in
//   `diag_json.rs` (exit 0 under `--error-format=json`).
// * `test-no-ice-compile-pass` runs the whole `compile_pass_corpus` target:
//   the valid corpus completing proves the compiler does not ICE on valid
//   programs (the no-ice property over the positive corpus), complementing
//   `test-no-ice`'s compile-fail-mode evidence over hostile inputs.
//
// Deliberately *no* companions for `TOOL-TEST-RUN-FAIL` or
// `TOOL-TEST-SNAPSHOT`: the policy now gives them feature-scoped rungs
// (a `run-fail` rung at L1+L2 for `TOOL-TEST-RUN-FAIL`, a `ui` rung at L1
// for `TOOL-TEST-SNAPSHOT` — see `ledger/policy.toml`), so their existing
// records climb to L2 and L1 respectively. Tagging compile-pass/
// compile-fail corpus runs with those features would still claim evidence
// from tests that never exercise the run-fail or snapshot modes, and the
// scoped rungs are scoped precisely so no other feature can climb on
// run-fail/ui records tagged with it.

const BC_VM_COMPILE_PASS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bytecode-vm",
    test_target: None,
    filters: &[
        "image_round_trips_hand_assembled_module",
        "image_round_trips_blockless_functions",
        "encode_is_deterministic",
        "image_header_is_self_describing",
    ],
    min_passed: 4,
}];

const BC_VM_COMPILE_FAIL_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bytecode-vm",
    test_target: None,
    filters: &[
        "decode_rejects_bad_magic",
        "decode_rejects_unsupported_version",
        "decode_rejects_truncated_header",
        "decode_rejects_truncated_function_payload",
        "decode_rejects_entry_out_of_range",
        "decode_rejects_block_offset_out_of_range",
        "decode_rejects_trailing_bytes",
    ],
    min_passed: 7,
}];

const CLI_LTO_CGU_COMPILE_PASS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("cli_flag_companions"),
    filters: &["lto_fat_obj_compile_pass", "codegen_units_obj_compile_pass"],
    min_passed: 2,
}];

const CLI_LTO_CGU_COMPILE_FAIL_INVOCATIONS: &[CargoInvocation] = &[
    CargoInvocation {
        package: "glyim-cli",
        test_target: None,
        filters: &["test_lto_invalid_value_rejected"],
        min_passed: 1,
    },
    CargoInvocation {
        package: "glyim-cli",
        test_target: Some("cli_flag_companions"),
        filters: &["codegen_units_malformed_program_compile_fail"],
        min_passed: 1,
    },
];

const CLI_OPT_BISECT_COMPILE_PASS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("cli_flag_companions"),
    filters: &["opt_bisect_obj_compile_pass"],
    min_passed: 1,
}];

const CLI_OPT_BISECT_COMPILE_FAIL_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("cli_flag_companions"),
    filters: &["opt_bisect_malformed_program_compile_fail"],
    min_passed: 1,
}];

const CLI_DIAG_JSON_COMPILE_PASS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: Some("diag_json"),
    filters: &["error_format_json_valid_program_exits_zero"],
    min_passed: 1,
}];

const TEST_NO_ICE_COMPILE_PASS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: Some("compile_pass_corpus"),
    filters: &[],
    min_passed: 1,
}];

const OPT_DCE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-opt",
    test_target: None,
    filters: &["dce"],
    min_passed: 15,
}];

const OPT_CFG_SIMPLIFY_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-opt",
    test_target: None,
    filters: &["cfg_simplify"],
    min_passed: 10,
}];

const OPT_DROP_ELAB_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-opt",
    test_target: None,
    filters: &["drop_elaboration"],
    min_passed: 5,
}];

const OPT_SLICE_DEGUGAR_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-opt",
    test_target: None,
    filters: &["slice_desugar"],
    min_passed: 4,
}];

const OPT_UNREACHABLE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-opt",
    test_target: None,
    filters: &["unreachable"],
    min_passed: 6,
}];

const BCK_TWO_PHASE_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-borrowck",
    test_target: None,
    filters: &["two_phase"],
    min_passed: 25,
}];

const SOLVE_OCCURS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-solve",
    test_target: None,
    filters: &["occurs"],
    min_passed: 8,
}];

const SOLVE_HRTB_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-solve",
    test_target: None,
    filters: &["hrtb"],
    min_passed: 25,
}];

const FRONT_CST_ROUNDTRIP_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-frontend",
    test_target: None,
    filters: &["roundtrip"],
    min_passed: 1,
}];

const FRONT_HIR_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-hir",
    test_target: None,
    filters: &[],
    min_passed: 100,
}];

/// The cdylib loader round trip: compile the `pm_doubler` fixture with the
/// host `rustc`, load the produced shared library, and expand through it.
const PROC_MACRO_LOADER_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-proc-macro",
    test_target: None,
    filters: &["load_cdylib_round_trip_compiles_and_expands"],
    min_passed: 1,
}];

/// In-memory registry expansion: identity expansion, the unknown-macro
/// `None`, and registry merging.
const PROC_MACRO_EXPANSION_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-proc-macro",
    test_target: None,
    filters: &[
        "registry_expands_identity_roundtrip",
        "registry_unknown_macro_returns_none",
        "registry_merge_combines_macros",
    ],
    min_passed: 3,
}];

/// The C-ABI token-stream round trip: alloc, push, read back, free.
const PROC_MACRO_ABI_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-proc-macro",
    test_target: None,
    filters: &["abi_alloc_push_free_roundtrip"],
    min_passed: 1,
}];

/// L3 run-pass ABI evidence: the `dlopen` round trip compiles the `pm_doubler`
/// fixture with the host `rustc`, loads the cdylib, and expands its `reverse`
/// macro through the C-ABI token stream (no LLVM compiler backend involved).
const PROC_MACRO_ABI_RUN_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-proc-macro",
    test_target: None,
    filters: &["load_cdylib_round_trip_compiles_and_expands"],
    min_passed: 1,
}];

/// L3 run-pass loader evidence: the same `load_cdylib` round trip asserts the
/// loaded dylib's registry contains the registered macro and expands it.
const PROC_MACRO_LOADER_RUN_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-proc-macro",
    test_target: None,
    filters: &["load_cdylib_round_trip_compiles_and_expands"],
    min_passed: 1,
}];

/// L3 run-pass evidence for proc-macro invocation from user code: the
/// expanded program is executed on the MIR interpreter (GAM) to the
/// macro-supplied exit code.
const PROC_MACRO_DECL_RUN_GAM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: None,
    filters: &["test_pipeline_runs_proc_macro_and_interprets_expanded_program"],
    min_passed: 1,
}];

/// L4 run-pass evidence: the glyim compiler emits a proc-macro cdylib through
/// the LLVM backend, `load_cdylib` dlopens it and expands `mk`, and a user
/// program compiles with `--proc-macro-deps`.
const PROC_MACRO_LLVM_RUN_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: None,
    filters: &["test_glyim_emitted_proc_macro_cdylib_loads_and_expands"],
    min_passed: 1,
}];

/// L3 run-pass: `--backend interp --emit=run` executes a program through the
/// in-process MIR interpreter and surfaces its exit code.
const CLI_BACKEND_RUN_PASS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-cli",
    test_target: None,
    filters: &["test_backend_interp_with_run_mode_executes"],
    min_passed: 1,
}];

/// L3 run-pass: a `--opt-level 2 --emit=run` program executes on the MIR
/// interpreter to the same exit code as the unbisected run (the test sets
/// opt level 2 and compares).
const TEST_COMPILE_PASS_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: Some("compile_pass_corpus"),
    filters: &[],
    min_passed: 1,
}];

/// L3 run-pass: the harness executor drives a compile-fail fixture through the
/// expected-rejection path and reports the mismatch outcome.
const TEST_COMPILE_FAIL_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: None,
    filters: &["witness_without_known_gap_reports_plain_mismatch"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for `glyip`'s git dependency surface: a
/// real local git repository is fetched by the production `GitCommandFetcher`,
/// resolved into `Glyip.lock`, and the project builds through the default
/// LLVM backend and runs natively.
const GLYIP_DEP_GIT_RUN_PASS_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["git_dependency_project_builds_and_runs_natively"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for `glyip`'s registry client: a loopback
/// HTTP registry serves the index metadata and `.crate` archive, the client
/// resolves the dependency and downloads it, and the project builds through
/// the default LLVM backend and runs natively.
const GLYIP_REGISTRY_RUN_PASS_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyip",
    test_target: None,
    filters: &["registry_dependency_project_builds_and_runs_natively"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for the `glyim-bench` corpus generator: a
/// generated program compiles through the real LLVM backend and its native
/// exit status matches the generator's reference exit.
const BENCH_CORPUS_GEN_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["tests::native_llvm::corpus_generated_program_runs_natively"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for `glyim-bench run`: the iterated runner
/// samples a native LLVM-built executable.
const BENCH_RUN_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["tests::native_llvm::bench_run_samples_native_llvm_binary"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for the `CoV` stability gate: the gate is
/// driven over samples of a native LLVM-built executable.
const BENCH_STABILITY_GATE_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["tests::native_llvm::stability_gate_agrees_with_native_run_samples"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for the counting allocator: the allocator
/// observes the allocations of a real LLVM compile on the way to producing
/// the native executable the test then runs.
const BENCH_COUNTING_ALLOC_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-bench",
    test_target: None,
    filters: &["tests::native_llvm::counting_allocator_counts_the_native_llvm_build"],
    min_passed: 1,
}];

const TEST_TOOLING_NATIVE_LLVM_TARGET: Option<&str> = Some("native_llvm_tooling");

/// Native LLVM run-pass evidence for the compile-pass fixture mode.
const TEST_COMPILE_PASS_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: TEST_TOOLING_NATIVE_LLVM_TARGET,
    filters: &["compile_pass_mode_compiles_natively"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for the compile-fail fixture mode.
const TEST_COMPILE_FAIL_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: TEST_TOOLING_NATIVE_LLVM_TARGET,
    filters: &["compile_fail_mode_rejects_invalid_program_natively"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for the UI fixture mode.
const TEST_UI_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: TEST_TOOLING_NATIVE_LLVM_TARGET,
    filters: &["ui_mode_matches_snapshot_natively"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for the snapshot dump mode: the snapshot is
/// taken from a program compiled natively through the real LLVM backend.
const TEST_SNAPSHOT_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: TEST_TOOLING_NATIVE_LLVM_TARGET,
    filters: &["snapshot_mode_dumps_native_compiled_mir"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for the phase mocking utilities: the mock
/// codegen seam records the pipeline's call and a native LLVM execution
/// verifies the same program.
const TEST_MOCKS_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: TEST_TOOLING_NATIVE_LLVM_TARGET,
    filters: &["mocks_drive_the_phase_pipeline_alongside_native_llvm"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for property-based type generation: a
/// property-generated program runs natively with its expected exit.
const TEST_PROP_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: TEST_TOOLING_NATIVE_LLVM_TARGET,
    filters: &["property_generated_program_runs_natively"],
    min_passed: 1,
}];

/// Native LLVM run-pass evidence for the no-ICE corpus: hostile inputs are
/// fed through the real LLVM pipeline without a panic.
const TEST_NO_ICE_NATIVE_LLVM_INVOCATIONS: &[CargoInvocation] = &[CargoInvocation {
    package: "glyim-test",
    test_target: TEST_TOOLING_NATIVE_LLVM_TARGET,
    filters: &["no_ice_hostile_inputs_survive_the_native_llvm_pipeline"],
    min_passed: 1,
}];

/// The committed scenario catalogue (descriptor order = record order).
static SCENARIOS: [Scenario; 264] = [
    Scenario {
        name: "gaps-compile-pass",
        kind: ScenarioKind::GapsCheckPass,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-GAPS"],
        primary: "ledger/gaps/known/0001-scenario.toml",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: None,
    },
    Scenario {
        name: "gaps-compile-fail",
        kind: ScenarioKind::GapsCheckFail(ledger_schema::CODE_UNKNOWN_AFFECTS),
        mode: "compile-fail",
        features: &["TOOL-LEDGER-GAPS"],
        primary: "ledger/gaps/known/0001-scenario.toml",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: None,
    },
    Scenario {
        name: "gaps-run-pass",
        kind: ScenarioKind::GapsLifecycle,
        mode: "run-pass",
        features: &["TOOL-LEDGER-GAPS"],
        primary: "ledger/features/tooling/ledger.toml",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: None,
    },
    Scenario {
        name: "registry-compile-pass",
        kind: ScenarioKind::RegistryCheckPass,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-REGISTRY"],
        primary: "ledger/features/tooling/ledger.toml",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: None,
    },
    Scenario {
        name: "registry-compile-fail",
        kind: ScenarioKind::RegistryCheckFail(ledger_schema::CODE_INVENTORY_UNMAPPED),
        mode: "compile-fail",
        features: &["TOOL-LEDGER-REGISTRY"],
        primary: "ledger/features/tooling/ledger.toml",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: None,
    },
    Scenario {
        name: "registry-run-pass",
        kind: ScenarioKind::RegistryRunPass,
        mode: "run-pass",
        features: &["TOOL-LEDGER-REGISTRY"],
        primary: "ledger/features/tooling/ledger.toml",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: None,
    },
    Scenario {
        name: "cli-emit-flags",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-CLI-EMIT-FLAGS"],
        primary: "crates/glyim-cli/tests/emit_modes.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_EMIT_INVOCATIONS),
    },
    Scenario {
        name: "cli-backend-flag",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-CLI-BACKEND-FLAG"],
        primary: "crates/glyim-cli/src/tests/cli_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_BACKEND_INVOCATIONS),
    },
    Scenario {
        name: "cli-lto-cgu",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-CLI-LTO", "TOOL-CLI-CGU"],
        primary: "crates/glyim-cli/tests/thin_lto_e2e.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_LTO_CGU_INVOCATIONS),
    },
    Scenario {
        name: "cli-debug-info",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-CLI-DEBUG-INFO"],
        primary: "crates/glyim-cli/src/tests/cli_tests.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_DEBUG_INFO_INVOCATIONS),
    },
    Scenario {
        name: "cli-opt-bisect",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-CLI-OPT-BISECT"],
        primary: "crates/glyim-cli/src/tests/cli_tests.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_OPT_BISECT_INVOCATIONS),
    },
    Scenario {
        name: "cli-diag-json",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-CLI-DIAG-JSON"],
        primary: "crates/glyim-cli/tests/diag_json.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_DIAG_JSON_INVOCATIONS),
    },
    Scenario {
        name: "lsp-code-actions",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-CODE-ACTIONS"],
        primary: "crates/glyim-lsp/src/code_action.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_CODE_ACTIONS_INVOCATIONS),
    },
    Scenario {
        name: "lsp-call-hierarchy",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-CALL-HIERARCHY"],
        primary: "crates/glyim-lsp/src/call_hierarchy.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_CALL_HIERARCHY_INVOCATIONS),
    },
    Scenario {
        name: "lsp-document-color",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-COLOR"],
        primary: "crates/glyim-lsp/src/document_color.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DOCUMENT_COLOR_INVOCATIONS),
    },
    Scenario {
        name: "lsp-code-lens",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-CODE-LENS"],
        primary: "crates/glyim-lsp/src/code_lens.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_CODE_LENS_INVOCATIONS),
    },
    Scenario {
        name: "lsp-document-link",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-DOC-LINK"],
        primary: "crates/glyim-lsp/src/document_link.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DOCUMENT_LINK_INVOCATIONS),
    },
    Scenario {
        name: "lsp-document-highlight",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-HIGHLIGHT"],
        primary: "crates/glyim-lsp/src/document_highlight.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DOCUMENT_HIGHLIGHT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-implementation",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-IMPLEMENTATION"],
        primary: "crates/glyim-lsp/src/implementation.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_IMPLEMENTATION_INVOCATIONS),
    },
    Scenario {
        name: "lsp-moniker",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-MONIKER"],
        primary: "crates/glyim-lsp/src/moniker.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_MONIKER_INVOCATIONS),
    },
    Scenario {
        name: "lsp-on-type-format",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-ON-TYPE-FORMAT"],
        primary: "crates/glyim-lsp/src/on_type_formatting.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_ON_TYPE_FORMAT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-range-format",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-RANGE-FORMAT"],
        primary: "crates/glyim-lsp/src/range_formatting.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_RANGE_FORMAT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-semantic-tokens",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-SEMANTIC-TOKENS"],
        primary: "crates/glyim-lsp/src/semantic_tokens.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SEMANTIC_TOKENS_INVOCATIONS),
    },
    Scenario {
        name: "lsp-signature-help",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-SIGNATURE-HELP"],
        primary: "crates/glyim-lsp/src/signature_help.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SIGNATURE_HELP_INVOCATIONS),
    },
    Scenario {
        name: "lsp-type-hierarchy",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-TYPE-HIERARCHY"],
        primary: "crates/glyim-lsp/src/type_hierarchy.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_TYPE_HIERARCHY_INVOCATIONS),
    },
    Scenario {
        name: "lsp-watched-files",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-WATCHED-FILES"],
        primary: "crates/glyim-lsp/src/watched_files.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WATCHED_FILES_INVOCATIONS),
    },
    Scenario {
        name: "lsp-will-save",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-WILL-SAVE"],
        primary: "crates/glyim-lsp/src/will_save.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WILL_SAVE_INVOCATIONS),
    },
    Scenario {
        name: "lsp-file-rename",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-FILE-RENAME"],
        primary: "crates/glyim-lsp/src/file_rename.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FILE_RENAME_INVOCATIONS),
    },
    Scenario {
        name: "lsp-pull-diag",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-PULL-DIAG"],
        primary: "crates/glyim-lsp/src/pull_diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_PULL_DIAG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-inline-value",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-INLINE-VALUE"],
        primary: "crates/glyim-lsp/src/inline_value.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_INLINE_VALUE_INVOCATIONS),
    },
    Scenario {
        name: "lsp-conformance",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &[
            "TOOL-LSP-CALL-HIERARCHY",
            "TOOL-LSP-CODE-LENS",
            "TOOL-LSP-COLOR",
            "TOOL-LSP-DECLARATION",
            "TOOL-LSP-DOC-LINK",
            "TOOL-LSP-EXEC-CMD",
            "TOOL-LSP-FILE-CREATE-DELETE",
            "TOOL-LSP-FILE-RENAME",
            "TOOL-LSP-HIGHLIGHT",
            "TOOL-LSP-IMPLEMENTATION",
            "TOOL-LSP-INLAY-HINT",
            "TOOL-LSP-INLINE-VALUE",
            "TOOL-LSP-LINKED-EDIT",
            "TOOL-LSP-MONIKER",
            "TOOL-LSP-ON-TYPE-FORMAT",
            "TOOL-LSP-RENAME",
            "TOOL-LSP-PULL-DIAG",
            "TOOL-LSP-RANGE-FORMAT",
            "TOOL-LSP-SELECTION",
            "TOOL-LSP-SEMANTIC-TOKENS",
            "TOOL-LSP-SIGNATURE-HELP",
            "TOOL-LSP-GOTO-TYPE-DEF",
            "TOOL-LSP-TYPE-HIERARCHY",
            "TOOL-LSP-WATCHED-FILES",
            "TOOL-LSP-WILL-SAVE",
            "TOOL-LSP-WORKSPACE-DIAG",
            "TOOL-LSP-WORKSPACE-FOLDERS",
            "TOOL-LSP-SYMBOLS",
        ],
        primary: "crates/glyim-lsp/src/tests/conformance.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_CONFORMANCE_INVOCATIONS),
    },
    Scenario {
        name: "lsp-end-to-end",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &[
            "TOOL-LSP-HOVER",
            "TOOL-LSP-GOTO-DEF",
            "TOOL-LSP-COMPLETION",
            "TOOL-LSP-SYMBOLS",
            "TOOL-LSP-FOLDING",
            "TOOL-LSP-FORMAT",
            "TOOL-LSP-REFERENCES",
            "TOOL-LSP-CODE-ACTIONS",
            "TOOL-LSP-CALL-HIERARCHY",
            "TOOL-LSP-CODE-LENS",
            "TOOL-LSP-COLOR",
            "TOOL-LSP-DECLARATION",
            "TOOL-LSP-DOC-LINK",
            "TOOL-LSP-EXEC-CMD",
            "TOOL-LSP-FILE-CREATE-DELETE",
            "TOOL-LSP-FILE-RENAME",
            "TOOL-LSP-GOTO-TYPE-DEF",
            "TOOL-LSP-HIGHLIGHT",
            "TOOL-LSP-IMPLEMENTATION",
            "TOOL-LSP-INLAY-HINT",
            "TOOL-LSP-INLINE-VALUE",
            "TOOL-LSP-LINKED-EDIT",
            "TOOL-LSP-MONIKER",
            "TOOL-LSP-ON-TYPE-FORMAT",
            "TOOL-LSP-PULL-DIAG",
            "TOOL-LSP-RANGE-FORMAT",
            "TOOL-LSP-RENAME",
            "TOOL-LSP-SELECTION",
            "TOOL-LSP-SEMANTIC-TOKENS",
            "TOOL-LSP-SIGNATURE-HELP",
            "TOOL-LSP-TYPE-HIERARCHY",
            "TOOL-LSP-WATCHED-FILES",
            "TOOL-LSP-WILL-SAVE",
            "TOOL-LSP-WORKSPACE-DIAG",
            "TOOL-LSP-WORKSPACE-FOLDERS",
        ],
        primary: "crates/glyim-lsp/src/tests/end_to_end_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_END_TO_END_INVOCATIONS),
    },
    Scenario {
        name: "lsp-call-hierarchy-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-CALL-HIERARCHY"],
        primary: "crates/glyim-lsp/src/call_hierarchy.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_CALL_HIERARCHY_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-code-lens-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-CODE-LENS"],
        primary: "crates/glyim-lsp/src/code_lens.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_CODE_LENS_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-document-color-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-COLOR"],
        primary: "crates/glyim-lsp/src/document_color.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DOCUMENT_COLOR_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-document-highlight-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-HIGHLIGHT"],
        primary: "crates/glyim-lsp/src/document_highlight.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DOCUMENT_HIGHLIGHT_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-document-link-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-DOC-LINK"],
        primary: "crates/glyim-lsp/src/document_link.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DOCUMENT_LINK_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-implementation-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-IMPLEMENTATION"],
        primary: "crates/glyim-lsp/src/implementation.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_IMPLEMENTATION_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-moniker-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-MONIKER"],
        primary: "crates/glyim-lsp/src/moniker.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_MONIKER_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-on-type-format-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-ON-TYPE-FORMAT"],
        primary: "crates/glyim-lsp/src/on_type_formatting.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_ON_TYPE_FORMAT_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-pull-diag-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-PULL-DIAG"],
        primary: "crates/glyim-lsp/src/pull_diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_PULL_DIAG_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-range-format-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-RANGE-FORMAT"],
        primary: "crates/glyim-lsp/src/range_formatting.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_RANGE_FORMAT_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-semantic-tokens-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-SEMANTIC-TOKENS"],
        primary: "crates/glyim-lsp/src/semantic_tokens.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SEMANTIC_TOKENS_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-signature-help-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-SIGNATURE-HELP"],
        primary: "crates/glyim-lsp/src/signature_help.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SIGNATURE_HELP_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-type-hierarchy-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-TYPE-HIERARCHY"],
        primary: "crates/glyim-lsp/src/type_hierarchy.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_TYPE_HIERARCHY_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-watched-files-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-WATCHED-FILES"],
        primary: "crates/glyim-lsp/src/watched_files.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WATCHED_FILES_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-will-save-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-WILL-SAVE"],
        primary: "crates/glyim-lsp/src/will_save.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WILL_SAVE_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-file-rename-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-FILE-RENAME"],
        primary: "crates/glyim-lsp/src/file_rename.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FILE_RENAME_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-inline-value-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-INLINE-VALUE"],
        primary: "crates/glyim-lsp/src/inline_value.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_INLINE_VALUE_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-completion",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-COMPLETION"],
        primary: "crates/glyim-lsp/src/completion.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_COMPLETION_INVOCATIONS),
    },
    Scenario {
        name: "lsp-completion-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-COMPLETION"],
        primary: "crates/glyim-lsp/src/completion.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_COMPLETION_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-declaration",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-DECLARATION"],
        primary: "crates/glyim-lsp/src/goto_declaration.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DECLARATION_INVOCATIONS),
    },
    Scenario {
        name: "lsp-declaration-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-DECLARATION"],
        primary: "crates/glyim-lsp/src/goto_declaration.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DECLARATION_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-diag",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-DIAG"],
        primary: "crates/glyim-lsp/src/diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DIAG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-exec-cmd",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-EXEC-CMD"],
        primary: "crates/glyim-lsp/src/execute_command.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_EXEC_CMD_INVOCATIONS),
    },
    Scenario {
        name: "lsp-exec-cmd-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-EXEC-CMD"],
        primary: "crates/glyim-lsp/src/execute_command.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_EXEC_CMD_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-file-create-delete",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-FILE-CREATE-DELETE"],
        primary: "crates/glyim-lsp/src/file_operations.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FILE_CREATE_DELETE_INVOCATIONS),
    },
    Scenario {
        name: "lsp-file-create-delete-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-FILE-CREATE-DELETE"],
        primary: "crates/glyim-lsp/src/file_operations.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FILE_CREATE_DELETE_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-folding",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-FOLDING"],
        primary: "crates/glyim-lsp/src/folding.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FOLDING_INVOCATIONS),
    },
    Scenario {
        name: "lsp-format",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-FORMAT"],
        primary: "crates/glyim-lsp/src/formatting.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FORMAT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-goto-def",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-GOTO-DEF"],
        primary: "crates/glyim-lsp/src/goto_definition.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_GOTO_DEF_INVOCATIONS),
    },
    Scenario {
        name: "lsp-goto-type-def",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-GOTO-TYPE-DEF"],
        primary: "crates/glyim-lsp/src/type_definition.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_GOTO_TYPE_DEF_INVOCATIONS),
    },
    Scenario {
        name: "lsp-goto-type-def-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-GOTO-TYPE-DEF"],
        primary: "crates/glyim-lsp/src/type_definition.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_GOTO_TYPE_DEF_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-hover",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-HOVER"],
        primary: "crates/glyim-lsp/src/hover.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_HOVER_INVOCATIONS),
    },
    Scenario {
        name: "lsp-inlay-hint",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-INLAY-HINT"],
        primary: "crates/glyim-lsp/src/inlay_hint.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_INLAY_HINT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-inlay-hint-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-INLAY-HINT"],
        primary: "crates/glyim-lsp/src/inlay_hint.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_INLAY_HINT_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-linked-edit",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-LINKED-EDIT"],
        primary: "crates/glyim-lsp/src/linked_editing.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_LINKED_EDIT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-linked-edit-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-LINKED-EDIT"],
        primary: "crates/glyim-lsp/src/linked_editing.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_LINKED_EDIT_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-log-file",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-LOG-FILE"],
        primary: "crates/glyim-lsp/src/server_log.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_LOG_FILE_INVOCATIONS),
    },
    Scenario {
        name: "lsp-log-file-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-LOG-FILE"],
        primary: "crates/glyim-lsp/src/server_log.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_LOG_FILE_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-references",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-REFERENCES"],
        primary: "crates/glyim-lsp/src/reference_graph.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_REFERENCES_INVOCATIONS),
    },
    Scenario {
        name: "lsp-related-diag",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-RELATED-DIAG"],
        primary: "crates/glyim-lsp/src/pull_diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_RELATED_DIAG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-related-diag-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-RELATED-DIAG"],
        primary: "crates/glyim-lsp/src/pull_diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_RELATED_DIAG_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-rename",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-RENAME"],
        primary: "crates/glyim-lsp/src/rename.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_RENAME_INVOCATIONS),
    },
    Scenario {
        name: "lsp-rename-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-RENAME"],
        primary: "crates/glyim-lsp/src/rename.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_RENAME_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-selection",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-SELECTION"],
        primary: "crates/glyim-lsp/src/selection_range.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SELECTION_INVOCATIONS),
    },
    Scenario {
        name: "lsp-selection-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-SELECTION"],
        primary: "crates/glyim-lsp/src/selection_range.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SELECTION_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-symbols",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-SYMBOLS"],
        primary: "crates/glyim-lsp/src/navigation.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SYMBOLS_INVOCATIONS),
    },
    Scenario {
        name: "lsp-symbols-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-SYMBOLS"],
        primary: "crates/glyim-lsp/src/navigation.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SYMBOLS_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-workspace-diag",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-WORKSPACE-DIAG"],
        primary: "crates/glyim-lsp/src/workspace_diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WORKSPACE_DIAG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-workspace-diag-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-WORKSPACE-DIAG"],
        primary: "crates/glyim-lsp/src/workspace_diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WORKSPACE_DIAG_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-workspace-folders",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LSP-WORKSPACE-FOLDERS"],
        primary: "crates/glyim-lsp/src/session_folders.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WORKSPACE_FOLDERS_INVOCATIONS),
    },
    Scenario {
        name: "lsp-workspace-folders-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-WORKSPACE-FOLDERS"],
        primary: "crates/glyim-lsp/src/session_folders.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WORKSPACE_FOLDERS_NEG_INVOCATIONS),
    },
    Scenario {
        name: "ledger-check",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-CHECK"],
        primary: "tools/glyim-ledger/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_CHECK_INVOCATIONS),
    },
    Scenario {
        name: "ledger-check-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LEDGER-CHECK"],
        primary: "tools/glyim-ledger/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_CHECK_NEG_INVOCATIONS),
    },
    Scenario {
        name: "ledger-schema",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-SCHEMA"],
        primary: "tools/ledger-schema/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_SCHEMA_INVOCATIONS),
    },
    Scenario {
        name: "ledger-schema-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LEDGER-SCHEMA"],
        primary: "tools/ledger-schema/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_SCHEMA_NEG_INVOCATIONS),
    },
    Scenario {
        name: "ledger-taxonomy",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-TAXONOMY"],
        primary: "tools/glyim-ledger/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_TAXONOMY_INVOCATIONS),
    },
    Scenario {
        name: "ledger-taxonomy-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LEDGER-TAXONOMY"],
        primary: "tools/glyim-ledger/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_TAXONOMY_NEG_INVOCATIONS),
    },
    Scenario {
        name: "ledger-next",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-NEXT"],
        primary: "tools/glyim-ledger/src/next.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_NEXT_INVOCATIONS),
    },
    Scenario {
        name: "ledger-next-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LEDGER-NEXT"],
        primary: "tools/glyim-ledger/src/next.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_NEXT_NEG_INVOCATIONS),
    },
    Scenario {
        name: "ledger-explain",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-EXPLAIN"],
        primary: "tools/glyim-ledger/src/explain.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_EXPLAIN_INVOCATIONS),
    },
    Scenario {
        name: "ledger-explain-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LEDGER-EXPLAIN"],
        primary: "tools/glyim-ledger/src/explain.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_EXPLAIN_NEG_INVOCATIONS),
    },
    Scenario {
        name: "ledger-compute",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-COMPUTE"],
        primary: "tools/glyim-ledger/src/compute.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_COMPUTE_INVOCATIONS),
    },
    Scenario {
        name: "ledger-compute-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LEDGER-COMPUTE"],
        primary: "tools/glyim-ledger/src/compute.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_COMPUTE_NEG_INVOCATIONS),
    },
    Scenario {
        name: "ledger-status",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-STATUS"],
        primary: "tools/glyim-ledger/src/status.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_STATUS_INVOCATIONS),
    },
    Scenario {
        name: "ledger-status-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LEDGER-STATUS"],
        primary: "tools/glyim-ledger/src/status.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_STATUS_NEG_INVOCATIONS),
    },
    Scenario {
        name: "cli-target",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-CLI-TARGET"],
        primary: "crates/glyim-cli/src/linker.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_TARGET_INVOCATIONS),
    },
    Scenario {
        name: "cli-target-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-CLI-TARGET"],
        primary: "crates/glyim-cli/src/linker.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_TARGET_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-build",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-BUILD"],
        primary: "crates/glyip/src/commands.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_BUILD_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-git",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-DEP-GIT"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_GIT_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-path",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-DEP-PATH"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_PATH_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-semver",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-DEP-SEMVER"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_SEMVER_INVOCATIONS),
    },
    Scenario {
        name: "glyip-lockfile",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-LOCKFILE"],
        primary: "crates/glyip/src/lockfile.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_LOCKFILE_INVOCATIONS),
    },
    Scenario {
        name: "glyip-manifest",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-MANIFEST"],
        primary: "crates/glyip/src/config.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_MANIFEST_INVOCATIONS),
    },
    Scenario {
        name: "glyip-new",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-NEW"],
        primary: "crates/glyip/src/commands.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_NEW_INVOCATIONS),
    },
    Scenario {
        name: "glyip-registry",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-REGISTRY"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_REGISTRY_INVOCATIONS),
    },
    Scenario {
        name: "glyip-run",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-RUN"],
        primary: "crates/glyip/src/commands.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_RUN_INVOCATIONS),
    },
    Scenario {
        name: "glyip-test",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-GLYIP-TEST"],
        primary: "crates/glyip/src/test_discovery.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_TEST_INVOCATIONS),
    },
    Scenario {
        name: "bench-corpus-gen",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-BENCH-CORPUS-GEN"],
        primary: "tools/glyim-bench/src/corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_CORPUS_INVOCATIONS),
    },
    Scenario {
        name: "bench-counting-alloc",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-BENCH-COUNTING-ALLOC"],
        primary: "tools/glyim-bench/src/alloc.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_ALLOC_INVOCATIONS),
    },
    Scenario {
        name: "bench-harness",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-BENCH-HARNESS"],
        primary: "tools/glyim-bench/src/runner.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_RUNNER_INVOCATIONS),
    },
    Scenario {
        name: "bench-run",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-BENCH-RUN"],
        primary: "tools/glyim-bench/src/cli.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_CLI_INVOCATIONS),
    },
    Scenario {
        name: "bench-stability-gate",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-BENCH-STABILITY-GATE"],
        primary: "tools/glyim-bench/src/stats.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_STATS_INVOCATIONS),
    },
    Scenario {
        name: "bench-corpus-gen-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-BENCH-CORPUS-GEN"],
        primary: "tools/glyim-bench/src/corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_CORPUS_NEG_INVOCATIONS),
    },
    Scenario {
        name: "bench-harness-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-BENCH-HARNESS"],
        primary: "tools/glyim-bench/src/runner.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_RUNNER_NEG_INVOCATIONS),
    },
    Scenario {
        name: "bench-run-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-BENCH-RUN"],
        primary: "tools/glyim-bench/src/cli.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_CLI_NEG_INVOCATIONS),
    },
    Scenario {
        name: "bench-stability-gate-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-BENCH-STABILITY-GATE"],
        primary: "tools/glyim-bench/src/matrix.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_MATRIX_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-path-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-DEP-PATH"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_PATH_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-git-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-DEP-GIT"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_GIT_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-semver-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-DEP-SEMVER"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_SEMVER_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-lockfile-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-LOCKFILE"],
        primary: "crates/glyip/src/lockfile.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_LOCKFILE_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-manifest-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-MANIFEST"],
        primary: "crates/glyip/src/config.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_MANIFEST_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-build-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-BUILD"],
        primary: "crates/glyip/src/commands.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_BUILD_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-new-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-NEW"],
        primary: "crates/glyip/src/commands.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_NEW_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-registry-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-REGISTRY"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_REGISTRY_NEG_INVOCATIONS),
    },
    Scenario {
        name: "bc-emit",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["CODEGEN-BC-EMIT"],
        primary: "crates/glyim-bytecode-vm/src/image.rs",
        backend: Backend::Bytecode,
        declared_backends: &["bytecode"],
        cargo: Some(BC_EMIT_INVOCATIONS),
    },
    Scenario {
        name: "bc-vm",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["CODEGEN-BC-VM"],
        primary: "crates/glyim-bytecode-vm/src/lib.rs",
        backend: Backend::Bytecode,
        declared_backends: &["bytecode"],
        cargo: Some(BC_VM_INVOCATIONS),
    },
    Scenario {
        name: "test-prop",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-TEST-PROP"],
        primary: "crates/glyim-test/tests/metamorphic.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_PROP_INVOCATIONS),
    },
    Scenario {
        name: "test-snapshot",
        kind: ScenarioKind::CargoTest,
        mode: "ui",
        features: &["TOOL-TEST-SNAPSHOT"],
        primary: "crates/glyim-test/tests/ui_corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_SNAPSHOT_INVOCATIONS),
    },
    Scenario {
        name: "test-no-ice",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-TEST-NO-ICE"],
        primary: "crates/glyim-test/tests/no_ice_corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_NO_ICE_INVOCATIONS),
    },
    Scenario {
        name: "test-run-fail",
        kind: ScenarioKind::CargoTest,
        mode: "run-fail",
        features: &["TOOL-TEST-RUN-FAIL"],
        primary: "crates/glyim-test/tests/run_fail_corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_RUN_FAIL_INVOCATIONS),
    },
    Scenario {
        name: "bc-vm-compile-pass",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["CODEGEN-BC-VM"],
        primary: "crates/glyim-bytecode-vm/src/image.rs",
        backend: Backend::Bytecode,
        declared_backends: &["bytecode"],
        cargo: Some(BC_VM_COMPILE_PASS_INVOCATIONS),
    },
    Scenario {
        name: "bc-vm-compile-fail",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["CODEGEN-BC-VM"],
        primary: "crates/glyim-bytecode-vm/src/image.rs",
        backend: Backend::Bytecode,
        declared_backends: &["bytecode"],
        cargo: Some(BC_VM_COMPILE_FAIL_INVOCATIONS),
    },
    Scenario {
        name: "cli-lto-cgu-compile-pass",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-CLI-LTO", "TOOL-CLI-CGU"],
        primary: "crates/glyim-cli/tests/cli_flag_companions.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_LTO_CGU_COMPILE_PASS_INVOCATIONS),
    },
    Scenario {
        name: "cli-lto-cgu-compile-fail",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-CLI-LTO", "TOOL-CLI-CGU"],
        primary: "crates/glyim-cli/tests/cli_flag_companions.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_LTO_CGU_COMPILE_FAIL_INVOCATIONS),
    },
    Scenario {
        name: "cli-opt-bisect-compile-pass",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-CLI-OPT-BISECT"],
        primary: "crates/glyim-cli/tests/cli_flag_companions.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_OPT_BISECT_COMPILE_PASS_INVOCATIONS),
    },
    Scenario {
        name: "cli-opt-bisect-compile-fail",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-CLI-OPT-BISECT"],
        primary: "crates/glyim-cli/tests/cli_flag_companions.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_OPT_BISECT_COMPILE_FAIL_INVOCATIONS),
    },
    Scenario {
        name: "cli-diag-json-compile-pass",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-CLI-DIAG-JSON"],
        primary: "crates/glyim-cli/tests/diag_json.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_DIAG_JSON_COMPILE_PASS_INVOCATIONS),
    },
    Scenario {
        name: "test-no-ice-compile-pass",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "compile-pass",
        features: &["TOOL-TEST-NO-ICE"],
        primary: "crates/glyim-test/tests/compile_pass_corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_NO_ICE_COMPILE_PASS_INVOCATIONS),
    },
    Scenario {
        name: "opt-dce",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-OPT-DCE"],
        primary: "crates/glyim-opt/src/tests/dce_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(OPT_DCE_INVOCATIONS),
    },
    Scenario {
        name: "opt-cfg-simplify",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-OPT-CFG-SIMPLIFY"],
        primary: "crates/glyim-opt/src/tests/cfg_simplify_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(OPT_CFG_SIMPLIFY_INVOCATIONS),
    },
    Scenario {
        name: "opt-drop-elab",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-OPT-DROP-ELAB"],
        primary: "crates/glyim-opt/src/tests/drop_elaboration.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(OPT_DROP_ELAB_INVOCATIONS),
    },
    Scenario {
        name: "opt-slice-degugar",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-OPT-SLICE-DEGUGAR"],
        primary: "crates/glyim-opt/src/tests/pass_plan.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(OPT_SLICE_DEGUGAR_INVOCATIONS),
    },
    Scenario {
        name: "opt-unreachable-elim",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-OPT-UNREACHABLE-ELIM"],
        primary: "crates/glyim-opt/src/tests/unreachable_elim_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(OPT_UNREACHABLE_INVOCATIONS),
    },
    Scenario {
        name: "bck-two-phase",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-BCK-TWO-PHASE"],
        primary: "crates/glyim-borrowck/src/tests/two_phase_borrows.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(BCK_TWO_PHASE_INVOCATIONS),
    },
    Scenario {
        name: "solve-occurs",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-TI-OCCURS"],
        primary: "crates/glyim-solve/src/tests/projection_occurs_check.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(SOLVE_OCCURS_INVOCATIONS),
    },
    Scenario {
        name: "solve-hrtb",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-SOLVE-HRTB"],
        primary: "crates/glyim-solve/src/tests/hrtb.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(SOLVE_HRTB_INVOCATIONS),
    },
    Scenario {
        name: "front-cst-roundtrip",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-FRONT-CST-ROUNDTRIP"],
        primary: "crates/glyim-frontend/src/tests/stress.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(FRONT_CST_ROUNDTRIP_INVOCATIONS),
    },
    Scenario {
        name: "front-hir",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-FRONT-HIR"],
        primary: "crates/glyim-hir/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(FRONT_HIR_INVOCATIONS),
    },
    Scenario {
        name: "proc-macro-loader",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-PROC-MACRO-LOADER"],
        primary: "crates/glyim-proc-macro/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(PROC_MACRO_LOADER_INVOCATIONS),
    },
    Scenario {
        name: "proc-macro-expansion",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-PROC-MACRO-EXPANSION"],
        primary: "crates/glyim-proc-macro/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(PROC_MACRO_EXPANSION_INVOCATIONS),
    },
    Scenario {
        name: "proc-macro-abi",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["COMPILER-PROC-MACRO-ABI"],
        primary: "crates/glyim-proc-macro/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(PROC_MACRO_ABI_INVOCATIONS),
    },
    Scenario {
        name: "cli-debug-info-compile-fail",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-CLI-DEBUG-INFO"],
        primary: "crates/glyim-cli/tests/cli_flag_companions.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_DEBUG_INFO_NEG_INVOCATIONS),
    },
    Scenario {
        name: "cli-opt-level",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-CLI-OPT-LEVEL"],
        primary: "crates/glyim-cli/tests/cli_flag_companions.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_OPT_LEVEL_INVOCATIONS),
    },
    Scenario {
        name: "cli-opt-level-compile-fail",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-CLI-OPT-LEVEL"],
        primary: "crates/glyim-cli/tests/cli_flag_companions.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_OPT_LEVEL_NEG_INVOCATIONS),
    },
    Scenario {
        name: "test-compile-pass-compile-fail",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-TEST-COMPILE-PASS"],
        primary: "crates/glyim-test/src/harness/strategy.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_COMPILE_PASS_NEG_INVOCATIONS),
    },
    Scenario {
        name: "test-prop-compile-fail",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-TEST-PROP"],
        primary: "crates/glyim-test/src/tests/property_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_PROP_NEG_INVOCATIONS),
    },
    Scenario {
        name: "test-snapshot-compile-pass",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-TEST-SNAPSHOT"],
        primary: "crates/glyim-test/src/snapshot/mod.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_SNAPSHOT_COMPILE_PASS_INVOCATIONS),
    },
    Scenario {
        name: "test-snapshot-compile-fail",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-TEST-SNAPSHOT"],
        primary: "crates/glyim-test/src/tests/harness_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_SNAPSHOT_COMPILE_FAIL_INVOCATIONS),
    },
    Scenario {
        name: "bench-counting-alloc-compile-fail",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-BENCH-COUNTING-ALLOC"],
        primary: "tools/glyim-bench/src/alloc.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_ALLOC_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-run-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-RUN"],
        primary: "crates/glyip/src/tests/run_cmd.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_RUN_NEG_INVOCATIONS),
    },
    Scenario {
        name: "glyip-test-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-GLYIP-TEST"],
        primary: "crates/glyip/src/tests/test_cmd.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_TEST_NEG_INVOCATIONS),
    },
    Scenario {
        name: "test-mocks",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-TEST-MOCKS"],
        primary: "crates/glyim-test/src/tests/mock_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_MOCKS_INVOCATIONS),
    },
    Scenario {
        name: "test-mocks-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-TEST-MOCKS"],
        primary: "crates/glyim-test/src/mock/lower_ctx.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_MOCKS_NEG_INVOCATIONS),
    },
    Scenario {
        name: "test-mocks-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-TEST-MOCKS"],
        primary: "crates/glyim-test/src/tests/harness_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_MOCKS_RUN_PASS_INVOCATIONS),
    },
    Scenario {
        name: "metrics-ratchet",
        kind: ScenarioKind::CargoTest,
        mode: "compile-pass",
        features: &["TOOL-METRICS-RATCHET"],
        primary: "tools/glyim-metrics/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(METRICS_RATCHET_INVOCATIONS),
    },
    Scenario {
        name: "metrics-ratchet-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-METRICS-RATCHET"],
        primary: "tools/glyim-metrics/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(METRICS_RATCHET_NEG_INVOCATIONS),
    },
    Scenario {
        name: "metrics-ratchet-cli",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-METRICS-RATCHET"],
        primary: "tools/glyim-metrics/tests/ratchet_cli.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(METRICS_RATCHET_CLI_INVOCATIONS),
    },
    Scenario {
        name: "lsp-code-actions-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-CODE-ACTIONS"],
        primary: "crates/glyim-lsp/src/code_action.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_CODE_ACTIONS_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-diag-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-DIAG"],
        primary: "crates/glyim-lsp/src/diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DIAG_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-folding-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-FOLDING"],
        primary: "crates/glyim-lsp/src/folding.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FOLDING_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-format-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-FORMAT"],
        primary: "crates/glyim-lsp/src/formatting.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FORMAT_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-goto-def-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-GOTO-DEF"],
        primary: "crates/glyim-lsp/src/goto_definition.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_GOTO_DEF_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-hover-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-HOVER"],
        primary: "crates/glyim-lsp/src/hover.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_HOVER_NEG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-references-negative",
        kind: ScenarioKind::CargoTest,
        mode: "compile-fail",
        features: &["TOOL-LSP-REFERENCES"],
        primary: "crates/glyim-lsp/src/reference_graph.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_REFERENCES_NEG_INVOCATIONS),
    },
    Scenario {
        name: "proc-macro-abi-run",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["COMPILER-PROC-MACRO-ABI"],
        primary: "crates/glyim-proc-macro/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(PROC_MACRO_ABI_RUN_INVOCATIONS),
    },
    Scenario {
        name: "proc-macro-loader-run",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["COMPILER-PROC-MACRO-LOADER"],
        primary: "crates/glyim-proc-macro/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(PROC_MACRO_LOADER_RUN_INVOCATIONS),
    },
    Scenario {
        name: "proc-macro-decl-run-gam",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["LANG-MACRO-PROC-DECL"],
        primary: "crates/glyim-test/src/tests/phase_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam"],
        cargo: Some(PROC_MACRO_DECL_RUN_GAM_INVOCATIONS),
    },
    Scenario {
        name: "proc-macro-llvm-run",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &[
            "COMPILER-PROC-MACRO-ABI",
            "COMPILER-PROC-MACRO-LOADER",
            "LANG-MACRO-PROC-DECL",
        ],
        primary: "crates/glyim-cli/src/tests/cli_tests.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(PROC_MACRO_LLVM_RUN_INVOCATIONS),
    },
    Scenario {
        name: "glyip-test-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-TEST"],
        primary: "crates/glyip/src/tests/test_cmd.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_TEST_RUN_PASS_GAM_INVOCATIONS),
    },
    Scenario {
        name: "glyip-test-run-pass-llvm",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-TEST"],
        primary: "crates/glyip/src/commands.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_TEST_RUN_PASS_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "cli-tooling-run-pass-gam",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &[
            "TOOL-CLI-EMIT-FLAGS",
            "TOOL-CLI-BACKEND-FLAG",
            "TOOL-CLI-OPT-LEVEL",
            "TOOL-CLI-DEBUG-INFO",
            "TOOL-CLI-TARGET",
        ],
        primary: "crates/glyim-cli/tests/tooling_run_pass.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_TOOLING_RUN_PASS_GAM_INVOCATIONS),
    },
    Scenario {
        name: "cli-tooling-run-pass-llvm",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &[
            "TOOL-CLI-EMIT-FLAGS",
            "TOOL-CLI-BACKEND-FLAG",
            "TOOL-CLI-OPT-LEVEL",
            "TOOL-CLI-DEBUG-INFO",
            "TOOL-CLI-TARGET",
        ],
        primary: "crates/glyim-cli/tests/tooling_run_pass.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_TOOLING_RUN_PASS_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "bench-corpus-gen-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-BENCH-CORPUS-GEN"],
        primary: "tools/glyim-bench/src/corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_CORPUS_INVOCATIONS),
    },
    Scenario {
        name: "bench-counting-alloc-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-BENCH-COUNTING-ALLOC"],
        primary: "tools/glyim-bench/src/alloc.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_ALLOC_INVOCATIONS),
    },
    Scenario {
        name: "bench-harness-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-BENCH-HARNESS"],
        primary: "tools/glyim-bench/src/runner.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_RUNNER_INVOCATIONS),
    },
    Scenario {
        name: "bench-run-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-BENCH-RUN"],
        primary: "tools/glyim-bench/src/cli.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_CLI_INVOCATIONS),
    },
    Scenario {
        name: "bench-stability-gate-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-BENCH-STABILITY-GATE"],
        primary: "tools/glyim-bench/src/stats.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_STATS_INVOCATIONS),
    },
    Scenario {
        name: "cli-backend-flag-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-CLI-BACKEND-FLAG"],
        primary: "crates/glyim-cli/src/tests/cli_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_BACKEND_RUN_PASS_INVOCATIONS),
    },
    Scenario {
        name: "cli-opt-level-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-CLI-OPT-LEVEL"],
        primary: "crates/glyim-cli/src/tests/cli_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(CLI_OPT_BISECT_INVOCATIONS),
    },
    Scenario {
        name: "glyip-build-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-BUILD"],
        primary: "crates/glyip/src/commands.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_BUILD_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-git-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-DEP-GIT"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_GIT_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-path-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-DEP-PATH"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_PATH_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-semver-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-DEP-SEMVER"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_SEMVER_INVOCATIONS),
    },
    Scenario {
        name: "glyip-lockfile-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-LOCKFILE"],
        primary: "crates/glyip/src/lockfile.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_LOCKFILE_INVOCATIONS),
    },
    Scenario {
        name: "glyip-manifest-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-MANIFEST"],
        primary: "crates/glyip/src/config.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_MANIFEST_INVOCATIONS),
    },
    Scenario {
        name: "glyip-new-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-NEW"],
        primary: "crates/glyip/src/commands.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_NEW_INVOCATIONS),
    },
    Scenario {
        name: "glyip-registry-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-REGISTRY"],
        primary: "crates/glyip/src/dep.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_REGISTRY_INVOCATIONS),
    },
    Scenario {
        name: "glyip-run-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-RUN"],
        primary: "crates/glyip/src/commands.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_RUN_INVOCATIONS),
    },
    Scenario {
        name: "ledger-check-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LEDGER-CHECK"],
        primary: "tools/glyim-ledger/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_CHECK_INVOCATIONS),
    },
    Scenario {
        name: "ledger-compute-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LEDGER-COMPUTE"],
        primary: "tools/glyim-ledger/src/compute.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_COMPUTE_INVOCATIONS),
    },
    Scenario {
        name: "ledger-explain-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LEDGER-EXPLAIN"],
        primary: "tools/glyim-ledger/src/explain.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_EXPLAIN_INVOCATIONS),
    },
    Scenario {
        name: "ledger-next-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LEDGER-NEXT"],
        primary: "tools/glyim-ledger/src/next.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_NEXT_INVOCATIONS),
    },
    Scenario {
        name: "ledger-schema-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LEDGER-SCHEMA"],
        primary: "tools/ledger-schema/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_SCHEMA_INVOCATIONS),
    },
    Scenario {
        name: "ledger-status-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LEDGER-STATUS"],
        primary: "tools/glyim-ledger/src/status.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_STATUS_INVOCATIONS),
    },
    Scenario {
        name: "ledger-taxonomy-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LEDGER-TAXONOMY"],
        primary: "tools/glyim-ledger/src/lib.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LEDGER_TAXONOMY_INVOCATIONS),
    },
    Scenario {
        name: "lsp-call-hierarchy-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-CALL-HIERARCHY"],
        primary: "crates/glyim-lsp/src/call_hierarchy.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_CALL_HIERARCHY_INVOCATIONS),
    },
    Scenario {
        name: "lsp-code-lens-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-CODE-LENS"],
        primary: "crates/glyim-lsp/src/code_lens.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_CODE_LENS_INVOCATIONS),
    },
    Scenario {
        name: "lsp-document-color-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-COLOR"],
        primary: "crates/glyim-lsp/src/document_color.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DOCUMENT_COLOR_INVOCATIONS),
    },
    Scenario {
        name: "lsp-declaration-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-DECLARATION"],
        primary: "crates/glyim-lsp/src/goto_declaration.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DECLARATION_INVOCATIONS),
    },
    Scenario {
        name: "lsp-diag-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-DIAG"],
        primary: "crates/glyim-lsp/src/diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DIAG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-document-link-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-DOC-LINK"],
        primary: "crates/glyim-lsp/src/document_link.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DOCUMENT_LINK_INVOCATIONS),
    },
    Scenario {
        name: "lsp-exec-cmd-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-EXEC-CMD"],
        primary: "crates/glyim-lsp/src/execute_command.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_EXEC_CMD_INVOCATIONS),
    },
    Scenario {
        name: "lsp-file-create-delete-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-FILE-CREATE-DELETE"],
        primary: "crates/glyim-lsp/src/file_operations.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FILE_CREATE_DELETE_INVOCATIONS),
    },
    Scenario {
        name: "lsp-file-rename-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-FILE-RENAME"],
        primary: "crates/glyim-lsp/src/file_rename.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_FILE_RENAME_INVOCATIONS),
    },
    Scenario {
        name: "lsp-goto-type-def-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-GOTO-TYPE-DEF"],
        primary: "crates/glyim-lsp/src/type_definition.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_GOTO_TYPE_DEF_INVOCATIONS),
    },
    Scenario {
        name: "lsp-document-highlight-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-HIGHLIGHT"],
        primary: "crates/glyim-lsp/src/document_highlight.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_DOCUMENT_HIGHLIGHT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-implementation-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-IMPLEMENTATION"],
        primary: "crates/glyim-lsp/src/implementation.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_IMPLEMENTATION_INVOCATIONS),
    },
    Scenario {
        name: "lsp-inlay-hint-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-INLAY-HINT"],
        primary: "crates/glyim-lsp/src/inlay_hint.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_INLAY_HINT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-inline-value-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-INLINE-VALUE"],
        primary: "crates/glyim-lsp/src/inline_value.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_INLINE_VALUE_INVOCATIONS),
    },
    Scenario {
        name: "lsp-linked-edit-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-LINKED-EDIT"],
        primary: "crates/glyim-lsp/src/linked_editing.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_LINKED_EDIT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-log-file-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-LOG-FILE"],
        primary: "crates/glyim-lsp/src/server_log.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_LOG_FILE_INVOCATIONS),
    },
    Scenario {
        name: "lsp-moniker-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-MONIKER"],
        primary: "crates/glyim-lsp/src/moniker.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_MONIKER_INVOCATIONS),
    },
    Scenario {
        name: "lsp-on-type-format-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-ON-TYPE-FORMAT"],
        primary: "crates/glyim-lsp/src/on_type_formatting.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_ON_TYPE_FORMAT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-pull-diag-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-PULL-DIAG"],
        primary: "crates/glyim-lsp/src/pull_diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_PULL_DIAG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-range-format-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-RANGE-FORMAT"],
        primary: "crates/glyim-lsp/src/range_formatting.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_RANGE_FORMAT_INVOCATIONS),
    },
    Scenario {
        name: "lsp-related-diag-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-RELATED-DIAG"],
        primary: "crates/glyim-lsp/src/pull_diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_RELATED_DIAG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-rename-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-RENAME"],
        primary: "crates/glyim-lsp/src/rename.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_RENAME_INVOCATIONS),
    },
    Scenario {
        name: "lsp-selection-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-SELECTION"],
        primary: "crates/glyim-lsp/src/selection_range.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SELECTION_INVOCATIONS),
    },
    Scenario {
        name: "lsp-semantic-tokens-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-SEMANTIC-TOKENS"],
        primary: "crates/glyim-lsp/src/semantic_tokens.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SEMANTIC_TOKENS_INVOCATIONS),
    },
    Scenario {
        name: "lsp-signature-help-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-SIGNATURE-HELP"],
        primary: "crates/glyim-lsp/src/signature_help.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_SIGNATURE_HELP_INVOCATIONS),
    },
    Scenario {
        name: "lsp-type-hierarchy-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-TYPE-HIERARCHY"],
        primary: "crates/glyim-lsp/src/type_hierarchy.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_TYPE_HIERARCHY_INVOCATIONS),
    },
    Scenario {
        name: "lsp-watched-files-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-WATCHED-FILES"],
        primary: "crates/glyim-lsp/src/watched_files.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WATCHED_FILES_INVOCATIONS),
    },
    Scenario {
        name: "lsp-will-save-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-WILL-SAVE"],
        primary: "crates/glyim-lsp/src/will_save.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WILL_SAVE_INVOCATIONS),
    },
    Scenario {
        name: "lsp-workspace-diag-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-WORKSPACE-DIAG"],
        primary: "crates/glyim-lsp/src/workspace_diagnostics.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WORKSPACE_DIAG_INVOCATIONS),
    },
    Scenario {
        name: "lsp-workspace-folders-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-LSP-WORKSPACE-FOLDERS"],
        primary: "crates/glyim-lsp/src/session_folders.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_WORKSPACE_FOLDERS_INVOCATIONS),
    },
    Scenario {
        name: "tool-test-compile-fail-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-TEST-COMPILE-FAIL"],
        primary: "crates/glyim-test/src/tests/harness_tests.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_COMPILE_FAIL_INVOCATIONS),
    },
    Scenario {
        name: "tool-test-compile-pass-run-pass",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-TEST-COMPILE-PASS"],
        primary: "crates/glyim-test/tests/compile_pass_corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_COMPILE_PASS_INVOCATIONS),
    },
    Scenario {
        name: "test-no-ice-compile-pass-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-TEST-NO-ICE"],
        primary: "crates/glyim-test/tests/no_ice_corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_NO_ICE_INVOCATIONS),
    },
    Scenario {
        name: "test-prop-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-TEST-PROP"],
        primary: "crates/glyim-test/tests/metamorphic.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_PROP_INVOCATIONS),
    },
    Scenario {
        name: "tool-test-run-fail-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-TEST-RUN-FAIL"],
        primary: "crates/glyim-test/tests/run_fail_corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_RUN_FAIL_INVOCATIONS),
    },
    Scenario {
        name: "test-snapshot-compile-pass-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-TEST-SNAPSHOT"],
        primary: "crates/glyim-test/tests/ui_corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_SNAPSHOT_INVOCATIONS),
    },
    Scenario {
        name: "tool-test-ui-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-TEST-UI"],
        primary: "crates/glyim-test/tests/ui_corpus.rs",
        backend: Backend::Gam,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_SNAPSHOT_INVOCATIONS),
    },
    Scenario {
        name: "glyip-build-run-pass-llvm",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-BUILD"],
        primary: "crates/glyip/src/tests/build.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_BUILD_RUN_PASS_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "glyip-new-run-pass-llvm",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-NEW"],
        primary: "crates/glyip/src/tests/new_project.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_NEW_RUN_PASS_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "glyip-run-run-pass-llvm",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-RUN"],
        primary: "crates/glyip/src/tests/run_cmd.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_RUN_RUN_PASS_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "tool-test-run-fail-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-TEST-RUN-FAIL"],
        primary: "crates/glyim-test/tests/run_fail_corpus.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_RUN_FAIL_RUN_PASS_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "lsp-end-to-end-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &[
            "TOOL-LSP-CALL-HIERARCHY",
            "TOOL-LSP-CODE-ACTIONS",
            "TOOL-LSP-CODE-LENS",
            "TOOL-LSP-COLOR",
            "TOOL-LSP-COMPLETION",
            "TOOL-LSP-DECLARATION",
            "TOOL-LSP-DIAG",
            "TOOL-LSP-DOC-LINK",
            "TOOL-LSP-EXEC-CMD",
            "TOOL-LSP-FILE-CREATE-DELETE",
            "TOOL-LSP-FILE-RENAME",
            "TOOL-LSP-FOLDING",
            "TOOL-LSP-FORMAT",
            "TOOL-LSP-GOTO-DEF",
            "TOOL-LSP-GOTO-TYPE-DEF",
            "TOOL-LSP-HIGHLIGHT",
            "TOOL-LSP-HOVER",
            "TOOL-LSP-IMPLEMENTATION",
            "TOOL-LSP-INLAY-HINT",
            "TOOL-LSP-INLINE-VALUE",
            "TOOL-LSP-LINKED-EDIT",
            "TOOL-LSP-LOG-FILE",
            "TOOL-LSP-MONIKER",
            "TOOL-LSP-ON-TYPE-FORMAT",
            "TOOL-LSP-PULL-DIAG",
            "TOOL-LSP-RANGE-FORMAT",
            "TOOL-LSP-REFERENCES",
            "TOOL-LSP-RELATED-DIAG",
            "TOOL-LSP-RENAME",
            "TOOL-LSP-SELECTION",
            "TOOL-LSP-SEMANTIC-TOKENS",
            "TOOL-LSP-SIGNATURE-HELP",
            "TOOL-LSP-SYMBOLS",
            "TOOL-LSP-TYPE-HIERARCHY",
            "TOOL-LSP-WATCHED-FILES",
            "TOOL-LSP-WILL-SAVE",
            "TOOL-LSP-WORKSPACE-DIAG",
            "TOOL-LSP-WORKSPACE-FOLDERS",
        ],
        primary: "crates/glyim-lsp/src/tests/end_to_end_tests.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(LSP_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "bc-emit-run-pass",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["CODEGEN-BC-EMIT"],
        primary: "crates/glyim-bytecode-vm/src/lib.rs",
        backend: Backend::Bytecode,
        declared_backends: &["bytecode"],
        cargo: Some(BC_VM_INVOCATIONS),
    },
    Scenario {
        name: "glyip-deps-run-pass-llvm",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &[
            "TOOL-GLYIP-DEP-PATH",
            "TOOL-GLYIP-DEP-SEMVER",
            "TOOL-GLYIP-LOCKFILE",
            "TOOL-GLYIP-MANIFEST",
        ],
        primary: "crates/glyip/src/tests/dep_native.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEPS_RUN_PASS_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "glyip-dep-git-run-pass-llvm",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-DEP-GIT"],
        primary: "crates/glyip/src/tests/dep_native.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_DEP_GIT_RUN_PASS_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "glyip-registry-run-pass-llvm",
        kind: ScenarioKind::CargoTest,
        mode: "run-pass",
        features: &["TOOL-GLYIP-REGISTRY"],
        primary: "crates/glyip/src/tests/dep_native.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(GLYIP_REGISTRY_RUN_PASS_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "bench-corpus-gen-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-BENCH-CORPUS-GEN"],
        primary: "tools/glyim-bench/src/tests/native_llvm.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_CORPUS_GEN_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "bench-run-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-BENCH-RUN"],
        primary: "tools/glyim-bench/src/tests/native_llvm.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_RUN_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "bench-stability-gate-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-BENCH-STABILITY-GATE"],
        primary: "tools/glyim-bench/src/tests/native_llvm.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_STABILITY_GATE_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "bench-counting-alloc-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-BENCH-COUNTING-ALLOC"],
        primary: "tools/glyim-bench/src/tests/native_llvm.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(BENCH_COUNTING_ALLOC_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "test-compile-pass-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-TEST-COMPILE-PASS"],
        primary: "crates/glyim-test/tests/native_llvm_tooling.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_COMPILE_PASS_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "test-compile-fail-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-TEST-COMPILE-FAIL"],
        primary: "crates/glyim-test/tests/native_llvm_tooling.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_COMPILE_FAIL_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "test-ui-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-TEST-UI"],
        primary: "crates/glyim-test/tests/native_llvm_tooling.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_UI_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "test-snapshot-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-TEST-SNAPSHOT"],
        primary: "crates/glyim-test/tests/native_llvm_tooling.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_SNAPSHOT_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "test-mocks-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-TEST-MOCKS"],
        primary: "crates/glyim-test/tests/native_llvm_tooling.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_MOCKS_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "test-prop-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-TEST-PROP"],
        primary: "crates/glyim-test/tests/native_llvm_tooling.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_PROP_NATIVE_LLVM_INVOCATIONS),
    },
    Scenario {
        name: "test-no-ice-run-pass-llvm",
        kind: ScenarioKind::CargoTestRealLlvm,
        mode: "run-pass",
        features: &["TOOL-TEST-NO-ICE"],
        primary: "crates/glyim-test/tests/native_llvm_tooling.rs",
        backend: Backend::Llvm,
        declared_backends: &["gam", "llvm"],
        cargo: Some(TEST_NO_ICE_NATIVE_LLVM_INVOCATIONS),
    },
];

/// Locates the committed scenario directory: under `root` (the production
/// spelling), falling back to this crate's own tree (so a run from any
/// working directory still finds the fixtures).
fn scenario_root(root: &Path) -> Option<PathBuf> {
    let under_root = root.join("tools/glyim-ledger/tests/scenarios");
    if under_root.is_dir() {
        return Some(under_root);
    }
    let under_crate = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scenarios");
    under_crate.is_dir().then_some(under_crate)
}

/// Executes one scenario against a fresh temporary copy of its `tree/`
/// and builds its evidence record. Every failure is a `String` detail the
/// caller wraps in [`LedgerCliError::RunScenario`].
fn execute_scenario(
    base: &Path,
    root: &Path,
    scenario: &Scenario,
) -> Result<LedgerEvidence, String> {
    let dir = base.join(scenario.name);
    let is_cargo = scenario.kind.is_cargo();
    let fixture = if is_cargo {
        scenario.primary.to_string()
    } else {
        format!(
            "tools/glyim-ledger/tests/scenarios/{}/tree/{}",
            scenario.name, scenario.primary
        )
    };
    check_manifest(&dir, scenario, &fixture)?;
    let repo = repo_root_for(root, scenario.primary);
    let primary_path = if is_cargo {
        repo.join(scenario.primary)
    } else {
        dir.join("tree").join(scenario.primary)
    };
    let fixture_sha256 =
        FileFixtureFingerprint
            .sha256_hex(&primary_path)
            .map_err(|err| match err {
                crate::evidence::FingerprintError::NotFound => {
                    format!("primary fixture {} not found", primary_path.display())
                }
                crate::evidence::FingerprintError::Unreadable(detail) => detail,
            })?;

    if is_cargo {
        execute_cargo(scenario, &repo)?;
    } else {
        let temp = temp_scenario_root(scenario.name)?;
        let result =
            copy_tree(&dir.join("tree"), &temp).and_then(|()| execute_kind(scenario, &temp));
        let _ = std::fs::remove_dir_all(&temp);
        result?;
    }

    let record = LedgerEvidence {
        schema: EVIDENCE_WIRE_SCHEMA.to_string(),
        name: scenario.name.to_string(),
        fixture,
        fixture_sha256,
        revision: String::new(),
        mode: scenario.mode.to_string(),
        outcome: EvidenceOutcome::Passed,
        reason: None,
        backend: scenario.backend,
        opt: 0,
        features: scenario.features.iter().map(ToString::to_string).collect(),
        declared_backends: scenario
            .declared_backends
            .iter()
            .map(ToString::to_string)
            .collect(),
        instructions: None,
        rss_kb: None,
    };
    let issues = record.validate();
    if !issues.is_empty() {
        return Err(format!("record failed validation: {}", issues.join("; ")));
    }
    Ok(record)
}

/// The per-kind assertion pass over the temporary tree at `temp`.
fn execute_kind(scenario: &Scenario, temp: &Path) -> Result<(), String> {
    match scenario.kind {
        ScenarioKind::GapsCheckPass => {
            let outcome = crate::run_check(temp);
            if !outcome.is_ok() {
                return Err(format!(
                    "gaps-compile-pass tree must pass `check`: {}",
                    join_diagnostics(&outcome.diagnostics)
                ));
            }
            let audit = crate::run_gaps_audit(temp);
            if !audit.is_ok() || audit.witnessed != 1 {
                return Err(format!(
                    "gaps audit must show witnessed=1, got witnessed={} diagnostics: {}",
                    audit.witnessed,
                    join_diagnostics(&audit.diagnostics)
                ));
            }
            Ok(())
        }
        ScenarioKind::GapsCheckFail(expected) | ScenarioKind::RegistryCheckFail(expected) => {
            let outcome = crate::run_check(temp);
            if outcome.is_ok() {
                return Err(format!(
                    "malformed tree was accepted by `check` (expected {expected})"
                ));
            }
            if outcome.diagnostics.iter().all(|d| d.code != expected) {
                return Err(format!(
                    "expected diagnostic {expected}, got: {}",
                    join_diagnostics(&outcome.diagnostics)
                ));
            }
            Ok(())
        }
        ScenarioKind::GapsLifecycle => execute_lifecycle(temp),
        ScenarioKind::RegistryCheckPass => {
            let outcome = crate::run_check(temp);
            if !outcome.is_ok() {
                return Err(format!(
                    "registry-compile-pass tree must pass `check`: {}",
                    join_diagnostics(&outcome.diagnostics)
                ));
            }
            Ok(())
        }
        ScenarioKind::RegistryRunPass => {
            let status = crate::run_status(temp, None);
            if !status.is_ok() {
                return Err(format!(
                    "`status` must succeed over the temp tree: {}",
                    join_diagnostics(&status.compute.diagnostics)
                ));
            }
            let inventory = crate::run_inventory(temp);
            if !inventory.is_ok() || !inventory.unmapped_keys.is_empty() {
                return Err(format!(
                    "inventory must show every item mapped-or-ignored (unmapped: {:?}): {}",
                    inventory.unmapped_keys,
                    join_diagnostics(&inventory.diagnostics)
                ));
            }
            let next = crate::run_next(temp);
            if !next.is_ok() {
                return Err(format!(
                    "`next` must succeed over the temp tree: {}",
                    join_diagnostics(&next.diagnostics)
                ));
            }
            Ok(())
        }
        // CargoTest scenarios never reach the temp-tree executor:
        // `execute_scenario` dispatches them to `execute_cargo`.
        ScenarioKind::CargoTest | ScenarioKind::CargoTestRealLlvm => {
            Err("cargo-test scenario reached the temp-tree executor".to_string())
        }
    }
}

/// Locates the repo root a `cargo-test` scenario runs in: the caller's
/// `root` when it resolves the scenario's primary file, otherwise this
/// crate's own repo root (`tools/glyim-ledger` → two parents up) — the
/// same fallback [`scenario_root`] uses for the scenario directories.
fn repo_root_for(root: &Path, primary: &str) -> PathBuf {
    if root.join(primary).is_file() {
        return root.to_path_buf();
    }
    let under_crate = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map_or_else(|| root.to_path_buf(), Path::to_path_buf);
    if under_crate.join(primary).is_file() {
        under_crate
    } else {
        root.to_path_buf()
    }
}

/// Executes every cargo invocation of a `cargo-test` scenario in `repo`.
fn execute_cargo(scenario: &Scenario, repo: &Path) -> Result<(), String> {
    let invocations = scenario
        .cargo
        .ok_or_else(|| "cargo-test scenario without cargo invocations".to_string())?;
    if invocations.is_empty() {
        return Err("cargo-test scenario without cargo invocations".to_string());
    }
    let real_llvm = scenario.kind == ScenarioKind::CargoTestRealLlvm;
    for invocation in invocations {
        execute_cargo_invocation(invocation, repo, real_llvm).map_err(|detail| {
            format!(
                "cargo test -p {} ({}): {detail}",
                invocation.package,
                invocation
                    .test_target
                    .map_or_else(|| "--lib".to_string(), |t| format!("--test {t}"))
            )
        })?;
    }
    Ok(())
}

/// Runs one `cargo test` invocation and asserts it really executed the
/// named tests: cargo must succeed, every named filter must appear on a
/// `... ok` line, and the reported passed count must meet the floor.
fn execute_cargo_invocation(
    invocation: &CargoInvocation,
    repo: &Path,
    real_llvm: bool,
) -> Result<(), String> {
    let mut command = std::process::Command::new(cargo_program());
    command
        .current_dir(repo)
        .arg("test")
        .arg("-p")
        .arg(invocation.package);
    match invocation.test_target {
        Some(target) => {
            command.arg("--test").arg(target);
        }
        None => {
            command.arg("--lib");
        }
    }
    if real_llvm {
        command.arg("--features").arg("glyim-test/real-llvm");
        command.env("GLYIM_TEST_REAL_LLVM", "1");
    }
    if !invocation.filters.is_empty() {
        command.arg("--");
        for filter in invocation.filters {
            command.arg(filter);
        }
    }
    let output = command
        .output()
        .map_err(|err| format!("cannot spawn cargo: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!(
            "cargo test failed with {}:\n--- stdout (tail) ---\n{}\n--- stderr (tail) ---\n{}",
            output.status,
            tail(&stdout, 4000),
            tail(&stderr, 4000)
        ));
    }
    for filter in invocation.filters {
        let ran = stdout
            .lines()
            .any(|line| line.contains(filter) && line.trim_end().ends_with("... ok"));
        if !ran {
            return Err(format!(
                "named test {filter:?} did not run to `ok` (zero-match filters pass cargo silently):\n{}",
                tail(&stdout, 4000)
            ));
        }
    }
    let passed = parse_passed(&stdout).ok_or_else(|| {
        format!(
            "no `test result: ok` line in cargo output:\n{}",
            tail(&stdout, 4000)
        )
    })?;
    let required = invocation.min_passed.max(invocation.filters.len());
    if passed < required {
        return Err(format!(
            "only {passed} test(s) passed, scenario requires at least {required}"
        ));
    }
    Ok(())
}

/// The cargo executable: `$CARGO` when the toolchain set it (it does for
/// test/binary processes cargo spawns), else the compile-time `CARGO`,
/// else a plain `cargo` on PATH.
fn cargo_program() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| std::ffi::OsString::from(env!("CARGO")))
}

/// The passed count from a libtest `test result: ok. N passed` line.
fn parse_passed(stdout: &str) -> Option<usize> {
    let marker = "test result: ok. ";
    let start = stdout.find(marker)? + marker.len();
    let digits: String = stdout[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The last `max` bytes of `text` (char-safe), for failure tails.
fn tail(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut start = text.len() - max;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// The gap lifecycle on a temp tree: open → witness → render-gaps
/// --check → retire, asserting each step (the dispatch-layer refresh is
/// the render write between steps).
fn execute_lifecycle(temp: &Path) -> Result<(), String> {
    use crate::gaps::{
        FileGapOpener, FileGapRetirer, FileGapWitnessRewriter, GapsOpenRequest, GapsRetireRequest,
        GapsWitnessRequest, run_gaps_open, run_gaps_retire, run_gaps_witness,
    };
    use crate::render::{KNOWN_GAPS_MD_TARGET, RenderGapsFormat, run_render_gaps};

    let opened = run_gaps_open(
        temp,
        &GapsOpenRequest {
            id: "GAP-9002".to_string(),
            class: ledger_schema::GapClass::C,
            title: "scenario lifecycle gap".to_string(),
            affects: vec!["TOOL-LEDGER-GAPS".to_string()],
            caps: ledger_schema::Level::L2,
            opened_in: "v0.4.0".to_string(),
            file: None,
        },
        &FileGapOpener,
    )
    .map_err(|err| err.to_string())?;
    let doc = temp.join(KNOWN_GAPS_MD_TARGET);
    run_render_gaps(temp, RenderGapsFormat::Markdown, Some(&doc), false)
        .map_err(|err| err.to_string())?;

    run_gaps_witness(
        temp,
        &GapsWitnessRequest {
            id: "GAP-9002".to_string(),
            witness: "fixtures/lifecycle-witness.g".to_string(),
        },
        &FileGapWitnessRewriter,
    )
    .map_err(|err| err.to_string())?;
    run_render_gaps(temp, RenderGapsFormat::Markdown, Some(&doc), false)
        .map_err(|err| err.to_string())?;
    run_render_gaps(temp, RenderGapsFormat::Markdown, None, true)
        .map_err(|err| format!("render-gaps --check after witness: {err}"))?;

    let check = crate::run_check(temp);
    if !check.is_ok() {
        return Err(format!(
            "witnessed lifecycle tree must pass `check`: {}",
            join_diagnostics(&check.diagnostics)
        ));
    }

    let retired = run_gaps_retire(
        temp,
        &GapsRetireRequest {
            id: "GAP-9002".to_string(),
        },
        &FileGapRetirer,
    )
    .map_err(|err| err.to_string())?;
    // Only the GAP-9000 seed gap remains (the mechanical file the opener
    // minted held exactly the retired block).
    if retired.remaining != 1 {
        return Err(format!(
            "retire must leave the seed gap only, remaining={}",
            retired.remaining
        ));
    }
    let target = std::fs::read_to_string(&opened.target)
        .map_err(|err| format!("cannot read opened file {}: {err}", opened.target))?;
    if target.contains("GAP-9002") {
        return Err("retired gap still present in its registry file".to_string());
    }
    Ok(())
}

fn join_diagnostics(diagnostics: &[ledger_schema::Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// Refuses a scenario whose `manifest.json` disagrees with its typed
/// descriptor (name/kind/mode/features/fixture) — the committed manifest
/// is documentation, the descriptor is authority, and drift between them
/// is a scenario bug, not a silent pass.
fn check_manifest(dir: &Path, scenario: &Scenario, fixture: &str) -> Result<(), String> {
    let path = dir.join("manifest.json");
    let text = std::fs::read_to_string(&path)
        .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    let field = |key: &str| -> Result<String, String> {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string)
            .ok_or_else(|| format!("{}: missing string field {key:?}", path.display()))
    };
    for (key, expected) in [
        ("name", scenario.name),
        ("kind", scenario.kind.as_str()),
        ("mode", scenario.mode),
        ("fixture", fixture),
    ] {
        let actual = field(key)?;
        if actual != expected {
            return Err(format!(
                "{}: manifest {key} is {actual:?}, descriptor says {expected:?}",
                path.display()
            ));
        }
    }
    let features = value
        .get("features")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("{}: missing array field \"features\"", path.display()))?;
    let actual: Vec<&str> = features
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    if actual != scenario.features {
        return Err(format!(
            "{}: manifest features {actual:?} disagree with descriptor {:?}",
            path.display(),
            scenario.features
        ));
    }
    Ok(())
}

/// Monotonic suffix source for temporary scenario trees: concurrent
/// `run` passes in one process (the test harness runs them in parallel)
/// must never share a tree path.
static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A fresh temporary project root for one scenario (process-scoped name;
/// any stale copy from a killed run is removed first).
fn temp_scenario_root(name: &str) -> Result<PathBuf, String> {
    let serial = TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = std::env::temp_dir().join(format!(
        "glyim-ledger-run-{}-{serial}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp)
        .map_err(|err| format!("cannot create temp tree {}: {err}", temp.display()))?;
    Ok(temp)
}

/// Recursively copies `src` to `dst` (the scenario tree → temp tree).
fn copy_tree(src: &Path, dst: &Path) -> Result<(), String> {
    let entries =
        std::fs::read_dir(src).map_err(|err| format!("cannot read {}: {err}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("cannot read {}: {err}", src.display()))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            std::fs::create_dir_all(&to)
                .map_err(|err| format!("cannot create {}: {err}", to.display()))?;
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).map_err(|err| {
                format!("cannot copy {} to {}: {err}", from.display(), to.display())
            })?;
        }
    }
    Ok(())
}

/// Renders records as JSONL (one canonical `glyim.evidence/1` line each,
/// trailing newline) — the stdout face.
#[must_use]
pub fn format_run_jsonl(records: &[crate::compute::LedgerEvidence]) -> String {
    let mut text = String::new();
    for record in records {
        text.push_str(&crate::evidence::canonical_line(record));
        text.push('\n');
    }
    text
}

/// Renders the one-line `ledger run` summary.
#[must_use]
pub fn format_run_text(outcome: &RunOutcome) -> String {
    match &outcome.out {
        Some(path) => format!(
            "ledger run: {} record(s) written to {} ({} bytes)\n",
            outcome.records.len(),
            path.display(),
            outcome.bytes
        ),
        None => format!(
            "ledger run: {} record(s) ({} bytes)\n",
            outcome.records.len(),
            outcome.bytes
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compute::{EVIDENCE_WIRE_SCHEMA, EvidenceOutcome, LedgerEvidence};
    use crate::evidence::{FileFixtureFingerprint, FixtureFingerprint};

    /// The repository root this crate lives in (`tools/glyim-ledger` →
    /// two parents up), the anchor scenario paths and registry checks
    /// resolve against.
    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("manifest dir has a repo root")
            .to_path_buf()
    }

    /// The one full-run test: the cargo-test scenarios spawn nested
    /// `cargo test` processes, so every full-run assertion (records,
    /// malformed-tree semantics, non-mutation) is folded into this
    /// single execution instead of re-running the producer per test.
    #[test]
    fn run_produces_parseable_records_with_real_hashes_and_features() {
        let root = repo_root();
        let sentinel = root.join(
            "tools/glyim-ledger/tests/scenarios/gaps-compile-pass/tree/ledger/gaps/known/0001-scenario.toml",
        );
        let sentinel_before = std::fs::read(&sentinel).expect("sentinel exists");
        let registry_sentinel = root.join("ledger/features/tooling/ledger.toml");
        let registry_before = std::fs::read(&registry_sentinel).expect("registry exists");

        let dir = tempfile::tempdir().expect("tmp");
        let out = dir.path().join("ev.jsonl");
        let outcome = run_scenarios(&root, Some(&out)).expect("run lands");
        assert_eq!(
            outcome.records.len(),
            SCENARIOS.len(),
            "one record per committed scenario"
        );
        // The run must never mutate the committed scenario trees or the
        // real registry (tree scenarios run on temp copies; cargo-test
        // scenarios only read/hash their primary sources).
        assert_eq!(std::fs::read(&sentinel).expect("sentinel"), sentinel_before);
        assert_eq!(
            std::fs::read(&registry_sentinel).expect("registry"),
            registry_before
        );

        let text = std::fs::read_to_string(&out).expect("output exists");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), SCENARIOS.len());
        let expected_modes = [
            "compile-pass",
            "compile-fail",
            "run-pass",
            "compile-pass",
            "compile-fail",
            "run-pass",
            "compile-pass",
            "compile-pass",
            "run-pass",
            "compile-pass",
            "run-pass",
            "compile-fail",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "run-pass",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-pass",
            "run-pass",
            "compile-pass",
            "ui",
            "compile-fail",
            "run-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-pass",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-pass",
            "compile-fail",
            "run-pass",
            "compile-pass",
            "compile-fail",
            "run-pass",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "compile-fail",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
            "run-pass",
        ];
        assert_eq!(expected_modes.len(), SCENARIOS.len());
        let registry = ledger_schema::load_project_registry(&root);
        for (index, line) in lines.iter().enumerate() {
            let record: LedgerEvidence =
                LedgerEvidence::from_jsonl_line(line).expect("record parses strictly");
            assert_eq!(record.schema, EVIDENCE_WIRE_SCHEMA);
            assert_eq!(record.outcome, EvidenceOutcome::Passed, "{record:?}");
            assert_eq!(record.mode, expected_modes[index], "{record:?}");
            assert!(
                record
                    .declared_backends
                    .iter()
                    .any(|b| b == record.backend.as_str()),
                "declared backends must contain the record backend: {record:?}"
            );
            assert_eq!(record.opt, 0);
            assert_eq!(record.revision, "");
            assert_eq!(record.reason, None);
            assert_eq!(record.instructions, None);
            assert_eq!(record.rss_kb, None);
            assert!(
                record.validate().is_empty(),
                "record must validate: {:?} {:?}",
                record.validate(),
                record.name
            );
            for feature in &record.features {
                assert!(
                    registry.registry.feature_by_id(feature).is_some(),
                    "record {} tags unknown feature {feature}",
                    record.name
                );
            }
            // The fixture path is repo-relative and resolves in the real
            // tree, and the recorded hash is the file's real digest.
            let fixture_path = root.join(&record.fixture);
            let digest = FileFixtureFingerprint
                .sha256_hex(&fixture_path)
                .expect("fixture hashes");
            assert_eq!(digest, record.fixture_sha256, "{}", record.name);
        }
        // The two target features are covered exactly as designed.
        let tagged: Vec<&str> = outcome
            .records
            .iter()
            .flat_map(|r| r.features.iter().map(String::as_str))
            .collect();
        assert_eq!(
            tagged.iter().filter(|f| **f == "TOOL-LEDGER-GAPS").count(),
            3
        );
        assert_eq!(
            tagged
                .iter()
                .filter(|f| **f == "TOOL-LEDGER-REGISTRY")
                .count(),
            3
        );
        // Every Rust-test-backed feature the cargo-test scenarios exist
        // for is tagged by at least one record.
        for feature in [
            "TOOL-CLI-EMIT-FLAGS",
            "TOOL-CLI-BACKEND-FLAG",
            "TOOL-CLI-LTO",
            "TOOL-CLI-CGU",
            "TOOL-CLI-DEBUG-INFO",
            "TOOL-CLI-OPT-BISECT",
            "TOOL-CLI-DIAG-JSON",
            "TOOL-LSP-CODE-ACTIONS",
            "CODEGEN-BC-EMIT",
            "CODEGEN-BC-VM",
            "TOOL-TEST-PROP",
            "TOOL-TEST-SNAPSHOT",
            "TOOL-TEST-NO-ICE",
            "TOOL-TEST-RUN-FAIL",
            "TOOL-CLI-OPT-LEVEL",
            "TOOL-TEST-COMPILE-PASS",
            "TOOL-GLYIP-RUN",
            "TOOL-GLYIP-TEST",
            "TOOL-BENCH-COUNTING-ALLOC",
        ] {
            assert!(tagged.contains(&feature), "no record tags {feature}");
        }
        // The compile-fail scenarios' trees are malformed on purpose; the
        // scenario passes when the ledger correctly rejects them, so the
        // record outcome is `passed` (harness compile-fail semantics).
        for name in ["gaps-compile-fail", "registry-compile-fail"] {
            let record = outcome
                .records
                .iter()
                .find(|r| r.name == name)
                .unwrap_or_else(|| panic!("{name} record present"));
            assert_eq!(record.mode, "compile-fail");
            assert_eq!(record.outcome, EvidenceOutcome::Passed);
        }
    }

    #[test]
    fn run_parses_out_flag_and_optional_root() {
        let cmd = crate::parse_args(
            [
                "run".to_string(),
                "--out".to_string(),
                "ev.jsonl".to_string(),
            ]
            .into_iter(),
        )
        .expect("parse");
        assert_eq!(
            cmd,
            crate::Command::Run {
                root: PathBuf::from("."),
                out: Some(PathBuf::from("ev.jsonl")),
            }
        );
        let cmd = crate::parse_args(["run".to_string(), "/tmp/reg".to_string()].into_iter())
            .expect("parse");
        assert_eq!(
            cmd,
            crate::Command::Run {
                root: PathBuf::from("/tmp/reg"),
                out: None,
            }
        );
        let err = crate::parse_args(["run".to_string(), "--out".to_string()].into_iter())
            .expect_err("reject");
        assert!(
            matches!(err, crate::LedgerCliError::RunMissingValue { .. }),
            "{err:?}"
        );
        assert!(crate::usage().contains("glyim-ledger run [ROOT] [--out PATH]"));
    }
}

#[cfg(test)]
mod scenario_selected_tests {
    use super::scenario_selected;

    #[test]
    fn selects_named_scenarios_from_the_list() {
        assert!(scenario_selected("opt-dce", "opt-dce"));
        assert!(scenario_selected("opt-dce", "opt-dce, proc-macro-abi"));
        assert!(!scenario_selected(
            "opt-cfg-simplify",
            "opt-dce,proc-macro-abi"
        ));
        assert!(!scenario_selected("opt-dce", ""));
    }
}
