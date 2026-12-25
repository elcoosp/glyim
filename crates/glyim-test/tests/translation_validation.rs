//! Translation-validation harness (plan RG-03 / CO-3).
//!
//! Two input classes, both checked by the semantic oracle in
//! [`glyim_test::tv`]:
//!
//! 1. **Fixtures** — every interpreter-runnable `run-pass` / `run-fail`
//!    fixture is compiled to MIR at `-O0` and `-O2` and both programs are
//!    interpreted with the canonical `run_program` seam; the observable
//!    outcome (kind, exit code, stdout, stderr) must match. Bodies that the
//!    optimizer structurally changed are counted (`changed`) so the run is
//!    non-vacuous.
//! 2. **Generated MIR bodies** — closed well-formed bodies from
//!    [`glyim_test::tv::MirBodyGen`] are optimized through the full `-O2`
//!    pipeline and interpreted before/after; the return value must match.
//!
//! `GLYIM_TRANSLATION_VALIDATION_EVIDENCE` names the JSONL store the RG-03
//! gate reads; the PR-tier defaults keep the test small, while the evidence
//! run widens it (`GLYIM_TV_GENERATED_BODIES=1000000`,
//! `GLYIM_TV_FIXTURE_LIMIT=0` for the whole corpus).

use glyim_db::{CrateConfig, Database};
use glyim_mir_interp::run_program;
use glyim_pipeline::{MirCompilation, Pipeline, compile_file_to_mir};
use glyim_test::tv::{MirBodyGen, TvTotals, fingerprint, validate_optimization};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const EVIDENCE_ENV: &str = "GLYIM_TRANSLATION_VALIDATION_EVIDENCE";
const GENERATED_BODIES_ENV: &str = "GLYIM_TV_GENERATED_BODIES";
const FIXTURE_LIMIT_ENV: &str = "GLYIM_TV_FIXTURE_LIMIT";

const DEFAULT_GENERATED_BODIES: u64 = 512;
const DEFAULT_FIXTURE_LIMIT: usize = 8;

#[derive(serde::Serialize)]
struct TranslationValidationEvidence<'a> {
    schema: &'a str,
    corpus: &'a str,
    bodies: u64,
    changed: u64,
    violations: u64,
    unknowns: u64,
    generated_bodies: u64,
    finished_at: String,
}

fn iso_date(days: i64) -> String {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn today_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    iso_date(secs.div_euclid(86_400))
}

fn emit_evidence(
    corpus: &str,
    bodies: u64,
    changed: u64,
    violations: u64,
    unknowns: u64,
    generated_bodies: u64,
) {
    let Ok(path) = std::env::var(EVIDENCE_ENV) else {
        return;
    };
    if path.trim().is_empty() {
        return;
    }
    let record = TranslationValidationEvidence {
        schema: "glyim.translation-validation-evidence/1",
        corpus,
        bodies,
        changed,
        violations,
        unknowns,
        generated_bodies,
        finished_at: today_iso(),
    };
    let mut line =
        serde_json::to_string(&record).expect("serialize translation-validation evidence");
    line.push('\n');
    if let Some(parent) = Path::new(&path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, line.as_bytes()));
    if let Err(err) = written {
        eprintln!("translation-validation[{corpus}]: cannot write evidence to {path}: {err}");
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => value.trim().parse().unwrap_or(default),
        _ => default,
    }
}

#[test]
fn generated_mir_optimizations_preserve_semantics() {
    let count = env_u64(GENERATED_BODIES_ENV, DEFAULT_GENERATED_BODIES);
    let mut ctx_mut = glyim_test::test_ty_ctx();
    let mut generator = MirBodyGen::new(0x5155_0003, &mut ctx_mut);
    let ctx = ctx_mut.freeze();
    let mut totals = TvTotals::default();
    for index in 0..count {
        let body = generator.next_body();
        let outcome = validate_optimization(&ctx, &body, 2);
        totals.record(&outcome, &format!("generated[{index}]"));
    }
    assert_eq!(
        totals.violations, 0,
        "translation-validation violations: {:?}",
        totals.samples
    );
    assert!(
        totals.changed > 0,
        "optimizer changed no generated body (vacuous)"
    );
    eprintln!(
        "translation-validation[generated-mir]: bodies={} changed={} violations={} unknowns={}",
        totals.bodies, totals.changed, totals.violations, totals.unknowns
    );
    emit_evidence(
        "generated-mir",
        totals.bodies,
        totals.changed,
        totals.violations,
        totals.unknowns,
        totals.bodies,
    );
}

