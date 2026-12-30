//! ICE-scan evidence records — the no-ICE input of RG-01
//! (plan RG-01: "0 ICEs over the full fuzz corpus + generated programs;
//! >= 1000 cumulative CPU-hours of fuzzing, last 100 CPU-hours clean").
//!
//! The script `scripts/ice-scan.py` compiles every file in the fuzz corpus
//! (`fuzz/corpus/`) plus a deterministic `glyim-smith` batch through the
//! shared front half, counting internal compiler errors (panics or
//! `internal compiler error` diagnostics), and appends one
//! `glyim.ice-scan/1` JSON line per run to `ledger/evidence/ice.jsonl`.
//! The gate (`ledger gates` RG-01) reads the newest scan back together with
//! the cumulative fuzz CPU-hours in `ledger/evidence/fuzz.jsonl`. Like the
//! Miri and campaign stores, the file is validated here, never by
//! `evidence check` (see [`is_ice_evidence_file`]).
//!
//! Record shape (strict, `deny_unknown_fields`):
//!
//! ```json
//! {"schema":"glyim.ice-scan/1","scanner":"scripts/ice-scan.py",
//!  "corpus_files":65,"generated_programs":240,"ices":0,
//!  "rustc":"rustc 1.95.0","host":"mac-mini-2.home",
//!  "finished_at":"2026-12-29"}
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::NaiveDate;

/// Schema tag pinned for the ICE-scan evidence record shape.
pub const ICE_EVIDENCE_SCHEMA: &str = "glyim.ice-scan/1";

/// Committed store file, relative to the project root.
pub const ICE_EVIDENCE_REL_PATH: &str = "ledger/evidence/ice.jsonl";

/// Base name of the store inside `ledger/evidence/`. Fixture evidence
/// discovery skips this file so ICE-scan records are never triaged as
/// `glyim.evidence/1` records.
pub const ICE_EVIDENCE_FILE_NAME: &str = "ice.jsonl";

/// One ICE scan over the fuzz corpus and a generated smith batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IceScanRecord {
    /// Schema tag (`glyim.ice-scan/1`).
    pub schema: String,
    /// Producing script/command that ran the scan.
    pub scanner: String,
    /// Number of fuzz-corpus files compiled.
    pub corpus_files: u32,
    /// Number of generated smith programs compiled.
    pub generated_programs: u32,
    /// Internal compiler errors observed (panics or ICE diagnostics).
    pub ices: u32,
    /// `rustc --version` line of the toolchain used.
    pub rustc: String,
    /// Host label the run executed on.
    pub host: String,
    /// ISO `YYYY-MM-DD` date the run finished.
    pub finished_at: String,
}

impl IceScanRecord {
    /// The parsed finish date, or `None` for a malformed date (the loader
    /// rejects those before a record reaches the gate).
    #[must_use]
    pub fn finished_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_iso(&self.finished_at)
    }
}

/// Outcome of loading and validating `ledger/evidence/ice.jsonl`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IceEvidenceLoad {
    /// Valid records in file order.
    pub records: Vec<IceScanRecord>,
    /// One error string per invalid line (empty when the store is clean
    /// or absent — a missing store is an honest zero-record load).
    pub errors: Vec<String>,
}

/// The canonical path of the store under `root`.
#[must_use]
pub fn ice_evidence_path(root: &Path) -> PathBuf {
    root.join("ledger")
        .join("evidence")
        .join(ICE_EVIDENCE_FILE_NAME)
}

/// Whether `path` is the ICE-scan evidence store (excluded from the
/// fixture evidence store's `ledger/evidence/*.jsonl` discovery).
#[must_use]
pub fn is_ice_evidence_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == ICE_EVIDENCE_FILE_NAME)
}

