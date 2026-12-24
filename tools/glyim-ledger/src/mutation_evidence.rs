//! Mutation-evidence records — the evidence input of the L5 hardening
//! axis [`crate::compute::HARDENING_MUTATION_RATE`].
//!
//! Mutation testing is non-deterministic and slow, so like fuzz campaigns
//! it never emits `glyim.evidence/1` fixture records. A mutation run
//! appends one `glyim.mutation-evidence/1` JSON line per target to the
//! append-only store `ledger/evidence/mutation.jsonl`:
//!
//! ```json
//! {"schema":"glyim.mutation-evidence/1","campaign":"2026-12-24-main",
//!  "target":"glyim-const-eval","killed":120,"survived":30,"finished_at":"2026-12-24"}
//! ```
//!
//! The ledger only computes the axis from records that actually exist: an
//! absent store is an honest zero-record load and leaves the axis
//! *unmeasured* (never a claimed pass). The file is excluded from the
//! fixture-evidence store (`ledger/evidence/*.jsonl`) exactly like
//! `fuzz.jsonl`, and validated here rather than by `evidence check`.
//!
//! The kill rate is aggregated across every valid record:
//! `killed / (killed + survived) * 100`, in whole-percent-comparable float
//! points (`75.0` means the policy's 75% bar is met).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::NaiveDate;

/// Schema tag pinned for the mutation-evidence record shape.
pub const MUTATION_EVIDENCE_SCHEMA: &str = "glyim.mutation-evidence/1";

/// Committed store file, relative to the project root.
pub const MUTATION_EVIDENCE_REL_PATH: &str = "ledger/evidence/mutation.jsonl";

/// Base name of the mutation-evidence store inside `ledger/evidence/`.
/// Fixture evidence discovery skips this file so mutation records are
/// never triaged as `glyim.evidence/1` records.
pub const MUTATION_EVIDENCE_FILE_NAME: &str = "mutation.jsonl";

/// One mutation-testing target result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MutationEvidenceRecord {
    /// Schema tag (`glyim.mutation-evidence/1`).
    pub schema: String,
    /// Mutation campaign identifier shared by every target in the run.
    pub campaign: String,
    /// Mutated source target (for example a workspace crate name).
    pub target: String,
    /// Mutants killed by the test suite.
    pub killed: u64,
    /// Mutants that survived (no test failed).
    pub survived: u64,
    /// ISO `YYYY-MM-DD` date the run finished.
    pub finished_at: String,
}

impl MutationEvidenceRecord {
    /// The parsed finish date, or `None` for a malformed date (the loader
    /// rejects those before a record reaches the engine).
    #[must_use]
    pub fn finished_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_iso(&self.finished_at)
    }
}

/// Outcome of loading and validating `ledger/evidence/mutation.jsonl`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MutationEvidenceLoad {
    /// Valid records in file order.
    pub records: Vec<MutationEvidenceRecord>,
    /// One error string per invalid line (empty when the store is clean
    /// or absent — a missing store is an honest zero-record load).
    pub errors: Vec<String>,
}

/// The canonical path of the mutation-evidence store under `root`.
#[must_use]
pub fn mutation_evidence_path(root: &Path) -> PathBuf {
    root.join("ledger")
        .join("evidence")
        .join(MUTATION_EVIDENCE_FILE_NAME)
}

/// Whether `path` is the mutation-evidence store (excluded from the
/// fixture evidence store's `ledger/evidence/*.jsonl` discovery).
#[must_use]
pub fn is_mutation_evidence_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == MUTATION_EVIDENCE_FILE_NAME)
}

/// Validates one parsed record against the mutation-evidence invariants.
///
/// # Errors
///
/// A human-readable reason naming the offending field; the loader prefixes
/// the file path and line number.
pub fn validate_mutation_evidence(record: &MutationEvidenceRecord) -> Result<(), String> {
    if record.schema != MUTATION_EVIDENCE_SCHEMA {
        return Err(format!(
            "schema tag is {:?}, expected {MUTATION_EVIDENCE_SCHEMA:?}",
            record.schema
        ));
    }
    if record.campaign.trim().is_empty() {
        return Err("campaign id is empty".to_string());
    }
    if record.target.trim().is_empty() {
        return Err("target is empty".to_string());
    }
    if record.killed + record.survived == 0 {
        return Err("killed + survived must be at least 1".to_string());
    }
    if NaiveDate::parse_iso(&record.finished_at).is_none() {
        return Err(format!(
            "finished_at {:?} is not an ISO YYYY-MM-DD date",
            record.finished_at
        ));
    }
    Ok(())
}

/// Parses and validates one JSONL line.
///
/// # Errors
///
/// A schema/parse error or an invariant violation from
/// [`validate_mutation_evidence`].
pub fn parse_mutation_evidence_line(line: &str) -> Result<MutationEvidenceRecord, String> {
    let record: MutationEvidenceRecord = serde_json::from_str(line)
        .map_err(|err| format!("not a mutation-evidence record: {err}"))?;
    validate_mutation_evidence(&record)?;
    Ok(record)
}

