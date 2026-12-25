//! Translation-validation records — the evidence input of RG-03 (plan §3.7:
//! "Optimizer validity: 0 translation-validation violations on the
//! optimization pipeline over fixtures + >= 1M generated MIR bodies; TV
//! unknown rate <= cal.").
//!
//! The translation-validation harness
//! (`crates/glyim-test/tests/translation_validation.rs`) interprets every
//! runnable fixture before and after the optimizer (`-O0` vs `-O2` MIR
//! bodies) and generates closed MIR bodies through `glyim_test::tv` and
//! checks each one's pre/post semantics. Each corpus slice appends one
//! `glyim.translation-validation-evidence/1` JSON line when
//! `GLYIM_TRANSLATION_VALIDATION_EVIDENCE` names an output path, and the
//! optimizer-validity gate (`ledger gates` RG-03) reads those records back
//! as inputs. Like the differential evidence store, the file is validated
//! here, never by `evidence check` (see [`is_translation_validation_evidence_file`]).
//!
//! Record shape (strict, `deny_unknown_fields`):
//!
//! ```json
//! {"schema":"glyim.translation-validation-evidence/1","corpus":"run-pass",
//!  "bodies":188,"changed":97,"violations":0,"unknowns":0,
//!  "generated_bodies":0,"finished_at":"2026-12-25"}
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::NaiveDate;

/// Schema tag pinned for the translation-validation record shape.
pub const TRANSLATION_VALIDATION_EVIDENCE_SCHEMA: &str = "glyim.translation-validation-evidence/1";

/// Committed store file, relative to the project root.
pub const TRANSLATION_VALIDATION_EVIDENCE_REL_PATH: &str =
    "ledger/evidence/translation-validation.jsonl";

/// Base name of the store inside `ledger/evidence/`. Fixture evidence
/// discovery skips this file so translation-validation records are never
/// triaged as `glyim.evidence/1` records.
pub const TRANSLATION_VALIDATION_EVIDENCE_FILE_NAME: &str = "translation-validation.jsonl";

/// The fixture corpora the RG-03 criterion quantifies over ("over
/// fixtures").
pub const TRANSLATION_VALIDATION_CORPORA: [&str; 2] = ["run-pass", "run-fail"];

/// The generated-MIR corpus name the RG-03 criterion's generated-body clause
/// records under.
pub const TRANSLATION_VALIDATION_GENERATED_CORPUS: &str = "generated-mir";

/// The plan RG-03 generated-MIR-body threshold.
pub const MIN_GENERATED_MIR_BODIES: u64 = 1_000_000;

/// Maximum tolerated "TV unknown" rate, in percent. The plan's failure
/// table (R4) says unknowns are tracked as a metric, not silent passes; the
/// calibration placeholder is 5% until measured numbers replace it.
pub const MAX_TV_UNKNOWN_RATE_PERCENT: u64 = 5;

/// One translation-validation corpus evidence record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslationValidationEvidenceRecord {
    /// Schema tag (`glyim.translation-validation-evidence/1`).
    pub schema: String,
    /// Corpus slice (`run-pass`, `run-fail`, or `generated-mir`).
    pub corpus: String,
    /// Bodies/programs validated in this slice.
    pub bodies: u64,
    /// Bodies the optimizer structurally changed (non-vacuity count).
    pub changed: u64,
    /// Bodies whose observable semantics changed after optimization.
    pub violations: u64,
    /// Bodies the oracle could not decide.
    pub unknowns: u64,
    /// Generated MIR bodies validated in this slice (`0` for fixture slices).
    pub generated_bodies: u64,
    /// ISO `YYYY-MM-DD` date the run finished.
    pub finished_at: String,
}

impl TranslationValidationEvidenceRecord {
    /// The parsed finish date, or `None` for a malformed date (the loader
    /// rejects those before a record reaches the gate).
    #[must_use]
    pub fn finished_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_iso(&self.finished_at)
    }
}

/// Outcome of loading and validating `ledger/evidence/translation-validation.jsonl`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranslationValidationEvidenceLoad {
    /// Valid records in file order.
    pub records: Vec<TranslationValidationEvidenceRecord>,
    /// One error string per invalid line (empty when the store is clean
    /// or absent — a missing store is an honest zero-record load).
    pub errors: Vec<String>,
}

/// The canonical path of the store under `root`.
#[must_use]
pub fn translation_validation_evidence_path(root: &Path) -> PathBuf {
    root.join("ledger")
        .join("evidence")
        .join(TRANSLATION_VALIDATION_EVIDENCE_FILE_NAME)
}

/// Whether `path` is the translation-validation evidence store (excluded
/// from the fixture evidence store's `ledger/evidence/*.jsonl` discovery).
#[must_use]
pub fn is_translation_validation_evidence_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == TRANSLATION_VALIDATION_EVIDENCE_FILE_NAME)
}

