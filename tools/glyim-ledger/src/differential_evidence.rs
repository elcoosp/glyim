//! Differential backend-agreement records — the evidence input of RG-02
//! (plan §3.7: "Backend agreement: 0 disagreements GAM vs LLVM-O0 vs
//! LLVM-O2 over all fixtures and >= 1M generated programs per release
//! candidate").
//!
//! The differential harness (`crates/glyim-test/tests/differential.rs`)
//! compares every runnable fixture across the MIR interpreter (the GAM
//! execution path) and the native LLVM backend at `-O0` and `-O2`. Each
//! corpus × opt-level slice appends one `glyim.differential-evidence/1`
//! JSON line when `GLYIM_DIFFERENTIAL_EVIDENCE` names an output path, and
//! the backend-agreement gate (`ledger gates` RG-02) reads those records
//! back as inputs. Like the fuzz campaign store, the file is validated
//! here, never by `evidence check` (see [`is_differential_evidence_file`]).
//!
//! Record shape (strict, `deny_unknown_fields`):
//!
//! ```json
//! {"schema":"glyim.differential-evidence/1","corpus":"run-pass","opt_level":0,
//!  "compared":53,"disagreements":0,"interp_only":0,"skipped":0,
//!  "generated_programs":0,"finished_at":"2026-12-24"}
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::NaiveDate;

/// Schema tag pinned for the differential evidence record shape.
pub const DIFFERENTIAL_EVIDENCE_SCHEMA: &str = "glyim.differential-evidence/1";

/// Committed store file, relative to the project root.
pub const DIFFERENTIAL_EVIDENCE_REL_PATH: &str = "ledger/evidence/differential.jsonl";

/// Base name of the store inside `ledger/evidence/`. Fixture evidence
/// discovery skips this file so differential records are never triaged as
/// `glyim.evidence/1` records.
pub const DIFFERENTIAL_EVIDENCE_FILE_NAME: &str = "differential.jsonl";

/// The corpora the RG-02 criterion quantifies over ("over all fixtures").
pub const DIFFERENTIAL_CORPORA: [&str; 2] = ["run-pass", "run-fail"];

/// The LLVM optimization levels the RG-02 criterion names (`LLVM-O0`,
/// `LLVM-O2`).
pub const DIFFERENTIAL_OPT_LEVELS: [u8; 2] = [0, 2];

/// The plan RG-02 generated-program threshold per release candidate.
pub const MIN_GENERATED_PROGRAMS: u64 = 1_000_000;

/// One differential corpus × opt-level evidence record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DifferentialEvidenceRecord {
    /// Schema tag (`glyim.differential-evidence/1`).
    pub schema: String,
    /// Corpus name (`run-pass` / `run-fail`).
    pub corpus: String,
    /// LLVM optimization level the LLVM side was compiled at.
    pub opt_level: u8,
    /// Programs compared across both backends: the fixture count for a
    /// fixture sweep, the generated-program count for a generated-program
    /// sweep (`glyim-generated-differential`).
    pub compared: u32,
    /// Observed backend disagreements (exit code, stdout, compile, panic,
    /// timeout).
    pub disagreements: u32,
    /// Fixtures for which no native executable was produced (no LLVM
    /// side to compare against).
    pub interp_only: u32,
    /// Fixtures skipped by the differential contract (ignored,
    /// `needs-llvm`, target-only, known-gap witnesses).
    pub skipped: u32,
    /// Generated programs compared in this slice (`0` when only the
    /// pinned fixture corpus ran).
    pub generated_programs: u64,
    /// ISO `YYYY-MM-DD` date the differential run finished.
    pub finished_at: String,
}

impl DifferentialEvidenceRecord {
    /// The parsed finish date, or `None` for a malformed date (the loader
    /// rejects those before a record reaches the gate).
    #[must_use]
    pub fn finished_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_iso(&self.finished_at)
    }
}

/// Outcome of loading and validating `ledger/evidence/differential.jsonl`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DifferentialEvidenceLoad {
    /// Valid records in file order.
    pub records: Vec<DifferentialEvidenceRecord>,
    /// One error string per invalid line (empty when the store is clean
    /// or absent — a missing store is an honest zero-record load).
    pub errors: Vec<String>,
}

/// The canonical path of the store under `root`.
#[must_use]
pub fn differential_evidence_path(root: &Path) -> PathBuf {
    root.join("ledger")
        .join("evidence")
        .join(DIFFERENTIAL_EVIDENCE_FILE_NAME)
}

/// Whether `path` is the differential evidence store (excluded from the
/// fixture evidence store's `ledger/evidence/*.jsonl` discovery).
#[must_use]
pub fn is_differential_evidence_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == DIFFERENTIAL_EVIDENCE_FILE_NAME)
}

