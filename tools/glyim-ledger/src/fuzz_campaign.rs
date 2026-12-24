//! Fuzz campaign records — the append-only evidence input of RG-24
//! (plan §3.4: "Non-deterministic activities (fuzzing, soak) are recorded
//! as campaign records in an append-only file (`ledger/evidence/fuzz.jsonl`:
//! campaign id, corpus hash, target, CPU-seconds, findings)").
//!
//! Fuzzing is non-deterministic, so it never emits `glyim.evidence/1`
//! fixture records. A campaign run appends one `glyim.fuzz-campaign/1`
//! JSON line per fuzz target; the continuous-fuzzing gate (`ledger gates`
//! RG-24) reads those records as inputs and reports whether the newest
//! campaign is recent and clean. The computation stays deterministic
//! because the record file — not the clock inside the engine — is the
//! input; the reference date is an explicit [`NaiveDate`] parameter the
//! executor supplies.
//!
//! The file is deliberately excluded from the fixture-evidence store
//! (`ledger/evidence/*.jsonl`): it has its own schema and is validated
//! here, never by `evidence check` (see [`is_fixture_evidence_file`]).
//!
//! Record shape (strict, `deny_unknown_fields`, append-only evolution by
//! adding fields at the end and bumping the schema tag):
//!
//! ```json
//! {"schema":"glyim.fuzz-campaign/1","campaign":"2026-12-24-main","target":"fuzz_parse_tokens",
//!  "corpus_sha256":"…","cpu_seconds":12.5,"findings":0,"finished_at":"2026-12-24"}
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::NaiveDate;

/// Schema tag pinned for the campaign record shape.
pub const FUZZ_CAMPAIGN_SCHEMA: &str = "glyim.fuzz-campaign/1";

/// Committed store file, relative to the project root (plan §3.4).
pub const FUZZ_CAMPAIGN_REL_PATH: &str = "ledger/evidence/fuzz.jsonl";

/// Base name of the campaign store inside `ledger/evidence/`. Fixture
/// evidence discovery skips this file so campaign records are never
/// triaged as `glyim.evidence/1` records.
pub const FUZZ_CAMPAIGN_FILE_NAME: &str = "fuzz.jsonl";

/// The plan RG-24 triage window: the newest campaign must be at most this
/// many days old (findings triaged < 7 days; the farm must be running).
pub const MAX_FUZZ_CAMPAIGN_AGE_DAYS: i64 = 7;

/// One fuzz campaign target record (plan §3.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FuzzCampaignRecord {
    /// Schema tag (`glyim.fuzz-campaign/1`).
    pub schema: String,
    /// Campaign identifier shared by every target run in the same campaign.
    pub campaign: String,
    /// Fuzz target name (e.g. `fuzz_parse_tokens`).
    pub target: String,
    /// SHA-256 (lowercase hex) over the target's sorted corpus inputs.
    pub corpus_sha256: String,
    /// CPU-seconds spent by this target's run.
    pub cpu_seconds: f64,
    /// Findings (crash/ICE artifacts) observed by this target's run.
    pub findings: u32,
    /// ISO `YYYY-MM-DD` date the target run finished.
    pub finished_at: String,
}

impl FuzzCampaignRecord {
    /// The parsed finish date, or `None` for a malformed date (the loader
    /// rejects those before a record reaches the gate).
    #[must_use]
    pub fn finished_date(&self) -> Option<NaiveDate> {
        NaiveDate::parse_iso(&self.finished_at)
    }
}

/// Outcome of loading and validating `ledger/evidence/fuzz.jsonl`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FuzzCampaignLoad {
    /// Valid records in file order.
    pub records: Vec<FuzzCampaignRecord>,
    /// One error string per invalid line (empty when the store is clean
    /// or absent — a missing store is an honest zero-campaign load).
    pub errors: Vec<String>,
}

/// The canonical path of the campaign store under `root`.
#[must_use]
pub fn campaign_path(root: &Path) -> PathBuf {
    root.join("ledger")
        .join("evidence")
        .join(FUZZ_CAMPAIGN_FILE_NAME)
}

/// Whether `path` is the campaign store (excluded from the fixture
/// evidence store's `ledger/evidence/*.jsonl` discovery).
#[must_use]
pub fn is_fuzz_campaign_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == FUZZ_CAMPAIGN_FILE_NAME)
}

