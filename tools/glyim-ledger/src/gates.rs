//! `ledger gates` — the M1.12 release-gate report (plan §6 M1.12, §3.7).
//!
//! The plan's 24 release gates (`RG-01`…`RG-24`) are declared in
//! `ledger/gates.toml` (schema: [`ledger_schema::gates`]); this module is
//! the verdict engine over that declaration: for every declared gate it
//! computes the [`GateVerdict`] the current evidence supports and renders
//! the `glyim.ledger-gates/1` contract or the text table.
//!
//! # Verdict honesty contract (plan M1.12: "unmeasured allowed but
//! displayed")
//!
//! Three verdicts exist, and none of them is invented:
//!
//! - [`GateVerdict::Pass`] — the gate's evidence source exists and its
//!   criterion holds under the current evidence;
//! - [`GateVerdict::Fail`] — the evidence source exists and the criterion
//!   does not hold (the detail line names the counts that miss);
//! - [`GateVerdict::Unmeasured`] — no evidence source records the gate
//!   yet (its declaration says `evidence = "none"`). Unmeasured is
//!   *displayed*, never silently passed, and never failed by itself: the
//!   M1.12 exit gate is "`ledger gates` prints all 24", so the command
//!   exits non-zero only on load/validation diagnostics — release
//!   blocking is the `diff`-style gate's job, and wiring verdicts into CI
//!   blocking is deliberately left to the later RG wiring slices.
//!
//! # Determinism contract (plan C1/M1.13)
//!
//! The engine reads no clock, no environment, no randomness: rows render
//! in registry file order, counts are set-based, diagnostics are sorted
//! and de-duplicated exactly like [`crate::run_check`], and running
//! [`evaluate_gates`] twice on the same inputs yields identical bytes
//! through both renderers (pinned by golden tests).
//!
//! # Seams
//!
//! The declaration seam is [`ledger_schema::GateRegistry`] (loaded by
//! [`ledger_schema::load_gates`]); the evidence seams are the ones the
//! ledger already owns — the M1.8 compute outcome ([`FeatureLevel`]
//! entries) for the `levels` source, the M1.7 gap registry
//! ([`Sourced<GapEntry>`]) for the `gaps` source, and the committed
//! performance measurement document (`perf/measurements.json`, schema
//! `glyim.bench-measurements/1`, loaded through
//! `glyim_bench::measure::load_measurements`) for the
//! `determinism` / `budgets` / `scaling` / `memory` / `ide-latency` /
//! `reproducible` sources, plus the committed supply-chain evidence
//! document (`supply-chain/evidence.json`, schema `glyim.supply-chain/1`)
//! for the `supply-chain` source, the append-only fuzz campaign records
//! (`ledger/evidence/fuzz.jsonl`) for the `fuzz` source, and the
//! differential backend-agreement records
//! (`ledger/evidence/differential.jsonl`) for the `differential` source.
//! The measurement rules compare the recorded
//! for the `supply-chain` source, and the committed platform-matrix record
//! (`platform-matrix/evidence.json`, schema `glyim.platform-matrix/1`) for
//! the `platform-matrix` source — a required target with no record renders
//! `unmeasured` with the missing targets named. The measurement rules compare the recorded
//! numbers against the plan's thresholds and render `unmeasured` when a
//! section, a coverage dimension, or a budget is absent — an unmeasured
//! dimension is never a silent pass. New evidence sources plug in as new
//! [`ledger_schema::GateEvidence`] variants plus one rule arm in
//! [`evaluate_gates`], never as verdict fields.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};

use glyim_bench::measure::{
    CompileTimeEvidence, DeterminismEvidence, IdeLatencyEvidence, Measurements, MemoryEvidence,
    ReproducibilityEvidence, RuntimeEvidence, ScalingEvidence,
};
use ledger_schema::{
    Diagnostic, GapClass, GapEntry, GapStatus, GateEntry, GateEvidence, GateRegistry, Level,
    Severity, Sourced, Tier, load_gates, load_project_registry,
};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::compute::{ComputeOutcome, FeatureLevel, run_compute};
use crate::diff::NaiveDate;
use crate::differential_evidence::{
    DIFFERENTIAL_CORPORA, DIFFERENTIAL_EVIDENCE_REL_PATH, DIFFERENTIAL_OPT_LEVELS,
    DifferentialEvidenceRecord, MIN_GENERATED_PROGRAMS,
};
use crate::fuzz_campaign::{
    FUZZ_CAMPAIGN_REL_PATH, FuzzCampaignRecord, MAX_FUZZ_CAMPAIGN_AGE_DAYS,
};
use crate::ice_evidence::{ICE_EVIDENCE_REL_PATH, IceScanRecord, load_ice_evidence};
use crate::incremental_evidence::{
    INCREMENTAL_EVIDENCE_REL_PATH, IncrementalLatencyRecord, IncrementalSoundnessRecord,
    MIN_INCREMENTAL_SEQUENCES, load_incremental_evidence,
};
use crate::miri_evidence::{MIRI_EVIDENCE_REL_PATH, load_miri_evidence};
use crate::mutation_run::{
    CORE_MUTATION_CRATES, MUTATION_RUN_REL_PATH, MutationRunRecord, load_mutation_runs,
};
use crate::translation_validation_evidence::{
    MAX_TV_UNKNOWN_RATE_PERCENT, MIN_GENERATED_MIR_BODIES, TRANSLATION_VALIDATION_CORPORA,
    TRANSLATION_VALIDATION_EVIDENCE_REL_PATH, TRANSLATION_VALIDATION_GENERATED_CORPUS,
    TranslationValidationEvidenceRecord,
};
use crate::{GapOutcome, run_gaps};

/// Schema tag of the gates output JSON contract.
pub const GATES_REPORT_SCHEMA: &str = "glyim.ledger-gates/1";

/// Diagnostic code for an unreadable or malformed `perf/measurements.json`.
pub const CODE_MEASUREMENTS_INVALID: &str = "LEDGER-MEASUREMENTS-INVALID";

/// Diagnostic code for a malformed `ledger/evidence/fuzz.jsonl` record.
pub const CODE_FUZZ_CAMPAIGN_INVALID: &str = "LEDGER-FUZZ-CAMPAIGN-INVALID";

/// Minimum cumulative fuzz CPU-hours required by RG-01.
pub const MIN_FUZZ_CPU_HOURS: f64 = 1000.0;

/// Trailing fuzz window that must be clean for RG-01.
pub const CLEAN_FUZZ_TAIL_CPU_HOURS: f64 = 100.0;

/// Diagnostic code for a malformed `ledger/evidence/differential.jsonl`
/// record.
pub const CODE_DIFFERENTIAL_EVIDENCE_INVALID: &str = "LEDGER-DIFFERENTIAL-EVIDENCE-INVALID";

/// Diagnostic code for a malformed
/// `ledger/evidence/translation-validation.jsonl` record.
pub const CODE_TRANSLATION_VALIDATION_EVIDENCE_INVALID: &str =
    "LEDGER-TRANSLATION-VALIDATION-EVIDENCE-INVALID";

/// Path of the RG-14 incremental latency calibration document.
pub const INCREMENTAL_BUDGETS_PATH: &str = "perf/incremental-budgets.toml";
/// Schema tag of the incremental latency calibration document.
pub const INCREMENTAL_BUDGETS_SCHEMA: &str = "glyim.incremental-budgets/1";

/// The plan's RG-12 scaling budget (fitted exponent `<= 1.2`).
pub const MAX_SCALING_EXPONENT: f64 = 1.2;

/// The plan's RG-16 IDE latency budgets, in milliseconds.
pub const IDE_DIAGNOSTICS_P95_BUDGET_MS: f64 = 100.0;
/// The plan's RG-16 completion p95 budget, in milliseconds.
pub const IDE_COMPLETION_P95_BUDGET_MS: f64 = 50.0;

/// Path of the committed supply-chain evidence document (RG-18).
pub const SUPPLY_CHAIN_EVIDENCE_PATH: &str = "supply-chain/evidence.json";
/// Path of the committed signed-artifact record (RG-18).
pub const SUPPLY_CHAIN_SIGNED_PATH: &str = "supply-chain/signed-artifacts.json";
/// Schema tag of the supply-chain evidence document.
pub const SUPPLY_CHAIN_SCHEMA: &str = "glyim.supply-chain/1";
/// Schema tag of the signed-artifact record.
pub const SIGNED_ARTIFACTS_SCHEMA: &str = "glyim.signed-artifacts/1";
/// Signature scheme recorded for each signed artifact.
pub const SIGNED_ARTIFACT_SCHEME: &str = "ed25519";
/// Repo-local Ed25519 test public key (`scripts/sign-artifacts.py`, the
/// public RFC 8032 test vector 1 pair). Pinned here so a record cannot
/// re-point the verifier at a different key without touching the gate.
pub const RELEASE_SIGNING_PUBLIC_KEY_HEX: &str =
    "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

/// Path of the committed platform-matrix record (RG-19).
pub const PLATFORM_MATRIX_EVIDENCE_PATH: &str = "platform-matrix/evidence.json";
/// Schema tag of the platform-matrix record.
pub const PLATFORM_MATRIX_SCHEMA: &str = "glyim.platform-matrix/1";
/// The required targets and the minimum core-feature level each must reach
/// (plan RG-19 / ADR-0015): Tier-1 at L4, Tier-2 at L3.
pub const PLATFORM_MATRIX_REQUIREMENTS: [(&str, &str, Level); 4] = [
    ("linux-x86_64", "Tier-1", Level::L4),
    ("linux-aarch64", "Tier-1", Level::L4),
    ("macos-aarch64", "Tier-1", Level::L4),
    ("windows-x86_64", "Tier-2", Level::L3),
];

/// The thread counts the plan's RG-04 determinism matrix requires.
pub const DETERMINISM_THREADS: [u64; 5] = [1, 2, 4, 8, 16];

/// The seven synthetic generator families RG-12 must fit.
pub const SCALING_GENERATORS: [&str; 7] = [
    "wide", "deep", "generic", "trait", "match", "macro", "closure",
];

/// The verdict the engine computed for one declared gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GateVerdict {
    /// The gate's evidence source exists and its criterion holds.
    Pass,
    /// The evidence source exists and the criterion does not hold.
    Fail,
    /// No evidence source records this gate yet (displayed, not failed).
    Unmeasured,
}

impl GateVerdict {
    /// Canonical wire and table spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Unmeasured => "unmeasured",
        }
    }
}

/// One declared gate with its computed verdict and the deterministic
/// detail line explaining the verdict (the JSON contract's entry shape).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateVerdictRow {
    /// Stable gate ID (`RG-NN`).
    pub id: String,
    /// The plan's gate name.
    pub title: String,
    /// The measurable pass condition (echoed from the declaration).
    pub criterion: String,
    /// The evidence source consulted for the verdict.
    pub evidence: GateEvidence,
    /// The computed verdict.
    pub verdict: GateVerdict,
    /// Counts or the honest absence note behind the verdict.
    pub detail: String,
}

/// Result of a full `ledger gates` run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatesOutcome {
    /// Load/validation diagnostics (declaration, registry, policy,
    /// evidence), sorted and de-duplicated.
    pub diagnostics: Vec<Diagnostic>,
    /// One row per declared gate, in declaration order.
    pub rows: Vec<GateVerdictRow>,
    /// Gates loaded from the declaration (0 when it failed to load).
    pub gates: usize,
    /// Rows whose verdict is [`GateVerdict::Fail`].
    pub failing: usize,
    /// Rows whose verdict is [`GateVerdict::Unmeasured`].
    pub unmeasured: usize,
}

impl GatesOutcome {
    /// Number of error-severity diagnostics.
    #[must_use]
    pub fn errors(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
    }

    /// True when no error-severity diagnostic was produced. Verdicts do
    /// not enter this: `fail` rows are report content (the M1.12 exit
    /// gate is "prints all 24", see the module docs), not command exit
    /// codes.
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.errors() == 0
    }
}

// -- engine -----------------------------------------------------------------

/// Inputs every gate rule may consult.
///
/// `root` is the project root the declaration was loaded from and is the
/// anchor for the filesystem-backed evidence sources (error-code registry,
/// surface ratchets, spec rules, stdlib sources, stability policy). The
/// level and gap sources keep the already-loaded in-memory outcomes so the
/// report and `ledger compute`/`gaps` can never disagree.
#[derive(Debug, Clone, Copy)]
pub struct GateInputs<'a> {
    /// Project root the evidence files are read from.
    pub root: &'a Path,
    /// The M1.8 compute outcome (per-feature readiness levels).
    pub levels: &'a [FeatureLevel],
    /// The M1.7 gap registry (open gaps, classes, witness debt).
    pub gaps: &'a [Sourced<GapEntry>],
    /// The committed performance measurement document (`perf/measurements.json`).
    pub measurements: Option<&'a Measurements>,
    /// Valid fuzz campaign records read from `ledger/evidence/fuzz.jsonl`.
    pub fuzz_campaigns: &'a [FuzzCampaignRecord],
    /// Malformed campaign-record errors (each one already a diagnostic).
    pub fuzz_errors: &'a [String],
    /// Valid differential backend-agreement records read from
    /// `ledger/evidence/differential.jsonl`.
    pub differential_records: &'a [DifferentialEvidenceRecord],
    /// Malformed differential-record errors (each one already a diagnostic).
    pub differential_errors: &'a [String],
    /// Valid translation-validation records read from
    /// `ledger/evidence/translation-validation.jsonl`.
    pub translation_validation_records: &'a [TranslationValidationEvidenceRecord],
    /// Malformed translation-validation-record errors (each one already a
    /// diagnostic).
    pub translation_validation_errors: &'a [String],
    /// Reference date the recency windows are evaluated against.
    pub as_of: NaiveDate,
}

/// Computes one [`GateVerdictRow`] per declared gate.
///
/// The rule arms are per [`GateEvidence`] source; `None` renders
/// [`GateVerdict::Unmeasured`] with the honest absence note. Rows keep
/// declaration order — the plan's RG-01…RG-24 order — so consumers never
/// re-sort.
#[must_use]
pub fn evaluate_gates(registry: &GateRegistry, inputs: &GateInputs<'_>) -> Vec<GateVerdictRow> {
    registry
        .gates
        .iter()
        .map(|gate| evaluate_gate(gate, inputs))
        .collect()
}

/// Verdict for a single declared gate (the per-gate arm of
/// [`evaluate_gates`]).
fn evaluate_gate(gate: &GateEntry, inputs: &GateInputs<'_>) -> GateVerdictRow {
    let (verdict, detail) = match gate.evidence {
        GateEvidence::None => (
            GateVerdict::Unmeasured,
            "no evidence source records this gate yet".to_string(),
        ),
        GateEvidence::Levels => levels_gate_verdict(inputs.levels),
        GateEvidence::Gaps => gaps_gate_verdict(inputs.gaps),
        GateEvidence::Diagnostics => diagnostics_gate_verdict(inputs.root),
        GateEvidence::Surface => surface_gate_verdict(inputs.root),
        GateEvidence::Spec => spec_gate_verdict(inputs.root),
        GateEvidence::Stdlib => stdlib_gate_verdict(inputs.root),
        GateEvidence::Tooling => tooling_gate_verdict(inputs.levels),
        GateEvidence::Stability => stability_gate_verdict(inputs.root),
        GateEvidence::Fuzz => {
            fuzz_gate_verdict(inputs.fuzz_campaigns, inputs.fuzz_errors, inputs.as_of)
        }
        GateEvidence::NoIce => {
            no_ice_gate_verdict(inputs.root, inputs.fuzz_campaigns, inputs.fuzz_errors)
        }
        GateEvidence::Differential => {
            backend_agreement_gate_verdict(inputs.differential_records, inputs.differential_errors)
        }
        GateEvidence::TranslationValidation => optimizer_validity_gate_verdict(
            inputs.translation_validation_records,
            inputs.translation_validation_errors,
        ),
        GateEvidence::IncrementalSoundness => incremental_soundness_gate_verdict(inputs.root),
        GateEvidence::IncrementalLatency => incremental_latency_gate_verdict(inputs.root),
        GateEvidence::Mutation => mutation_gate_verdict(inputs.root),
        GateEvidence::SupplyChain => supply_chain_gate_verdict(inputs.root),
        GateEvidence::PlatformMatrix => platform_matrix_gate_verdict(inputs.root),
        GateEvidence::Determinism => {
            determinism_gate_verdict(inputs.measurements.and_then(|m| m.determinism.as_ref()))
        }
        GateEvidence::Budgets => {
            budgets_gate_verdict(inputs.measurements.and_then(|m| m.compile_time.as_ref()))
        }
        GateEvidence::Scaling => {
            scaling_gate_verdict(inputs.measurements.and_then(|m| m.scaling.as_ref()))
        }
        GateEvidence::Memory => {
            memory_gate_verdict(inputs.measurements.and_then(|m| m.memory.as_ref()))
        }
        GateEvidence::Runtime => {
            runtime_gate_verdict(inputs.measurements.and_then(|m| m.runtime.as_ref()))
        }
        GateEvidence::IdeLatency => {
            ide_latency_gate_verdict(inputs.measurements.and_then(|m| m.ide_latency.as_ref()))
        }
        GateEvidence::Reproducible => {
            reproducible_gate_verdict(inputs.measurements.and_then(|m| m.reproducibility.as_ref()))
        }
    };
    GateVerdictRow {
        id: gate.id.clone(),
        title: gate.title.clone(),
        criterion: gate.criterion.clone(),
        evidence: gate.evidence,
        verdict,
        detail,
    }
}

/// Rule arm for the `levels` evidence source (plan RG-09: "all core and
/// std features ≥ L4; core ≥ L5").
///
/// The second clause is evaluated against the same computed levels the
/// first clause uses: an L5 target can only be met when the compute
/// engine's hardening axes are measured, so a core feature stuck below L5
/// is reported as a fail naming the unmeasured axes — never as an
/// unmeasured gate (the *gate's* measurement exists; it is the levels
/// that miss).
fn levels_gate_verdict(levels: &[FeatureLevel]) -> (GateVerdict, String) {
    if levels.is_empty() {
        return (
            GateVerdict::Unmeasured,
            "no readiness entries to evaluate".to_string(),
        );
    }
    let core_std = levels
        .iter()
        .filter(|entry| matches!(entry.tier, Tier::Core | Tier::Std))
        .count();
    if core_std == 0 {
        return (
            GateVerdict::Unmeasured,
            "no core or std features in the readiness registry".to_string(),
        );
    }
    let below_l4: Vec<&FeatureLevel> = levels
        .iter()
        .filter(|entry| {
            matches!(entry.tier, Tier::Core | Tier::Std)
                && (entry.computed_level as usize) < (Level::L4 as usize)
        })
        .collect();
    if !below_l4.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} core/std feature(s) below L4 (e.g. {})",
                below_l4.len(),
                below_l4
                    .iter()
                    .take(3)
                    .map(|entry| entry.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
    let core_below_l5: Vec<&FeatureLevel> = levels
        .iter()
        .filter(|entry| {
            matches!(entry.tier, Tier::Core)
                && (entry.computed_level as usize) < (Level::L5 as usize)
        })
        .collect();
    if !core_below_l5.is_empty() {
        let hardening_note = core_below_l5
            .iter()
            .flat_map(|entry| entry.missing.iter())
            .find(|reason| reason.starts_with("L5:"))
            .map_or_else(String::new, |reason| format!(" — {reason}"));
        return (
            GateVerdict::Fail,
            format!(
                "{} core feature(s) below L5 — L5 hardening axes are unmet or unmeasured \
                 (e.g. {}){hardening_note}",
                core_below_l5.len(),
                core_below_l5
                    .iter()
                    .take(3)
                    .map(|entry| entry.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
    (
        GateVerdict::Pass,
        "every core/std feature at target".to_string(),
    )
}

/// Rule arm for the `gaps` evidence source (plan RG-10: "0 open class-b
/// gaps; every class-a gap has diagnostic + docs; witness debt = 0").
///
/// The registry holds only *open* gaps (closed ones retire their entry),
/// so every counted entry is open by construction.
fn gaps_gate_verdict(gaps: &[Sourced<GapEntry>]) -> (GateVerdict, String) {
    let class_b = gaps.iter().filter(|g| g.entry.class == GapClass::B).count();
    let class_a_without_diagnostic = gaps
        .iter()
        .filter(|g| g.entry.class == GapClass::A && g.entry.expect.is_none())
        .count();
    let witness_debt = gaps
        .iter()
        .filter(|g| g.entry.status == GapStatus::Unwitnessed)
        .count();
    let detail = format!(
        "{class_b} open class-b gap(s); {class_a_without_diagnostic} class-a gap(s) \
         without a pinned diagnostic; {witness_debt} unwitnessed gap(s)"
    );
    if class_b == 0 && class_a_without_diagnostic == 0 && witness_debt == 0 {
        (GateVerdict::Pass, detail)
    } else {
        (GateVerdict::Fail, detail)
    }
}

/// Rule arm for the `determinism` evidence source (plan RG-04: "byte-identical
/// outputs across threads {1,2,4,8,16}, hash seeds, path prefixes, two
/// machines").
///
/// Coverage is checked before identity: a matrix that did not actually cover
/// a dimension is `unmeasured`, never a pass on the dimensions it did cover.
fn determinism_gate_verdict(evidence: Option<&DeterminismEvidence>) -> (GateVerdict, String) {
    let Some(evidence) = evidence else {
        return (
            GateVerdict::Unmeasured,
            "no determinism measurement recorded".to_string(),
        );
    };
    let mut missing = Vec::new();
    let covered_threads: Vec<u64> = DETERMINISM_THREADS
        .iter()
        .copied()
        .filter(|thread| evidence.threads.contains(thread))
        .collect();
    if covered_threads.len() != DETERMINISM_THREADS.len() {
        missing.push("threads {1,2,4,8,16}");
    }
    let mut seeds = evidence.seeds.clone();
    seeds.sort_unstable();
    seeds.dedup();
    if seeds.len() < 2 {
        missing.push(">=2 hash seeds");
    }
    let mut prefixes = evidence.path_prefixes.clone();
    prefixes.sort();
    prefixes.dedup();
    if prefixes.len() < 2 {
        missing.push(">=2 path prefixes");
    }
    let mut machines = evidence.machines.clone();
    machines.sort();
    machines.dedup();
    if machines.len() < 2 {
        missing.push("two machines");
    }
    if !missing.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!(
                "determinism measured over {} case(s); missing: {}",
                evidence.cases,
                missing.join(", ")
            ),
        );
    }
    if evidence.cases == 0 {
        return (
            GateVerdict::Fail,
            "0 determinism case(s) compared across the covered matrix".to_string(),
        );
    }
    if evidence.identical {
        (
            GateVerdict::Pass,
            format!(
                "{} case(s) byte-identical across {} thread count(s), {} seed(s), \
                 {} path prefix(es), {} machine(s) (digest {})",
                evidence.cases,
                covered_threads.len(),
                seeds.len(),
                prefixes.len(),
                machines.len(),
                evidence.digest
            ),
        )
    } else {
        (
            GateVerdict::Fail,
            format!(
                "{} determinism case(s) produced non-identical output",
                evidence.cases
            ),
        )
    }
}

/// Rule arm for the `budgets` evidence source (plan RG-11: "all benchmarks
/// within budget (instruction count)").
///
/// Instruction counts are the gated quantity. `llvm-ir` is the
/// deterministic host-independent proxy (emitted LLVM IR instruction count);
/// `perf` / `callgrind` are accepted retired-instruction counters. A
/// wall-only host reports `unmeasured`, naming why, instead of comparing a
/// wall-clock number against an instruction budget, and an unknown source
/// label cannot pass as an instruction count.
fn budgets_gate_verdict(evidence: Option<&CompileTimeEvidence>) -> (GateVerdict, String) {
    let Some(evidence) = evidence else {
        return (
            GateVerdict::Unmeasured,
            "no compile-time budget measurement recorded".to_string(),
        );
    };
    if evidence.entries.is_empty() {
        return (
            GateVerdict::Unmeasured,
            "no benchmark program measured".to_string(),
        );
    }
    let zero_mean = evidence
        .entries
        .iter()
        .filter(|entry| entry.instructions_mean == Some(0))
        .count();
    if zero_mean > 0 {
        return (
            GateVerdict::Unmeasured,
            format!("{zero_mean} benchmark(s) recorded a zero instruction count"),
        );
    }
    let unmeasured = evidence
        .entries
        .iter()
        .filter(|entry| entry.instructions_mean.is_none())
        .count();
    if evidence.source == "wall" || unmeasured > 0 {
        return (
            GateVerdict::Unmeasured,
            format!(
                "instruction counts not measured (source `{}`); {unmeasured} of {} benchmark(s) have no instruction count",
                evidence.source,
                evidence.entries.len()
            ),
        );
    }
    if !matches!(evidence.source.as_str(), "llvm-ir" | "perf" | "callgrind") {
        return (
            GateVerdict::Unmeasured,
            format!(
                "unknown instruction-count source `{}` (expected `llvm-ir`, `perf`, or `callgrind`)",
                evidence.source
            ),
        );
    }
    let unbudgeted = evidence
        .entries
        .iter()
        .filter(|entry| entry.budget_instructions.is_none_or(|budget| budget == 0))
        .count();
    if unbudgeted > 0 {
        return (
            GateVerdict::Unmeasured,
            format!("{unbudgeted} benchmark(s) have no committed instruction budget"),
        );
    }
    let over: Vec<&str> = evidence
        .entries
        .iter()
        .filter(|entry| {
            matches!(
                (entry.instructions_mean, entry.budget_instructions),
                (Some(actual), Some(budget)) if actual > budget
            )
        })
        .map(|entry| entry.program.as_str())
        .collect();
    if over.is_empty() {
        (
            GateVerdict::Pass,
            format!(
                "{} benchmark(s) within instruction budget",
                evidence.entries.len()
            ),
        )
    } else {
        (
            GateVerdict::Fail,
            format!(
                "{} benchmark(s) over instruction budget (e.g. {})",
                over.len(),
                over.iter().take(3).copied().collect::<Vec<_>>().join(", ")
            ),
        )
    }
}

/// Rule arm for the `scaling` evidence source (plan RG-12: "fitted
/// complexity exponent <= 1.2 on every scaling generator").
fn scaling_gate_verdict(evidence: Option<&ScalingEvidence>) -> (GateVerdict, String) {
    let Some(evidence) = evidence else {
        return (
            GateVerdict::Unmeasured,
            "no scaling measurement recorded".to_string(),
        );
    };
    let missing: Vec<&str> = SCALING_GENERATORS
        .iter()
        .copied()
        .filter(|generator| {
            !evidence.entries.iter().any(|entry| {
                entry.generator == *generator && entry.exponent.is_some() && entry.points >= 2
            })
        })
        .collect();
    if !missing.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!("no scaling fit for: {}", missing.join(", ")),
        );
    }
    let over: Vec<&str> = evidence
        .entries
        .iter()
        .filter(|entry| entry.exponent.is_some_and(|e| e > MAX_SCALING_EXPONENT))
        .map(|entry| entry.generator.as_str())
        .collect();
    if over.is_empty() {
        let max = evidence
            .entries
            .iter()
            .filter_map(|entry| entry.exponent)
            .fold(f64::MIN, f64::max);
        (
            GateVerdict::Pass,
            format!("every generator fits exponent <= {MAX_SCALING_EXPONENT} (max {max:.3})"),
        )
    } else {
        (
            GateVerdict::Fail,
            format!(
                "{} generator(s) exceed exponent {MAX_SCALING_EXPONENT}: {}",
                over.len(),
                over.iter().take(3).copied().collect::<Vec<_>>().join(", ")
            ),
        )
    }
}