/// Validates one parsed record against the record schema invariants.
///
/// # Errors
///
/// A human-readable reason naming the offending field; the loader prefixes
/// the file path and line number.
pub fn validate_differential_evidence(record: &DifferentialEvidenceRecord) -> Result<(), String> {
    if record.schema != DIFFERENTIAL_EVIDENCE_SCHEMA {
        return Err(format!(
            "schema tag is {:?}, expected {DIFFERENTIAL_EVIDENCE_SCHEMA:?}",
            record.schema
        ));
    }
    if record.corpus.trim().is_empty() {
        return Err("corpus is empty".to_string());
    }
    if record.compared == 0 {
        return Err("compared is 0 — a record must compare at least one fixture".to_string());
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
/// [`validate_differential_evidence`].
pub fn parse_differential_evidence_line(line: &str) -> Result<DifferentialEvidenceRecord, String> {
    let record: DifferentialEvidenceRecord = serde_json::from_str(line)
        .map_err(|err| format!("not a differential evidence record: {err}"))?;
    validate_differential_evidence(&record)?;
    Ok(record)
}

/// Loads `ROOT/ledger/evidence/differential.jsonl`.
///
/// An absent file is an empty store (honest zero-record load, mirroring
/// the fixture evidence store's absent-directory contract); a malformed
/// line is an error string, never a silent drop.
#[must_use]
pub fn load_differential_evidence(root: &Path) -> DifferentialEvidenceLoad {
    let path = differential_evidence_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return DifferentialEvidenceLoad::default();
        }
        Err(err) => {
            return DifferentialEvidenceLoad {
                records: Vec::new(),
                errors: vec![format!("cannot read {}: {err}", path.display())],
            };
        }
    };
    let mut load = DifferentialEvidenceLoad::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_differential_evidence_line(line) {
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

    fn record(corpus: &str, opt_level: u8, disagreements: u32) -> DifferentialEvidenceRecord {
        DifferentialEvidenceRecord {
            schema: DIFFERENTIAL_EVIDENCE_SCHEMA.to_string(),
            corpus: corpus.to_string(),
            opt_level,
            compared: 53,
            disagreements,
            interp_only: 0,
            skipped: 2,
            generated_programs: 0,
            finished_at: "2026-12-24".to_string(),
        }
    }

    #[test]
    fn valid_line_round_trips_and_rejects_unknown_fields() {
        let line = serde_json::to_string(&record("run-pass", 0, 0)).expect("serialize");
        let parsed = parse_differential_evidence_line(&line).expect("parse");
        assert_eq!(parsed, record("run-pass", 0, 0));

        let extra = line.replacen('}', ",\"waiver\":true}", 1);
        assert!(
            parse_differential_evidence_line(&extra).is_err(),
            "unknown field must fail"
        );
    }

    #[test]
    fn validation_rejects_foreign_schema_and_bad_fields() {
        let mut bad = record("run-pass", 0, 0);
        bad.schema = "glyim.differential-evidence/2".to_string();
        assert!(
            validate_differential_evidence(&bad)
                .unwrap_err()
                .contains("schema tag")
        );

        let bad = record("", 0, 0);
        assert!(
            validate_differential_evidence(&bad)
                .unwrap_err()
                .contains("corpus")
        );

        let mut bad = record("run-pass", 0, 0);
        bad.compared = 0;
        assert!(
            validate_differential_evidence(&bad)
                .unwrap_err()
                .contains("compared")
        );

        let bad = DifferentialEvidenceRecord {
            finished_at: "24/12/2026".to_string(),
            ..record("run-pass", 0, 0)
        };
        assert!(
            validate_differential_evidence(&bad)
                .unwrap_err()
                .contains("finished_at")
        );

        assert!(validate_differential_evidence(&record("run-pass", 0, 0)).is_ok());
    }

    #[test]
    fn missing_store_is_empty_and_malformed_lines_are_reported() {
        let dir = tempfile::tempdir().expect("tmp");
        let load = load_differential_evidence(dir.path());
        assert!(load.records.is_empty());
        assert!(load.errors.is_empty());

        let evidence = dir.path().join("ledger/evidence");
        fs::create_dir_all(&evidence).expect("mkdir");
        fs::write(
            evidence.join(DIFFERENTIAL_EVIDENCE_FILE_NAME),
            format!(
                "{}\nnot json\n\n",
                serde_json::to_string(&record("run-pass", 0, 0)).expect("serialize")
            ),
        )
        .expect("write");
        let load = load_differential_evidence(dir.path());
        assert_eq!(load.records.len(), 1);
        assert_eq!(load.errors.len(), 1);
        assert!(load.errors[0].contains(":2:"), "{:?}", load.errors);
    }

    #[test]
    fn store_file_is_not_a_fixture_evidence_file() {
        assert!(is_differential_evidence_file(Path::new(
            "ledger/evidence/differential.jsonl"
        )));
        assert!(!is_differential_evidence_file(Path::new(
            "ledger/evidence/test.jsonl"
        )));
    }
}
