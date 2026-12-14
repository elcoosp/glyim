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

use std::path::{Path, PathBuf};

use ledger_schema::Backend;

use crate::LedgerCliError;
use crate::compute::{EVIDENCE_WIRE_SCHEMA, EvidenceOutcome, LedgerEvidence};
use crate::evidence::{FileFixtureFingerprint, FixtureFingerprint};

/// Schema tag of the `run` text summary is not versioned separately: the
/// emitted records themselves carry `glyim.evidence/1`.
pub const RUN_SCHEMA: &str = "glyim.ledger-run/1";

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
    let mut records = Vec::with_capacity(SCENARIOS.len());
    for scenario in &SCENARIOS {
        let record =
            execute_scenario(&base, scenario).map_err(|detail| LedgerCliError::RunScenario {
                scenario: scenario.name.to_string(),
                detail,
            })?;
        records.push(record);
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
        }
    }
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
    /// Primary fixture file, relative to the scenario's `tree/`.
    primary: &'static str,
}

/// The committed scenario catalogue (descriptor order = record order).
const SCENARIOS: [Scenario; 6] = [
    Scenario {
        name: "gaps-compile-pass",
        kind: ScenarioKind::GapsCheckPass,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-GAPS"],
        primary: "ledger/gaps/known/0001-scenario.toml",
    },
    Scenario {
        name: "gaps-compile-fail",
        kind: ScenarioKind::GapsCheckFail(ledger_schema::CODE_UNKNOWN_AFFECTS),
        mode: "compile-fail",
        features: &["TOOL-LEDGER-GAPS"],
        primary: "ledger/gaps/known/0001-scenario.toml",
    },
    Scenario {
        name: "gaps-run-pass",
        kind: ScenarioKind::GapsLifecycle,
        mode: "run-pass",
        features: &["TOOL-LEDGER-GAPS"],
        primary: "ledger/features/tooling/ledger.toml",
    },
    Scenario {
        name: "registry-compile-pass",
        kind: ScenarioKind::RegistryCheckPass,
        mode: "compile-pass",
        features: &["TOOL-LEDGER-REGISTRY"],
        primary: "ledger/features/tooling/ledger.toml",
    },
    Scenario {
        name: "registry-compile-fail",
        kind: ScenarioKind::RegistryCheckFail(ledger_schema::CODE_INVENTORY_UNMAPPED),
        mode: "compile-fail",
        features: &["TOOL-LEDGER-REGISTRY"],
        primary: "ledger/features/tooling/ledger.toml",
    },
    Scenario {
        name: "registry-run-pass",
        kind: ScenarioKind::RegistryRunPass,
        mode: "run-pass",
        features: &["TOOL-LEDGER-REGISTRY"],
        primary: "ledger/features/tooling/ledger.toml",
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
fn execute_scenario(base: &Path, scenario: &Scenario) -> Result<LedgerEvidence, String> {
    let dir = base.join(scenario.name);
    let fixture = format!(
        "tools/glyim-ledger/tests/scenarios/{}/tree/{}",
        scenario.name, scenario.primary
    );
    check_manifest(&dir, scenario, &fixture)?;
    let primary_path = dir.join("tree").join(scenario.primary);
    let fixture_sha256 =
        FileFixtureFingerprint
            .sha256_hex(&primary_path)
            .map_err(|err| match err {
                crate::evidence::FingerprintError::NotFound => {
                    format!("primary fixture {} not found", primary_path.display())
                }
                crate::evidence::FingerprintError::Unreadable(detail) => detail,
            })?;

    let temp = temp_scenario_root(scenario.name)?;
    let result = copy_tree(&dir.join("tree"), &temp).and_then(|()| execute_kind(scenario, &temp));
    let _ = std::fs::remove_dir_all(&temp);
    result?;

    let record = LedgerEvidence {
        schema: EVIDENCE_WIRE_SCHEMA.to_string(),
        name: scenario.name.to_string(),
        fixture,
        fixture_sha256,
        revision: String::new(),
        mode: scenario.mode.to_string(),
        outcome: EvidenceOutcome::Passed,
        reason: None,
        backend: Backend::Gam,
        opt: 0,
        features: scenario.features.iter().map(ToString::to_string).collect(),
        declared_backends: vec!["gam".to_string()],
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
    }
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
    use ledger_schema::Backend;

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

    #[test]
    fn run_produces_six_parseable_records_with_real_hashes_and_features() {
        let root = repo_root();
        let dir = tempfile::tempdir().expect("tmp");
        let out = dir.path().join("ev.jsonl");
        let outcome = run_scenarios(&root, Some(&out)).expect("run lands");
        assert_eq!(outcome.records.len(), 6, "six committed scenarios");

        let text = std::fs::read_to_string(&out).expect("output exists");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 6);
        let expected_modes = [
            "compile-pass",
            "compile-fail",
            "run-pass",
            "compile-pass",
            "compile-fail",
            "run-pass",
        ];
        let registry = ledger_schema::load_project_registry(&root);
        for (index, line) in lines.iter().enumerate() {
            let record: LedgerEvidence =
                LedgerEvidence::from_jsonl_line(line).expect("record parses strictly");
            assert_eq!(record.schema, EVIDENCE_WIRE_SCHEMA);
            assert_eq!(record.outcome, EvidenceOutcome::Passed, "{record:?}");
            assert_eq!(record.mode, expected_modes[index], "{record:?}");
            assert_eq!(record.backend, Backend::Gam);
            assert_eq!(record.opt, 0);
            assert_eq!(record.revision, "");
            assert_eq!(record.reason, None);
            assert_eq!(record.instructions, None);
            assert_eq!(record.rss_kb, None);
            assert_eq!(record.declared_backends, vec!["gam".to_string()]);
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
    }

    #[test]
    fn malformed_scenarios_still_yield_passed_records() {
        // The compile-fail scenarios' trees are malformed on purpose; the
        // scenario passes when the ledger correctly rejects them, so the
        // record outcome is `passed` (harness compile-fail semantics).
        let root = repo_root();
        let outcome = run_scenarios(&root, None).expect("run lands");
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

    #[test]
    fn run_never_mutates_the_committed_scenario_trees() {
        let root = repo_root();
        let sentinel = root.join(
            "tools/glyim-ledger/tests/scenarios/gaps-compile-pass/tree/ledger/gaps/known/0001-scenario.toml",
        );
        let before = std::fs::read(&sentinel).expect("sentinel exists");
        let registry_sentinel = root.join("ledger/features/tooling/ledger.toml");
        let registry_before = std::fs::read(&registry_sentinel).expect("registry exists");

        let dir = tempfile::tempdir().expect("tmp");
        run_scenarios(&root, Some(&dir.path().join("ev.jsonl"))).expect("run lands");

        assert_eq!(std::fs::read(&sentinel).expect("sentinel"), before);
        assert_eq!(
            std::fs::read(&registry_sentinel).expect("registry"),
            registry_before
        );
    }
}