/// Rule arm for the `memory` evidence source (plan RG-13: "peak RSS within
/// budget on corpus").
///
/// The peak RSS itself is recorded even when no budget is calibrated yet;
/// the verdict stays `unmeasured` until every measured program carries a
/// committed budget, so an uncalibrated budget can never silently pass.
fn memory_gate_verdict(evidence: Option<&MemoryEvidence>) -> (GateVerdict, String) {
    let Some(evidence) = evidence else {
        return (
            GateVerdict::Unmeasured,
            "no memory measurement recorded".to_string(),
        );
    };
    if evidence.entries.is_empty() {
        return (
            GateVerdict::Unmeasured,
            "no corpus program measured".to_string(),
        );
    }
    if let Some(entry) = evidence.entries.iter().find(|entry| entry.peak_rss_kb == 0) {
        return (
            GateVerdict::Unmeasured,
            format!(
                "benchmark `{}` recorded a zero peak RSS; measurement did not run",
                entry.program
            ),
        );
    }
    let peak = evidence
        .entries
        .iter()
        .map(|entry| entry.peak_rss_kb)
        .max()
        .unwrap_or(0);
    let unbudgeted = evidence
        .entries
        .iter()
        .filter(|entry| entry.budget_rss_kb.is_none_or(|budget| budget == 0))
        .count();
    if unbudgeted > 0 {
        return (
            GateVerdict::Unmeasured,
            format!(
                "{} corpus program(s) measured (peak {peak} KiB); {unbudgeted} have no RSS budget",
                evidence.entries.len()
            ),
        );
    }
    let over: Vec<&str> = evidence
        .entries
        .iter()
        .filter(|entry| {
            entry
                .budget_rss_kb
                .is_some_and(|budget| entry.peak_rss_kb > budget)
        })
        .map(|entry| entry.program.as_str())
        .collect();
    if over.is_empty() {
        (
            GateVerdict::Pass,
            format!(
                "{} corpus program(s) within RSS budget (peak {peak} KiB)",
                evidence.entries.len()
            ),
        )
    } else {
        (
            GateVerdict::Fail,
            format!(
                "{} program(s) over RSS budget (e.g. {})",
                over.len(),
                over.iter().take(3).copied().collect::<Vec<_>>().join(", ")
            ),
        )
    }
}

/// Rule arm for the `runtime` evidence source (plan RG-15: "geo-mean
/// runtime within cal. of reference implementations on the runtime
/// benchmark set").
///
/// The calibrated quantity is the geometric mean of the per-benchmark
/// `generated / reference` runtime ratios, compared with the committed
/// `max_geo_mean_ratio` calibration. An absent calibration, an empty set,
/// or a zero reference mean renders `unmeasured` (never a silent pass).
fn runtime_gate_verdict(evidence: Option<&RuntimeEvidence>) -> (GateVerdict, String) {
    let Some(evidence) = evidence else {
        return (
            GateVerdict::Unmeasured,
            "no generated-code runtime measurement recorded".to_string(),
        );
    };
    if evidence.entries.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!(
                "no runtime benchmark measured against {}",
                evidence.reference
            ),
        );
    }
    let Some(budget) = evidence.max_geo_mean_ratio else {
        return (
            GateVerdict::Unmeasured,
            format!(
                "{} runtime benchmark(s) measured against {}; no calibrated \
                 geo-mean ratio budget",
                evidence.entries.len(),
                evidence.reference
            ),
        );
    };
    if let Some(entry) = evidence.entries.iter().find(|entry| entry.mean_ns == 0) {
        return (
            GateVerdict::Unmeasured,
            format!(
                "benchmark `{}` recorded a zero generated mean; runtime not measured",
                entry.program
            ),
        );
    }
    if let Some(entry) = evidence
        .entries
        .iter()
        .find(|entry| entry.reference_mean_ns == 0)
    {
        return (
            GateVerdict::Unmeasured,
            format!(
                "benchmark `{}` recorded a zero reference mean; ratio undefined",
                entry.program
            ),
        );
    }
    let log_sum: f64 = evidence
        .entries
        .iter()
        .map(|entry| (entry.mean_ns as f64 / entry.reference_mean_ns as f64).ln())
        .sum();
    let geo_mean = (log_sum / evidence.entries.len() as f64).exp();
    let detail = format!(
        "{} runtime benchmark(s) vs {}: geo-mean ratio {geo_mean:.3} (budget {budget:.3})",
        evidence.entries.len(),
        evidence.reference
    );
    if geo_mean <= budget {
        (GateVerdict::Pass, detail)
    } else {
        (GateVerdict::Fail, detail)
    }
}

/// Rule arm for the `ide-latency` evidence source (plan RG-16: "LSP p95:
/// diagnostics <= 100 ms (single-body edit), completion <= 50 ms").
fn ide_latency_gate_verdict(evidence: Option<&IdeLatencyEvidence>) -> (GateVerdict, String) {
    let Some(evidence) = evidence else {
        return (
            GateVerdict::Unmeasured,
            "no IDE latency measurement recorded".to_string(),
        );
    };
    if evidence.samples == 0 {
        return (
            GateVerdict::Fail,
            "0 latency sample(s) recorded; p95 is unmeasured".to_string(),
        );
    }
    let detail = format!(
        "p95 diagnostics {:.1} ms (budget {IDE_DIAGNOSTICS_P95_BUDGET_MS:.0} ms), \
         completion {:.1} ms (budget {IDE_COMPLETION_P95_BUDGET_MS:.0} ms) over {} sample(s)",
        evidence.diagnostics_p95_ms, evidence.completion_p95_ms, evidence.samples
    );
    if evidence.diagnostics_p95_ms <= IDE_DIAGNOSTICS_P95_BUDGET_MS
        && evidence.completion_p95_ms <= IDE_COMPLETION_P95_BUDGET_MS
    {
        (GateVerdict::Pass, detail)
    } else {
        (GateVerdict::Fail, detail)
    }
}

/// Rule arm for the `reproducible` evidence source (plan RG-17:
/// "bit-identical artifacts from two independent builds").
fn reproducible_gate_verdict(evidence: Option<&ReproducibilityEvidence>) -> (GateVerdict, String) {
    let Some(evidence) = evidence else {
        return (
            GateVerdict::Unmeasured,
            "no reproducible-build measurement recorded".to_string(),
        );
    };
    if evidence.builds < 2 {
        return (
            GateVerdict::Unmeasured,
            format!(
                "{} build(s) recorded; two independent builds required",
                evidence.builds
            ),
        );
    }
    if evidence.artifacts.is_empty() {
        return (GateVerdict::Unmeasured, "no artifacts recorded".to_string());
    }
    let mismatched: Vec<&str> = evidence
        .artifacts
        .iter()
        .filter(|artifact| {
            let mut digests = artifact.digests.clone();
            digests.sort();
            digests.dedup();
            artifact.digests.len() < 2 || digests.len() != 1
        })
        .map(|artifact| artifact.name.as_str())
        .collect();
    if mismatched.is_empty() {
        (
            GateVerdict::Pass,
            format!(
                "{} artifact(s) bit-identical across {} independent builds",
                evidence.artifacts.len(),
                evidence.builds
            ),
        )
    } else {
        (
            GateVerdict::Fail,
            format!(
                "{} artifact(s) differ across builds (e.g. {})",
                mismatched.len(),
                mismatched
                    .iter()
                    .take(3)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    }
}

/// A human-size sample of up to three names for a deterministic detail line.
fn sample_names<S: AsRef<str>>(names: &[S]) -> String {
    let picked: Vec<&str> = names.iter().take(3).map(AsRef::as_ref).collect();
    if picked.is_empty() {
        "none".to_string()
    } else {
        picked.join(", ")
    }
}

/// Rule arm for the `diagnostics` evidence source (plan RG-06: "every error
/// code documented (`--explain`), has >= 1 negative fixture, spans valid,
/// ordering deterministic").
///
/// The registry and the compile-fail fixture declarations are both on disk
/// (`crates/glyim-diag/errors/codes.toml`, `//@ expect-error-code:`), so
/// documentation and negative-fixture coverage are computed exactly. Span
/// validity and deterministic ordering are measured by exercising the live
/// `glyim-diag` pipeline (`run_diagnostics_quality_probe`): the probe checks
/// spans against attached source, proves the validator rejects an
/// out-of-bounds span, and runs the batch through both ordering faces in
/// several insertion orders. A miss in any measured clause fails the gate.
fn diagnostics_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let codes = match crate::error_codes::registered_codes(root) {
        Ok(codes) => codes,
        Err(message) => {
            return (
                GateVerdict::Unmeasured,
                format!("cannot read the error-code registry: {message}"),
            );
        }
    };
    if codes.is_empty() {
        return (
            GateVerdict::Unmeasured,
            "error-code registry declares no codes".to_string(),
        );
    }
    let declared: BTreeSet<String> = crate::error_codes::fixture_declared_codes(root)
        .into_iter()
        .map(|(code, _)| code)
        .collect();
    let known: BTreeSet<&str> = codes.iter().map(|code| code.display.as_str()).collect();
    let undocumented: Vec<&str> = codes
        .iter()
        .filter(|code| !code.documented)
        .map(|code| code.display.as_str())
        .collect();
    let uncovered: Vec<&str> = codes
        .iter()
        .filter(|code| !declared.contains(&code.display))
        .map(|code| code.display.as_str())
        .collect();
    let unregistered: Vec<&str> = declared
        .iter()
        .filter(|code| !known.contains(code.as_str()))
        .map(String::as_str)
        .collect();
    let total = codes.len();
    if !undocumented.is_empty() || !uncovered.is_empty() || !unregistered.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{}/{total} error code(s) documented (--explain); {}/{total} have >= 1 negative fixture; \
                 {} fixture-declared code(s) unregistered (examples: documented missing=[{}], \
                 fixture missing=[{}], unregistered=[{}])",
                total - undocumented.len(),
                total - uncovered.len(),
                unregistered.len(),
                sample_names(&undocumented),
                sample_names(&uncovered),
                sample_names(&unregistered),
            ),
        );
    }
    let prefix = format!(
        "{total}/{total} error code(s) documented (--explain) and covered by >= 1 negative fixture"
    );
    match glyim_diag::run_diagnostics_quality_probe() {
        Ok(report) => (
            GateVerdict::Pass,
            format!(
                "{prefix}; span validity verified on {} span(s) with out-of-bounds rejection \
                 exercised; ordering deterministic across {} sink and {} sort permutation(s)",
                report.spans_checked,
                report.sink_permutations_checked,
                report.sort_permutations_checked,
            ),
        ),
        Err(message) => (
            GateVerdict::Fail,
            format!("{prefix}; diagnostics quality probe failed: {message}"),
        ),
    }
}

/// Rule arm for the `tooling` evidence source (plan RG-22: "`glyip`, LSP,
/// formatter features at their `target_level`").
fn tooling_gate_verdict(levels: &[FeatureLevel]) -> (GateVerdict, String) {
    let tooling: Vec<&FeatureLevel> = levels
        .iter()
        .filter(|entry| entry.tier == Tier::Tooling)
        .collect();
    if tooling.is_empty() {
        return (
            GateVerdict::Unmeasured,
            "no tooling features in the readiness registry".to_string(),
        );
    }
    let below: Vec<&FeatureLevel> = tooling
        .iter()
        .copied()
        .filter(|entry| (entry.computed_level as usize) < (entry.target_level as usize))
        .collect();
    let ids: Vec<String> = below.iter().map(|entry| entry.id.clone()).collect();
    let detail = format!(
        "{}/{} tooling feature(s) at target_level; {} below (examples: {})",
        tooling.len() - below.len(),
        tooling.len(),
        below.len(),
        sample_names(&ids),
    );
    if below.is_empty() {
        (GateVerdict::Pass, detail)
    } else {
        (GateVerdict::Fail, detail)
    }
}

/// Count allow-listed panic sites from `ledger/panic-allowlist.toml` when
/// present (`[[allow]]` entries); an absent file is an empty allow-list, not
/// an error.
fn panic_allowlist_entries(root: &Path) -> Result<usize, String> {
    let path = root.join("ledger").join("panic-allowlist.toml");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };
    let value: toml::Value =
        toml::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(value
        .get("allow")
        .and_then(toml::Value::as_array)
        .map_or(0, Vec::len))
}

/// Rule arm for the `surface` evidence source (plan RG-07: "`unwrap/expect/
/// panic` outside allow-list = 0; `unsafe` only in allow-listed modules,
/// each Miri-clean").
///
/// The panic count reuses the M0.6 metrics scanner (test regions stripped)
/// and the unsafe count reuses the CT-8 ratchet against
/// `ledger/unsafe-allowlist.toml`. Miri-clean status is read from
/// `ledger/evidence/miri.jsonl`: every allow-listed crate must have a
/// newest record with zero UB errors, else the gate is `unmeasured`
/// (missing crate) or `fail` (UB reported / malformed store).
fn surface_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let allowlist_path = root.join("ledger").join("unsafe-allowlist.toml");
    let allowlist = match glyim_metrics::UnsafeAllowlist::load(&allowlist_path) {
        Ok(allowlist) => allowlist,
        Err(message) => {
            return (
                GateVerdict::Unmeasured,
                format!("cannot load ledger/unsafe-allowlist.toml: {message}"),
            );
        }
    };
    let allowed_panic = match panic_allowlist_entries(root) {
        Ok(count) => count,
        Err(message) => {
            return (
                GateVerdict::Unmeasured,
                format!("cannot read ledger/panic-allowlist.toml: {message}"),
            );
        }
    };
    let metrics = glyim_metrics::scan_tree(root);
    let panic_macros = glyim_metrics::count_panic_sites(root);
    let panic_sites = metrics.unwrap_count + panic_macros;
    let outside_panic = panic_sites.saturating_sub(allowed_panic);
    let unsafe_outside = glyim_metrics::count_unsafe_outside_allowlist(root, &allowlist);
    let miri = load_miri_evidence(root);
    if !miri.errors.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} invalid Miri evidence record(s) in {MIRI_EVIDENCE_REL_PATH} (first: {})",
                miri.errors.len(),
                miri.errors[0]
            ),
        );
    }
    let allowed_crates = allowlist.allowed_crates();
    let mut missing: Vec<&str> = Vec::new();
    let mut ub_crates: Vec<&str> = Vec::new();
    for crate_name in &allowed_crates {
        let newest = miri
            .records
            .iter()
            .filter(|record| record.crate_name == *crate_name)
            .max_by_key(|record| record.finished_date());
        match newest {
            None => missing.push(crate_name),
            Some(record) if record.ub_errors > 0 => ub_crates.push(crate_name),
            Some(_) => {}
        }
    }
    let miri_status = if !ub_crates.is_empty() {
        format!("Miri reported UB in {}", ub_crates.join(", "))
    } else if !missing.is_empty() {
        format!("no Miri-clean record for {}", missing.join(", "))
    } else {
        format!(
            "{}/{} allow-listed crate(s) Miri-clean",
            allowed_crates.len(),
            allowed_crates.len()
        )
    };
    let detail = format!(
        "{outside_panic} unwrap/expect/panic site(s) outside tests and the {allowed_panic}-entry \
         panic allow-list ({} unwrap/expect + {panic_macros} panic{}); {} unsafe item(s) outside the \
         {}-crate unsafe allow-list; {miri_status}",
        metrics.unwrap_count,
        "!",
        unsafe_outside.total,
        allowed_crates.len(),
    );
    if outside_panic > 0 || unsafe_outside.total > 0 || !ub_crates.is_empty() {
        (GateVerdict::Fail, detail)
    } else if !missing.is_empty() {
        (GateVerdict::Unmeasured, detail)
    } else if metrics.rust_files == 0 {
        (
            GateVerdict::Unmeasured,
            format!("{detail}; no Rust source files scanned"),
        )
    } else {
        (GateVerdict::Pass, detail)
    }
}

/// The GAM / language-reference rule registry, generated from the feature
/// registry and evidence store by `scripts/gen-spec-rules.py`.
const SPEC_RULE_REGISTRY: &str = "ledger/spec-rules.toml";

/// Rule arm for the `spec` evidence source (plan RG-20: ">= 95% of GAM and
/// language-reference rules have a positive and a negative test").
///
/// The rule registry (`ledger/spec-rules.toml`, `[[rule]]` entries with
/// `id`, `positive`, `negative` test counts) is derived from the
/// language-reference feature IDs in `ledger/features/lang/` and the
/// committed evidence store. A missing or empty registry is `unmeasured`
/// rather than passed.
fn spec_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let path = root.join(SPEC_RULE_REGISTRY);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (
                GateVerdict::Unmeasured,
                format!(
                    "no spec rule registry at {SPEC_RULE_REGISTRY} (the GAM spec and \
                     language-reference rule IDs do not exist yet)"
                ),
            );
        }
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("cannot read {SPEC_RULE_REGISTRY}: {err}"),
            );
        }
    };
    let value: toml::Value = match toml::from_str(&text) {
        Ok(value) => value,
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("{SPEC_RULE_REGISTRY}: {err}"),
            );
        }
    };
    let rules = value
        .get("rule")
        .and_then(toml::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let total = rules.len();
    if total == 0 {
        return (
            GateVerdict::Unmeasured,
            format!("{SPEC_RULE_REGISTRY} declares no [[rule]] entries"),
        );
    }
    let mut covered = 0usize;
    let mut uncovered = Vec::new();
    for rule in &rules {
        let positive = rule
            .get("positive")
            .and_then(toml::Value::as_integer)
            .unwrap_or(0)
            > 0;
        let negative = rule
            .get("negative")
            .and_then(toml::Value::as_integer)
            .unwrap_or(0)
            > 0;
        if positive && negative {
            covered += 1;
        } else {
            uncovered.push(
                rule.get("id")
                    .and_then(toml::Value::as_str)
                    .unwrap_or("<unnamed>")
                    .to_string(),
            );
        }
    }
    let pass = covered * 100 >= total * 95;
    let detail = format!(
        "{covered}/{total} GAM/language-reference rule(s) have a positive and a negative test \
         ({}%, target >= 95%)",
        covered * 100 / total
    );
    if pass {
        (GateVerdict::Pass, detail)
    } else {
        (
            GateVerdict::Fail,
            format!("{detail}; uncovered: {}", sample_names(&uncovered)),
        )
    }
}

/// True when the top-level declaration named `item` in a stdlib `.g` file
/// is immediately preceded (attribute lines skipped) by a `///` or `/**`
/// doc comment.
fn stdlib_item_documented(source: &str, item: &str) -> bool {
    let lines: Vec<&str> = source.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        if line.trim().is_empty() || line.starts_with(char::is_whitespace) {
            continue;
        }
        let body = line.strip_prefix("pub ").unwrap_or(line);
        // An `extern "C" fn` declaration is a top-level item too, so drop the
        // `extern "<abi>" ` prefix before matching the declaration keyword.
        let body = body
            .strip_prefix("extern ")
            .and_then(|rest| rest.split_once(' ').map(|(_, tail)| tail))
            .unwrap_or(body);
        let Some(rest) = [
            "fn ", "struct ", "enum ", "trait ", "type ", "const ", "static ", "macro ",
        ]
        .iter()
        .find_map(|keyword| body.strip_prefix(keyword)) else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '!')
            .collect();
        if name.trim_end_matches('!') != item.trim_end_matches('!') {
            continue;
        }
        let mut back = index;
        while back > 0 {
            back -= 1;
            let previous = lines[back].trim();
            if previous.starts_with("#[") {
                continue;
            }
            if previous.starts_with("///") || previous.starts_with("/**") {
                return true;
            }
            break;
        }
    }
    false
}

/// Path of the committed stdlib benchmark evidence document (RG-21).
pub const STDLIB_BENCH_PATH: &str = "perf/stdlib-bench.json";

/// Schema tag of the stdlib benchmark evidence document.
pub const STDLIB_BENCH_SCHEMA: &str = "glyim.stdlib-bench/1";

/// Committed stdlib benchmark evidence (RG-21): one measured wall-clock mean
/// and its committed budget per stdlib benchmark program.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StdlibBenchDocument {
    schema: String,
    entries: Vec<StdlibBenchEntry>,
}

/// One stdlib benchmark program's measured mean and budget.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StdlibBenchEntry {
    benchmark: String,
    source: String,
    wall_mean_ns: u64,
    budget_wall_mean_ns: u64,
}

/// Identifier tokens referenced by one fixture source. Lexed with the
/// compiler's own lexer so comments and string literals never count as a
/// reference.
fn fixture_identifiers(source: &str) -> BTreeSet<String> {
    glyim_frontend::lex(source, glyim_span::FileId::from_usize(0))
        .tokens
        .into_iter()
        .filter(|token| token.kind == glyim_syntax::SyntaxKind::Ident)
        .map(|token| token.text.to_string())
        .collect()
}

