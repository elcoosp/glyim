//! Miri-clean evidence records — the UB-checking input of RG-07
//! (plan RG-07: "`unwrap/expect/panic` outside allow-list = 0; `unsafe`
//! only in allow-listed modules, each Miri-clean").
//!
//! The script `scripts/miri-evidence.py` runs `cargo +nightly miri test`
//! over a targeted set of tests exercising each crate on
//! `ledger/unsafe-allowlist.toml` and appends one `glyim.miri-evidence/1`
//! JSON line per crate to `ledger/evidence/miri.jsonl`. The surface gate
//! (`ledger gates` RG-07) reads those records back: every allow-listed
//! crate must have a clean record (`ub_errors == 0`). Like the differential
//! store, the file is validated here, never by `evidence check` (see
//! [`is_miri_evidence_file`]).
//!
//! Record shape (strict, `deny_unknown_fields`):
//!
//! ```json
//! {"schema":"glyim.miri-evidence/1","crate":"glyim-runtime",
//!  "tests":"tests::alloc::","tests_run":4,"ub_errors":0,
//!  "toolchain":"nightly-aarch64-apple-darwin",
//!  "rustc":"rustc 1.102.0-nightly (e25a27c33 2026-12-10)",
//!  "miri":"miri 0.1.0 (e25a27c333 2026-12-10)",
//!  "host":"mac-mini-2.home","finished_at":"2026-12-29"}
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::NaiveDate;

/// Schema tag pinned for the Miri evidence record shape.
pub const MIRI_EVIDENCE_SCHEMA: &str = "glyim.miri-evidence/1";

/// Committed store file, relative to the project root.
pub const MIRI_EVIDENCE_REL_PATH: &str = "ledger/evidence/miri.jsonl";

/// Base name of the store inside `ledger/evidence/`. Fixture evidence
/// discovery skips this file so Miri records are never triaged as
/// `glyim.evidence/1` records.
pub const MIRI_EVIDENCE_FILE_NAME: &str = "miri.jsonl";

/// One crate's targeted Miri run under `ledger/unsafe-allowlist.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MiriEvidenceRecord {
    /// Schema tag (`glyim.miri-evidence/1`).
    pub schema: String,
    /// Workspace crate the tests were run in.
    #[serde(rename = "crate")]
    pub crate_name: String,
    /// Test filter/selection description that was executed.
    pub tests: String,
    /// Number of tests that ran under Miri.
    pub tests_run: u32,
    /// Undefined-behaviour errors reported by Miri.
    pub ub_errors: u32,
    /// Rustup toolchain name (`nightly-aarch64-apple-darwin`).
    pub toolchain: String,
    /// `rustc --version` line of the nightly toolchain.
    pub rustc: String,
    /// `cargo miri --version` line.
    pub miri: String,
    /// Host label the run executed on.
    pub host: String,
    /// ISO `YYYY-MM-DD` date the run finished.
    pub finished_at: String,
}

impl MiriEvidenceRecord {
    /// The parsed finish date, or `None` for a malformed date (the loader
    /// rejects those before a record reaches the gate).
    #[must_use]
    pub fn finished_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_iso(&self.finished_at)
    }
}

/// Outcome of loading and validating `ledger/evidence/miri.jsonl`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MiriEvidenceLoad {
    /// Valid records in file order.
    pub records: Vec<MiriEvidenceRecord>,
    /// One error string per invalid line (empty when the store is clean
    /// or absent — a missing store is an honest zero-record load).
    pub errors: Vec<String>,
}

/// The canonical path of the store under `root`.
#[must_use]
pub fn miri_evidence_path(root: &Path) -> PathBuf {
    root.join("ledger")
        .join("evidence")
        .join(MIRI_EVIDENCE_FILE_NAME)
}

/// Whether `path` is the Miri evidence store (excluded from the fixture
/// evidence store's `ledger/evidence/*.jsonl` discovery).
#[must_use]
pub fn is_miri_evidence_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == MIRI_EVIDENCE_FILE_NAME)
}