/// Validates one parsed record against the campaign schema invariants.
///
/// # Errors
///
/// A human-readable reason naming the offending field; the loader prefixes
/// the file path and line number.
pub fn validate_campaign(record: &FuzzCampaignRecord) -> Result<(), String> {
    if record.schema != FUZZ_CAMPAIGN_SCHEMA {
        return Err(format!(
            "schema tag is {:?}, expected {FUZZ_CAMPAIGN_SCHEMA:?}",
            record.schema
        ));
    }
    if record.campaign.trim().is_empty() {
        return Err("campaign id is empty".to_string());
    }
    if record.target.trim().is_empty() {
        return Err("target is empty".to_string());
    }
    if record.corpus_sha256.len() != 64
        || !record
            .corpus_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(format!(
            "corpus_sha256 {:?} is not a 64-character lowercase hex digest",
            record.corpus_sha256
        ));
    }
    if !record.cpu_seconds.is_finite() || record.cpu_seconds < 0.0 {
        return Err(format!(
            "cpu_seconds {} is not a finite non-negative number",
            record.cpu_seconds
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
/// [`validate_campaign`].
pub fn parse_campaign_line(line: &str) -> Result<FuzzCampaignRecord, String> {
    let record: FuzzCampaignRecord =
        serde_json::from_str(line).map_err(|err| format!("not a fuzz campaign record: {err}"))?;
    validate_campaign(&record)?;
    Ok(record)
}

/// Loads `ROOT/ledger/evidence/fuzz.jsonl`.
///
/// An absent file is an empty store (honest zero-campaign load, mirroring
/// the fixture evidence store's absent-directory contract); a malformed
/// line is an error string, never a silent drop.
#[must_use]
pub fn load_fuzz_campaigns(root: &Path) -> FuzzCampaignLoad {
    let path = campaign_path(root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return FuzzCampaignLoad::default();
        }
        Err(err) => {
            return FuzzCampaignLoad {
                records: Vec::new(),
                errors: vec![format!("cannot read {}: {err}", path.display())],
            };
        }
    };
    let mut load = FuzzCampaignLoad::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_campaign_line(line) {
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

    const DIGEST: &str = "00000000000000000000000000000000000000000000000000000000000000ff";

    fn record(campaign: &str, findings: u32, finished_at: &str) -> FuzzCampaignRecord {
        FuzzCampaignRecord {
            schema: FUZZ_CAMPAIGN_SCHEMA.to_string(),
            campaign: campaign.to_string(),
            target: "fuzz_parse_tokens".to_string(),
            corpus_sha256: DIGEST.to_string(),
            cpu_seconds: 1.5,
            findings,
            finished_at: finished_at.to_string(),
        }
    }

    #[test]
    fn valid_line_round_trips_and_rejects_unknown_fields() {
        let line = serde_json::to_string(&record("c1", 0, "2026-12-24")).expect("serialize");
        let parsed = parse_campaign_line(&line).expect("parse");
        assert_eq!(parsed, record("c1", 0, "2026-12-24"));

        let extra = line.replacen('}', ",\"waiver\":true}", 1);
        assert!(
            parse_campaign_line(&extra).is_err(),
            "unknown field must fail"
        );
    }

    #[test]
    fn validation_rejects_foreign_schema_and_bad_fields() {
        let mut bad = record("c1", 0, "2026-12-24");
        bad.schema = "glyim.fuzz-campaign/2".to_string();
        assert!(validate_campaign(&bad).unwrap_err().contains("schema tag"));

        let bad = record("", 0, "2026-12-24");
        assert!(validate_campaign(&bad).unwrap_err().contains("campaign id"));

        let mut bad = record("c1", 0, "2026-12-24");
        bad.corpus_sha256 = "abc".to_string();
        assert!(
            validate_campaign(&bad)
                .unwrap_err()
                .contains("corpus_sha256")
        );

        let mut bad = record("c1", 0, "2026-12-24");
        bad.cpu_seconds = f64::NAN;
        assert!(validate_campaign(&bad).unwrap_err().contains("cpu_seconds"));

        let bad = record("c1", 0, "24/12/2026");
        assert!(validate_campaign(&bad).unwrap_err().contains("finished_at"));

        let ok = record("c1", 0, "2026-12-24");
        assert!(validate_campaign(&ok).is_ok());
    }

    #[test]
    fn missing_store_is_empty_and_malformed_lines_are_reported() {
        let dir = tempfile::tempdir().expect("tmp");
        let load = load_fuzz_campaigns(dir.path());
        assert!(load.records.is_empty());
        assert!(load.errors.is_empty());

        let evidence = dir.path().join("ledger/evidence");
        fs::create_dir_all(&evidence).expect("mkdir");
        fs::write(
            evidence.join(FUZZ_CAMPAIGN_FILE_NAME),
            format!(
                "{}\nnot json\n\n",
                serde_json::to_string(&record("c1", 0, "2026-12-24")).expect("serialize")
            ),
        )
        .expect("write");
        let load = load_fuzz_campaigns(dir.path());
        assert_eq!(load.records.len(), 1);
        assert_eq!(load.errors.len(), 1);
        assert!(load.errors[0].contains(":2:"), "{:?}", load.errors);
    }

    #[test]
    fn campaign_file_is_not_a_fixture_evidence_file() {
        assert!(is_fuzz_campaign_file(Path::new(
            "ledger/evidence/fuzz.jsonl"
        )));
        assert!(!is_fuzz_campaign_file(Path::new(
            "ledger/evidence/test.jsonl"
        )));
    }
}