/// Loads `ROOT/ledger/evidence/mutation.jsonl`.
///
/// An absent file is an empty store (honest zero-record load, mirroring
/// the fixture evidence store's absent-directory contract); a malformed
/// line is an error string, never a silent drop.
#[must_use]
pub fn load_mutation_evidence(root: &Path) -> MutationEvidenceLoad {
    let path = mutation_evidence_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return MutationEvidenceLoad::default();
        }
        Err(err) => {
            return MutationEvidenceLoad {
                records: Vec::new(),
                errors: vec![format!("cannot read {}: {err}", path.display())],
            };
        }
    };
    let mut load = MutationEvidenceLoad::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_mutation_evidence_line(line) {
            Ok(record) => load.records.push(record),
            Err(err) => load
                .errors
                .push(format!("{}:{}: {err}", path.display(), index + 1)),
        }
    }
    load
}

/// Total killed / total evaluated mutants across every valid record, with
/// the kill rate in whole percent when at least one mutant was evaluated.
#[must_use]
pub fn aggregate_kill_rate(records: &[MutationEvidenceRecord]) -> Option<(u64, u64, f64)> {
    let killed: u64 = records.iter().map(|record| record.killed).sum();
    let survived: u64 = records.iter().map(|record| record.survived).sum();
    let total = killed + survived;
    if total == 0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let rate = killed as f64 / total as f64 * 100.0;
    Some((killed, total, rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(campaign: &str, killed: u64, survived: u64) -> MutationEvidenceRecord {
        MutationEvidenceRecord {
            schema: MUTATION_EVIDENCE_SCHEMA.to_string(),
            campaign: campaign.to_string(),
            target: "glyim-const-eval".to_string(),
            killed,
            survived,
            finished_at: "2026-12-24".to_string(),
        }
    }

    #[test]
    fn valid_line_round_trips_and_rejects_unknown_fields() {
        let line = serde_json::to_string(&record("c1", 80, 20)).expect("serialize");
        let parsed = parse_mutation_evidence_line(&line).expect("parse");
        assert_eq!(parsed, record("c1", 80, 20));

        let extra = line.replacen('}', ",\"waiver\":true}", 1);
        assert!(
            parse_mutation_evidence_line(&extra).is_err(),
            "unknown field must fail"
        );
    }

    #[test]
    fn validation_rejects_foreign_schema_and_bad_fields() {
        let mut bad = record("c1", 80, 20);
        bad.schema = "glyim.mutation-evidence/2".to_string();
        assert!(
            validate_mutation_evidence(&bad)
                .unwrap_err()
                .contains("schema tag")
        );

        let bad = record("", 80, 20);
        assert!(
            validate_mutation_evidence(&bad)
                .unwrap_err()
                .contains("campaign id")
        );

        let mut bad = record("c1", 80, 20);
        bad.target = " ".to_string();
        assert!(
            validate_mutation_evidence(&bad)
                .unwrap_err()
                .contains("target")
        );

        let bad = record("c1", 0, 0);
        assert!(
            validate_mutation_evidence(&bad)
                .unwrap_err()
                .contains("killed + survived")
        );

        let mut bad = record("c1", 80, 20);
        bad.finished_at = "24/12/2026".to_string();
        assert!(
            validate_mutation_evidence(&bad)
                .unwrap_err()
                .contains("finished_at")
        );

        let ok = record("c1", 80, 20);
        assert!(validate_mutation_evidence(&ok).is_ok());
    }

    #[test]
    fn missing_store_is_empty_and_malformed_lines_are_reported() {
        let dir = tempfile::tempdir().expect("tmp");
        let load = load_mutation_evidence(dir.path());
        assert!(load.records.is_empty());
        assert!(load.errors.is_empty());

        let evidence = dir.path().join("ledger/evidence");
        fs::create_dir_all(&evidence).expect("mkdir");
        fs::write(
            evidence.join(MUTATION_EVIDENCE_FILE_NAME),
            format!(
                "{}\nnot json\n\n",
                serde_json::to_string(&record("c1", 80, 20)).expect("serialize")
            ),
        )
        .expect("write");
        let load = load_mutation_evidence(dir.path());
        assert_eq!(load.records.len(), 1);
        assert_eq!(load.errors.len(), 1);
        assert!(load.errors[0].contains(":2:"), "{:?}", load.errors);
    }

    #[test]
    fn kill_rate_aggregates_across_records_and_is_none_when_empty() {
        assert_eq!(aggregate_kill_rate(&[]), None);
        let records = [record("c1", 80, 20), record("c1", 70, 30)];
        let (killed, total, rate) =
            aggregate_kill_rate(&records).expect("non-empty evaluates a rate");
        assert_eq!(killed, 150);
        assert_eq!(total, 200);
        assert!((rate - 75.0).abs() < 1e-9, "rate {rate}");
    }

    #[test]
    fn mutation_file_is_not_a_fixture_evidence_file() {
        assert!(is_mutation_evidence_file(Path::new(
            "ledger/evidence/mutation.jsonl"
        )));
        assert!(!is_mutation_evidence_file(Path::new(
            "ledger/evidence/test.jsonl"
        )));
    }
}