/// Validates one parsed record against the record schema invariants.
///
/// # Errors
///
/// A human-readable reason naming the offending field; the loader prefixes
/// the file path and line number.
pub fn validate_ice_evidence(record: &IceScanRecord) -> Result<(), String> {
    if record.schema != ICE_EVIDENCE_SCHEMA {
        return Err(format!(
            "schema tag is {:?}, expected {ICE_EVIDENCE_SCHEMA:?}",
            record.schema
        ));
    }
    if record.scanner.trim().is_empty() {
        return Err("scanner is empty".to_string());
    }
    if record.corpus_files == 0 {
        return Err("corpus_files is 0 — a scan must compile the fuzz corpus".to_string());
    }
    if record.generated_programs == 0 {
        return Err(
            "generated_programs is 0 — a scan must compile a generated smith batch".to_string(),
        );
    }
    if record.rustc.trim().is_empty() {
        return Err("rustc is empty".to_string());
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
/// [`validate_ice_evidence`].
pub fn parse_ice_evidence_line(line: &str) -> Result<IceScanRecord, String> {
    let record: IceScanRecord =
        serde_json::from_str(line).map_err(|err| format!("not an ICE scan record: {err}"))?;
    validate_ice_evidence(&record)?;
    Ok(record)
}

/// Loads `ROOT/ledger/evidence/ice.jsonl`.
///
/// An absent file is an empty store (honest zero-record load, mirroring
/// the fixture evidence store's absent-directory contract); a malformed
/// line is an error string, never a silent drop.
#[must_use]
pub fn load_ice_evidence(root: &Path) -> IceEvidenceLoad {
    let path = ice_evidence_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return IceEvidenceLoad::default();
        }
        Err(err) => {
            return IceEvidenceLoad {
                records: Vec::new(),
                errors: vec![format!("cannot read {}: {err}", path.display())],
            };
        }
    };
    let mut load = IceEvidenceLoad::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_ice_evidence_line(line) {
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

    fn record(ices: u32) -> IceScanRecord {
        IceScanRecord {
            schema: ICE_EVIDENCE_SCHEMA.to_string(),
            scanner: "scripts/ice-scan.py".to_string(),
            corpus_files: 65,
            generated_programs: 240,
            ices,
            rustc: "rustc 1.95.0 (59807616e 2026-04-14)".to_string(),
            host: "mac-mini-2.home".to_string(),
            finished_at: "2026-12-29".to_string(),
        }
    }

    #[test]
    fn valid_line_round_trips_and_rejects_unknown_fields() {
        let line = serde_json::to_string(&record(0)).expect("serialize");
        let parsed = parse_ice_evidence_line(&line).expect("parse");
        assert_eq!(parsed, record(0));

        let extra = line.replacen('}', ",\"skipped\":true}", 1);
        assert!(
            parse_ice_evidence_line(&extra).is_err(),
            "unknown field must fail"
        );
    }

    #[test]
    fn validation_rejects_foreign_schema_and_bad_fields() {
        let mut bad = record(0);
        bad.schema = "glyim.ice-scan/2".to_string();
        assert!(
            validate_ice_evidence(&bad)
                .unwrap_err()
                .contains("schema tag")
        );

        bad = record(0);
        bad.scanner.clear();
        assert!(validate_ice_evidence(&bad).is_err());
        bad = record(0);
        bad.corpus_files = 0;
        assert!(validate_ice_evidence(&bad).is_err());
        bad = record(0);
        bad.generated_programs = 0;
        assert!(validate_ice_evidence(&bad).is_err());
        bad = record(0);
        bad.finished_at = "29-12-2026".to_string();
        assert!(validate_ice_evidence(&bad).is_err());
    }

    #[test]
    fn store_name_is_excluded_from_fixture_discovery() {
        assert!(is_ice_evidence_file(Path::new("ledger/evidence/ice.jsonl")));
        assert!(!is_ice_evidence_file(Path::new(
            "ledger/evidence/test.jsonl"
        )));
    }

    #[test]
    fn missing_store_loads_empty_without_errors() {
        let dir = tempfile::tempdir().unwrap();
        let load = load_ice_evidence(dir.path());
        assert!(load.records.is_empty());
        assert!(load.errors.is_empty());
    }
}
