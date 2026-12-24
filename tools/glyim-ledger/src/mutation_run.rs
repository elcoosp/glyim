//! Mutation-run records — the append-only evidence input of RG-08
//! (plan §5 CO-8: "`cargo-mutants` on the correctness-critical crates
//! with per-crate score thresholds ratcheting up (RG-08)").
//!
//! Mutation testing is non-deterministic in wall time and depends on a
//! full test build per mutant, so it never emits `glyim.evidence/1`
//! fixture records. A run appends one `glyim.mutation-run/1` JSON line
//! per crate to `ledger/evidence/mutation.jsonl`; the release gate
//! (`ledger gates` RG-08) reads those records and requires the newest
//! run of every core crate to meet the policy's
//! `[hardening] mutation_kill_rate_pct` bar.
//!
//! The file is excluded from the fixture-evidence store
//! (`ledger/evidence/*.jsonl`): it has its own schema and is validated
//! here, never by `evidence check` (see [`is_mutation_run_file`]).
//!
//! Record shape (strict, `deny_unknown_fields`, append-only evolution by
//! adding fields at the end and bumping the schema tag):
//!
//! ```json
//! {"schema":"glyim.mutation-run/1","run":"2026-12-24-main","crate":"glyim-layout",
//!  "mutants":120,"caught":100,"missed":18,"timeout":2,"unviable":5,
//!  "finished_at":"2026-12-24"}
//! ```
//!
//! `mutants` is the number of tested (challenged) mutants and must equal
//! `caught + missed + timeout`; unviable mutants were never tested and
//! are recorded for completeness but excluded from the kill rate, the
//! same way `cargo-mutants` reports it.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::NaiveDate;

/// Schema tag pinned for the mutation-run record shape.
pub const MUTATION_RUN_SCHEMA: &str = "glyim.mutation-run/1";

/// Committed store file, relative to the project root.
pub const MUTATION_RUN_REL_PATH: &str = "ledger/evidence/mutation.jsonl";

/// Base name of the mutation-run store inside `ledger/evidence/`.
/// Fixture evidence discovery skips this file so mutation records are
/// never triaged as `glyim.evidence/1` records.
pub const MUTATION_RUN_FILE_NAME: &str = "mutation.jsonl";

/// The correctness-critical crates RG-08 scores (plan §5 CO-8, M4.10:
/// frontend / solve / typeck / lower / borrowck / opt / layout).
pub const CORE_MUTATION_CRATES: [&str; 7] = [
    "glyim-frontend",
    "glyim-solve",
    "glyim-typeck",
    "glyim-lower",
    "glyim-borrowck",
    "glyim-opt",
    "glyim-layout",
];

/// One mutation-run record for one crate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MutationRunRecord {
    /// Schema tag (`glyim.mutation-run/1`).
    pub schema: String,
    /// Run identifier shared by every crate run in the same session.
    pub run: String,
    /// Crate (package) the mutants were generated in.
    #[serde(rename = "crate")]
    pub package: String,
    /// Number of tested (challenged) mutants: `caught + missed + timeout`.
    pub mutants: u32,
    /// Mutants killed by the test suite.
    pub caught: u32,
    /// Mutants that survived the test suite.
    pub missed: u32,
    /// Mutants that timed out while running tests (counted as survivors).
    pub timeout: u32,
    /// Mutants that did not compile or were otherwise unviable (never
    /// tested; excluded from the kill rate).
    pub unviable: u32,
    /// ISO `YYYY-MM-DD` date the run finished.
    pub finished_at: String,
    /// Set when only a `cargo-mutants --shard` sample ran (`1/64`); a
    /// sampled run cannot satisfy RG-08 on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<String>,
}

impl MutationRunRecord {
    /// The parsed finish date, or `None` for a malformed date (the loader
    /// rejects those before a record reaches the gate).
    #[must_use]
    pub fn finished_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_iso(&self.finished_at)
    }

    /// Kill rate in percent (`caught / mutants * 100`); `None` when
    /// `mutants == 0` (rejected by validation before the gate sees it).
    #[must_use]
    pub fn score_pct(&self) -> Option<f64> {
        if self.mutants == 0 {
            None
        } else {
            Some(f64::from(self.caught) * 100.0 / f64::from(self.mutants))
        }
    }
}

/// Outcome of loading and validating `ledger/evidence/mutation.jsonl`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MutationRunLoad {
    /// Valid records in file order.
    pub records: Vec<MutationRunRecord>,
    /// One error string per invalid line (empty when the store is clean
    /// or absent — a missing store is an honest zero-run load).
    pub errors: Vec<String>,
}

/// The canonical path of the mutation-run store under `root`.
#[must_use]
pub fn mutation_run_path(root: &Path) -> PathBuf {
    root.join("ledger")
        .join("evidence")
        .join(MUTATION_RUN_FILE_NAME)
}

/// Whether `path` is the mutation-run store (excluded from the fixture
/// evidence store's `ledger/evidence/*.jsonl` discovery).
#[must_use]
pub fn is_mutation_run_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == MUTATION_RUN_FILE_NAME)
}