fn fixture_files(corpus: &str) -> Vec<PathBuf> {
    let root = Path::new("tests").join(corpus);
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(&root)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "g"))
        .map(|entry| entry.into_path())
        .collect();
    files.sort();
    files.retain(|path| {
        let Ok(source) = std::fs::read_to_string(path) else {
            return false;
        };
        source.contains(&format!("mode: {corpus}"))
            && !source.contains("needs-llvm")
            && !source.contains("compile-flags: --with-stdlib")
            && !source.contains("//@ known-gap")
    });
    files
}

fn compile_to_mir(path: &Path, opt_level: u8) -> Result<MirCompilation, String> {
    let mut db = Database::new(CrateConfig {
        name: format!("glyim_tv_{opt_level}"),
        target_triple: format!(
            "{}-unknown-{}",
            std::env::consts::ARCH,
            std::env::consts::OS
        ),
        opt_level,
    });
    compile_file_to_mir(&mut db, path, opt_level).map_err(|diagnostics| {
        diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    })
}

#[test]
fn fixtures_optimizations_preserve_semantics() {
    let limit = env_u64(FIXTURE_LIMIT_ENV, DEFAULT_FIXTURE_LIMIT as u64) as usize;
    for corpus in ["run-pass", "run-fail"] {
        let files = fixture_files(corpus);
        let selected: Vec<PathBuf> = if limit == 0 {
            files
        } else {
            files.into_iter().take(limit).collect()
        };
        let mut compared = 0u64;
        let mut bodies = 0u64;
        let mut changed = 0u64;
        let mut unknown_fixtures = 0u64;
        let mut violations: Vec<String> = Vec::new();
        for path in selected {
            let out0 = match compile_to_mir(&path, 0) {
                Ok(compilation) => compilation,
                Err(diagnostics) => {
                    eprintln!(
                        "translation-validation[{corpus}]: {} skipped (no -O0 MIR: {diagnostics})",
                        path.display()
                    );
                    unknown_fixtures += 1;
                    continue;
                }
            };
            let out2 = match compile_to_mir(&path, 2) {
                Ok(compilation) => compilation,
                Err(diagnostics) => {
                    violations.push(format!(
                        "{}: compiles at -O0 but -O2 rejected it: {diagnostics}",
                        path.display()
                    ));
                    continue;
                }
            };
            let mut body_pairs = 0u64;
            for (owner, before) in &out0.bodies {
                if let Some(after) = out2.bodies.get(owner) {
                    body_pairs += 1;
                    if fingerprint(before) != fingerprint(after) {
                        changed += 1;
                    }
                }
            }
            let mut db0 = Database::new(CrateConfig {
                name: "glyim_tv_entry".to_string(),
                target_triple: format!(
                    "{}-unknown-{}",
                    std::env::consts::ARCH,
                    std::env::consts::OS
                ),
                opt_level: 0,
            });
            let entry0 = Pipeline::entry_main_local_id(&mut db0, &path);
            let mut db2 = Database::new(CrateConfig {
                name: "glyim_tv_entry".to_string(),
                target_triple: format!(
                    "{}-unknown-{}",
                    std::env::consts::ARCH,
                    std::env::consts::OS
                ),
                opt_level: 2,
            });
            let entry2 = Pipeline::entry_main_local_id(&mut db2, &path);
            let bodies0: Vec<Arc<glyim_mir::Body>> = out0.all_bodies.clone();
            let bodies2: Vec<Arc<glyim_mir::Body>> = out2.all_bodies.clone();
            let run0 = run_program(&bodies0, out0.ty_ctx.as_ref(), entry0);
            let run2 = run_program(&bodies2, out2.ty_ctx.as_ref(), entry2);
            if run0 != run2 {
                violations.push(format!(
                    "{}: observable outcome changed: {run0:?} -> {run2:?}",
                    path.display()
                ));
            }
            compared += 1;
            bodies += body_pairs;
        }
        eprintln!(
            "translation-validation[{corpus}]: programs={compared} bodies={bodies} changed={changed} violations={} unknown_programs={unknown_fixtures}",
            violations.len()
        );
        assert!(
            violations.is_empty(),
            "translation-validation violations over {corpus}:\n{}",
            violations.join("\n")
        );
        assert!(
            compared > 0,
            "no {corpus} fixture compared (fixtures missing?)"
        );
        assert!(changed > 0, "optimizer changed no {corpus} body (vacuous)");
        emit_evidence(
            corpus,
            bodies,
            changed,
            violations.len() as u64,
            unknown_fixtures,
            0,
        );
    }
}
