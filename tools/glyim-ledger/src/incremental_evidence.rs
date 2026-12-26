//! Incremental-compilation evidence — the input of RG-05 (incremental
//! soundness) and RG-14 (incremental latency).
//!
//! Both gates read one append-only store, `ledger/evidence/incremental.jsonl`.
//! Every line carries one of two strict record shapes, dispatched on its
//! `schema` tag:
//!
//! ```json
//! {"schema":"glyim.incremental-soundness/1","sequences":10000,"edits":10000,
//!  "object_comparisons":10000,"diagnostic_mismatches":0,"object_mismatches":0,
//!  "seed":1234,"finished_at":"2026-12-26"}
//! ```
//!
//! ```json
//! {"schema":"glyim.incremental-latency/1","crate_loc":50000,"edits":35,
//!  "check_us_p95":12345,"check_us_max":23456,"build_to_exe_ms":12345,
//!  "host":"mac-mini-2","finished_at":"2026-12-26"}
//! ```
//!
//! The soundness record is produced by the seeded incremental ≡ clean
//! oracle (`scripts/incremental-evidence.py` drives the Rust harness):
//! after every edit an incremental database's diagnostics and object bytes
//! are compared to a clean database's. The latency record is produced on a
//! synthetic 50k-LOC crate: the p95/max of a body-only edit check and the
//! debug build-to-executable time. A malformed line is reported, never
//! silently dropped.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::NaiveDate;

/// Schema tag of an incremental-soundness record (RG-05).
pub const INCREMENTAL_SOUNDNESS_SCHEMA: &str = "glyim.incremental-soundness/1";

/// Schema tag of an incremental-latency record (RG-14).
pub const INCREMENTAL_LATENCY_SCHEMA: &str = "glyim.incremental-latency/1";

/// Committed store file, relative to the project root.
pub const INCREMENTAL_EVIDENCE_REL_PATH: &str = "ledger/evidence/incremental.jsonl";

/// Base name of the store inside `ledger/evidence/`.
pub const INCREMENTAL_EVIDENCE_FILE_NAME: &str = "incremental.jsonl";

/// The plan RG-05 edit-sequence threshold.
pub const MIN_INCREMENTAL_SEQUENCES: u64 = 10_000;

/// One incremental ≡ clean oracle run (RG-05).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncrementalSoundnessRecord {
    /// Schema tag (`glyim.incremental-soundness/1`).
    pub schema: String,
    /// Seeded random edit sequences exercised.
    pub sequences: u64,
    /// Total edits across all sequences.
    pub edits: u64,
    /// Edits whose incremental result was compared to a clean recomputation.
    pub object_comparisons: u64,
    /// Edits whose diagnostics differed between incremental and clean.
    pub diagnostic_mismatches: u64,
    /// Edits whose object bytes differed between incremental and clean.
    pub object_mismatches: u64,
    /// PRNG seed the sequences were generated from.
    pub seed: u64,
    /// ISO `YYYY-MM-DD` date the run finished.
    pub finished_at: String,
}

impl IncrementalSoundnessRecord {
    /// The parsed finish date, or `None` for a malformed date.
    #[must_use]
    pub fn finished_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_iso(&self.finished_at)
    }
}

/// One body-only-edit latency run on the synthetic 50k-LOC crate (RG-14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncrementalLatencyRecord {
    /// Schema tag (`glyim.incremental-latency/1`).
    pub schema: String,
    /// Lines of code in the synthetic crate.
    pub crate_loc: u64,
    /// Body-only edits measured.
    pub edits: u64,
    /// p95 body-only-edit check latency, in microseconds.
    pub check_us_p95: u64,
    /// Maximum body-only-edit check latency, in microseconds.
    pub check_us_max: u64,
    /// Debug build-to-executable time, in milliseconds.
    pub build_to_exe_ms: u64,
    /// Host label the measurement ran on.
    pub host: String,
    /// ISO `YYYY-MM-DD` date the run finished.
    pub finished_at: String,
}

impl IncrementalLatencyRecord {
    /// The parsed finish date, or `None` for a malformed date.
    #[must_use]
    pub fn finished_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_iso(&self.finished_at)
    }
}

/// Outcome of loading and validating `ledger/evidence/incremental.jsonl`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IncrementalEvidenceLoad {
    /// Valid RG-05 soundness records in file order.
    pub soundness: Vec<IncrementalSoundnessRecord>,
    /// Valid RG-14 latency records in file order.
    pub latency: Vec<IncrementalLatencyRecord>,
    /// One error string per invalid line (empty when the store is clean
    /// or absent).
    pub errors: Vec<String>,
}