/// Validates one parsed record against the mutation-run invariants.
///
/// # Errors
///
/// A human-readable reason naming the offending field; the loader prefixes
/// the file path and line number.
pub fn validate_mutation_run(record: &MutationRunRecord) -> Result<(), String> {
    if record.schema != MUTATION_RUN_SCHEMA {
        return Err(format!(
            "schema tag is {:?}, expected {MUTATION_RUN_SCHEMA:?}",
            record.schema
        ));
    }
    if record.run.trim().is_empty() {
        return Err("run id is empty".to_string());
    }
    if record.package.trim().is_empty() {
        return Err("crate is empty".to_string());
    }
    if NaiveDate::parse_iso(&record.finished_at).is_none() {
        return Err(format!(
            "finished_at {:?} is not an ISO YYYY-MM-DD date",
            record.finished_at
        ));
    }
    if record
        .sample
        .as_deref()
        .is_some_and(|sample| sample.trim().is_empty())
    {
        return Err("sample is present but empty".to_string());
    }
    if record.mutants == 0 {
        return Err("mutants is zero — a run with no tested mutants has no score".to_string());
    }
    let accounted = record
        .caught
        .checked_add(record.missed)
        .and_then(|n| n.checked_add(record.timeout));
    if accounted != Some(record.mutants) {
        return Err(format!(
            "caught + missed + timeout ({} + {} + {}) does not equal mutants ({})",
            record.caught, record.missed, record.timeout, record.mutants
        ));
    }
    Ok(())
}

/// Parses and validates one JSONL line.
///
/// # Errors
///
/// A schema/parse error or an invariant violation from
/// [`validate_mutation_run`].
pub fn parse_mutation_run_line(line: &str) -> Result<MutationRunRecord, String> {
    let record: MutationRunRecord =
        serde_json::from_str(line).map_err(|err| format!("not a mutation run record: {err}"))?;
    validate_mutation_run(&record)?;
    Ok(record)
}

/// Loads `ROOT/ledger/evidence/mutation.jsonl`.
///
/// An absent file is an empty store (honest zero-run load); a malformed
/// line is an error string, never a silent drop.
#[must_use]
pub fn load_mutation_runs(root: &Path) -> MutationRunLoad {
    let path = mutation_run_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return MutationRunLoad::default();
        }
        Err(err) => {
            return MutationRunLoad {
                records: Vec::new(),
                errors: vec![format!("cannot read {}: {err}", path.display())],
            };
        }
    };
    let mut load = MutationRunLoad::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_mutation_run_line(line) {
            Ok(record) => load.records.push(record),
            Err(err) => load
                .errors
                .push(format!("{}:{}: {err}", path.display(), index + 1)),
        }
    }
    load
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(package: &str, caught: u32, missed: u32, timeout: u32) -> MutationRunRecord {
        MutationRunRecord {
            schema: MUTATION_RUN_SCHEMA.to_string(),
            run: "c1".to_string(),
            package: package.to_string(),
            mutants: caught + missed + timeout,
            caught,
            missed,
            timeout,
            unviable: 2,
            finished_at: "2026-12-24".to_string(),
            sample: None,
        }
    }

    #[test]
    fn valid_line_round_trips_and_rejects_unknown_fields() {
        let line = serde_json::to_string(&record("glyim-layout", 8, 2, 0)).expect("serialize");
        let parsed = parse_mutation_run_line(&line).expect("parse");
        assert_eq!(parsed, record("glyim-layout", 8, 2, 0));

        let extra = line.replacen('}', ",\"waiver\":true}", 1);
        assert!(
            parse_mutation_run_line(&extra).is_err(),
            "unknown field must fail"
        );
    }

    #[test]
    fn validation_rejects_foreign_schema_and_bad_fields() {
        let mut bad = record("glyim-layout", 8, 2, 0);
        bad.schema = "glyim.mutation-run/2".to_string();
        assert!(
            validate_mutation_run(&bad)
                .unwrap_err()
                .contains("schema tag")
        );

        let bad = record("", 8, 2, 0);
        assert!(
            validate_mutation_run(&bad)
                .unwrap_err()
                .contains("crate is empty")
        );

        let mut bad = record("glyim-layout", 8, 2, 0);
        bad.finished_at = "24/12/2026".to_string();
        assert!(
            validate_mutation_run(&bad)
                .unwrap_err()
                .contains("finished_at")
        );

        let mut bad = record("glyim-layout", 8, 2, 0);
        bad.mutants = 0;
        assert!(validate_mutation_run(&bad).unwrap_err().contains("zero"));

        let mut bad = record("glyim-layout", 8, 2, 0);
        bad.mutants = 99;
        assert!(
            validate_mutation_run(&bad)
                .unwrap_err()
                .contains("does not equal")
        );
    }

    #[test]
    fn score_is_the_kill_rate_over_tested_mutants() {
        let record = record("glyim-layout", 8, 2, 0);
        assert_eq!(record.score_pct(), Some(80.0));
        let mut timed_out = record;
        timed_out.timeout = 1;
        timed_out.mutants = 11;
        assert!((timed_out.score_pct().unwrap() - (8.0 * 100.0 / 11.0)).abs() < 1e-9);
    }

    #[test]
    fn missing_store_is_empty_and_malformed_lines_are_reported() {
        let dir = tempfile::tempdir().expect("tmp");
        let load = load_mutation_runs(dir.path());
        assert!(load.records.is_empty());
        assert!(load.errors.is_empty());

        let evidence = dir.path().join("ledger/evidence");
        fs::create_dir_all(&evidence).expect("mkdir");
        fs::write(
            evidence.join(MUTATION_RUN_FILE_NAME),
            format!(
                "{}\nnot json\n\n",
                serde_json::to_string(&record("glyim-layout", 8, 2, 0)).expect("serialize")
            ),
        )
        .expect("write");
        let load = load_mutation_runs(dir.path());
        assert_eq!(load.records.len(), 1);
        assert_eq!(load.errors.len(), 1);
        assert!(load.errors[0].contains(":2:"), "{:?}", load.errors);
    }

    #[test]
    fn mutation_file_is_not_a_fixture_evidence_file() {
        assert!(is_mutation_run_file(Path::new(
            "ledger/evidence/mutation.jsonl"
        )));
        assert!(!is_mutation_run_file(Path::new(
            "ledger/evidence/test.jsonl"
        )));
    }
}