/// Every identifier referenced by at least one fixture that passed in a
/// positive mode in the committed evidence store (`ledger/evidence/*.jsonl`).
///
/// A fixture can only exercise stdlib code when it ran and passed; negative
/// modes and ignored/failed records are excluded, and non-`.g` records
/// (Rust unit tests cited in the store) are not stdlib fixtures.
fn stdlib_fixture_references(root: &Path) -> BTreeSet<String> {
    use crate::compute::{EvidenceOutcome, EvidenceSource, ProjectEvidenceSource};

    let batch = ProjectEvidenceSource::new(root, None).load();
    let mut sources: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut references = BTreeSet::new();
    for record in &batch.records {
        if record.outcome != EvidenceOutcome::Passed {
            continue;
        }
        if record.mode != "compile-pass" && record.mode != "run-pass" {
            continue;
        }
        if !Path::new(&record.fixture)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("g"))
        {
            continue;
        }
        let source = sources
            .entry(record.fixture.clone())
            .or_insert_with(|| fs::read_to_string(root.join(&record.fixture)).ok());
        if let Some(text) = source {
            references.extend(fixture_identifiers(text));
        }
    }
    references
}

/// The stdlib benchmark-budget clause of RG-21: every committed benchmark
/// entry must carry a budget its measured mean does not exceed.
///
/// A missing, unreadable or malformed document is `unmeasured` (never a
/// silent pass); an empty suite, a missing fixture, a zero budget, or an
/// over-budget mean fails.
fn stdlib_bench_clause(root: &Path) -> (GateVerdict, String) {
    let path = root.join(STDLIB_BENCH_PATH);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (
                GateVerdict::Unmeasured,
                format!("no stdlib benchmark evidence at {STDLIB_BENCH_PATH}"),
            );
        }
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("unreadable {STDLIB_BENCH_PATH}: {err}"),
            );
        }
    };
    let document: StdlibBenchDocument = match serde_json::from_str(&text) {
        Ok(document) => document,
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("malformed {STDLIB_BENCH_PATH}: {err}"),
            );
        }
    };
    if document.schema != STDLIB_BENCH_SCHEMA {
        return (
            GateVerdict::Unmeasured,
            format!(
                "{STDLIB_BENCH_PATH}: schema tag is {:?}, expected {STDLIB_BENCH_SCHEMA:?}",
                document.schema
            ),
        );
    }
    if document.entries.is_empty() {
        return (
            GateVerdict::Fail,
            format!("{STDLIB_BENCH_PATH} declares no benchmark entries"),
        );
    }
    let mut over = Vec::new();
    let mut missing = Vec::new();
    for entry in &document.entries {
        if !root.join(&entry.source).is_file() {
            missing.push(entry.source.clone());
        }
        if entry.budget_wall_mean_ns == 0 || entry.wall_mean_ns > entry.budget_wall_mean_ns {
            over.push(entry.benchmark.clone());
        }
    }
    let total = document.entries.len();
    if !missing.is_empty() || !over.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{}/{total} stdlib benchmark(s) within budget; {} missing source (examples: {}); \
                 {} over budget (examples: {})",
                total - over.len(),
                missing.len(),
                sample_names(&missing),
                over.len(),
                sample_names(&over),
            ),
        );
    }
    (
        GateVerdict::Pass,
        format!("{total}/{total} stdlib benchmark(s) within budget"),
    )
}

/// Rule arm for the `stdlib` evidence source (plan RG-21: "100% public items
/// documented and tested; stdlib benchmark suite has budgets").
///
/// Three clauses are measured:
/// - documentation: every inventory item (`stdlib.<crate>.<module>.<item>`)
///   is doc-commented in its `.g` source;
/// - item-level test coverage: every item's identifier is referenced by at
///   least one fixture that passed in a positive mode in the committed
///   evidence store (`ledger/evidence/*.jsonl`);
/// - benchmark budgets: every entry in the committed stdlib benchmark
///   document (`perf/stdlib-bench.json`) has a budget its measured mean does
///   not exceed.
///
/// Any undocumented or untested item, or an over-budget benchmark, fails the
/// gate naming the counts; a clean surface with no benchmark document is
/// `unmeasured` rather than passed.
fn stdlib_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let loaded = load_project_registry(root);
    let mut keys: BTreeSet<String> = BTreeSet::new();
    for feature in loaded.registry.features() {
        for key in &feature.entry.inventory {
            if key.starts_with("stdlib.") {
                keys.insert(key.clone());
            }
        }
    }
    let total = keys.len();
    if total == 0 {
        return (
            GateVerdict::Unmeasured,
            "no stdlib public items in the feature inventory".to_string(),
        );
    }
    let references = stdlib_fixture_references(root);
    let mut cache: BTreeMap<PathBuf, Option<String>> = BTreeMap::new();
    let mut documented = 0usize;
    let mut undocumented = Vec::new();
    let mut tested = 0usize;
    let mut untested = Vec::new();
    for key in &keys {
        let mut parts = key.split('.');
        let _stdlib = parts.next();
        let crate_short = parts.next().unwrap_or_default();
        let module = parts.next().unwrap_or_default();
        let item = parts.next().unwrap_or_default();
        let Some(path) = ledger_schema::STDLIB_LIB_DIRS
            .iter()
            .find(|(_, short)| *short == crate_short)
            .map(|(dir, _)| root.join(dir).join(format!("{module}.g")))
        else {
            undocumented.push(key.clone());
            untested.push(key.clone());
            continue;
        };
        let source = cache
            .entry(path.clone())
            .or_insert_with(|| fs::read_to_string(&path).ok());
        match source {
            Some(text) if stdlib_item_documented(text, item) => documented += 1,
            _ => undocumented.push(key.clone()),
        }
        if references.contains(item) {
            tested += 1;
        } else {
            untested.push(key.clone());
        }
    }
    let (bench_verdict, bench_detail) = stdlib_bench_clause(root);
    let detail = format!(
        "{documented}/{total} stdlib public item(s) documented; {} undocumented (examples: {}); \
         {tested}/{total} stdlib public item(s) referenced by a passing fixture; {} untested \
         (examples: {}); benchmark budgets: {bench_detail}",
        undocumented.len(),
        sample_names(&undocumented),
        untested.len(),
        sample_names(&untested),
    );
    if !undocumented.is_empty() || !untested.is_empty() {
        (GateVerdict::Fail, detail)
    } else if bench_verdict == GateVerdict::Unmeasured {
        (GateVerdict::Unmeasured, detail)
    } else {
        (bench_verdict, detail)
    }
}

/// Collect every `.toml` file under `dir` in sorted order.
fn collect_toml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_toml_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "toml") {
            out.push(path);
        }
    }
}

/// Count public language-surface features (tier `core` or `std`) and how
/// many carry a `stability = "stable" | "unstable"` tag.
fn count_stability_tags(root: &Path) -> (usize, usize) {
    let mut paths = Vec::new();
    collect_toml_files(&root.join("ledger").join("features"), &mut paths);
    paths.sort();
    let mut tagged = 0usize;
    let mut surface = 0usize;
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = toml::from_str::<toml::Value>(&text) else {
            continue;
        };
        let Some(features) = value.get("feature").and_then(toml::Value::as_array) else {
            continue;
        };
        for feature in features {
            let tier = feature
                .get("tier")
                .and_then(toml::Value::as_str)
                .unwrap_or_default();
            if tier != "core" && tier != "std" {
                continue;
            }
            surface += 1;
            let tag = feature
                .get("stability")
                .and_then(toml::Value::as_str)
                .unwrap_or_default();
            if tag == "stable" || tag == "unstable" {
                tagged += 1;
            }
        }
    }
    (tagged, surface)
}

/// Rule arm for the `stability` evidence source (plan RG-23: "edition policy
/// written; public language surface tagged stable/unstable").
fn stability_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let policy_path = root.join("docs").join("edition-policy.md");
    let policy_written = fs::read_to_string(&policy_path).is_ok_and(|text| !text.trim().is_empty());
    let (tagged, surface) = count_stability_tags(root);
    let detail = format!(
        "edition policy {}; {tagged}/{surface} public language/std feature(s) tagged \
         stable/unstable",
        if policy_written {
            "written"
        } else {
            "not written (docs/edition-policy.md missing)"
        },
    );
    if policy_written && surface > 0 && tagged == surface {
        (GateVerdict::Pass, detail)
    } else {
        (GateVerdict::Fail, detail)
    }
}

/// Rule arm for the `no-ice` evidence source (plan RG-01: "0 ICEs over the
/// full fuzz corpus + generated programs; >= 1000 cumulative CPU-hours of
/// fuzzing, last 100 CPU-hours clean").
///
/// The newest `glyim.ice-scan/1` record in `ledger/evidence/ice.jsonl`
/// must report zero ICEs and cover at least every file currently in
/// `fuzz/corpus/`. The cumulative fuzz CPU-hours and the cleanliness of the
/// trailing 100 CPU-hours are read from the same campaign records the RG-24
/// gate consumes (`ledger/evidence/fuzz.jsonl`).
fn no_ice_gate_verdict(
    root: &Path,
    campaigns: &[FuzzCampaignRecord],
    fuzz_errors: &[String],
) -> (GateVerdict, String) {
    let scan = load_ice_evidence(root);
    if !scan.errors.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} invalid ICE scan record(s) in {ICE_EVIDENCE_REL_PATH} (first: {})",
                scan.errors.len(),
                scan.errors[0]
            ),
        );
    }
    if scan.records.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!("no ICE scan records in {ICE_EVIDENCE_REL_PATH}"),
        );
    }
    let scan_key = |record: &IceScanRecord| {
        record
            .finished_date()
            .map(NaiveDate::to_days)
            .unwrap_or(i64::MIN)
    };
    let Some(newest) = scan.records.iter().max_by_key(|record| scan_key(record)) else {
        return (
            GateVerdict::Unmeasured,
            format!("no ICE scan records in {ICE_EVIDENCE_REL_PATH}"),
        );
    };
    let scanned_corpus = u64::from(newest.corpus_files);
    let scanned_generated = u64::from(newest.generated_programs);
    let scanned_programs = scanned_corpus + scanned_generated;
    let scan_summary = format!(
        "newest ICE scan ({}): {} ICE(s) over {scanned_programs} program(s) \
         ({scanned_corpus} corpus file(s) + {scanned_generated} generated)",
        newest.finished_at, newest.ices
    );
    let corpus_on_disk = count_files_under(&root.join("fuzz").join("corpus"));
    if scanned_corpus < corpus_on_disk as u64 {
        return (
            GateVerdict::Fail,
            format!(
                "{scan_summary}; scan covered {scanned_corpus} of {corpus_on_disk} fuzz corpus file(s) — rescan required"
            ),
        );
    }
    if newest.ices > 0 {
        return (
            GateVerdict::Fail,
            format!("{scan_summary}; zero ICEs required"),
        );
    }
    if scanned_programs == 0 {
        return (
            GateVerdict::Fail,
            format!("{scan_summary}; scan covered 0 program(s) — nothing was tested"),
        );
    }
    if !fuzz_errors.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{scan_summary}; {} invalid fuzz campaign record(s) in {FUZZ_CAMPAIGN_REL_PATH} (first: {})",
                fuzz_errors.len(),
                fuzz_errors[0]
            ),
        );
    }
    if campaigns.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{scan_summary}; no fuzz campaign records in {FUZZ_CAMPAIGN_REL_PATH}; \
                 cumulative fuzz 0.00 CPU-hours of {MIN_FUZZ_CPU_HOURS:.0} required"
            ),
        );
    }
    let cumulative_seconds: f64 = campaigns.iter().map(|record| record.cpu_seconds).sum();
    let cumulative_hours = cumulative_seconds / 3600.0;
    let mut ordered: Vec<&FuzzCampaignRecord> = campaigns.iter().collect();
    ordered.sort_by_key(|record| {
        (
            Reverse(
                record
                    .finished_date()
                    .map(NaiveDate::to_days)
                    .unwrap_or(i64::MIN),
            ),
            Reverse(record.campaign.clone()),
            Reverse(record.target.clone()),
        )
    });
    let mut tail_seconds = 0.0;
    let mut tail_findings = 0u64;
    for record in ordered {
        if tail_seconds >= CLEAN_FUZZ_TAIL_CPU_HOURS * 3600.0 {
            break;
        }
        tail_seconds += record.cpu_seconds;
        tail_findings += u64::from(record.findings);
    }
    let tail_covered = tail_seconds >= CLEAN_FUZZ_TAIL_CPU_HOURS * 3600.0;
    let mut failures: Vec<String> = Vec::new();
    if cumulative_hours < MIN_FUZZ_CPU_HOURS {
        failures.push(format!(
            "cumulative fuzz {cumulative_hours:.2} CPU-hours of {MIN_FUZZ_CPU_HOURS:.0} required"
        ));
    }
    if !tail_covered {
        failures.push(format!(
            "last {CLEAN_FUZZ_TAIL_CPU_HOURS:.0} CPU-hours not covered (only {cumulative_hours:.2} recorded, {tail_findings} finding(s))"
        ));
    } else if tail_findings > 0 {
        failures.push(format!(
            "last {CLEAN_FUZZ_TAIL_CPU_HOURS:.0} CPU-hours recorded {tail_findings} finding(s)"
        ));
    }
    if failures.is_empty() {
        (
            GateVerdict::Pass,
            format!(
                "{scan_summary}; cumulative fuzz {cumulative_hours:.2} CPU-hours >= {MIN_FUZZ_CPU_HOURS:.0}; \
                 last {CLEAN_FUZZ_TAIL_CPU_HOURS:.0} CPU-hours clean"
            ),
        )
    } else {
        (
            GateVerdict::Fail,
            format!("{scan_summary}; {}", failures.join("; ")),
        )
    }
}

/// Number of regular files under `dir` (used to bound how much of
/// `fuzz/corpus/` an ICE scan must have covered). Missing directories count
/// as zero.
fn count_files_under(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                count_files_under(&path)
            } else {
                1
            }
        })
        .sum()
}

/// Rule arm for the `fuzz` evidence source (plan RG-24: "Fuzz farm running
/// on main; findings triaged < 7 days").
///
/// Pass only when the newest campaign (the campaign of the newest record)
/// finished within [`MAX_FUZZ_CAMPAIGN_AGE_DAYS`] of `as_of` and recorded
/// zero findings across all its target records. An absent store is
/// `unmeasured` (no campaign has ever run); a malformed record fails the
/// gate with the first parse error named.
fn fuzz_gate_verdict(
    campaigns: &[FuzzCampaignRecord],
    errors: &[String],
    as_of: NaiveDate,
) -> (GateVerdict, String) {
    if !errors.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} invalid campaign record(s) in {FUZZ_CAMPAIGN_REL_PATH} (first: {})",
                errors.len(),
                errors[0]
            ),
        );
    }
    if campaigns.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!("no fuzz campaign records in {FUZZ_CAMPAIGN_REL_PATH}"),
        );
    }
    // Deterministic newest record: by finish date, then campaign id, then
    // target so ties never depend on file order.
    let key = |record: &FuzzCampaignRecord| {
        (
            record
                .finished_date()
                .map(NaiveDate::to_days)
                .unwrap_or(i64::MIN),
            record.campaign.clone(),
            record.target.clone(),
        )
    };
    let Some(newest) = campaigns.iter().max_by(|a, b| key(a).cmp(&key(b))) else {
        return (
            GateVerdict::Unmeasured,
            format!("no fuzz campaign records in {FUZZ_CAMPAIGN_REL_PATH}"),
        );
    };
    let campaign = &newest.campaign;
    let mut finished = newest
        .finished_date()
        .unwrap_or_else(|| NaiveDate::new_unchecked(1970, 1, 1));
    let mut targets = 0usize;
    let mut findings = 0u64;
    let mut campaign_seconds = 0.0f64;
    for record in campaigns.iter().filter(|r| &r.campaign == campaign) {
        targets += 1;
        findings += u64::from(record.findings);
        campaign_seconds += record.cpu_seconds;
        if let Some(date) = record.finished_date() {
            if date > finished {
                finished = date;
            }
        }
    }
    if campaign_seconds <= 0.0 {
        return (
            GateVerdict::Fail,
            format!(
                "newest campaign {campaign} recorded 0.00 CPU-seconds across {targets} target \
                 record(s) — zero fuzzing is not a clean campaign"
            ),
        );
    }
    let age_days = as_of.to_days() - finished.to_days();
    if age_days < 0 {
        return (
            GateVerdict::Fail,
            format!(
                "newest campaign {campaign} finished {} is in the future (as of {})",
                finished.to_iso(),
                as_of.to_iso()
            ),
        );
    }
    if findings > 0 {
        return (
            GateVerdict::Fail,
            format!(
                "newest campaign {campaign} finished {} ({age_days} day(s) ago) recorded \
                 {findings} finding(s) across {targets} target record(s) — findings must be \
                 triaged within {MAX_FUZZ_CAMPAIGN_AGE_DAYS} days",
                finished.to_iso()
            ),
        );
    }
    if age_days > MAX_FUZZ_CAMPAIGN_AGE_DAYS {
        return (
            GateVerdict::Fail,
            format!(
                "newest campaign {campaign} finished {} ({age_days} day(s) ago) is stale — \
                 older than the {MAX_FUZZ_CAMPAIGN_AGE_DAYS}-day triage window",
                finished.to_iso()
            ),
        );
    }
    (
        GateVerdict::Pass,
        format!(
            "newest campaign {campaign} finished {} ({age_days} day(s) ago) is clean across \
             {targets} target record(s), within the {MAX_FUZZ_CAMPAIGN_AGE_DAYS}-day window",
            finished.to_iso()
        ),
    )
}

/// Rule arm for the `differential` evidence source (plan RG-02: "0
/// disagreements GAM vs LLVM-O0 vs LLVM-O2 over all fixtures and >= 1M
/// generated programs per release candidate").
///
/// For every corpus × opt-level slice named by the criterion
/// ([`DIFFERENTIAL_CORPORA`] × [`DIFFERENTIAL_OPT_LEVELS`]) the newest
/// record is selected (by finish date, then compared count, then opt
/// level so ties never depend on file order). The gate passes only when
/// every slice exists, recorded zero disagreements, and the newest run
/// compared at least [`MIN_GENERATED_PROGRAMS`] generated programs. An
/// absent store is `unmeasured`; a malformed record, a missing slice, a
/// disagreement, or a generated-program shortfall fails with the precise
/// counts.
fn backend_agreement_gate_verdict(
    records: &[DifferentialEvidenceRecord],
    errors: &[String],
) -> (GateVerdict, String) {
    if !errors.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} invalid differential record(s) in {DIFFERENTIAL_EVIDENCE_REL_PATH} (first: {})",
                errors.len(),
                errors[0]
            ),
        );
    }
    if records.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!("no differential evidence records in {DIFFERENTIAL_EVIDENCE_REL_PATH}"),
        );
    }
    let key = |record: &DifferentialEvidenceRecord| {
        (
            record
                .finished_date()
                .map(NaiveDate::to_days)
                .unwrap_or(i64::MIN),
            record.compared,
            record.opt_level,
        )
    };
    let mut compared_total: u64 = 0;
    let mut generated: u64 = 0;
    for corpus in DIFFERENTIAL_CORPORA {
        for opt_level in DIFFERENTIAL_OPT_LEVELS {
            let newest = records
                .iter()
                .filter(|r| r.corpus == corpus && r.opt_level == opt_level)
                .max_by(|a, b| key(a).cmp(&key(b)));
            let Some(record) = newest else {
                return (
                    GateVerdict::Fail,
                    format!(
                        "missing differential record for corpus {corpus} at -O{opt_level} in \
                         {DIFFERENTIAL_EVIDENCE_REL_PATH}"
                    ),
                );
            };
            if record.compared == 0 {
                return (
                    GateVerdict::Fail,
                    format!(
                        "{corpus} at -O{opt_level}: 0 programs compared — nothing was tested \
                         (finished {})",
                        record.finished_at
                    ),
                );
            }
            if record.disagreements > 0 {
                return (
                    GateVerdict::Fail,
                    format!(
                        "{corpus} at -O{opt_level}: {} disagreement(s) over {} compared \
                         fixture(s) (finished {})",
                        record.disagreements, record.compared, record.finished_at
                    ),
                );
            }
            compared_total += u64::from(record.compared);
            generated = generated.max(record.generated_programs);
        }
    }
    if generated < MIN_GENERATED_PROGRAMS {
        return (
            GateVerdict::Fail,
            format!(
                "0 disagreement(s) over {compared_total} compared program(s) \
                 (fixtures + generated, run-pass + run-fail at -O0 and -O2), but {generated} generated program(s) \
                 compared < {MIN_GENERATED_PROGRAMS} required per release candidate"
            ),
        );
    }
    (
        GateVerdict::Pass,
        format!(
            "0 disagreement(s) over {compared_total} compared program(s) \
             (fixtures + generated, run-pass + run-fail at -O0 and -O2) and {generated} generated program(s) \
             (>= {MIN_GENERATED_PROGRAMS})"
        ),
    )
}

/// Rule arm for the `translation-validation` evidence source (plan RG-03:
/// "0 translation-validation violations on the optimization pipeline over
/// fixtures + >= 1M generated MIR bodies; TV unknown rate <= cal.").
///
/// For every fixture corpus ([`TRANSLATION_VALIDATION_CORPORA`]) the newest
/// record is selected (by finish date, then body count so ties never depend
/// on file order). The gate passes only when every corpus exists with zero
/// violations and an unknown rate within [`MAX_TV_UNKNOWN_RATE_PERCENT`],
/// and the newest generated-MIR record validated at least
/// [`MIN_GENERATED_MIR_BODIES`] bodies. An absent store is `unmeasured`; a
/// malformed record, missing corpus, violation, unknown-rate overrun, or
/// generated-body shortfall fails with the precise counts.
fn optimizer_validity_gate_verdict(
    records: &[TranslationValidationEvidenceRecord],
    errors: &[String],
) -> (GateVerdict, String) {
    if !errors.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} invalid translation-validation record(s) in \
                 {TRANSLATION_VALIDATION_EVIDENCE_REL_PATH} (first: {})",
                errors.len(),
                errors[0]
            ),
        );
    }
    if records.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!(
                "no translation-validation evidence records in \
                 {TRANSLATION_VALIDATION_EVIDENCE_REL_PATH}"
            ),
        );
    }
    let key = |record: &TranslationValidationEvidenceRecord| {
        (
            record
                .finished_date()
                .map(NaiveDate::to_days)
                .unwrap_or(i64::MIN),
            record.bodies,
        )
    };
    let newest_for = |corpus: &str| {
        records
            .iter()
            .filter(|record| record.corpus == corpus)
            .max_by(|a, b| key(a).cmp(&key(b)))
    };
    let mut validated_total: u64 = 0;
    for corpus in TRANSLATION_VALIDATION_CORPORA {
        let Some(record) = newest_for(corpus) else {
            return (
                GateVerdict::Fail,
                format!(
                    "missing translation-validation record for corpus {corpus} in \
                     {TRANSLATION_VALIDATION_EVIDENCE_REL_PATH}"
                ),
            );
        };
        if record.bodies == 0 {
            return (
                GateVerdict::Fail,
                format!(
                    "{corpus}: 0 bodies validated — nothing was tested (finished {})",
                    record.finished_at
                ),
            );
        }
        if record.violations > 0 {
            return (
                GateVerdict::Fail,
                format!(
                    "{corpus}: {} translation-validation violation(s) over {} bodies \
                     (finished {})",
                    record.violations, record.bodies, record.finished_at
                ),
            );
        }
        if u128::from(record.unknowns) * 100
            > u128::from(MAX_TV_UNKNOWN_RATE_PERCENT) * u128::from(record.bodies)
        {
            return (
                GateVerdict::Fail,
                format!(
                    "{corpus}: unknown rate {}/{} exceeds {MAX_TV_UNKNOWN_RATE_PERCENT}% \
                     (finished {})",
                    record.unknowns, record.bodies, record.finished_at
                ),
            );
        }
        validated_total = validated_total.saturating_add(record.bodies);
    }
    let Some(generated) = newest_for(TRANSLATION_VALIDATION_GENERATED_CORPUS) else {
        return (
            GateVerdict::Fail,
            format!(
                "missing translation-validation record for corpus \
                 {TRANSLATION_VALIDATION_GENERATED_CORPUS} in \
                 {TRANSLATION_VALIDATION_EVIDENCE_REL_PATH}"
            ),
        );
    };
    if generated.bodies == 0 {
        return (
            GateVerdict::Fail,
            format!(
                "{TRANSLATION_VALIDATION_GENERATED_CORPUS}: 0 bodies validated — nothing was \
                 tested (finished {})",
                generated.finished_at
            ),
        );
    }
    if generated.violations > 0 {
        return (
            GateVerdict::Fail,
            format!(
                "{TRANSLATION_VALIDATION_GENERATED_CORPUS}: {} translation-validation \
                 violation(s) over {} generated bodies (finished {})",
                generated.violations, generated.bodies, generated.finished_at
            ),
        );
    }
    if u128::from(generated.unknowns) * 100
        > u128::from(MAX_TV_UNKNOWN_RATE_PERCENT) * u128::from(generated.bodies)
    {
        return (
            GateVerdict::Fail,
            format!(
                "{TRANSLATION_VALIDATION_GENERATED_CORPUS}: unknown rate {}/{} exceeds \
                 {MAX_TV_UNKNOWN_RATE_PERCENT}% (finished {})",
                generated.unknowns, generated.bodies, generated.finished_at
            ),
        );
    }
    if generated.generated_bodies < MIN_GENERATED_MIR_BODIES {
        return (
            GateVerdict::Fail,
            format!(
                "0 translation-validation violation(s) over {validated_total} fixture body/bodies, \
                 but {} generated MIR body/bodies validated < {MIN_GENERATED_MIR_BODIES} \
                 required per release candidate",
                generated.generated_bodies
            ),
        );
    }
    (
        GateVerdict::Pass,
        format!(
            "0 translation-validation violation(s) over {validated_total} fixture body/bodies \
             (run-pass + run-fail) and {} generated MIR body/bodies (>= {MIN_GENERATED_MIR_BODIES}), \
             unknown rate within {MAX_TV_UNKNOWN_RATE_PERCENT}%",
            generated.generated_bodies
        ),
    )
}