/// Validates one parsed record against the record schema invariants.
///
/// # Errors
///
/// A human-readable reason naming the offending field; the loader prefixes
/// the file path and line number.
pub fn validate_miri_evidence(record: &MiriEvidenceRecord) -> Result<(), String> {
    if record.schema != MIRI_EVIDENCE_SCHEMA {
        return Err(format!(
            "schema tag is {:?}, expected {MIRI_EVIDENCE_SCHEMA:?}",
            record.schema
        ));
    }
    if record.crate_name.trim().is_empty() {
        return Err("crate is empty".to_string());
    }
    if record.tests.trim().is_empty() {
        return Err("tests is empty — a record must name the executed selection".to_string());
    }
    if record.tests_run == 0 {
        return Err("tests_run is 0 — a record must exercise at least one test".to_string());
    }
    if record.toolchain.trim().is_empty() {
        return Err("toolchain is empty".to_string());
    }
    if record.rustc.trim().is_empty() {
        return Err("rustc is empty".to_string());
    }
    if record.miri.trim().is_empty() {
        return Err("miri is empty".to_string());
    }
    if record.host.trim().is_empty() {
        return Err("host is empty".to_string());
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
/// [`validate_miri_evidence`].
pub fn parse_miri_evidence_line(line: &str) -> Result<MiriEvidenceRecord, String> {
    let record: MiriEvidenceRecord =
        serde_json::from_str(line).map_err(|err| format!("not a Miri evidence record: {err}"))?;
    validate_miri_evidence(&record)?;
    Ok(record)
}

/// Loads `ROOT/ledger/evidence/miri.jsonl`.
///
/// An absent file is an empty store (honest zero-record load, mirroring
/// the fixture evidence store's absent-directory contract); a malformed
/// line is an error string, never a silent drop.
#[must_use]
pub fn load_miri_evidence(root: &Path) -> MiriEvidenceLoad {
    let path = miri_evidence_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return MiriEvidenceLoad::default();
        }
        Err(err) => {
            return MiriEvidenceLoad {
                records: Vec::new(),
                errors: vec![format!("cannot read {}: {err}", path.display())],
            };
        }
    };
    let mut load = MiriEvidenceLoad::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_miri_evidence_line(line) {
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

    fn record(crate_name: &str, ub_errors: u32) -> MiriEvidenceRecord {
        MiriEvidenceRecord {
            schema: MIRI_EVIDENCE_SCHEMA.to_string(),
            crate_name: crate_name.to_string(),
            tests: "tests::alloc::".to_string(),
            tests_run: 10,
            ub_errors,
            toolchain: "nightly-aarch64-apple-darwin".to_string(),
            rustc: "rustc 1.102.0-nightly (e25a27c33 2026-12-10)".to_string(),
            miri: "miri 0.1.0 (e25a27c333 2026-12-10)".to_string(),
            host: "mac-mini-2.home".to_string(),
            finished_at: "2026-12-29".to_string(),
        }
    }

    #[test]
    fn valid_line_round_trips_and_rejects_unknown_fields() {
        let line = serde_json::to_string(&record("glyim-runtime", 0)).expect("serialize");
        let parsed = parse_miri_evidence_line(&line).expect("parse");
        assert_eq!(parsed, record("glyim-runtime", 0));

        let extra = line.replacen('}', ",\"skipped\":true}", 1);
        assert!(
            parse_miri_evidence_line(&extra).is_err(),
            "unknown field must fail"
        );
    }

    #[test]
    fn validation_rejects_foreign_schema_and_bad_fields() {
        let mut bad = record("glyim-runtime", 0);
        bad.schema = "glyim.miri-evidence/2".to_string();
        assert!(
            validate_miri_evidence(&bad)
                .unwrap_err()
                .contains("schema tag")
        );

        bad = record("", 0);
        assert!(validate_miri_evidence(&bad).is_err());
        bad = record("glyim-runtime", 0);
        bad.tests_run = 0;
        assert!(validate_miri_evidence(&bad).is_err());
        bad = record("glyim-runtime", 0);
        bad.finished_at = "29-12-2026".to_string();
        assert!(validate_miri_evidence(&bad).is_err());
    }

    #[test]
    fn store_name_is_excluded_from_fixture_discovery() {
        assert!(is_miri_evidence_file(Path::new(
            "ledger/evidence/miri.jsonl"
        )));
        assert!(!is_miri_evidence_file(Path::new(
            "ledger/evidence/test.jsonl"
        )));
    }

    #[test]
    fn missing_store_loads_empty_without_errors() {
        let dir = tempfile::tempdir().unwrap();
        let load = load_miri_evidence(dir.path());
        assert!(load.records.is_empty());
        assert!(load.errors.is_empty());
    }
}