/// The canonical path of the store under `root`.
#[must_use]
pub fn incremental_evidence_path(root: &Path) -> PathBuf {
    root.join("ledger")
        .join("evidence")
        .join(INCREMENTAL_EVIDENCE_FILE_NAME)
}

/// Whether `path` is the incremental evidence store (excluded from the
/// fixture evidence store's `ledger/evidence/*.jsonl` discovery).
#[must_use]
pub fn is_incremental_evidence_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == INCREMENTAL_EVIDENCE_FILE_NAME)
}

/// Validates one parsed soundness record against the record invariants.
///
/// # Errors
///
/// A human-readable reason naming the offending field.
pub fn validate_incremental_soundness(record: &IncrementalSoundnessRecord) -> Result<(), String> {
    if record.schema != INCREMENTAL_SOUNDNESS_SCHEMA {
        return Err(format!(
            "schema tag is {:?}, expected {INCREMENTAL_SOUNDNESS_SCHEMA:?}",
            record.schema
        ));
    }
    if record.sequences == 0 {
        return Err("sequences is 0 — a record must exercise at least one sequence".to_string());
    }
    if record.edits == 0 {
        return Err("edits is 0 — a record must exercise at least one edit".to_string());
    }
    if record.object_comparisons == 0 {
        return Err(
            "object_comparisons is 0 — an oracle record must compare object bytes".to_string(),
        );
    }
    if record.diagnostic_mismatches > record.object_comparisons {
        return Err(format!(
            "diagnostic_mismatches {} exceeds object_comparisons {}",
            record.diagnostic_mismatches, record.object_comparisons
        ));
    }
    if record.object_mismatches > record.object_comparisons {
        return Err(format!(
            "object_mismatches {} exceeds object_comparisons {}",
            record.object_mismatches, record.object_comparisons
        ));
    }
    if NaiveDate::parse_iso(&record.finished_at).is_none() {
        return Err(format!(
            "finished_at {:?} is not an ISO YYYY-MM-DD date",
            record.finished_at
        ));
    }
    Ok(())
}