/// `perf/incremental-budgets.toml` — the calibrated RG-14 thresholds.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IncrementalBudgets {
    schema: String,
    min_crate_loc: u64,
    max_body_edit_check_ms: u64,
    max_build_to_exe_s: u64,
}

/// Rule arm for the `incremental-soundness` evidence source (plan RG-05:
/// "10k random edit sequences: incremental == clean (diagnostics + object
/// bytes)").
///
/// The newest record (by finish date, then sequences, then edits) must cover
/// at least [`MIN_INCREMENTAL_SEQUENCES`] sequences with zero diagnostic
/// mismatches and zero object-byte mismatches. An absent store is
/// `unmeasured`; a malformed record or a short/failing run fails with the
/// precise counts.
fn incremental_soundness_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let load = load_incremental_evidence(root);
    if !load.errors.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} invalid incremental evidence record(s) in {INCREMENTAL_EVIDENCE_REL_PATH} \
                 (first: {})",
                load.errors.len(),
                load.errors[0]
            ),
        );
    }
    if load.soundness.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!("no incremental-soundness records in {INCREMENTAL_EVIDENCE_REL_PATH}"),
        );
    }
    let key = |record: &IncrementalSoundnessRecord| {
        (
            record
                .finished_date()
                .map(NaiveDate::to_days)
                .unwrap_or(i64::MIN),
            record.sequences,
            record.edits,
        )
    };
    let newest = load
        .soundness
        .iter()
        .max_by(|a, b| key(a).cmp(&key(b)))
        .unwrap_or(&load.soundness[0]);
    if newest.sequences < MIN_INCREMENTAL_SEQUENCES {
        return (
            GateVerdict::Fail,
            format!(
                "{} sequence(s) < {MIN_INCREMENTAL_SEQUENCES} required (finished {})",
                newest.sequences, newest.finished_at
            ),
        );
    }
    if newest.diagnostic_mismatches > 0 || newest.object_mismatches > 0 {
        return (
            GateVerdict::Fail,
            format!(
                "{} diagnostic mismatch(es) and {} object-byte mismatch(es) across {} edit(s) \
                 (finished {})",
                newest.diagnostic_mismatches,
                newest.object_mismatches,
                newest.edits,
                newest.finished_at
            ),
        );
    }
    (
        GateVerdict::Pass,
        format!(
            "{} sequence(s), {} edit(s), {} object-byte comparison(s): 0 diagnostic and 0 \
             object-byte mismatches (seed {})",
            newest.sequences, newest.edits, newest.object_comparisons, newest.seed
        ),
    )
}

/// Rule arm for the `incremental-latency` evidence source (plan RG-14:
/// "Body-only edit: check <= cal. ms, debug build-to-exe <= cal. s on 50k-LOC
/// crate").
///
/// Calibration comes from `perf/incremental-budgets.toml` (measured baseline
/// × 2 headroom, the same contract as the RG-11/RG-13 budgets). The newest
/// record (by finish date, then edits) must measure the required crate size
/// and stay within both calibrated bounds. A missing calibration or store is
/// `unmeasured`; an undersized crate or a miss fails with the measured and
/// budgeted numbers named.
fn incremental_latency_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let budgets_path = root.join(INCREMENTAL_BUDGETS_PATH);
    let text = match fs::read_to_string(&budgets_path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (
                GateVerdict::Unmeasured,
                format!("no incremental latency calibration at {INCREMENTAL_BUDGETS_PATH}"),
            );
        }
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("unreadable incremental latency calibration: {err}"),
            );
        }
    };
    let budgets: IncrementalBudgets = match toml::from_str(&text) {
        Ok(budgets) => budgets,
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("malformed incremental latency calibration: {err}"),
            );
        }
    };
    if budgets.schema != INCREMENTAL_BUDGETS_SCHEMA {
        return (
            GateVerdict::Unmeasured,
            format!(
                "{INCREMENTAL_BUDGETS_PATH}: unexpected schema `{}`",
                budgets.schema
            ),
        );
    }
    let load = load_incremental_evidence(root);
    if !load.errors.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} invalid incremental evidence record(s) in {INCREMENTAL_EVIDENCE_REL_PATH} \
                 (first: {})",
                load.errors.len(),
                load.errors[0]
            ),
        );
    }
    if load.latency.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!("no incremental-latency records in {INCREMENTAL_EVIDENCE_REL_PATH}"),
        );
    }
    let key = |record: &IncrementalLatencyRecord| {
        (
            record
                .finished_date()
                .map(NaiveDate::to_days)
                .unwrap_or(i64::MIN),
            record.edits,
        )
    };
    let newest = load
        .latency
        .iter()
        .max_by(|a, b| key(a).cmp(&key(b)))
        .unwrap_or(&load.latency[0]);
    if newest.crate_loc < budgets.min_crate_loc {
        return (
            GateVerdict::Fail,
            format!(
                "measured crate is {} LOC < {} required",
                newest.crate_loc, budgets.min_crate_loc
            ),
        );
    }
    if newest.check_us_p95 == 0 {
        return (
            GateVerdict::Fail,
            format!(
                "body-only edit check p95 is 0 us over {} edit(s) — latency not measured",
                newest.edits
            ),
        );
    }
    let check_ms = newest.check_us_p95.div_ceil(1000);
    if check_ms > budgets.max_body_edit_check_ms {
        return (
            GateVerdict::Fail,
            format!(
                "body-only edit check p95 {check_ms} ms > {} ms budget on {} LOC",
                budgets.max_body_edit_check_ms, newest.crate_loc
            ),
        );
    }
    if newest.build_to_exe_ms > budgets.max_build_to_exe_s.saturating_mul(1000) {
        return (
            GateVerdict::Fail,
            format!(
                "debug build-to-exe {} ms > {} s budget on {} LOC",
                newest.build_to_exe_ms, budgets.max_build_to_exe_s, newest.crate_loc
            ),
        );
    }
    (
        GateVerdict::Pass,
        format!(
            "{} LOC: body-only edit check p95 {check_ms} ms (<= {} ms), debug build-to-exe {} ms \
             (<= {} s) over {} edit(s), host {}",
            newest.crate_loc,
            budgets.max_body_edit_check_ms,
            newest.build_to_exe_ms,
            budgets.max_build_to_exe_s,
            newest.edits,
            newest.host
        ),
    )
}

/// Rule arm for the `mutation` evidence source (plan RG-08: "Mutation
/// score >= cal. (start 60%, ratchet to >= 80%) on core crates").
///
/// Pass only when the newest run of every core crate ([`CORE_MUTATION_CRATES`])
/// has a kill rate at or above the policy's `[hardening]
/// mutation_kill_rate_pct`. A crate with no run is `unmeasured` (the gate is
/// never passed on partial coverage); a recorded score below the bar fails.
/// An absent store is `unmeasured` — no run happened, so no score exists.
fn mutation_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let load = load_mutation_runs(root);
    if !load.errors.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} invalid mutation run record(s) in {MUTATION_RUN_REL_PATH} (first: {})",
                load.errors.len(),
                load.errors[0]
            ),
        );
    }
    if load.records.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!("no mutation run records in {MUTATION_RUN_REL_PATH}"),
        );
    }
    let (policy, policy_diagnostics) = ledger_schema::load_policy(root);
    let Some(policy) = policy else {
        let reason = policy_diagnostics
            .first()
            .map(|d| d.message.clone())
            .unwrap_or_else(|| "policy failed to load".to_string());
        return (
            GateVerdict::Unmeasured,
            format!("cannot read the RG-08 threshold from ledger/policy.toml: {reason}"),
        );
    };
    let threshold = u32::from(policy.hardening.mutation_kill_rate_pct);
    let newest_for = |package: &str| {
        load.records
            .iter()
            .filter(|record| record.package == package)
            .max_by(|a, b| {
                let key = |record: &MutationRunRecord| {
                    (
                        record
                            .finished_date()
                            .map(NaiveDate::to_days)
                            .unwrap_or(i64::MIN),
                        record.run.clone(),
                    )
                };
                key(a).cmp(&key(b))
            })
    };
    let mut missing: Vec<&str> = Vec::new();
    let mut below: Vec<String> = Vec::new();
    let mut lowest: Option<(f64, &str)> = None;
    for package in CORE_MUTATION_CRATES {
        let Some(record) = newest_for(package) else {
            missing.push(package);
            continue;
        };
        if record.sample.is_some() {
            missing.push(package);
            continue;
        }
        let score = record.score_pct().unwrap_or(0.0);
        if lowest.is_none_or(|(best, _)| score < best) {
            lowest = Some((score, package));
        }
        if score < f64::from(threshold) {
            below.push(format!("{package} {score:.1}%"));
        }
    }
    if !missing.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!(
                "{}/{} core crate(s) have a full (unsampled) mutation run; missing: {}",
                CORE_MUTATION_CRATES.len() - missing.len(),
                CORE_MUTATION_CRATES.len(),
                missing.join(", ")
            ),
        );
    }
    let (low_score, low_crate) = lowest.unwrap_or((0.0, ""));
    if below.is_empty() {
        (
            GateVerdict::Pass,
            format!(
                "{} core crate(s) at or above {threshold}% (lowest {low_crate} {low_score:.1}%)",
                CORE_MUTATION_CRATES.len()
            ),
        )
    } else {
        (
            GateVerdict::Fail,
            format!(
                "{} core crate(s) below the {threshold}% mutation score bar: {}",
                below.len(),
                below.join(", ")
            ),
        )
    }
}

/// Committed supply-chain evidence document (RG-18).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SupplyChainDocument {
    schema: String,
    deny: SupplyChainDeny,
    audit: SupplyChainAudit,
    sbom: SupplyChainSbom,
}

/// `cargo deny check` result recorded by the evidence producer.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SupplyChainDeny {
    clean: bool,
    summary: String,
}

/// `cargo audit` result recorded by the evidence producer.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SupplyChainAudit {
    clean: bool,
    vulnerabilities: u64,
    warnings: u64,
    #[serde(default)]
    error: Option<String>,
}

/// SBOM record; the gate re-hashes the referenced file with the ledger's
/// own SHA-256 so a hand-edited digest can never pass.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SupplyChainSbom {
    path: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    spec_version: String,
    #[serde(default)]
    components: u64,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    error: Option<String>,
}

/// Release-pipeline record of signed artifacts.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedArtifactsDocument {
    schema: String,
    artifacts: Vec<SignedArtifact>,
}

/// One signed release artifact.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedArtifact {
    name: String,
    sha256: String,
    signature: String,
    scheme: String,
    verified: bool,
}

fn load_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))?;
    serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))
}

/// Rule arm for the `supply-chain` evidence source (plan RG-18: "cargo deny
/// + cargo vet/audit clean; SBOM produced; signed artifacts").
///
/// The verdict is computed from the committed evidence document and the
/// artifacts it names — the SBOM bytes are re-hashed and the signed-artifact
/// record must list verified signatures. A missing document is `unmeasured`;
/// a document with a failed check is `fail` with the missing clauses named.
fn supply_chain_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let evidence_path = root.join(SUPPLY_CHAIN_EVIDENCE_PATH);
    let text = match fs::read_to_string(&evidence_path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (
                GateVerdict::Unmeasured,
                format!("no supply-chain evidence at {SUPPLY_CHAIN_EVIDENCE_PATH}"),
            );
        }
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("unreadable supply-chain evidence: {err}"),
            );
        }
    };
    let document: SupplyChainDocument = match serde_json::from_str(&text) {
        Ok(document) => document,
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("malformed supply-chain evidence: {err}"),
            );
        }
    };
    if document.schema != SUPPLY_CHAIN_SCHEMA {
        return (
            GateVerdict::Unmeasured,
            format!(
                "{}: unexpected schema `{}`",
                SUPPLY_CHAIN_EVIDENCE_PATH, document.schema
            ),
        );
    }

    let mut failures: Vec<String> = Vec::new();
    if !document.deny.clean {
        failures.push(format!("cargo deny not clean ({})", document.deny.summary));
    }
    if !document.audit.clean {
        let reason = document
            .audit
            .error
            .clone()
            .unwrap_or_else(|| format!("{} vulnerabilities", document.audit.vulnerabilities));
        failures.push(format!("cargo audit not clean ({reason})"));
    }

    let sbom_path = root.join(&document.sbom.path);
    let sbom_bytes = fs::read(&sbom_path).ok();
    let actual_digest = sbom_bytes.as_deref().map(sha256_hex);
    let mut sbom_state = "SBOM missing";
    if let Some(err) = &document.sbom.error {
        failures.push(format!("SBOM generation failed ({err})"));
    } else if document.sbom.format != "CycloneDX" || !document.sbom.spec_version.starts_with("1.") {
        failures.push(format!(
            "SBOM is not CycloneDX 1.x (format `{}`, spec `{}`)",
            document.sbom.format, document.sbom.spec_version
        ));
    } else if document.sbom.components == 0 {
        failures.push("SBOM declares 0 components".to_string());
    } else if actual_digest.as_deref() != Some(document.sbom.sha256.as_str()) {
        failures.push(format!("SBOM digest mismatch at {}", document.sbom.path));
    } else {
        sbom_state = "SBOM digest verified";
    }

    let signed_path = root.join(SUPPLY_CHAIN_SIGNED_PATH);
    let signed: Option<SignedArtifactsDocument> =
        match load_json::<SignedArtifactsDocument>(&signed_path) {
            Ok(document) if document.schema == SIGNED_ARTIFACTS_SCHEMA => Some(document),
            _ => None,
        };
    let mut verified_artifacts = 0usize;
    let signed_total = signed
        .as_ref()
        .map_or(0, |document| document.artifacts.len());
    if let Some(document) = &signed {
        for artifact in &document.artifacts {
            match verify_signed_artifact(root, artifact) {
                Ok(()) => verified_artifacts += 1,
                Err(reason) => {
                    failures.push(format!("signed artifact `{}`: {reason}", artifact.name));
                }
            }
        }
    }
    if signed_total == 0 {
        failures.push("no signed artifacts recorded".to_string());
    } else if verified_artifacts != signed_total {
        failures.push(format!(
            "{verified_artifacts}/{signed_total} signed artifact(s) verified"
        ));
    }

    if failures.is_empty() {
        (
            GateVerdict::Pass,
            format!(
                "cargo deny clean ({}); cargo audit clean ({} vulnerabilities, {} warnings); \
                 {sbom_state} ({} components, sha256 {}); {} signed artifact(s) verified (ed25519)",
                document.deny.summary,
                document.audit.vulnerabilities,
                document.audit.warnings,
                document.sbom.components,
                document.sbom.sha256,
                verified_artifacts
            ),
        )
    } else {
        (
            GateVerdict::Fail,
            format!(
                "{} supply-chain clause(s) unmet: {}",
                failures.len(),
                failures.join("; ")
            ),
        )
    }
}

/// Committed platform-matrix record (RG-19).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatformMatrixDocument {
    schema: String,
    #[serde(default)]
    targets: Vec<PlatformTargetRecord>,
}

/// One target's last CI run and computed core minimum level.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatformTargetRecord {
    target: String,
    ci_job: String,
    run_id: u64,
    head_sha: String,
    conclusion: String,
    completed_at: String,
    core_features: u64,
    core_min_level: Level,
}

/// Rule arm for the `platform-matrix` evidence source (plan RG-19: "Core
/// features >= L4 on Tier-1 targets (linux-x86_64, linux-aarch64,
/// macos-aarch64); Tier-2 (windows-x86_64) >= L3").
///
/// The committed document records, per target, the last CI run (job name,
/// run id, head SHA, conclusion, completion date) and the minimum computed
/// core-feature level on that target. A missing document, a missing required
/// target, or an empty record renders `unmeasured`; a failed CI run or a
/// level below the tier floor renders `fail`.
fn platform_matrix_gate_verdict(root: &Path) -> (GateVerdict, String) {
    let evidence_path = root.join(PLATFORM_MATRIX_EVIDENCE_PATH);
    let text = match fs::read_to_string(&evidence_path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (
                GateVerdict::Unmeasured,
                format!("no platform-matrix evidence at {PLATFORM_MATRIX_EVIDENCE_PATH}"),
            );
        }
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("unreadable platform-matrix evidence: {err}"),
            );
        }
    };
    let document: PlatformMatrixDocument = match serde_json::from_str(&text) {
        Ok(document) => document,
        Err(err) => {
            return (
                GateVerdict::Unmeasured,
                format!("malformed platform-matrix evidence: {err}"),
            );
        }
    };
    if document.schema != PLATFORM_MATRIX_SCHEMA {
        return (
            GateVerdict::Unmeasured,
            format!(
                "{PLATFORM_MATRIX_EVIDENCE_PATH}: unexpected schema `{}`",
                document.schema
            ),
        );
    }

    let mut failures: Vec<String> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let mut satisfied: Vec<String> = Vec::new();
    for (target, tier, floor) in PLATFORM_MATRIX_REQUIREMENTS {
        let Some(record) = document.targets.iter().find(|r| r.target == target) else {
            missing.push(format!("{target} ({tier} >= {floor})"));
            continue;
        };
        if record.ci_job.trim().is_empty()
            || record.head_sha.len() != 40
            || !record
                .head_sha
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || record.completed_at.trim().is_empty()
        {
            failures.push(format!(
                "{target} has an incomplete CI record (job `{}`, head `{}`, date `{}`)",
                record.ci_job, record.head_sha, record.completed_at
            ));
            continue;
        }
        if record.conclusion != "success" {
            failures.push(format!(
                "{target} CI job {} run {} concluded `{}`",
                record.ci_job, record.run_id, record.conclusion
            ));
            continue;
        }
        if record.core_features == 0 {
            failures.push(format!("{target} recorded 0 core feature(s)"));
            continue;
        }
        if record.core_min_level < floor {
            failures.push(format!(
                "{target} core minimum {} is below the {tier} floor {floor}",
                record.core_min_level
            ));
            continue;
        }
        satisfied.push(format!(
            "{target} {} ({} core feature(s), run {})",
            record.core_min_level, record.core_features, record.run_id
        ));
    }

    if !failures.is_empty() {
        return (
            GateVerdict::Fail,
            format!(
                "{} platform clause(s) unmet: {}",
                failures.len(),
                failures.join("; ")
            ),
        );
    }
    if !missing.is_empty() {
        return (
            GateVerdict::Unmeasured,
            format!(
                "{} of {} required target(s) have no CI record ({}) — produce \
                 {PLATFORM_MATRIX_EVIDENCE_PATH} with scripts/platform-matrix-evidence.py",
                missing.len(),
                PLATFORM_MATRIX_REQUIREMENTS.len(),
                missing.join(", ")
            ),
        );
    }
    (
        GateVerdict::Pass,
        format!(
            "{} of {} target(s) at floor: {}",
            satisfied.len(),
            PLATFORM_MATRIX_REQUIREMENTS.len(),
            satisfied.join("; ")
        ),
    )
}

/// Recompute the digest and Ed25519 signature of one recorded artifact.
///
/// The record's `verified` flag is a claim, not evidence: the artifact bytes
/// under `root` must hash to the recorded `sha256` and the signature must
/// verify under the pinned release key over those exact bytes.
fn verify_signed_artifact(root: &Path, artifact: &SignedArtifact) -> Result<(), String> {
    if !artifact.verified {
        return Err("record is not marked verified".to_string());
    }
    if artifact.scheme != SIGNED_ARTIFACT_SCHEME {
        return Err(format!("unsupported scheme `{}`", artifact.scheme));
    }
    let relative = Path::new(&artifact.name);
    if artifact.name.is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("name must be a repo-relative artifact path".to_string());
    }
    let bytes = fs::read(root.join(relative))
        .map_err(|err| format!("cannot read artifact `{}`: {err}", artifact.name))?;
    let digest = sha256_hex(&bytes);
    if digest != artifact.sha256 {
        return Err(format!(
            "sha256 mismatch (recorded {}, actual {digest})",
            artifact.sha256
        ));
    }
    let signature = decode_hex(&artifact.signature)
        .ok_or_else(|| "signature is not lowercase hex".to_string())?;
    if signature.len() != 64 {
        return Err(format!(
            "signature is {} bytes, expected 64",
            signature.len()
        ));
    }
    let public_key = decode_hex(RELEASE_SIGNING_PUBLIC_KEY_HEX)
        .ok_or_else(|| "release public key is not hex".to_string())?;
    UnparsedPublicKey::new(&ED25519, public_key)
        .verify(&bytes, &signature)
        .map_err(|_| "ed25519 signature does not match the artifact".to_string())
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    let (pairs, remainder) = text.as_bytes().as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(pairs.len());
    for [high_byte, low_byte] in pairs {
        let high = hex_nibble(*high_byte)?;
        let low = hex_nibble(*low_byte)?;
        out.push((high << 4) | low);
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

// -- executor ---------------------------------------------------------------

/// Today's UTC date, parsed from [`crate::today_iso`]. The single place a
/// gate run consults the wall clock; the pure rule arms take the date as a
/// value so two runs on the same day — and a golden replay pinned to its
/// recorded `as_of` — are byte-identical.
#[must_use]
pub fn today_date() -> NaiveDate {
    crate::diff::today()
}

/// Runs a full `ledger gates` pass over `root`: loads the gate
/// declaration (`ledger/gates.toml`), recomputes the readiness levels
/// (same evidence contract as [`crate::run_compute`]) and the gap
/// registry, and evaluates every declared gate.
#[must_use]
pub fn run_gates(root: &Path, evidence: Option<&Path>) -> GatesOutcome {
    run_gates_at(root, evidence, today_date())
}

/// Runs a full `ledger gates` pass evaluated as of `as_of` (the pure
/// reference date seam behind [`run_gates`]; golden replays pin the date
/// they were recorded with).
#[must_use]
pub fn run_gates_at(root: &Path, evidence: Option<&Path>, as_of: NaiveDate) -> GatesOutcome {
    let span = tracing::info_span!("gates", root = %root.display());
    let _enter = span.enter();

    let mut diagnostics = Vec::new();
    let (registry, load) = load_gates(root);
    diagnostics.extend(load);

    let compute: ComputeOutcome = run_compute(root, evidence);
    diagnostics.extend(compute.diagnostics.iter().cloned());

    let gaps: GapOutcome = run_gaps(root);
    diagnostics.extend(gaps.diagnostics.iter().cloned());

    let fuzz = crate::fuzz_campaign::load_fuzz_campaigns(root);
    for error in &fuzz.errors {
        diagnostics.push(Diagnostic {
            code: CODE_FUZZ_CAMPAIGN_INVALID,
            message: error.clone(),
            severity: Severity::Error,
        });
    }

    let differential = crate::differential_evidence::load_differential_evidence(root);
    for error in &differential.errors {
        diagnostics.push(Diagnostic {
            code: CODE_DIFFERENTIAL_EVIDENCE_INVALID,
            message: error.clone(),
            severity: Severity::Error,
        });
    }

    let translation_validation =
        crate::translation_validation_evidence::load_translation_validation_evidence(root);
    for error in &translation_validation.errors {
        diagnostics.push(Diagnostic {
            code: CODE_TRANSLATION_VALIDATION_EVIDENCE_INVALID,
            message: error.clone(),
            severity: Severity::Error,
        });
    }

    let measurements = match glyim_bench::measure::load_measurements(root) {
        Ok(measurements) => measurements,
        Err(message) => {
            diagnostics.push(Diagnostic {
                code: CODE_MEASUREMENTS_INVALID,
                message,
                severity: Severity::Error,
            });
            None
        }
    };

    diagnostics.sort_by(|a, b| a.code.cmp(b.code).then(a.message.cmp(&b.message)));
    diagnostics.dedup();

    let Some(registry) = registry else {
        return GatesOutcome {
            diagnostics,
            rows: Vec::new(),
            gates: 0,
            failing: 0,
            unmeasured: 0,
        };
    };

    let rows = evaluate_gates(
        &registry,
        &GateInputs {
            root,
            levels: &compute.entries,
            gaps: &gaps.gaps,
            measurements: measurements.as_ref(),
            fuzz_campaigns: &fuzz.records,
            fuzz_errors: &fuzz.errors,
            differential_records: &differential.records,
            differential_errors: &differential.errors,
            translation_validation_records: &translation_validation.records,
            translation_validation_errors: &translation_validation.errors,
            as_of,
        },
    );
    let failing = rows
        .iter()
        .filter(|row| row.verdict == GateVerdict::Fail)
        .count();
    let unmeasured = rows
        .iter()
        .filter(|row| row.verdict == GateVerdict::Unmeasured)
        .count();

    tracing::debug!(
        gates = rows.len(),
        failing,
        unmeasured,
        diagnostics = diagnostics.len(),
        "release-gate verdicts computed"
    );

    GatesOutcome {
        diagnostics,
        gates: rows.len(),
        failing,
        unmeasured,
        rows,
    }
}

// -- renderers ---------------------------------------------------------------

/// JSON document rendered by [`format_gates_json`].
#[derive(Serialize)]
struct GatesJson<'a> {
    schema: &'static str,
    gates: usize,
    pass: usize,
    fail: usize,
    unmeasured: usize,
    entries: &'a [GateVerdictRow],
}

