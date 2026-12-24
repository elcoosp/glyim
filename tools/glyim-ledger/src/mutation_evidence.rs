//! Mutation-evidence records — compatibility alias for the L5 hardening
//! axis [`crate::compute::HARDENING_MUTATION_RATE`].
//!
//! The canonical schema of the append-only store
//! `ledger/evidence/mutation.jsonl` is `glyim.mutation-run/1`
//! ([`crate::mutation_run`]): one line per crate run with `mutants`,
//! `caught`, `missed`, `timeout`, `unviable` and `finished_at`. The
//! hardening axis aggregates the same store, counting `caught` as killed
//! and `missed + timeout` as survived (`unviable` never challenged).

pub use crate::mutation_run::{
    MUTATION_RUN_FILE_NAME as MUTATION_EVIDENCE_FILE_NAME,
    MUTATION_RUN_REL_PATH as MUTATION_EVIDENCE_REL_PATH,
    MUTATION_RUN_SCHEMA as MUTATION_EVIDENCE_SCHEMA, MutationRunLoad as MutationEvidenceLoad,
    MutationRunRecord as MutationEvidenceRecord, is_mutation_run_file as is_mutation_evidence_file,
    load_mutation_runs as load_mutation_evidence, mutation_run_path as mutation_evidence_path,
    parse_mutation_run_line as parse_mutation_evidence_line,
    validate_mutation_run as validate_mutation_evidence,
};

/// Total killed / total evaluated mutants across every valid record, with
/// the kill rate in percent when at least one mutant was evaluated.
#[must_use]
pub fn aggregate_kill_rate(records: &[MutationEvidenceRecord]) -> Option<(u64, u64, f64)> {
    let killed: u64 = records.iter().map(|record| u64::from(record.caught)).sum();
    let total: u64 = records.iter().map(|record| u64::from(record.mutants)).sum();
    if total == 0 {
        return None;
    }
    let rate = crate::compute::rate_f64(killed) / crate::compute::rate_f64(total) * 100.0;
    Some((killed, total, rate))
}