/// Validates one parsed latency record against the record invariants.
///
/// # Errors
///
/// A human-readable reason naming the offending field.
pub fn validate_incremental_latency(record: &IncrementalLatencyRecord) -> Result<(), String> {
    if record.schema != INCREMENTAL_LATENCY_SCHEMA {
        return Err(format!(
            "schema tag is {:?}, expected {INCREMENTAL_LATENCY_SCHEMA:?}",
            record.schema
        ));
    }
    if record.crate_loc == 0 {
        return Err("crate_loc is 0 — a record must name the measured crate size".to_string());
    }
    if record.edits == 0 {
        return Err("edits is 0 — a record must exercise at least one body-only edit".to_string());
    }
    if record.check_us_p95 > record.check_us_max {
        return Err(format!(
            "check_us_p95 {} exceeds check_us_max {}",
            record.check_us_p95, record.check_us_max
        ));
    }
    if record.build_to_exe_ms == 0 {
        return Err("build_to_exe_ms is 0 — a record must measure the debug link".to_string());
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

#[derive(Deserialize)]
struct SchemaProbe {
    schema: String,
}

/// One validated incremental-evidence record, dispatched on its schema tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IncrementalEvidenceRecord {
    /// An RG-05 incremental ≡ clean oracle record.
    Soundness(IncrementalSoundnessRecord),
    /// An RG-14 incremental latency record.
    Latency(IncrementalLatencyRecord),
}

/// Parses and validates one JSONL line, dispatching on its schema tag.
///
/// # Errors
///
/// A schema/parse error or an invariant violation from the matching
/// validator.
pub fn parse_incremental_evidence_record(line: &str) -> Result<IncrementalEvidenceRecord, String> {
    let probe: SchemaProbe = serde_json::from_str(line)
        .map_err(|err| format!("not an incremental evidence record: {err}"))?;
    match probe.schema.as_str() {
        INCREMENTAL_SOUNDNESS_SCHEMA => {
            let record: IncrementalSoundnessRecord = serde_json::from_str(line)
                .map_err(|err| format!("not a soundness evidence record: {err}"))?;
            validate_incremental_soundness(&record)?;
            Ok(IncrementalEvidenceRecord::Soundness(record))
        }
        INCREMENTAL_LATENCY_SCHEMA => {
            let record: IncrementalLatencyRecord = serde_json::from_str(line)
                .map_err(|err| format!("not a latency evidence record: {err}"))?;
            validate_incremental_latency(&record)?;
            Ok(IncrementalEvidenceRecord::Latency(record))
        }
        other => Err(format!(
            "unknown incremental evidence schema {other:?} (expected \
             {INCREMENTAL_SOUNDNESS_SCHEMA:?} or {INCREMENTAL_LATENCY_SCHEMA:?})"
        )),
    }
}

/// Loads `ROOT/ledger/evidence/incremental.jsonl`.
///
/// An absent file is an empty store; a malformed line is an error string,
/// never a silent drop.
#[must_use]
pub fn load_incremental_evidence(root: &Path) -> IncrementalEvidenceLoad {
    let path = incremental_evidence_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return IncrementalEvidenceLoad::default();
        }
        Err(err) => {
            return IncrementalEvidenceLoad {
                errors: vec![format!("cannot read {}: {err}", path.display())],
                ..IncrementalEvidenceLoad::default()
            };
        }
    };
    let mut load = IncrementalEvidenceLoad::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_incremental_evidence_record(line) {
            Ok(IncrementalEvidenceRecord::Soundness(record)) => load.soundness.push(record),
            Ok(IncrementalEvidenceRecord::Latency(record)) => load.latency.push(record),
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

    fn soundness() -> IncrementalSoundnessRecord {
        IncrementalSoundnessRecord {
            schema: INCREMENTAL_SOUNDNESS_SCHEMA.to_string(),
            sequences: 10_000,
            edits: 10_000,
            object_comparisons: 10_000,
            diagnostic_mismatches: 0,
            object_mismatches: 0,
            seed: 1,
            finished_at: "2026-12-26".to_string(),
        }
    }

    fn latency() -> IncrementalLatencyRecord {
        IncrementalLatencyRecord {
            schema: INCREMENTAL_LATENCY_SCHEMA.to_string(),
            crate_loc: 50_000,
            edits: 20,
            check_us_p95: 1000,
            check_us_max: 1200,
            build_to_exe_ms: 10_000,
            host: "test-host".to_string(),
            finished_at: "2026-12-26".to_string(),
        }
    }

    #[test]
    fn valid_lines_round_trip_and_reject_unknown_fields() {
        let sound = serde_json::to_string(&soundness()).expect("serialize");
        assert!(matches!(
            parse_incremental_evidence_record(&sound),
            Ok(IncrementalEvidenceRecord::Soundness(record)) if record == soundness()
        ));
        let extra = sound.replacen('}', ",\"waiver\":true}", 1);
        assert!(parse_incremental_evidence_record(&extra).is_err());

        let lat = serde_json::to_string(&latency()).expect("serialize");
        assert!(matches!(
            parse_incremental_evidence_record(&lat),
            Ok(IncrementalEvidenceRecord::Latency(record)) if record == latency()
        ));
    }

    #[test]
    fn validation_rejects_bad_fields() {
        let mut bad = soundness();
        bad.object_comparisons = 0;
        assert!(
            validate_incremental_soundness(&bad)
                .unwrap_err()
                .contains("object_comparisons")
        );

        let mut bad = latency();
        bad.check_us_p95 = 2000;
        assert!(
            validate_incremental_latency(&bad)
                .unwrap_err()
                .contains("check_us_p95")
        );

        let mut bad = latency();
        bad.crate_loc = 0;
        assert!(
            validate_incremental_latency(&bad)
                .unwrap_err()
                .contains("crate_loc")
        );
    }

    #[test]
    fn missing_store_is_empty_and_malformed_lines_are_reported() {
        let dir = tempfile::tempdir().expect("tmp");
        let load = load_incremental_evidence(dir.path());
        assert!(load.soundness.is_empty() && load.latency.is_empty() && load.errors.is_empty());

        let evidence = dir.path().join("ledger/evidence");
        fs::create_dir_all(&evidence).expect("mkdir");
        fs::write(
            evidence.join(INCREMENTAL_EVIDENCE_FILE_NAME),
            format!(
                "{}\nnot json\n{}\n",
                serde_json::to_string(&soundness()).expect("serialize"),
                serde_json::to_string(&latency()).expect("serialize")
            ),
        )
        .expect("write");
        let load = load_incremental_evidence(dir.path());
        assert_eq!(load.soundness.len(), 1);
        assert_eq!(load.latency.len(), 1);
        assert_eq!(load.errors.len(), 1);
        assert!(load.errors[0].contains(":2:"), "{:?}", load.errors);
    }

    #[test]
    fn store_file_is_not_a_fixture_evidence_file() {
        assert!(is_incremental_evidence_file(Path::new(
            "ledger/evidence/incremental.jsonl"
        )));
        assert!(!is_incremental_evidence_file(Path::new(
            "ledger/evidence/test.jsonl"
        )));
    }
}