/// Validates one parsed record against the record schema invariants.
///
/// # Errors
///
/// A human-readable reason naming the offending field; the loader prefixes
/// the file path and line number.
pub fn validate_translation_validation_evidence(
    record: &TranslationValidationEvidenceRecord,
) -> Result<(), String> {
    if record.schema != TRANSLATION_VALIDATION_EVIDENCE_SCHEMA {
        return Err(format!(
            "schema tag is {:?}, expected {TRANSLATION_VALIDATION_EVIDENCE_SCHEMA:?}",
            record.schema
        ));
    }
    let known_corpus = TRANSLATION_VALIDATION_CORPORA.contains(&record.corpus.as_str())
        || record.corpus == TRANSLATION_VALIDATION_GENERATED_CORPUS;
    if !known_corpus {
        return Err(format!(
            "corpus {:?} is not one of run-pass, run-fail, generated-mir",
            record.corpus
        ));
    }
    if record.bodies == 0 {
        return Err("bodies is 0 — a record must validate at least one body".to_string());
    }
    if record.generated_bodies > record.bodies {
        return Err(format!(
            "generated_bodies {} exceeds bodies {}",
            record.generated_bodies, record.bodies
        ));
    }
    if record.violations > record.bodies {
        return Err(format!(
            "violations {} exceeds bodies {}",
            record.violations, record.bodies
        ));
    }
    if record.unknowns > record.bodies {
        return Err(format!(
            "unknowns {} exceeds bodies {}",
            record.unknowns, record.bodies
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

/// Parses and validates one JSONL line.
///
/// # Errors
///
/// A schema/parse error or an invariant violation from
/// [`validate_translation_validation_evidence`].
pub fn parse_translation_validation_evidence_line(
    line: &str,
) -> Result<TranslationValidationEvidenceRecord, String> {
    let record: TranslationValidationEvidenceRecord = serde_json::from_str(line)
        .map_err(|err| format!("not a translation-validation evidence record: {err}"))?;
    validate_translation_validation_evidence(&record)?;
    Ok(record)
}

/// Loads `ROOT/ledger/evidence/translation-validation.jsonl`.
///
/// An absent file is an empty store (honest zero-record load, mirroring
/// the differential evidence store's contract); a malformed line is an
/// error string, never a silent drop.
#[must_use]
pub fn load_translation_validation_evidence(root: &Path) -> TranslationValidationEvidenceLoad {
    let path = translation_validation_evidence_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return TranslationValidationEvidenceLoad::default();
        }
        Err(err) => {
            return TranslationValidationEvidenceLoad {
                records: Vec::new(),
                errors: vec![format!("cannot read {}: {err}", path.display())],
            };
        }
    };
    let mut load = TranslationValidationEvidenceLoad::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_translation_validation_evidence_line(line) {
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

    fn record(corpus: &str, violations: u64) -> TranslationValidationEvidenceRecord {
        TranslationValidationEvidenceRecord {
            schema: TRANSLATION_VALIDATION_EVIDENCE_SCHEMA.to_string(),
            corpus: corpus.to_string(),
            bodies: 64,
            changed: 24,
            violations,
            unknowns: 0,
            generated_bodies: 0,
            finished_at: "2026-12-25".to_string(),
        }
    }

    #[test]
    fn valid_line_round_trips_and_rejects_unknown_fields() {
        let line = serde_json::to_string(&record("run-pass", 0)).expect("serialize");
        let parsed = parse_translation_validation_evidence_line(&line).expect("parse");
        assert_eq!(parsed, record("run-pass", 0));

        let extra = line.replacen('}', ",\"waiver\":true}", 1);
        assert!(
            parse_translation_validation_evidence_line(&extra).is_err(),
            "unknown field must fail"
        );
    }

    #[test]
    fn validation_rejects_foreign_schema_and_bad_fields() {
        let mut bad = record("run-pass", 0);
        bad.schema = "glyim.translation-validation-evidence/2".to_string();
        assert!(
            validate_translation_validation_evidence(&bad)
                .unwrap_err()
                .contains("schema tag")
        );

        let bad = record("compile-fail", 0);
        assert!(
            validate_translation_validation_evidence(&bad)
                .unwrap_err()
                .contains("corpus")
        );

        let mut bad = record("run-pass", 0);
        bad.bodies = 0;
        assert!(
            validate_translation_validation_evidence(&bad)
                .unwrap_err()
                .contains("bodies")
        );

        let mut bad = record("generated-mir", 0);
        bad.generated_bodies = 65;
        assert!(
            validate_translation_validation_evidence(&bad)
                .unwrap_err()
                .contains("generated_bodies")
        );

        let bad = TranslationValidationEvidenceRecord {
            finished_at: "25/12/2026".to_string(),
            ..record("run-pass", 0)
        };
        assert!(
            validate_translation_validation_evidence(&bad)
                .unwrap_err()
                .contains("finished_at")
        );

        assert!(validate_translation_validation_evidence(&record("generated-mir", 0)).is_ok());
    }

    #[test]
    fn missing_store_is_empty_and_malformed_lines_are_reported() {
        let dir = tempfile::tempdir().expect("tmp");
        let load = load_translation_validation_evidence(dir.path());
        assert!(load.records.is_empty());
        assert!(load.errors.is_empty());

        let evidence = dir.path().join("ledger/evidence");
        fs::create_dir_all(&evidence).expect("mkdir");
        fs::write(
            evidence.join(TRANSLATION_VALIDATION_EVIDENCE_FILE_NAME),
            format!(
                "{}\nnot json\n\n",
                serde_json::to_string(&record("run-pass", 0)).expect("serialize")
            ),
        )
        .expect("write");
        let load = load_translation_validation_evidence(dir.path());
        assert_eq!(load.records.len(), 1);
        assert_eq!(load.errors.len(), 1);
        assert!(load.errors[0].contains(":2:"), "{:?}", load.errors);
    }

    #[test]
    fn store_file_is_not_a_fixture_evidence_file() {
        assert!(is_translation_validation_evidence_file(Path::new(
            "ledger/evidence/translation-validation.jsonl"
        )));
        assert!(!is_translation_validation_evidence_file(Path::new(
            "ledger/evidence/test.jsonl"
        )));
    }
}