/// Renders the `glyim.ledger-gates/1` JSON contract (pretty-printed).
#[must_use]
pub fn format_gates_json(outcome: &GatesOutcome) -> String {
    let pass = outcome.gates - outcome.failing - outcome.unmeasured;
    let document = GatesJson {
        schema: GATES_REPORT_SCHEMA,
        gates: outcome.gates,
        pass,
        fail: outcome.failing,
        unmeasured: outcome.unmeasured,
        entries: &outcome.rows,
    };
    let mut text = serde_json::to_string_pretty(&document).unwrap_or_else(|err| {
        // Field sets are fixed and values are plain strings/numbers, so
        // serialization is infallible by construction; this arm keeps the
        // renderer total without introducing a Result into the format_*
        // family contract (same shape as `format_status_json`).
        format!("{{\"schema\":\"{GATES_REPORT_SCHEMA}\",\"error\":\"{err}\"}}")
    });
    text.push('\n');
    text
}

/// Renders the text release-gate table: a summary line, then one line per
/// gate (`ID  verdict  [evidence]  title`) with the criterion indented
/// underneath and the detail line last, then any diagnostics.
#[must_use]
pub fn format_gates_text(outcome: &GatesOutcome) -> String {
    let pass = outcome.gates - outcome.failing - outcome.unmeasured;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "gates: {} declared, {pass} pass, {} fail, {} unmeasured, {} diagnostic(s)",
        outcome.gates,
        outcome.failing,
        outcome.unmeasured,
        outcome.diagnostics.len(),
    );
    for row in &outcome.rows {
        let _ = writeln!(
            text,
            "  {:<6} {:<10} [{}] {}",
            row.id,
            row.verdict.as_str(),
            row.evidence.as_str(),
            row.title,
        );
        let _ = writeln!(text, "         criterion: {}", row.criterion);
        let _ = writeln!(text, "         detail: {}", row.detail);
    }
    for diagnostic in &outcome.diagnostics {
        let _ = writeln!(text, "{diagnostic}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use glyim_bench::measure::{
        CompileTimeEntry, MEASUREMENTS_SCHEMA, MemoryEntry, ReproducibilityArtifact, RuntimeEntry,
        ScalingEntry,
    };
    use ledger_schema::GapExpectation;

    fn gate(id: &str, evidence: GateEvidence) -> GateEntry {
        GateEntry {
            id: id.to_string(),
            title: format!("gate {id}"),
            criterion: "criterion".to_string(),
            evidence,
        }
    }

    fn registry(gates: &[GateEntry]) -> GateRegistry {
        GateRegistry {
            gates: gates.to_vec(),
        }
    }

    fn evaluate(
        registry: &GateRegistry,
        levels: &[FeatureLevel],
        gaps: &[Sourced<GapEntry>],
    ) -> Vec<GateVerdictRow> {
        evaluate_gates(
            registry,
            &GateInputs {
                root: Path::new("."),
                levels,
                gaps,
                measurements: None,
                fuzz_campaigns: &[],
                fuzz_errors: &[],
                differential_records: &[],
                differential_errors: &[],
                translation_validation_records: &[],
                translation_validation_errors: &[],
                as_of: NaiveDate::new_unchecked(2026, 12, 24),
            },
        )
    }

    fn feature(id: &str, tier: Tier, computed: Level) -> FeatureLevel {
        FeatureLevel {
            id: id.to_string(),
            tier,
            target_level: Level::L5,
            computed_level: computed,
            capped_by: Vec::new(),
            unmeasured: Vec::new(),
            missing: Vec::new(),
        }
    }

    fn gap(
        id: &str,
        class: GapClass,
        witnessed: bool,
        diagnostic: Option<&str>,
    ) -> Sourced<GapEntry> {
        Sourced {
            path: "ledger/gaps/known/test.toml".into(),
            entry: GapEntry {
                id: id.to_string(),
                class,
                title: format!("gap {id}"),
                affects: Vec::new(),
                caps: Level::L2,
                witness: witnessed.then(|| "fixture.g".to_string()),
                expect: diagnostic.map(|code| GapExpectation {
                    diagnostic: code.to_string(),
                }),
                opened_in: "v0.3.0".to_string(),
                target_milestone: None,
                prevention: Vec::new(),
                status: if witnessed {
                    GapStatus::Witnessed
                } else {
                    GapStatus::Unwitnessed
                },
            },
        }
    }

    fn outcome(rows: Vec<GateVerdictRow>) -> GatesOutcome {
        let failing = rows
            .iter()
            .filter(|row| row.verdict == GateVerdict::Fail)
            .count();
        let unmeasured = rows
            .iter()
            .filter(|row| row.verdict == GateVerdict::Unmeasured)
            .count();
        GatesOutcome {
            diagnostics: Vec::new(),
            gates: rows.len(),
            failing,
            unmeasured,
            rows,
        }
    }

    // -- verdict rules -------------------------------------------------------

    #[test]
    fn gates_without_evidence_are_unmeasured_and_displayed() {
        let rows = evaluate(&registry(&[gate("RG-01", GateEvidence::None)]), &[], &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].verdict, GateVerdict::Unmeasured);
        assert!(
            rows[0].detail.contains("no evidence source"),
            "the absence must be named: {}",
            rows[0].detail
        );
        assert_eq!(GateVerdict::Unmeasured.as_str(), "unmeasured");
    }

    #[test]
    fn rg10_passes_on_an_empty_gap_registry() {
        let rows = evaluate(&registry(&[gate("RG-10", GateEvidence::Gaps)]), &[], &[]);
        assert_eq!(rows[0].verdict, GateVerdict::Pass, "{}", rows[0].detail);
    }

    #[test]
    fn rg10_fails_on_open_class_b_gaps() {
        let rows = evaluate(
            &registry(&[gate("RG-10", GateEvidence::Gaps)]),
            &[],
            &[gap("GAP-0002", GapClass::B, true, None)],
        );
        assert_eq!(rows[0].verdict, GateVerdict::Fail);
        assert!(
            rows[0].detail.contains("1 open class-b gap(s)"),
            "{}",
            rows[0].detail
        );
    }

    #[test]
    fn rg10_fails_when_a_class_a_gap_lacks_a_pinned_diagnostic() {
        let rows = evaluate(
            &registry(&[gate("RG-10", GateEvidence::Gaps)]),
            &[],
            &[gap("GAP-0009", GapClass::A, true, None)],
        );
        assert_eq!(rows[0].verdict, GateVerdict::Fail);
        assert!(
            rows[0]
                .detail
                .contains("1 class-a gap(s) without a pinned diagnostic"),
            "{}",
            rows[0].detail
        );
    }

    #[test]
    fn rg10_fails_on_witness_debt() {
        let rows = evaluate(
            &registry(&[gate("RG-10", GateEvidence::Gaps)]),
            &[],
            &[gap("GAP-0002", GapClass::B, false, None)],
        );
        assert_eq!(rows[0].verdict, GateVerdict::Fail);
        assert!(
            rows[0].detail.contains("1 unwitnessed gap(s)"),
            "{}",
            rows[0].detail
        );
    }

    #[test]
    fn rg10_passes_when_every_gap_is_diagnosed_and_witnessed() {
        let rows = evaluate(
            &registry(&[gate("RG-10", GateEvidence::Gaps)]),
            &[],
            &[
                gap("GAP-0001", GapClass::A, true, Some("T0060")),
                gap("GAP-0003", GapClass::C, true, None),
            ],
        );
        assert_eq!(rows[0].verdict, GateVerdict::Pass, "{}", rows[0].detail);
    }

    #[test]
    fn rg09_fails_naming_core_std_features_below_l4() {
        let rows = evaluate(
            &registry(&[gate("RG-09", GateEvidence::Levels)]),
            &[
                feature("LANG-TRAITS", Tier::Core, Level::L2),
                feature("STD-VEC", Tier::Std, Level::L4),
            ],
            &[],
        );
        assert_eq!(rows[0].verdict, GateVerdict::Fail);
        assert!(
            rows[0].detail.contains("1 core/std feature(s) below L4"),
            "{}",
            rows[0].detail
        );
        assert!(rows[0].detail.contains("LANG-TRAITS"));
    }

    #[test]
    fn rg09_fails_on_core_features_below_l5_even_when_l4_is_met() {
        let rows = evaluate(
            &registry(&[gate("RG-09", GateEvidence::Levels)]),
            &[
                feature("LANG-TRAITS", Tier::Core, Level::L4),
                feature("STD-VEC", Tier::Std, Level::L4),
            ],
            &[],
        );
        assert_eq!(rows[0].verdict, GateVerdict::Fail);
        assert!(rows[0].detail.contains("below L5"), "{}", rows[0].detail);
    }

    #[test]
    fn rg09_ignores_tooling_and_experimental_tiers() {
        let rows = evaluate(
            &registry(&[gate("RG-09", GateEvidence::Levels)]),
            &[
                feature("TOOL-LSP", Tier::Tooling, Level::L0),
                feature("EXP-GSX", Tier::Experimental, Level::L0),
            ],
            &[],
        );
        assert_eq!(
            rows[0].verdict,
            GateVerdict::Unmeasured,
            "{}",
            rows[0].detail
        );
        assert!(
            rows[0].detail.contains("no core or std features"),
            "{}",
            rows[0].detail
        );
    }

    #[test]
    fn rg09_is_unmeasured_without_readiness_entries() {
        let rows = evaluate(&registry(&[gate("RG-09", GateEvidence::Levels)]), &[], &[]);
        assert_eq!(rows[0].verdict, GateVerdict::Unmeasured);
    }

    #[test]
    fn rg09_passes_only_when_core_reaches_l5() {
        let rows = evaluate(
            &registry(&[gate("RG-09", GateEvidence::Levels)]),
            &[
                feature("LANG-TRAITS", Tier::Core, Level::L5),
                feature("STD-VEC", Tier::Std, Level::L4),
            ],
            &[],
        );
        assert_eq!(rows[0].verdict, GateVerdict::Pass, "{}", rows[0].detail);
    }

    #[test]
    fn rows_keep_declaration_order() {
        let rows = evaluate(
            &registry(&[
                gate("RG-09", GateEvidence::Levels),
                gate("RG-01", GateEvidence::None),
                gate("RG-10", GateEvidence::Gaps),
            ]),
            &[],
            &[],
        );
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["RG-09", "RG-01", "RG-10"]);
    }

    #[test]
    fn evaluation_is_deterministic_under_repeated_calls() {
        let reg = registry(&[gate("RG-10", GateEvidence::Gaps)]);
        let gaps = vec![gap("GAP-0002", GapClass::B, true, None)];
        let first = evaluate(&reg, &[], &gaps);
        let second = evaluate(&reg, &[], &gaps);
        assert_eq!(first, second);
    }

    // -- new evidence sources -------------------------------------------

    const ONE_CODE: &str = "[[code]]\ncategory = \"Type\"\nnumber = 50\ntitle = \"non-exhaustive match\"\nexplanation = \"add arms\"\n";

    fn seed_diagnostics(root: &Path, with_fixture: bool, with_explanation: bool) {
        let diag = root.join("crates/glyim-diag/errors");
        std::fs::create_dir_all(&diag).unwrap();
        let codes = if with_explanation {
            ONE_CODE.to_string()
        } else {
            ONE_CODE.replace("explanation = \"add arms\"", "explanation = \"\"")
        };
        std::fs::write(diag.join("codes.toml"), codes).unwrap();
        if with_fixture {
            let fixture = root.join("crates/glyim-test/tests/compile-fail/match.g");
            std::fs::create_dir_all(fixture.parent().unwrap()).unwrap();
            std::fs::write(fixture, "//@ expect-error-code: T0050\nfn main() {}\n").unwrap();
        }
    }

    #[test]
    fn rg06_passes_when_codes_are_documented_covered_and_pipeline_checks_hold() {
        let dir = tempfile::tempdir().unwrap();
        seed_diagnostics(dir.path(), true, true);
        let (verdict, detail) = diagnostics_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(detail.contains("1/1 error code(s) documented"), "{detail}");
        assert!(detail.contains("span validity verified"), "{detail}");
        assert!(detail.contains("ordering deterministic"), "{detail}");
    }

    #[test]
    fn rg06_fails_when_a_code_is_uncovered_or_undocumented() {
        let dir = tempfile::tempdir().unwrap();
        seed_diagnostics(dir.path(), false, true);
        let (verdict, detail) = diagnostics_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("0/1 have >= 1 negative fixture"),
            "{detail}"
        );

        let dir = tempfile::tempdir().unwrap();
        seed_diagnostics(dir.path(), true, false);
        let (verdict, detail) = diagnostics_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("0/1 error code(s) documented"), "{detail}");
    }

    #[test]
    fn rg06_arm_reads_the_registry_at_the_input_root() {
        let dir = tempfile::tempdir().unwrap();
        seed_diagnostics(dir.path(), true, true);
        let reg = registry(&[gate("RG-06", GateEvidence::Diagnostics)]);
        let rows = evaluate_gates(
            &reg,
            &GateInputs {
                root: dir.path(),
                levels: &[],
                gaps: &[],
                measurements: None,
                fuzz_campaigns: &[],
                fuzz_errors: &[],
                differential_records: &[],
                differential_errors: &[],
                translation_validation_records: &[],
                translation_validation_errors: &[],
                as_of: NaiveDate::new_unchecked(2026, 12, 24),
            },
        );
        assert_eq!(rows[0].verdict, GateVerdict::Pass);
        assert!(
            rows[0].detail.contains("1/1 error code(s)"),
            "{}",
            rows[0].detail
        );
    }

    fn seed_unsafe_allowlist(root: &Path) {
        let ledger = root.join("ledger");
        std::fs::create_dir_all(&ledger).unwrap();
        std::fs::write(
            ledger.join("unsafe-allowlist.toml"),
            "schema = \"glyim.unsafe-allowlist/1\"\n\n[[allow]]\ncrate = \"glyim-runtime\"\nrationale = \"ffi boundary\"\n",
        )
        .unwrap();
    }

    #[test]
    fn rg07_fails_on_unwrap_outside_the_allowlist() {
        let dir = tempfile::tempdir().unwrap();
        seed_unsafe_allowlist(dir.path());
        let src = dir.path().join("crates/glyim-fake/src/lib.rs");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, "pub fn f(x: Option<u8>) -> u8 { x.unwrap() }\n").unwrap();
        let (verdict, detail) = surface_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("1 unwrap/expect/panic site(s)"), "{detail}");
        assert!(detail.contains("panic allow-list"), "{detail}");
    }

    #[test]
    fn rg07_counts_panic_macros_and_reports_clean_surface_unmeasured() {
        let dir = tempfile::tempdir().unwrap();
        seed_unsafe_allowlist(dir.path());
        let src = dir.path().join("crates/glyim-fake/src/lib.rs");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, "pub fn f() { panic!(\"boom\"); }\n").unwrap();
        let (verdict, detail) = surface_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("1 panic!"), "{detail}");

        std::fs::write(&src, "pub fn f() -> u8 { 1 }\n").unwrap();
        let (verdict, detail) = surface_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("0 unsafe item(s)"), "{detail}");
    }

    fn seed_miri_record(root: &Path, crate_name: &str, ub_errors: u32) {
        let evidence = root.join("ledger/evidence");
        std::fs::create_dir_all(&evidence).unwrap();
        let record = crate::miri_evidence::MiriEvidenceRecord {
            schema: crate::miri_evidence::MIRI_EVIDENCE_SCHEMA.to_string(),
            crate_name: crate_name.to_string(),
            tests: "tests::alloc::".to_string(),
            tests_run: 4,
            ub_errors,
            toolchain: "nightly-aarch64-apple-darwin".to_string(),
            rustc: "rustc 1.102.0-nightly".to_string(),
            miri: "miri 0.1.0".to_string(),
            host: "test-host".to_string(),
            finished_at: "2026-12-29".to_string(),
        };
        let line = serde_json::to_string(&record).unwrap();
        let path = evidence.join("miri.jsonl");
        let mut text = std::fs::read_to_string(&path).unwrap_or_default();
        text.push_str(&line);
        text.push('\n');
        std::fs::write(&path, text).unwrap();
    }

    #[test]
    fn rg07_passes_when_every_allowlisted_crate_is_miri_clean() {
        let dir = tempfile::tempdir().unwrap();
        seed_unsafe_allowlist(dir.path());
        let src = dir.path().join("crates/glyim-fake/src/lib.rs");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, "pub fn f() -> u8 { 1 }\n").unwrap();
        seed_miri_record(dir.path(), "glyim-runtime", 0);
        let (verdict, detail) = surface_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(
            detail.contains("1/1 allow-listed crate(s) Miri-clean"),
            "{detail}"
        );
    }

    #[test]
    fn rg07_fails_when_miri_reports_ub() {
        let dir = tempfile::tempdir().unwrap();
        seed_unsafe_allowlist(dir.path());
        seed_miri_record(dir.path(), "glyim-runtime", 2);
        let (verdict, detail) = surface_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("Miri reported UB in glyim-runtime"),
            "{detail}"
        );
    }

    #[test]
    fn rg07_is_unmeasured_when_an_allowlisted_crate_has_no_miri_record() {
        let dir = tempfile::tempdir().unwrap();
        seed_unsafe_allowlist(dir.path());
        seed_miri_record(dir.path(), "glyim-runtime", 0);
        let src = dir.path().join("crates/glyim-fake/src/lib.rs");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, "pub fn f() -> u8 { 1 }\n").unwrap();
        let (verdict, detail) = surface_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");

        seed_unsafe_allowlist_two(dir.path());
        let (verdict, detail) = surface_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(
            detail.contains("no Miri-clean record for glyim-bench"),
            "{detail}"
        );
    }

    fn seed_unsafe_allowlist_two(root: &Path) {
        let ledger = root.join("ledger");
        std::fs::create_dir_all(&ledger).unwrap();
        std::fs::write(
            ledger.join("unsafe-allowlist.toml"),
            "schema = \"glyim.unsafe-allowlist/1\"\n\n[[allow]]\ncrate = \"glyim-runtime\"\nrationale = \"ffi boundary\"\n\n[[allow]]\ncrate = \"glyim-bench\"\nrationale = \"allocator\"\n",
        )
        .unwrap();
    }

    #[test]
    fn rg07_is_unmeasured_when_no_rust_sources_are_scanned() {
        let dir = tempfile::tempdir().unwrap();
        seed_unsafe_allowlist(dir.path());
        seed_miri_record(dir.path(), "glyim-runtime", 0);
        let (verdict, detail) = surface_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("no Rust source files scanned"), "{detail}");
    }

    #[test]
    fn rg07_fails_on_a_malformed_miri_evidence_store() {
        let dir = tempfile::tempdir().unwrap();
        seed_unsafe_allowlist(dir.path());
        let evidence = dir.path().join("ledger/evidence");
        std::fs::create_dir_all(&evidence).unwrap();
        std::fs::write(evidence.join("miri.jsonl"), "{\"schema\":\"bad\"}\n").unwrap();
        let (verdict, detail) = surface_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("invalid Miri evidence record"), "{detail}");
    }

    #[test]
    fn rg20_is_unmeasured_without_a_spec_rule_registry() {
        let dir = tempfile::tempdir().unwrap();
        let (verdict, detail) = spec_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("no spec rule registry"), "{detail}");
    }

    fn seed_spec_rules(root: &Path, covered: usize, total: usize) {
        let ledger = root.join("ledger");
        std::fs::create_dir_all(&ledger).unwrap();
        let mut text = String::new();
        for index in 0..total {
            let (positive, negative) = if index < covered { (1, 1) } else { (1, 0) };
            let _ = write!(
                text,
                "[[rule]]\nid = \"GAM-TEST-{index:03}\"\npositive = {positive}\nnegative = {negative}\n\n"
            );
        }
        std::fs::write(ledger.join("spec-rules.toml"), text).unwrap();
    }

    #[test]
    fn rg20_passes_at_95_percent_and_fails_below() {
        let dir = tempfile::tempdir().unwrap();
        seed_spec_rules(dir.path(), 19, 20);
        let (verdict, detail) = spec_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(detail.contains("19/20"), "{detail}");

        let dir = tempfile::tempdir().unwrap();
        seed_spec_rules(dir.path(), 18, 20);
        let (verdict, detail) = spec_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("GAM-TEST-018"), "{detail}");
    }

    fn seed_stdlib(root: &Path, documented: bool) {
        let features = root.join("ledger/features/std");
        std::fs::create_dir_all(&features).unwrap();
        std::fs::write(
            features.join("std.toml"),
            "[[feature]]\n\
             id = \"STD-STD-IO\"\n\
             title = \"io\"\n\
             area = \"std.std\"\n\
             tier = \"std\"\n\
             spec = \"README.md\"\n\
             target_level = \"L4\"\n\
             backends = [\"gam\"]\n\
             owner_lane = \"B\"\n\
             inventory = [\"stdlib.std.io.foo\"]\n",
        )
        .unwrap();
        let lib = root.join("crates/glyim-lang-std/lib");
        std::fs::create_dir_all(&lib).unwrap();
        let source = if documented {
            "/// Doc comment.\nfn foo() {}\n"
        } else {
            "fn foo() {}\n"
        };
        std::fs::write(lib.join("io.g"), source).unwrap();
    }

    fn seed_stdlib_fixture(root: &Path, body: &str) {
        let fixture = root.join("crates/glyim-test/tests/run-pass/std_stdlib_probe.g");
        std::fs::create_dir_all(fixture.parent().unwrap()).unwrap();
        std::fs::write(&fixture, body).unwrap();
        let store = root.join("ledger/evidence");
        std::fs::create_dir_all(&store).unwrap();
        let record = format!(
            "{{\"schema\":\"glyim.evidence/1\",\"name\":\"std_stdlib_probe.g\",\
             \"fixture\":\"crates/glyim-test/tests/run-pass/std_stdlib_probe.g\",\
             \"fixture_sha256\":\"{}\",\"revision\":\"default\",\"mode\":\"run-pass\",\
             \"outcome\":\"passed\",\"reason\":null,\"backend\":\"gam\",\"opt\":0,\
             \"features\":[\"STD-STD-IO\"],\"declared_backends\":[\"gam\"],\
             \"instructions\":null,\"rss_kb\":null}}\n",
            "0".repeat(64)
        );
        std::fs::write(store.join("test.jsonl"), record).unwrap();
    }

    fn seed_stdlib_bench(root: &Path, measured: u64, budget: u64) {
        let source = root.join("crates/glyim-lang-std/benches/stdlib.rs");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "fn main() {}\n").unwrap();
        std::fs::create_dir_all(root.join("perf")).unwrap();
        std::fs::write(
            root.join(STDLIB_BENCH_PATH),
            format!(
                "{{\"schema\":\"{STDLIB_BENCH_SCHEMA}\",\"entries\":[{{\
                 \"benchmark\":\"foo\",\"source\":\"crates/glyim-lang-std/benches/stdlib.rs\",\
                 \"wall_mean_ns\":{measured},\"budget_wall_mean_ns\":{budget}}}]}}\n"
            ),
        )
        .unwrap();
    }

    #[test]
    fn rg21_fails_on_undocumented_stdlib_items() {
        let dir = tempfile::tempdir().unwrap();
        seed_stdlib(dir.path(), false);
        let (verdict, detail) = stdlib_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("0/1 stdlib public item(s) documented"),
            "{detail}"
        );
    }

    #[test]
    fn rg21_fails_on_untested_stdlib_items() {
        let dir = tempfile::tempdir().unwrap();
        seed_stdlib(dir.path(), true);
        let (verdict, detail) = stdlib_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("1/1 stdlib public item(s) documented"),
            "{detail}"
        );
        assert!(
            detail.contains("0/1 stdlib public item(s) referenced by a passing fixture"),
            "{detail}"
        );
        assert!(
            detail.contains("stdlib.std.io.foo"),
            "the untested item must be named: {detail}"
        );
    }

    #[test]
    fn rg21_counts_references_in_comments_and_strings_as_untested() {
        let dir = tempfile::tempdir().unwrap();
        seed_stdlib(dir.path(), true);
        seed_stdlib_fixture(
            dir.path(),
            "//@ mode: run-pass\n// foo is mentioned here only\nfn main() -> i32 { let s = \"foo\"; 0 }\n",
        );
        let (verdict, detail) = stdlib_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("0/1 stdlib public item(s) referenced by a passing fixture"),
            "{detail}"
        );
    }

    #[test]
    fn rg21_reports_measured_coverage_and_unmeasured_benchmarks() {
        let dir = tempfile::tempdir().unwrap();
        seed_stdlib(dir.path(), true);
        seed_stdlib_fixture(
            dir.path(),
            "//@ mode: run-pass\n//@ feature: STD-STD-IO\nfn main() -> i32 { foo(); 0 }\n",
        );
        let (verdict, detail) = stdlib_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(
            detail.contains("1/1 stdlib public item(s) referenced by a passing fixture"),
            "{detail}"
        );
        assert!(detail.contains("no stdlib benchmark evidence"), "{detail}");
    }

    #[test]
    fn rg21_passes_when_documented_tested_and_within_benchmark_budget() {
        let dir = tempfile::tempdir().unwrap();
        seed_stdlib(dir.path(), true);
        seed_stdlib_fixture(
            dir.path(),
            "//@ mode: run-pass\n//@ feature: STD-STD-IO\nfn main() -> i32 { foo(); 0 }\n",
        );
        seed_stdlib_bench(dir.path(), 100, 200);
        let (verdict, detail) = stdlib_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(
            detail.contains("1/1 stdlib benchmark(s) within budget"),
            "{detail}"
        );
    }

    #[test]
    fn rg21_fails_when_a_stdlib_benchmark_exceeds_its_budget() {
        let dir = tempfile::tempdir().unwrap();
        seed_stdlib(dir.path(), true);
        seed_stdlib_fixture(
            dir.path(),
            "//@ mode: run-pass\n//@ feature: STD-STD-IO\nfn main() -> i32 { foo(); 0 }\n",
        );
        seed_stdlib_bench(dir.path(), 300, 200);
        let (verdict, detail) = stdlib_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("0/1 stdlib benchmark(s) within budget"),
            "{detail}"
        );
        assert!(detail.contains("over budget"), "{detail}");
    }

    #[test]
    fn stdlib_item_documented_accepts_extern_fn_declarations() {
        let source = "/// C-ABI entry point.\nextern \"C\" fn trampoline(arg: *mut u8) {}\n";
        assert!(stdlib_item_documented(source, "trampoline"));
        let undocumented = "extern \"C\" fn trampoline(arg: *mut u8) {}\n";
        assert!(!stdlib_item_documented(undocumented, "trampoline"));
    }

    fn feature_with_target(id: &str, tier: Tier, target: Level, computed: Level) -> FeatureLevel {
        FeatureLevel {
            id: id.to_string(),
            tier,
            target_level: target,
            computed_level: computed,
            capped_by: Vec::new(),
            unmeasured: Vec::new(),
            missing: Vec::new(),
        }
    }

    #[test]
    fn rg22_fails_tooling_features_below_target_and_passes_at_target() {
        let levels = [
            feature_with_target("TOOL-LSP-DIAG", Tier::Tooling, Level::L4, Level::L2),
            feature_with_target("LANG-CORE", Tier::Core, Level::L5, Level::L4),
        ];
        let (verdict, detail) = tooling_gate_verdict(&levels);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("0/1 tooling feature(s) at target_level"),
            "{detail}"
        );
        assert!(detail.contains("TOOL-LSP-DIAG"), "{detail}");

        let levels = [feature_with_target(
            "TOOL-LSP-DIAG",
            Tier::Tooling,
            Level::L4,
            Level::L4,
        )];
        let (verdict, detail) = tooling_gate_verdict(&levels);
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
    }

    #[test]
    fn rg23_fails_without_edition_policy_or_stability_tags_and_passes_with_both() {
        let dir = tempfile::tempdir().unwrap();
        let (verdict, detail) = stability_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("edition policy not written"), "{detail}");

        let docs = dir.path().join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("edition-policy.md"), "# Edition policy\n").unwrap();
        let features = dir.path().join("ledger/features/lang");
        std::fs::create_dir_all(&features).unwrap();
        std::fs::write(
            features.join("core.toml"),
            "[[feature]]\nid = \"LANG-CORE\"\ntier = \"core\"\nstability = \"stable\"\n",
        )
        .unwrap();
        let (verdict, detail) = stability_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(
            detail.contains("1/1 public language/std feature(s)"),
            "{detail}"
        );
    }

    // -- RG-24 fuzz campaigns ---------------------------------------------

    fn campaign(
        target: &str,
        campaign: &str,
        findings: u32,
        finished_at: &str,
    ) -> FuzzCampaignRecord {
        FuzzCampaignRecord {
            schema: crate::fuzz_campaign::FUZZ_CAMPAIGN_SCHEMA.to_string(),
            campaign: campaign.to_string(),
            target: target.to_string(),
            corpus_sha256: "0".repeat(64),
            cpu_seconds: 2.0,
            findings,
            finished_at: finished_at.to_string(),
        }
    }

    fn as_of(year: i32, month: u8, day: u8) -> NaiveDate {
        NaiveDate::new_unchecked(year, month, day)
    }

    #[test]
    fn rg24_is_unmeasured_without_campaign_records() {
        let (verdict, detail) = fuzz_gate_verdict(&[], &[], as_of(2026, 12, 24));
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("no fuzz campaign records"), "{detail}");
    }

    #[test]
    fn rg24_fails_with_zero_cpu_seconds() {
        let mut record = campaign("fuzz_parse_tokens", "c1", 0, "2026-12-24");
        record.cpu_seconds = 0.0;
        let (verdict, detail) = fuzz_gate_verdict(&[record], &[], as_of(2026, 12, 24));
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("0.00 CPU-seconds"), "{detail}");
    }

    #[test]
    fn rg24_passes_with_a_recent_clean_campaign() {
        let records = [
            campaign("fuzz_parse_tokens", "c1", 0, "2026-12-22"),
            campaign("fuzz_mir_passes", "c1", 0, "2026-12-22"),
        ];
        let (verdict, detail) = fuzz_gate_verdict(&records, &[], as_of(2026, 12, 24));
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(detail.contains("newest campaign c1"), "{detail}");
        assert!(detail.contains("2 day(s) ago"), "{detail}");
        assert!(detail.contains("2 target record(s)"), "{detail}");
    }

    #[test]
    fn rg24_accepts_the_seven_day_boundary_and_fails_at_eight() {
        let at_boundary = [campaign("t", "c1", 0, "2026-12-17")];
        let (verdict, detail) = fuzz_gate_verdict(&at_boundary, &[], as_of(2026, 12, 24));
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");

        let stale = [campaign("t", "c1", 0, "2026-12-16")];
        let (verdict, detail) = fuzz_gate_verdict(&stale, &[], as_of(2026, 12, 24));
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("is stale"), "{detail}");
        assert!(detail.contains("8 day(s) ago"), "{detail}");
    }

    #[test]
    fn rg24_fails_when_the_newest_campaign_recorded_findings() {
        let records = [
            campaign("fuzz_parse_tokens", "c1", 0, "2026-12-24"),
            campaign("fuzz_mir_passes", "c1", 2, "2026-12-24"),
        ];
        let (verdict, detail) = fuzz_gate_verdict(&records, &[], as_of(2026, 12, 24));
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("2 finding(s)"), "{detail}");
    }

    #[test]
    fn rg24_judges_the_newest_campaign_not_an_older_clean_one() {
        let records = [
            campaign("fuzz_parse_tokens", "old", 0, "2026-12-01"),
            campaign("fuzz_parse_tokens", "new", 1, "2026-12-24"),
        ];
        let (verdict, detail) = fuzz_gate_verdict(&records, &[], as_of(2026, 12, 24));
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("newest campaign new"), "{detail}");
    }

    #[test]
    fn rg24_fails_on_invalid_records_and_future_dates() {
        let (verdict, detail) = fuzz_gate_verdict(
            &[campaign("t", "c1", 0, "2026-12-24")],
            &["ledger/evidence/fuzz.jsonl:1: bad".to_string()],
            as_of(2026, 12, 24),
        );
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("1 invalid campaign record(s)"), "{detail}");

        let future = [campaign("t", "c1", 0, "2026-12-30")];
        let (verdict, detail) = fuzz_gate_verdict(&future, &[], as_of(2026, 12, 24));
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("in the future"), "{detail}");
    }

    #[test]
    fn rg24_arm_reads_campaigns_at_the_input_root() {
        let dir = tempfile::tempdir().unwrap();
        let evidence = dir.path().join("ledger/evidence");
        std::fs::create_dir_all(&evidence).unwrap();
        let record = campaign("fuzz_parse_tokens", "c1", 0, "2026-12-24");
        std::fs::write(
            evidence.join("fuzz.jsonl"),
            format!(
                "{}\n",
                serde_json::to_string(&record).expect("serialize campaign")
            ),
        )
        .unwrap();
        let loaded = crate::fuzz_campaign::load_fuzz_campaigns(dir.path());
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let rows = evaluate_gates(
            &registry(&[gate("RG-24", GateEvidence::Fuzz)]),
            &GateInputs {
                root: dir.path(),
                levels: &[],
                gaps: &[],
                measurements: None,
                fuzz_campaigns: &loaded.records,
                fuzz_errors: &loaded.errors,
                differential_records: &[],
                differential_errors: &[],
                translation_validation_records: &[],
                translation_validation_errors: &[],
                as_of: as_of(2026, 12, 24),
            },
        );
        assert_eq!(rows[0].verdict, GateVerdict::Pass, "{}", rows[0].detail);
    }

    // -- RG-01 no ICE ------------------------------------------------------

    fn seed_ice_record(root: &Path, ices: u32, corpus_files: u32) {
        let evidence = root.join("ledger/evidence");
        std::fs::create_dir_all(&evidence).unwrap();
        let record = crate::ice_evidence::IceScanRecord {
            schema: crate::ice_evidence::ICE_EVIDENCE_SCHEMA.to_string(),
            scanner: "scripts/ice-scan.py".to_string(),
            corpus_files,
            generated_programs: 240,
            ices,
            rustc: "rustc 1.95.0".to_string(),
            host: "test-host".to_string(),
            finished_at: "2026-12-29".to_string(),
        };
        let path = evidence.join("ice.jsonl");
        let mut text = std::fs::read_to_string(&path).unwrap_or_default();
        text.push_str(&serde_json::to_string(&record).unwrap());
        text.push('\n');
        std::fs::write(&path, text).unwrap();
    }

    fn seed_corpus_file(root: &Path, name: &str) {
        let dir = root.join("fuzz/corpus/fuzz_parse");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), "fn main() -> i32 { 0 }\n").unwrap();
    }

    fn fuzz_hours(
        target: &str,
        campaign: &str,
        cpu_hours: f64,
        findings: u32,
        finished_at: &str,
    ) -> FuzzCampaignRecord {
        FuzzCampaignRecord {
            schema: crate::fuzz_campaign::FUZZ_CAMPAIGN_SCHEMA.to_string(),
            campaign: campaign.to_string(),
            target: target.to_string(),
            corpus_sha256: "0".repeat(64),
            cpu_seconds: cpu_hours * 3600.0,
            findings,
            finished_at: finished_at.to_string(),
        }
    }

    #[test]
    fn rg01_is_unmeasured_without_ice_scan_records() {
        let dir = tempfile::tempdir().unwrap();
        let (verdict, detail) = no_ice_gate_verdict(dir.path(), &[], &[]);
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("no ICE scan records"), "{detail}");
    }

    #[test]
    fn rg01_fails_with_the_real_fuzz_cpu_hour_shortfall() {
        let dir = tempfile::tempdir().unwrap();
        seed_corpus_file(dir.path(), "empty_main.g");
        seed_ice_record(dir.path(), 0, 1);
        let campaigns = [fuzz_hours("t", "c1", 7.0, 0, "2026-12-29")];
        let (verdict, detail) = no_ice_gate_verdict(dir.path(), &campaigns, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("0 ICE(s) over 241 program(s)"), "{detail}");
        assert!(
            detail.contains("cumulative fuzz 7.00 CPU-hours of 1000 required"),
            "{detail}"
        );
        assert!(
            detail.contains("last 100 CPU-hours not covered"),
            "{detail}"
        );
    }

    #[test]
    fn rg01_fails_when_the_newest_scan_records_an_ice() {
        let dir = tempfile::tempdir().unwrap();
        seed_corpus_file(dir.path(), "empty_main.g");
        seed_ice_record(dir.path(), 0, 1);
        seed_ice_record(dir.path(), 2, 1);
        let (verdict, detail) = no_ice_gate_verdict(dir.path(), &[], &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("2 ICE(s)"), "{detail}");
        assert!(detail.contains("zero ICEs required"), "{detail}");
    }

    #[test]
    fn rg01_passes_with_a_clean_scan_and_enough_clean_fuzz_hours() {
        let dir = tempfile::tempdir().unwrap();
        seed_corpus_file(dir.path(), "empty_main.g");
        seed_ice_record(dir.path(), 0, 1);
        let campaigns = [
            fuzz_hours("t", "old", 900.0, 0, "2026-12-28"),
            fuzz_hours("t", "new", 200.0, 0, "2026-12-29"),
        ];
        let (verdict, detail) = no_ice_gate_verdict(dir.path(), &campaigns, &[]);
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(
            detail.contains("cumulative fuzz 1100.00 CPU-hours >= 1000"),
            "{detail}"
        );
        assert!(detail.contains("last 100 CPU-hours clean"), "{detail}");
    }

    #[test]
    fn rg01_fails_when_the_last_hundred_cpu_hours_recorded_findings() {
        let dir = tempfile::tempdir().unwrap();
        seed_corpus_file(dir.path(), "empty_main.g");
        seed_ice_record(dir.path(), 0, 1);
        let campaigns = [
            fuzz_hours("t", "old", 1000.0, 0, "2026-12-28"),
            fuzz_hours("t", "new", 150.0, 1, "2026-12-29"),
        ];
        let (verdict, detail) = no_ice_gate_verdict(dir.path(), &campaigns, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("last 100 CPU-hours recorded 1 finding(s)"),
            "{detail}"
        );
    }

    #[test]
    fn rg01_fails_when_the_scan_lags_the_fuzz_corpus() {
        let dir = tempfile::tempdir().unwrap();
        seed_corpus_file(dir.path(), "a.g");
        seed_corpus_file(dir.path(), "b.g");
        seed_ice_record(dir.path(), 0, 1);
        let campaigns = [fuzz_hours("t", "c1", 1000.0, 0, "2026-12-29")];
        let (verdict, detail) = no_ice_gate_verdict(dir.path(), &campaigns, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("scan covered 1 of 2 fuzz corpus file(s)"),
            "{detail}"
        );
    }

    #[test]
    fn rg01_fails_on_a_zero_corpus_scan() {
        let dir = tempfile::tempdir().unwrap();
        let evidence = dir.path().join("ledger/evidence");
        std::fs::create_dir_all(&evidence).unwrap();
        let record = crate::ice_evidence::IceScanRecord {
            schema: crate::ice_evidence::ICE_EVIDENCE_SCHEMA.to_string(),
            scanner: "scripts/ice-scan.py".to_string(),
            corpus_files: 0,
            generated_programs: 0,
            ices: 0,
            rustc: "rustc 1.95.0".to_string(),
            host: "test-host".to_string(),
            finished_at: "2026-12-29".to_string(),
        };
        std::fs::write(
            evidence.join("ice.jsonl"),
            format!("{}\n", serde_json::to_string(&record).unwrap()),
        )
        .unwrap();
        let campaigns = [fuzz_hours("t", "c1", 1000.0, 0, "2026-12-29")];
        let (verdict, detail) = no_ice_gate_verdict(dir.path(), &campaigns, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("invalid ICE scan record"), "{detail}");
        assert!(detail.contains("corpus_files is 0"), "{detail}");
    }

    #[test]
    fn rg01_fails_on_a_malformed_ice_evidence_store() {
        let dir = tempfile::tempdir().unwrap();
        let evidence = dir.path().join("ledger/evidence");
        std::fs::create_dir_all(&evidence).unwrap();
        std::fs::write(evidence.join("ice.jsonl"), "{\"schema\":\"bad\"}\n").unwrap();
        let (verdict, detail) = no_ice_gate_verdict(dir.path(), &[], &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("invalid ICE scan record"), "{detail}");
    }

    // -- RG-02 backend agreement ------------------------------------------

    fn diff_record(
        corpus: &str,
        opt_level: u8,
        disagree: u32,
        generated: u64,
        finished_at: &str,
    ) -> DifferentialEvidenceRecord {
        DifferentialEvidenceRecord {
            schema: crate::differential_evidence::DIFFERENTIAL_EVIDENCE_SCHEMA.to_string(),
            corpus: corpus.to_string(),
            opt_level,
            compared: 50,
            disagreements: disagree,
            interp_only: 0,
            skipped: 1,
            generated_programs: generated,
            finished_at: finished_at.to_string(),
        }
    }

    fn clean_differential_run(
        generated: u64,
        finished_at: &str,
    ) -> Vec<DifferentialEvidenceRecord> {
        DIFFERENTIAL_CORPORA
            .into_iter()
            .flat_map(|corpus| {
                DIFFERENTIAL_OPT_LEVELS
                    .into_iter()
                    .map(move |opt| diff_record(corpus, opt, 0, generated, finished_at))
            })
            .collect()
    }

    #[test]
    fn rg02_is_unmeasured_without_differential_records() {
        let (verdict, detail) = backend_agreement_gate_verdict(&[], &[]);
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(
            detail.contains("no differential evidence records"),
            "{detail}"
        );
    }

    #[test]
    fn rg02_fails_on_invalid_records_and_missing_slices() {
        let (verdict, detail) = backend_agreement_gate_verdict(
            &clean_differential_run(MIN_GENERATED_PROGRAMS, "2026-12-24"),
            &["ledger/evidence/differential.jsonl:1: bad".to_string()],
        );
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("1 invalid differential record(s)"),
            "{detail}"
        );

        let partial = [
            diff_record("run-pass", 0, 0, MIN_GENERATED_PROGRAMS, "2026-12-24"),
            diff_record("run-pass", 2, 0, MIN_GENERATED_PROGRAMS, "2026-12-24"),
        ];
        let (verdict, detail) = backend_agreement_gate_verdict(&partial, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("missing differential record for corpus run-fail at -O0"),
            "{detail}"
        );
    }

    #[test]
    fn rg02_fails_on_any_disagreement_and_names_the_slice() {
        let mut records = clean_differential_run(MIN_GENERATED_PROGRAMS, "2026-12-24");
        records
            .iter_mut()
            .find(|r| r.corpus == "run-fail" && r.opt_level == 2)
            .expect("slice present")
            .disagreements = 3;
        let (verdict, detail) = backend_agreement_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("run-fail at -O2: 3 disagreement(s)"),
            "{detail}"
        );
    }

    #[test]
    fn rg02_fails_on_a_zero_compared_slice() {
        let mut records = clean_differential_run(MIN_GENERATED_PROGRAMS, "2026-12-24");
        records
            .iter_mut()
            .find(|r| r.corpus == "run-pass" && r.opt_level == 0)
            .expect("slice present")
            .compared = 0;
        let (verdict, detail) = backend_agreement_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("0 programs compared"), "{detail}");
    }

    #[test]
    fn rg02_fails_below_the_generated_program_threshold() {
        let records = clean_differential_run(MIN_GENERATED_PROGRAMS - 1, "2026-12-24");
        let (verdict, detail) = backend_agreement_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("999999 generated program(s) compared < 1000000"),
            "{detail}"
        );
    }

    #[test]
    fn rg02_passes_only_when_every_slice_is_clean_and_generated_bound_is_met() {
        let records = clean_differential_run(MIN_GENERATED_PROGRAMS, "2026-12-24");
        let (verdict, detail) = backend_agreement_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(detail.contains("0 disagreement(s)"), "{detail}");
        assert!(detail.contains("200 compared program(s)"), "{detail}");
        assert!(detail.contains("1000000 generated program(s)"), "{detail}");
    }

    #[test]
    fn rg02_judges_the_newest_record_per_slice() {
        let mut records = clean_differential_run(MIN_GENERATED_PROGRAMS, "2026-12-01");
        let mut newer = diff_record("run-pass", 0, 2, MIN_GENERATED_PROGRAMS, "2026-12-24");
        newer.compared = 50;
        records.push(newer);
        let (verdict, detail) = backend_agreement_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("run-pass at -O0: 2 disagreement(s)"),
            "{detail}"
        );
    }

    #[test]
    fn rg02_arm_reads_records_at_the_input_root() {
        let dir = tempfile::tempdir().unwrap();
        let evidence = dir.path().join("ledger/evidence");
        std::fs::create_dir_all(&evidence).unwrap();
        let mut lines = String::new();
        for record in clean_differential_run(MIN_GENERATED_PROGRAMS, "2026-12-24") {
            lines.push_str(&serde_json::to_string(&record).expect("serialize record"));
            lines.push('\n');
        }
        std::fs::write(evidence.join("differential.jsonl"), lines).unwrap();
        let loaded = crate::differential_evidence::load_differential_evidence(dir.path());
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let rows = evaluate_gates(
            &registry(&[gate("RG-02", GateEvidence::Differential)]),
            &GateInputs {
                root: dir.path(),
                levels: &[],
                gaps: &[],
                measurements: None,
                fuzz_campaigns: &[],
                fuzz_errors: &[],
                differential_records: &loaded.records,
                differential_errors: &loaded.errors,
                translation_validation_records: &[],
                translation_validation_errors: &[],
                as_of: as_of(2026, 12, 24),
            },
        );
        assert_eq!(rows[0].verdict, GateVerdict::Pass, "{}", rows[0].detail);
        assert_eq!(rows[0].evidence.as_str(), "differential");
    }

    // -- RG-03 optimizer validity ---------------------------------------

    fn tv_record(
        corpus: &str,
        bodies: u64,
        violations: u64,
        unknowns: u64,
        generated: u64,
        finished: &str,
    ) -> TranslationValidationEvidenceRecord {
        TranslationValidationEvidenceRecord {
            schema: crate::translation_validation_evidence::TRANSLATION_VALIDATION_EVIDENCE_SCHEMA
                .to_string(),
            corpus: corpus.to_string(),
            bodies,
            changed: bodies / 2,
            violations,
            unknowns,
            generated_bodies: generated,
            finished_at: finished.to_string(),
        }
    }

    fn clean_tv_run(generated: u64) -> Vec<TranslationValidationEvidenceRecord> {
        vec![
            tv_record("run-pass", 120, 0, 0, 0, "2026-12-25"),
            tv_record("run-fail", 16, 0, 0, 0, "2026-12-25"),
            tv_record("generated-mir", generated, 0, 0, generated, "2026-12-25"),
        ]
    }

    #[test]
    fn rg03_is_unmeasured_without_translation_validation_records() {
        let (verdict, detail) = optimizer_validity_gate_verdict(&[], &[]);
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(
            detail.contains("no translation-validation evidence records"),
            "{detail}"
        );
    }

    #[test]
    fn rg03_fails_on_invalid_records_and_missing_corpora() {
        let (verdict, detail) = optimizer_validity_gate_verdict(
            &clean_tv_run(MIN_GENERATED_MIR_BODIES),
            &["ledger/evidence/translation-validation.jsonl:1: bad".to_string()],
        );
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("1 invalid translation-validation record(s)"),
            "{detail}"
        );

        let partial = [
            tv_record("run-pass", 120, 0, 0, 0, "2026-12-25"),
            tv_record(
                "generated-mir",
                MIN_GENERATED_MIR_BODIES,
                0,
                0,
                MIN_GENERATED_MIR_BODIES,
                "2026-12-25",
            ),
        ];
        let (verdict, detail) = optimizer_validity_gate_verdict(&partial, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("missing translation-validation record for corpus run-fail"),
            "{detail}"
        );
    }

    #[test]
    fn rg03_fails_on_any_violation_and_names_the_corpus() {
        let mut records = clean_tv_run(MIN_GENERATED_MIR_BODIES);
        records
            .iter_mut()
            .find(|r| r.corpus == "run-pass")
            .expect("corpus present")
            .violations = 2;
        let (verdict, detail) = optimizer_validity_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("run-pass: 2 translation-validation violation(s)"),
            "{detail}"
        );
    }

    #[test]
    fn rg03_fails_when_the_unknown_rate_exceeds_the_calibration_bound() {
        let mut records = clean_tv_run(MIN_GENERATED_MIR_BODIES);
        records
            .iter_mut()
            .find(|r| r.corpus == "run-fail")
            .expect("corpus present")
            .unknowns = 1;
        let (verdict, detail) = optimizer_validity_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("unknown rate 1/16 exceeds"), "{detail}");
    }

    #[test]
    fn rg03_fails_on_a_zero_body_slice() {
        let mut records = clean_tv_run(MIN_GENERATED_MIR_BODIES);
        records
            .iter_mut()
            .find(|r| r.corpus == "run-pass")
            .expect("corpus present")
            .bodies = 0;
        let (verdict, detail) = optimizer_validity_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("run-pass: 0 bodies validated"), "{detail}");

        let mut records = clean_tv_run(MIN_GENERATED_MIR_BODIES);
        records
            .iter_mut()
            .find(|r| r.corpus == "generated-mir")
            .expect("corpus present")
            .bodies = 0;
        let (verdict, detail) = optimizer_validity_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("generated-mir: 0 bodies validated"),
            "{detail}"
        );
    }

    #[test]
    fn rg03_fails_below_the_generated_mir_body_threshold() {
        let records = clean_tv_run(MIN_GENERATED_MIR_BODIES - 1);
        let (verdict, detail) = optimizer_validity_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("999999 generated MIR body/bodies validated < 1000000"),
            "{detail}"
        );
    }

    #[test]
    fn rg03_passes_only_when_every_corpus_is_clean_and_generated_bound_is_met() {
        let records = clean_tv_run(MIN_GENERATED_MIR_BODIES);
        let (verdict, detail) = optimizer_validity_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(
            detail.contains("0 translation-validation violation(s)"),
            "{detail}"
        );
        assert!(
            detail.contains("1000000 generated MIR body/bodies"),
            "{detail}"
        );
    }

    #[test]
    fn rg03_judges_the_newest_record_per_corpus() {
        let mut records = clean_tv_run(MIN_GENERATED_MIR_BODIES);
        let mut newer = tv_record("run-pass", 120, 1, 0, 0, "2026-12-26");
        newer.bodies = 130;
        records.push(newer);
        let (verdict, detail) = optimizer_validity_gate_verdict(&records, &[]);
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("run-pass: 1 translation-validation violation(s)"),
            "{detail}"
        );
    }

    #[test]
    fn rg03_arm_reads_records_at_the_input_root() {
        let dir = tempfile::tempdir().unwrap();
        let evidence = dir.path().join("ledger/evidence");
        std::fs::create_dir_all(&evidence).unwrap();
        let mut lines = String::new();
        for record in clean_tv_run(MIN_GENERATED_MIR_BODIES) {
            lines.push_str(&serde_json::to_string(&record).expect("serialize record"));
            lines.push('\n');
        }
        std::fs::write(evidence.join("translation-validation.jsonl"), lines).unwrap();
        let loaded = crate::translation_validation_evidence::load_translation_validation_evidence(
            dir.path(),
        );
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let rows = evaluate_gates(
            &registry(&[gate("RG-03", GateEvidence::TranslationValidation)]),
            &GateInputs {
                root: dir.path(),
                levels: &[],
                gaps: &[],
                measurements: None,
                fuzz_campaigns: &[],
                fuzz_errors: &[],
                differential_records: &[],
                differential_errors: &[],
                translation_validation_records: &loaded.records,
                translation_validation_errors: &loaded.errors,
                as_of: as_of(2026, 12, 25),
            },
        );
        assert_eq!(rows[0].verdict, GateVerdict::Pass, "{}", rows[0].detail);
        assert_eq!(rows[0].evidence.as_str(), "translation-validation");
    }

    // -- outcome ---------------------------------------------------------

    #[test]
    fn outcome_counts_fail_and_unmeasured_rows() {
        let parsed = outcome(vec![
            GateVerdictRow {
                id: "RG-09".to_string(),
                title: "t".to_string(),
                criterion: "c".to_string(),
                evidence: GateEvidence::Levels,
                verdict: GateVerdict::Fail,
                detail: "d".to_string(),
            },
            GateVerdictRow {
                id: "RG-01".to_string(),
                title: "t".to_string(),
                criterion: "c".to_string(),
                evidence: GateEvidence::None,
                verdict: GateVerdict::Unmeasured,
                detail: "d".to_string(),
            },
            GateVerdictRow {
                id: "RG-10".to_string(),
                title: "t".to_string(),
                criterion: "c".to_string(),
                evidence: GateEvidence::Gaps,
                verdict: GateVerdict::Pass,
                detail: "d".to_string(),
            },
        ]);
        assert_eq!(parsed.gates, 3);
        assert_eq!(parsed.failing, 1);
        assert_eq!(parsed.unmeasured, 1);
        assert!(parsed.is_ok());
    }

    // -- renderers -------------------------------------------------------

    #[test]
    fn text_table_renders_summary_rows_and_details() {
        let parsed = outcome(vec![GateVerdictRow {
            id: "RG-01".to_string(),
            title: "No ICE".to_string(),
            criterion: "0 ICEs".to_string(),
            evidence: GateEvidence::None,
            verdict: GateVerdict::Unmeasured,
            detail: "no evidence source records this gate yet".to_string(),
        }]);
        let text = format_gates_text(&parsed);
        assert!(
            text.contains("gates: 1 declared, 0 pass, 0 fail, 1 unmeasured"),
            "{text}"
        );
        assert!(text.contains("RG-01"), "{text}");
        assert!(text.contains("[none]"), "{text}");
        assert!(text.contains("criterion: 0 ICEs"), "{text}");
        assert!(text.contains("detail: no evidence source"), "{text}");
    }

    #[test]
    fn json_contract_carries_schema_counts_and_rows() {
        let parsed = outcome(vec![GateVerdictRow {
            id: "RG-10".to_string(),
            title: "Gap closure".to_string(),
            criterion: "0 open class-b gaps".to_string(),
            evidence: GateEvidence::Gaps,
            verdict: GateVerdict::Fail,
            detail: "1 open class-b gap(s)".to_string(),
        }]);
        let json = format_gates_json(&parsed);
        let value: serde_json::Value = serde_json::from_str(&json).expect("json");
        assert_eq!(value["schema"], GATES_REPORT_SCHEMA);
        assert_eq!(value["gates"], 1);
        assert_eq!(value["fail"], 1);
        assert_eq!(value["pass"], 0);
        assert_eq!(value["entries"][0]["id"], "RG-10");
        assert_eq!(value["entries"][0]["verdict"], "fail");
        assert_eq!(value["entries"][0]["evidence"], "gaps");
    }

    #[test]
    fn renderers_are_byte_identical_on_repeat_runs() {
        let parsed = outcome(vec![GateVerdictRow {
            id: "RG-01".to_string(),
            title: "No ICE".to_string(),
            criterion: "0 ICEs".to_string(),
            evidence: GateEvidence::None,
            verdict: GateVerdict::Unmeasured,
            detail: "d".to_string(),
        }]);
        assert_eq!(format_gates_text(&parsed), format_gates_text(&parsed));
        assert_eq!(format_gates_json(&parsed), format_gates_json(&parsed));
    }

    // -- performance measurement sources -----------------------------------

    fn determinism_evidence() -> DeterminismEvidence {
        DeterminismEvidence {
            threads: vec![1, 2, 4, 8, 16],
            seeds: vec![0, 1, 42],
            path_prefixes: vec!["/a".to_string(), "/b".to_string()],
            machines: vec!["host-a".to_string(), "host-b".to_string()],
            cases: 12,
            identical: true,
            digest: "deadbeef".to_string(),
        }
    }

    fn measurements_with(determinism: Option<DeterminismEvidence>) -> Measurements {
        Measurements {
            schema: MEASUREMENTS_SCHEMA.to_string(),
            determinism,
            ..Measurements::empty()
        }
    }

    fn eval_measurements(evidence: GateEvidence, measurements: &Measurements) -> GateVerdictRow {
        let mut rows = evaluate_gates(
            &registry(&[gate("RG-XX", evidence)]),
            &GateInputs {
                root: Path::new("."),
                levels: &[],
                gaps: &[],
                measurements: Some(measurements),
                fuzz_campaigns: &[],
                fuzz_errors: &[],
                differential_records: &[],
                differential_errors: &[],
                translation_validation_records: &[],
                translation_validation_errors: &[],
                as_of: NaiveDate::new_unchecked(2026, 12, 24),
            },
        );
        rows.remove(0)
    }

    #[test]
    fn rg04_passes_when_every_dimension_is_covered_and_identical() {
        let doc = measurements_with(Some(determinism_evidence()));
        let row = eval_measurements(GateEvidence::Determinism, &doc);
        assert_eq!(row.verdict, GateVerdict::Pass, "{}", row.detail);
        assert!(row.detail.contains("byte-identical"), "{}", row.detail);
    }

    #[test]
    fn rg04_is_unmeasured_when_a_dimension_is_missing() {
        let mut evidence = determinism_evidence();
        evidence.machines = vec!["host-a".to_string()];
        let doc = measurements_with(Some(evidence));
        let row = eval_measurements(GateEvidence::Determinism, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
        assert!(row.detail.contains("two machines"), "{}", row.detail);
    }

    #[test]
    fn rg04_fails_when_outputs_differ() {
        let mut evidence = determinism_evidence();
        evidence.identical = false;
        let doc = measurements_with(Some(evidence));
        let row = eval_measurements(GateEvidence::Determinism, &doc);
        assert_eq!(row.verdict, GateVerdict::Fail);
    }

    #[test]
    fn rg04_fails_with_zero_cases() {
        let mut evidence = determinism_evidence();
        evidence.cases = 0;
        let doc = measurements_with(Some(evidence));
        let row = eval_measurements(GateEvidence::Determinism, &doc);
        assert_eq!(row.verdict, GateVerdict::Fail, "{}", row.detail);
        assert!(
            row.detail.contains("0 determinism case(s)"),
            "{}",
            row.detail
        );
    }

    #[test]
    fn rg04_without_a_measurement_is_unmeasured() {
        let doc = measurements_with(None);
        let row = eval_measurements(GateEvidence::Determinism, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
    }

    #[test]
    fn rg11_is_unmeasured_on_a_wall_only_host() {
        let mut doc = measurements_with(None);
        doc.compile_time = Some(CompileTimeEvidence {
            source: "wall".to_string(),
            entries: vec![CompileTimeEntry {
                program: "./bench".to_string(),
                instructions_mean: None,
                budget_instructions: Some(100),
            }],
        });
        let row = eval_measurements(GateEvidence::Budgets, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
        assert!(row.detail.contains("wall"), "{}", row.detail);
    }

    #[test]
    fn rg11_passes_below_and_fails_above_the_instruction_budget() {
        let mut doc = measurements_with(None);
        doc.compile_time = Some(CompileTimeEvidence {
            source: "perf".to_string(),
            entries: vec![CompileTimeEntry {
                program: "./bench".to_string(),
                instructions_mean: Some(90),
                budget_instructions: Some(100),
            }],
        });
        assert_eq!(
            eval_measurements(GateEvidence::Budgets, &doc).verdict,
            GateVerdict::Pass
        );
        doc.compile_time = Some(CompileTimeEvidence {
            source: "perf".to_string(),
            entries: vec![CompileTimeEntry {
                program: "./bench".to_string(),
                instructions_mean: Some(110),
                budget_instructions: Some(100),
            }],
        });
        assert_eq!(
            eval_measurements(GateEvidence::Budgets, &doc).verdict,
            GateVerdict::Fail
        );
    }

    #[test]
    fn rg11_accepts_the_llvm_ir_proxy_and_fails_above_budget() {
        let mut doc = measurements_with(None);
        doc.compile_time = Some(CompileTimeEvidence {
            source: "llvm-ir".to_string(),
            entries: vec![CompileTimeEntry {
                program: "./bench".to_string(),
                instructions_mean: Some(227),
                budget_instructions: Some(454),
            }],
        });
        assert_eq!(
            eval_measurements(GateEvidence::Budgets, &doc).verdict,
            GateVerdict::Pass
        );
        doc.compile_time = Some(CompileTimeEvidence {
            source: "llvm-ir".to_string(),
            entries: vec![CompileTimeEntry {
                program: "./bench".to_string(),
                instructions_mean: Some(455),
                budget_instructions: Some(454),
            }],
        });
        assert_eq!(
            eval_measurements(GateEvidence::Budgets, &doc).verdict,
            GateVerdict::Fail
        );
    }

    #[test]
    fn rg11_is_unmeasured_on_zero_counts_and_zero_budgets() {
        let mut doc = measurements_with(None);
        doc.compile_time = Some(CompileTimeEvidence {
            source: "perf".to_string(),
            entries: vec![CompileTimeEntry {
                program: "./bench".to_string(),
                instructions_mean: Some(0),
                budget_instructions: Some(100),
            }],
        });
        let row = eval_measurements(GateEvidence::Budgets, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured, "{}", row.detail);
        assert!(
            row.detail.contains("zero instruction count"),
            "{}",
            row.detail
        );

        doc.compile_time = Some(CompileTimeEvidence {
            source: "perf".to_string(),
            entries: vec![CompileTimeEntry {
                program: "./bench".to_string(),
                instructions_mean: Some(90),
                budget_instructions: Some(0),
            }],
        });
        let row = eval_measurements(GateEvidence::Budgets, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured, "{}", row.detail);
        assert!(
            row.detail.contains("no committed instruction budget"),
            "{}",
            row.detail
        );
    }

    #[test]
    fn rg11_is_unmeasured_for_an_unknown_instruction_source() {
        let mut doc = measurements_with(None);
        doc.compile_time = Some(CompileTimeEvidence {
            source: "magic".to_string(),
            entries: vec![CompileTimeEntry {
                program: "./bench".to_string(),
                instructions_mean: Some(90),
                budget_instructions: Some(100),
            }],
        });
        let row = eval_measurements(GateEvidence::Budgets, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
        assert!(row.detail.contains("unknown"), "{}", row.detail);
    }

    #[test]
    fn rg12_passes_all_generators_below_one_point_two_and_fails_above() {
        let mut doc = measurements_with(None);
        let entries: Vec<ScalingEntry> = SCALING_GENERATORS
            .iter()
            .map(|generator| ScalingEntry {
                generator: (*generator).to_string(),
                exponent: Some(1.05),
                points: 4,
            })
            .collect();
        doc.scaling = Some(ScalingEvidence { entries });
        assert_eq!(
            eval_measurements(GateEvidence::Scaling, &doc).verdict,
            GateVerdict::Pass
        );

        let mut entries: Vec<ScalingEntry> = SCALING_GENERATORS
            .iter()
            .map(|generator| ScalingEntry {
                generator: (*generator).to_string(),
                exponent: Some(1.05),
                points: 4,
            })
            .collect();
        entries[0].exponent = Some(1.5);
        doc.scaling = Some(ScalingEvidence { entries });
        let row = eval_measurements(GateEvidence::Scaling, &doc);
        assert_eq!(row.verdict, GateVerdict::Fail);
        assert!(row.detail.contains("wide"), "{}", row.detail);
    }

    #[test]
    fn rg12_is_unmeasured_when_a_generator_is_not_fitted() {
        let mut doc = measurements_with(None);
        doc.scaling = Some(ScalingEvidence {
            entries: vec![ScalingEntry {
                generator: "wide".to_string(),
                exponent: Some(1.0),
                points: 4,
            }],
        });
        let row = eval_measurements(GateEvidence::Scaling, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
        assert!(row.detail.contains("deep"), "{}", row.detail);
    }

    #[test]
    fn rg12_is_unmeasured_when_a_generator_has_zero_points() {
        let mut doc = measurements_with(None);
        let mut entries: Vec<ScalingEntry> = SCALING_GENERATORS
            .iter()
            .map(|generator| ScalingEntry {
                generator: (*generator).to_string(),
                exponent: Some(1.05),
                points: 4,
            })
            .collect();
        entries[0].points = 0;
        doc.scaling = Some(ScalingEvidence { entries });
        let row = eval_measurements(GateEvidence::Scaling, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured, "{}", row.detail);
        assert!(row.detail.contains("wide"), "{}", row.detail);
    }

    #[test]
    fn rg13_stays_unmeasured_without_an_rss_budget() {
        let mut doc = measurements_with(None);
        doc.memory = Some(MemoryEvidence {
            entries: vec![MemoryEntry {
                program: "wide-0-32".to_string(),
                peak_rss_kb: 20_000,
                budget_rss_kb: None,
            }],
        });
        let row = eval_measurements(GateEvidence::Memory, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
        assert!(row.detail.contains("20000 KiB"), "{}", row.detail);
    }

    #[test]
    fn rg13_is_unmeasured_with_a_zero_peak_rss_or_zero_budget() {
        let mut doc = measurements_with(None);
        doc.memory = Some(MemoryEvidence {
            entries: vec![MemoryEntry {
                program: "wide-0-32".to_string(),
                peak_rss_kb: 0,
                budget_rss_kb: Some(30_000),
            }],
        });
        let row = eval_measurements(GateEvidence::Memory, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured, "{}", row.detail);
        assert!(row.detail.contains("zero peak RSS"), "{}", row.detail);

        doc.memory = Some(MemoryEvidence {
            entries: vec![MemoryEntry {
                program: "wide-0-32".to_string(),
                peak_rss_kb: 20_000,
                budget_rss_kb: Some(0),
            }],
        });
        let row = eval_measurements(GateEvidence::Memory, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured, "{}", row.detail);
    }

    #[test]
    fn rg13_passes_within_budget_and_fails_above() {
        let mut doc = measurements_with(None);
        doc.memory = Some(MemoryEvidence {
            entries: vec![MemoryEntry {
                program: "wide-0-32".to_string(),
                peak_rss_kb: 20_000,
                budget_rss_kb: Some(30_000),
            }],
        });
        assert_eq!(
            eval_measurements(GateEvidence::Memory, &doc).verdict,
            GateVerdict::Pass
        );
        doc.memory = Some(MemoryEvidence {
            entries: vec![MemoryEntry {
                program: "wide-0-32".to_string(),
                peak_rss_kb: 20_000,
                budget_rss_kb: Some(10_000),
            }],
        });
        assert_eq!(
            eval_measurements(GateEvidence::Memory, &doc).verdict,
            GateVerdict::Fail
        );
    }

    #[test]
    fn rg15_is_unmeasured_without_runtime_evidence() {
        let doc = measurements_with(None);
        let row = eval_measurements(GateEvidence::Runtime, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
    }

    #[test]
    fn rg15_is_unmeasured_without_a_calibrated_ratio_budget() {
        let mut doc = measurements_with(None);
        doc.runtime = Some(RuntimeEvidence {
            reference: "cc -O2".to_string(),
            max_geo_mean_ratio: None,
            entries: vec![RuntimeEntry {
                program: "sum-mod".to_string(),
                mean_ns: 10,
                reference_mean_ns: 5,
            }],
        });
        let row = eval_measurements(GateEvidence::Runtime, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
        assert!(row.detail.contains("no calibrated"), "{}", row.detail);
    }

    #[test]
    fn rg15_computes_the_geo_mean_ratio_against_the_budget() {
        let mut doc = measurements_with(None);
        // ratios 2.0 and 0.5: geometric mean = 1.0.
        doc.runtime = Some(RuntimeEvidence {
            reference: "cc -O2".to_string(),
            max_geo_mean_ratio: Some(1.0),
            entries: vec![
                RuntimeEntry {
                    program: "a".to_string(),
                    mean_ns: 20,
                    reference_mean_ns: 10,
                },
                RuntimeEntry {
                    program: "b".to_string(),
                    mean_ns: 10,
                    reference_mean_ns: 20,
                },
            ],
        });
        let row = eval_measurements(GateEvidence::Runtime, &doc);
        assert_eq!(row.verdict, GateVerdict::Pass, "{}", row.detail);
        assert!(row.detail.contains("1.000"), "{}", row.detail);

        doc.runtime = Some(RuntimeEvidence {
            reference: "cc -O2".to_string(),
            max_geo_mean_ratio: Some(0.9),
            entries: vec![RuntimeEntry {
                program: "a".to_string(),
                mean_ns: 20,
                reference_mean_ns: 10,
            }],
        });
        let row = eval_measurements(GateEvidence::Runtime, &doc);
        assert_eq!(row.verdict, GateVerdict::Fail, "{}", row.detail);
        assert!(row.detail.contains("2.000"), "{}", row.detail);
    }

    #[test]
    fn rg15_is_unmeasured_with_a_zero_reference_mean() {
        let mut doc = measurements_with(None);
        doc.runtime = Some(RuntimeEvidence {
            reference: "cc -O2".to_string(),
            max_geo_mean_ratio: Some(2.0),
            entries: vec![RuntimeEntry {
                program: "a".to_string(),
                mean_ns: 20,
                reference_mean_ns: 0,
            }],
        });
        let row = eval_measurements(GateEvidence::Runtime, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
        assert!(row.detail.contains("zero reference"), "{}", row.detail);
    }

    #[test]
    fn rg15_is_unmeasured_with_a_zero_generated_mean() {
        let mut doc = measurements_with(None);
        doc.runtime = Some(RuntimeEvidence {
            reference: "cc -O2".to_string(),
            max_geo_mean_ratio: Some(2.0),
            entries: vec![RuntimeEntry {
                program: "a".to_string(),
                mean_ns: 0,
                reference_mean_ns: 10,
            }],
        });
        let row = eval_measurements(GateEvidence::Runtime, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured, "{}", row.detail);
        assert!(row.detail.contains("zero generated mean"), "{}", row.detail);
    }

    #[test]
    fn rg16_fails_with_zero_samples() {
        let mut doc = measurements_with(None);
        doc.ide_latency = Some(IdeLatencyEvidence {
            samples: 0,
            diagnostics_p95_ms: 10.0,
            completion_p95_ms: 5.0,
        });
        let row = eval_measurements(GateEvidence::IdeLatency, &doc);
        assert_eq!(row.verdict, GateVerdict::Fail, "{}", row.detail);
        assert!(row.detail.contains("0 latency sample(s)"), "{}", row.detail);
    }

    #[test]
    fn rg16_passes_within_the_plan_latency_budgets_and_fails_above() {
        let mut doc = measurements_with(None);
        doc.ide_latency = Some(IdeLatencyEvidence {
            samples: 20,
            diagnostics_p95_ms: 80.0,
            completion_p95_ms: 40.0,
        });
        assert_eq!(
            eval_measurements(GateEvidence::IdeLatency, &doc).verdict,
            GateVerdict::Pass
        );
        doc.ide_latency = Some(IdeLatencyEvidence {
            samples: 20,
            diagnostics_p95_ms: 120.0,
            completion_p95_ms: 40.0,
        });
        assert_eq!(
            eval_measurements(GateEvidence::IdeLatency, &doc).verdict,
            GateVerdict::Fail
        );
    }

    #[test]
    fn rg17_passes_bit_identical_artifacts_and_fails_divergent_ones() {
        let mut doc = measurements_with(None);
        doc.reproducibility = Some(ReproducibilityEvidence {
            builds: 2,
            artifacts: vec![ReproducibilityArtifact {
                name: "wide-0-32".to_string(),
                digests: vec!["aa".to_string(), "aa".to_string()],
            }],
        });
        assert_eq!(
            eval_measurements(GateEvidence::Reproducible, &doc).verdict,
            GateVerdict::Pass
        );
        doc.reproducibility = Some(ReproducibilityEvidence {
            builds: 2,
            artifacts: vec![ReproducibilityArtifact {
                name: "wide-0-32".to_string(),
                digests: vec!["aa".to_string(), "bb".to_string()],
            }],
        });
        let row = eval_measurements(GateEvidence::Reproducible, &doc);
        assert_eq!(row.verdict, GateVerdict::Fail);
        assert!(row.detail.contains("wide-0-32"), "{}", row.detail);
    }

    #[test]
    fn rg17_is_unmeasured_with_only_one_build() {
        let mut doc = measurements_with(None);
        doc.reproducibility = Some(ReproducibilityEvidence {
            builds: 1,
            artifacts: vec![ReproducibilityArtifact {
                name: "wide-0-32".to_string(),
                digests: vec!["aa".to_string()],
            }],
        });
        let row = eval_measurements(GateEvidence::Reproducible, &doc);
        assert_eq!(row.verdict, GateVerdict::Unmeasured);
        assert!(
            row.detail.contains("two independent builds"),
            "{}",
            row.detail
        );
    }

    // -- RG-18 supply chain ---------------------------------------------------

    const TEST_SBOM: &str =
        r#"{"bomFormat":"CycloneDX","specVersion":"1.5","components":[{"name":"serde"}]}"#;

    const TEST_SIGNING_SEED_HEX: &str =
        "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";

    fn sign_test_artifact(bytes: &[u8]) -> String {
        let seed = decode_hex(TEST_SIGNING_SEED_HEX).unwrap();
        let public = decode_hex(RELEASE_SIGNING_PUBLIC_KEY_HEX).unwrap();
        let key_pair =
            ring::signature::Ed25519KeyPair::from_seed_and_public_key(&seed, &public).unwrap();
        let signature = key_pair.sign(bytes);
        let mut hex = String::with_capacity(signature.as_ref().len() * 2);
        for byte in signature.as_ref() {
            let _ = write!(hex, "{byte:02x}");
        }
        hex
    }

    fn write_signed_record(root: &Path, digest: &str, signature: &str, verified: bool) {
        let document = format!(
            r#"{{"schema": "{SIGNED_ARTIFACTS_SCHEMA}", "artifacts": [{{"name": "supply-chain/sbom.cdx.json", "sha256": "{digest}", "signature": "{signature}", "scheme": "{SIGNED_ARTIFACT_SCHEME}", "verified": {verified}}}]}}"#
        );
        std::fs::write(root.join("supply-chain/signed-artifacts.json"), document).unwrap();
    }

    fn seed_supply_chain(root: &Path, deny_clean: bool, audit_clean: bool, signed: bool) -> String {
        let dir = root.join("supply-chain");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sbom.cdx.json"), TEST_SBOM).unwrap();
        let digest = sha256_hex(TEST_SBOM.as_bytes());
        let evidence = format!(
            r#"{{
  "schema": "{SUPPLY_CHAIN_SCHEMA}",
  "deny": {{"clean": {deny_clean}, "summary": "advisories ok, bans ok, licenses ok, sources ok"}},
  "audit": {{"clean": {audit_clean}, "vulnerabilities": 0, "warnings": 5}},
  "sbom": {{"path": "supply-chain/sbom.cdx.json", "format": "CycloneDX", "spec_version": "1.5", "components": 1, "sha256": "{digest}"}}
}}"#
        );
        std::fs::write(dir.join("evidence.json"), evidence).unwrap();
        if signed {
            let signature = sign_test_artifact(TEST_SBOM.as_bytes());
            write_signed_record(root, &digest, &signature, true);
        }
        digest
    }

    #[test]
    fn rg18_is_unmeasured_without_supply_chain_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let (verdict, detail) = supply_chain_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured);
        assert!(detail.contains("no supply-chain evidence"), "{detail}");
    }

    #[test]
    fn rg18_passes_only_with_clean_checks_verified_sbom_and_signed_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        seed_supply_chain(dir.path(), true, true, true);
        let (verdict, detail) = supply_chain_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(detail.contains("SBOM digest verified"), "{detail}");
        assert!(detail.contains("1 signed artifact(s)"), "{detail}");
    }

    #[test]
    fn rg18_fails_when_signed_artifacts_are_missing() {
        let dir = tempfile::tempdir().unwrap();
        seed_supply_chain(dir.path(), true, true, false);
        let (verdict, detail) = supply_chain_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("no signed artifacts recorded"), "{detail}");
    }

    #[test]
    fn rg18_fails_when_a_signed_artifact_is_tampered() {
        let dir = tempfile::tempdir().unwrap();
        let digest = seed_supply_chain(dir.path(), true, true, true);
        let signature = sign_test_artifact(TEST_SBOM.as_bytes());
        let mut tampered = signature.clone();
        let last = tampered.pop().unwrap();
        tampered.push(if last == '0' { '1' } else { '0' });
        write_signed_record(dir.path(), &digest, &tampered, true);
        let (verdict, detail) = supply_chain_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("ed25519 signature does not match"),
            "{detail}"
        );
    }

    #[test]
    fn rg18_fails_when_the_signed_bytes_change() {
        let dir = tempfile::tempdir().unwrap();
        seed_supply_chain(dir.path(), true, true, true);
        std::fs::write(
            dir.path().join("supply-chain/sbom.cdx.json"),
            r#"{"tampered":true}"#,
        )
        .unwrap();
        let (verdict, detail) = supply_chain_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("signed artifact `supply-chain/sbom.cdx.json`: sha256 mismatch"),
            "{detail}"
        );
    }

    #[test]
    fn rg18_does_not_trust_the_verified_flag() {
        let dir = tempfile::tempdir().unwrap();
        let digest = seed_supply_chain(dir.path(), true, true, true);
        let signature = sign_test_artifact(TEST_SBOM.as_bytes());
        write_signed_record(dir.path(), &digest, &signature, false);
        let (verdict, detail) = supply_chain_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("not marked verified"), "{detail}");
    }

    #[test]
    fn rg18_fails_when_a_check_or_the_sbom_digest_is_not_clean() {
        let dir = tempfile::tempdir().unwrap();
        seed_supply_chain(dir.path(), false, true, true);
        let (verdict, detail) = supply_chain_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("cargo deny not clean"), "{detail}");

        let dir = tempfile::tempdir().unwrap();
        seed_supply_chain(dir.path(), true, false, true);
        let (verdict, detail) = supply_chain_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("cargo audit not clean"), "{detail}");

        let dir = tempfile::tempdir().unwrap();
        seed_supply_chain(dir.path(), true, true, true);
        std::fs::write(dir.path().join("supply-chain/sbom.cdx.json"), "{}").unwrap();
        let (verdict, detail) = supply_chain_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("SBOM digest mismatch"), "{detail}");
    }

    #[test]
    fn rg18_gate_arm_is_wired_and_reports_pass_through_evaluate_gates() {
        let dir = tempfile::tempdir().unwrap();
        seed_supply_chain(dir.path(), true, true, true);
        let reg = registry(&[gate("RG-18", GateEvidence::SupplyChain)]);
        let rows = evaluate_gates(
            &reg,
            &GateInputs {
                root: dir.path(),
                levels: &[],
                gaps: &[],
                measurements: None,
                fuzz_campaigns: &[],
                fuzz_errors: &[],
                differential_records: &[],
                differential_errors: &[],
                translation_validation_records: &[],
                translation_validation_errors: &[],
                as_of: NaiveDate::new_unchecked(2026, 12, 24),
            },
        );
        assert_eq!(rows[0].verdict, GateVerdict::Pass, "{}", rows[0].detail);
        assert_eq!(rows[0].evidence.as_str(), "supply-chain");
    }
    // -- RG-05 incremental soundness / RG-14 incremental latency -------------

    fn seed_incremental(root: &Path, records: &[&str]) {
        let dir = root.join("ledger/evidence");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("incremental.jsonl"), records.join("\n") + "\n").unwrap();
    }

    fn seed_incremental_budgets(root: &Path, check_ms: u64, build_s: u64) {
        let dir = root.join("perf");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("incremental-budgets.toml"),
            format!(
                "schema = \"glyim.incremental-budgets/1\"\nmin_crate_loc = 50000\n\
                 max_body_edit_check_ms = {check_ms}\nmax_build_to_exe_s = {build_s}\n"
            ),
        )
        .unwrap();
    }

    fn soundness_json(
        sequences: u64,
        diagnostic_mismatches: u64,
        object_mismatches: u64,
    ) -> String {
        format!(
            "{{\"schema\":\"glyim.incremental-soundness/1\",\"sequences\":{sequences},\
             \"edits\":{sequences},\"object_comparisons\":{sequences},\
             \"diagnostic_mismatches\":{diagnostic_mismatches},\
             \"object_mismatches\":{object_mismatches},\"seed\":1,\"finished_at\":\"2026-12-26\"}}"
        )
    }

    fn latency_json(loc: u64, check_us: u64, build_ms: u64) -> String {
        format!(
            "{{\"schema\":\"glyim.incremental-latency/1\",\"crate_loc\":{loc},\"edits\":5,\
             \"check_us_p95\":{check_us},\"check_us_max\":{check_us},\
             \"build_to_exe_ms\":{build_ms},\"host\":\"test-host\",\"finished_at\":\"2026-12-26\"}}"
        )
    }

    #[test]
    fn rg05_is_unmeasured_without_soundness_records() {
        let dir = tempfile::tempdir().unwrap();
        let (verdict, detail) = incremental_soundness_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(
            detail.contains("no incremental-soundness records"),
            "{detail}"
        );
    }

    #[test]
    fn rg05_fails_below_the_10k_sequence_floor_and_on_mismatches() {
        let dir = tempfile::tempdir().unwrap();
        seed_incremental(dir.path(), &[&soundness_json(9_999, 0, 0)]);
        let (verdict, detail) = incremental_soundness_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("9999 sequence(s)"), "{detail}");

        seed_incremental(dir.path(), &[&soundness_json(10_000, 1, 2)]);
        let (verdict, detail) = incremental_soundness_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("1 diagnostic mismatch"), "{detail}");
    }

    #[test]
    fn rg05_passes_on_a_full_clean_oracle_record() {
        let dir = tempfile::tempdir().unwrap();
        seed_incremental(dir.path(), &[&soundness_json(10_000, 0, 0)]);
        let (verdict, detail) = incremental_soundness_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(detail.contains("10000 sequence(s)"), "{detail}");
    }

    #[test]
    fn rg14_is_unmeasured_without_calibration_or_records() {
        let dir = tempfile::tempdir().unwrap();
        let (verdict, detail) = incremental_latency_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(
            detail.contains("no incremental latency calibration"),
            "{detail}"
        );

        seed_incremental_budgets(dir.path(), 70_000, 70);
        let (verdict, detail) = incremental_latency_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(
            detail.contains("no incremental-latency records"),
            "{detail}"
        );
    }

    #[test]
    fn rg14_fails_with_zero_check_latency() {
        let dir = tempfile::tempdir().unwrap();
        seed_incremental_budgets(dir.path(), 70_000, 70);
        seed_incremental(dir.path(), &[&latency_json(50_000, 0, 35_000)]);
        let (verdict, detail) = incremental_latency_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("p95 is 0 us"), "{detail}");
    }

    #[test]
    fn rg14_passes_within_calibration_and_fails_over_budget() {
        let dir = tempfile::tempdir().unwrap();
        seed_incremental_budgets(dir.path(), 70_000, 70);
        seed_incremental(dir.path(), &[&latency_json(50_000, 34_000_000, 35_000)]);
        let (verdict, detail) = incremental_latency_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(detail.contains("34000 ms"), "{detail}");

        seed_incremental(dir.path(), &[&latency_json(50_000, 80_000_000, 35_000)]);
        let (verdict, detail) = incremental_latency_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("check p95 80000 ms"), "{detail}");

        seed_incremental(dir.path(), &[&latency_json(49_999, 1_000, 1_000)]);
        let (verdict, detail) = incremental_latency_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("49999 LOC"), "{detail}");
    }

    // -- RG-08 test strength (mutation) --------------------------------------

    fn seed_mutation_runs(root: &Path, rows: &[(&str, u32, u32, u32, &str)]) {
        let dir = root.join("ledger");
        std::fs::create_dir_all(dir.join("evidence")).unwrap();
        std::fs::write(
            dir.join("policy.toml"),
            "schema = \"glyim.ledger-policy/1\"\n[hardening]\nmutation_kill_rate_pct = 75\n",
        )
        .unwrap();
        let mut text = String::new();
        for (package, caught, missed, timeout, finished_at) in rows {
            let _ = writeln!(
                text,
                "{{\"schema\":\"glyim.mutation-run/1\",\"run\":\"c1\",\"crate\":\"{package}\",\"mutants\":{},\"caught\":{caught},\"missed\":{missed},\"timeout\":{timeout},\"unviable\":0,\"finished_at\":\"{finished_at}\"}}",
                caught + missed + timeout
            );
        }
        std::fs::write(dir.join("evidence/mutation.jsonl"), text).unwrap();
    }

    fn core_rows(caught: u32, missed: u32) -> Vec<(&'static str, u32, u32, u32, &'static str)> {
        CORE_MUTATION_CRATES
            .iter()
            .map(|package| (*package, caught, missed, 0, "2026-12-24"))
            .collect()
    }

    #[test]
    fn rg08_is_unmeasured_without_mutation_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (verdict, detail) = mutation_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("no mutation run records"), "{detail}");
    }

    #[test]
    fn rg08_is_unmeasured_when_a_core_crate_has_no_run() {
        let dir = tempfile::tempdir().unwrap();
        let rows = core_rows(9, 1);
        seed_mutation_runs(dir.path(), &rows[..rows.len() - 1]);
        let (verdict, detail) = mutation_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("missing: glyim-layout"), "{detail}");
    }

    #[test]
    fn rg08_passes_when_every_core_crate_meets_the_policy_bar() {
        let dir = tempfile::tempdir().unwrap();
        seed_mutation_runs(dir.path(), &core_rows(9, 1));
        let (verdict, detail) = mutation_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(detail.contains("at or above 75%"), "{detail}");
    }

    #[test]
    fn rg08_fails_when_a_core_crate_is_below_the_policy_bar() {
        let dir = tempfile::tempdir().unwrap();
        let mut rows = core_rows(9, 1);
        rows[0].1 = 7;
        rows[0].2 = 3;
        seed_mutation_runs(dir.path(), &rows);
        let (verdict, detail) = mutation_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("glyim-frontend 70.0%"), "{detail}");
    }

    #[test]
    fn rg08_judges_the_newest_run_per_crate() {
        let dir = tempfile::tempdir().unwrap();
        let mut rows = core_rows(9, 1);
        rows[0].1 = 5;
        rows[0].2 = 5;
        rows[0].4 = "2026-12-01";
        seed_mutation_runs(dir.path(), &rows);
        let path = dir.path().join("ledger/evidence/mutation.jsonl");
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str(
            "{\"schema\":\"glyim.mutation-run/1\",\"run\":\"c2\",\"crate\":\"glyim-frontend\",\"mutants\":10,\"caught\":9,\"missed\":1,\"timeout\":0,\"unviable\":0,\"finished_at\":\"2026-12-24\"}\n",
        );
        std::fs::write(&path, text).unwrap();
        let (verdict, detail) = mutation_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
    }

    #[test]
    fn rg08_stays_unmeasured_when_a_core_crate_only_has_a_shard_sample() {
        let dir = tempfile::tempdir().unwrap();
        seed_mutation_runs(dir.path(), &core_rows(9, 1));
        let path = dir.path().join("ledger/evidence/mutation.jsonl");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| {
                if line.contains("\"crate\":\"glyim-opt\"") {
                    line.replacen(
                        "\"finished_at\":\"2026-12-24\"",
                        "\"finished_at\":\"2026-12-24\",\"sample\":\"1/64\"",
                        1,
                    )
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, format!("{text}\n")).unwrap();
        let (verdict, detail) = mutation_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("missing: glyim-opt"), "{detail}");
    }

    #[test]
    fn rg08_fails_on_invalid_records() {
        let dir = tempfile::tempdir().unwrap();
        let dir_path = dir.path().join("ledger");
        std::fs::create_dir_all(dir_path.join("evidence")).unwrap();
        std::fs::write(dir_path.join("evidence/mutation.jsonl"), "not json\n").unwrap();
        let (verdict, detail) = mutation_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("invalid mutation run record"), "{detail}");
    }

    #[test]
    fn rg08_gate_arm_is_wired_through_evaluate_gates() {
        let dir = tempfile::tempdir().unwrap();
        seed_mutation_runs(dir.path(), &core_rows(9, 1));
        let reg = registry(&[gate("RG-08", GateEvidence::Mutation)]);
        let rows = evaluate_gates(
            &reg,
            &GateInputs {
                root: dir.path(),
                levels: &[],
                gaps: &[],
                measurements: None,
                fuzz_campaigns: &[],
                fuzz_errors: &[],
                as_of: NaiveDate::new_unchecked(2026, 12, 24),
                differential_records: &[],
                differential_errors: &[],
                translation_validation_records: &[],
                translation_validation_errors: &[],
            },
        );
        assert_eq!(rows[0].verdict, GateVerdict::Pass, "{}", rows[0].detail);
        assert_eq!(rows[0].evidence.as_str(), "mutation");
    }

    // -- RG-19 platform matrix ------------------------------------------------

    fn platform_record(
        target: &str,
        ci_job: &str,
        conclusion: &str,
        core_min_level: &str,
        core_features: u64,
    ) -> serde_json::Value {
        serde_json::json!({
            "target": target,
            "ci_job": ci_job,
            "run_id": 42,
            "head_sha": "0123456789abcdef0123456789abcdef01234567",
            "conclusion": conclusion,
            "completed_at": "2026-12-20",
            "core_features": core_features,
            "core_min_level": core_min_level,
        })
    }

    fn seed_platform_matrix(root: &Path, targets: Vec<serde_json::Value>) {
        let dir = root.join("platform-matrix");
        std::fs::create_dir_all(&dir).unwrap();
        let document = serde_json::json!({
            "schema": PLATFORM_MATRIX_SCHEMA,
            "targets": targets,
        });
        std::fs::write(dir.join("evidence.json"), document.to_string()).unwrap();
    }

    fn all_targets_at_floor() -> Vec<serde_json::Value> {
        vec![
            platform_record("linux-x86_64", "test-ubuntu", "success", "L4", 120),
            platform_record("linux-aarch64", "test-linux-aarch64", "success", "L4", 120),
            platform_record("macos-aarch64", "test-macos", "success", "L4", 120),
            platform_record("windows-x86_64", "test-windows", "success", "L3", 80),
        ]
    }

    #[test]
    fn rg19_is_unmeasured_without_platform_matrix_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let (verdict, detail) = platform_matrix_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured);
        assert!(detail.contains("no platform-matrix evidence"), "{detail}");
    }

    #[test]
    fn rg19_is_unmeasured_while_required_targets_have_no_record() {
        let dir = tempfile::tempdir().unwrap();
        seed_platform_matrix(dir.path(), Vec::new());
        let (verdict, detail) = platform_matrix_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("4 of 4 required target(s)"), "{detail}");
        assert!(detail.contains("linux-aarch64 (Tier-1 >= L4)"), "{detail}");
        assert!(
            detail.contains("scripts/platform-matrix-evidence.py"),
            "{detail}"
        );

        let dir = tempfile::tempdir().unwrap();
        seed_platform_matrix(dir.path(), all_targets_at_floor()[..3].to_vec());
        let (verdict, detail) = platform_matrix_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Unmeasured, "{detail}");
        assert!(detail.contains("windows-x86_64 (Tier-2 >= L3)"), "{detail}");
    }

    #[test]
    fn rg19_passes_when_every_target_meets_its_tier_floor() {
        let dir = tempfile::tempdir().unwrap();
        seed_platform_matrix(dir.path(), all_targets_at_floor());
        let (verdict, detail) = platform_matrix_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Pass, "{detail}");
        assert!(detail.contains("4 of 4 target(s) at floor"), "{detail}");
    }

    #[test]
    fn rg19_fails_when_a_tier1_core_level_is_below_l4() {
        let dir = tempfile::tempdir().unwrap();
        let mut targets = all_targets_at_floor();
        targets[0] = platform_record("linux-x86_64", "test-ubuntu", "success", "L3", 120);
        seed_platform_matrix(dir.path(), targets);
        let (verdict, detail) = platform_matrix_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("linux-x86_64 core minimum L3 is below the Tier-1 floor L4"),
            "{detail}"
        );
    }

    #[test]
    fn rg19_fails_when_a_ci_run_did_not_succeed_or_the_record_is_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let mut targets = all_targets_at_floor();
        targets[3] = platform_record("windows-x86_64", "test-windows", "failure", "L3", 80);
        seed_platform_matrix(dir.path(), targets);
        let (verdict, detail) = platform_matrix_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(detail.contains("concluded `failure`"), "{detail}");

        let dir = tempfile::tempdir().unwrap();
        let mut targets = all_targets_at_floor();
        targets[1] = platform_record("linux-aarch64", "test-linux-aarch64", "success", "L4", 0);
        seed_platform_matrix(dir.path(), targets);
        let (verdict, detail) = platform_matrix_gate_verdict(dir.path());
        assert_eq!(verdict, GateVerdict::Fail, "{detail}");
        assert!(
            detail.contains("linux-aarch64 recorded 0 core feature(s)"),
            "{detail}"
        );
    }

    #[test]
    fn rg19_gate_arm_is_wired_and_reports_pass_through_evaluate_gates() {
        let dir = tempfile::tempdir().unwrap();
        seed_platform_matrix(dir.path(), all_targets_at_floor());
        let reg = registry(&[gate("RG-19", GateEvidence::PlatformMatrix)]);
        let rows = evaluate_gates(
            &reg,
            &GateInputs {
                root: dir.path(),
                levels: &[],
                gaps: &[],
                measurements: None,
                fuzz_campaigns: &[],
                fuzz_errors: &[],
                as_of: NaiveDate::new_unchecked(2026, 12, 24),
                differential_records: &[],
                differential_errors: &[],
                translation_validation_records: &[],
                translation_validation_errors: &[],
            },
        );
        assert_eq!(rows[0].verdict, GateVerdict::Pass, "{}", rows[0].detail);
        assert_eq!(rows[0].evidence.as_str(), "platform-matrix");
    }
}
