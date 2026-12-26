//! `glyim-generated-differential` — the M4.4 generated-program differential
//! driver (plan §6 M4.4; the RG-02 generated-program axis).
//!
//! Generates programs with `glyim-smith`, compiles each one through the real
//! `LlvmBackend` at the requested optimization levels, runs BOTH the native
//! binary and the MIR interpreter, and compares observable behaviour (exit
//! code + stdout). Every generated program also carries its recorded exit
//! checksum (`SmithProgram::expected_exit`), which is asserted against the
//! interpreter outcome — a generated program always asserts (§3.11).
//!
//! Usage:
//!
//! ```text
//! glyim-generated-differential [--programs N] [--seed-start S]
//!     [--sizes 1,6,24,48] [--opt-levels 0,2] [--evidence PATH]
//!     [--jobs N] [--max-size 96]
//! ```
//!
//! * `--programs` — generated programs per opt level (default `100`).
//! * `--seed-start` — first seed; program `i` uses seed `seed_start + i`
//!   (default `0`).
//! * `--opt-levels` — comma-separated LLVM opt levels (default `0,2`, the
//!   RG-02 criterion's `LLVM-O0` and `LLVM-O2`).
//! * `--evidence` — append one `glyim.differential-evidence/1` record per
//!   opt-level slice to this JSONL file (default: `GLYIM_DIFFERENTIAL_EVIDENCE`
//!   if set; unset means print only, no evidence written).
//! * `--jobs` — rayon worker threads (default: the host's core count).
//!
//! The driver is deterministic in `(profile, seed, size)`: program `i` is
//! `profile = GeneratorProfile::ALL[i % 5]`, `seed = seed_start + i`,
//! `size = sizes[i % sizes.len()]`. Disagreements are bucketed by signature
//! (crash/mismatch class) so a big run reports a compact inventory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glyim_smith::{GeneratorProfile, MAX_SIZE, SmithProgram, generate, masked_exit};
use glyim_test::harness::compiler::{PipelineCompiler, TestCompiler};
use glyim_test::harness::interpreter_runner::InterpRunner;
use glyim_test::harness::runner::ProgramRunner;
use glyim_test::mock::MockCodegen;
use rayon::prelude::*;

/// Wall-clock budget for one interpreter or native execution.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Differential evidence schema tag (mirrors `glyim.differential-evidence/1`).
const EVIDENCE_SCHEMA: &str = "glyim.differential-evidence/1";

/// Environment variable naming the differential evidence output path.
const EVIDENCE_ENV: &str = "GLYIM_DIFFERENTIAL_EVIDENCE";

/// The corpus tag a generated run records under: generated programs are
/// compile-and-run-success programs, i.e. the `run-pass` slice.
const GENERATED_CORPUS: &str = "run-pass";

#[derive(serde::Serialize)]
struct DifferentialEvidence<'a> {
    schema: &'a str,
    corpus: &'a str,
    opt_level: u8,
    compared: u32,
    disagreements: u32,
    interp_only: u32,
    skipped: u32,
    generated_programs: u64,
    finished_at: String,
}

/// Civil date for `days` since 1970-01-01 (Howard Hinnant's algorithm) as
/// `YYYY-MM-DD`; keeps the driver date conversion dependency-free.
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

/// One program's differential outcome.
struct Outcome {
    /// Both sides ran and were compared.
    compared: bool,
    /// No native executable was produced (no LLVM side to compare against).
    interp_only: bool,
    /// `(signature, detail)` pairs: the bucketed class and the full report.
    disagreements: Vec<(String, String)>,
}

impl Outcome {
    fn new() -> Self {
        Self {
            compared: false,
            interp_only: false,
            disagreements: Vec::new(),
        }
    }

    fn disagree(&mut self, signature: impl Into<String>, detail: impl Into<String>) {
        self.disagreements.push((signature.into(), detail.into()));
    }
}

/// Panic payload as a printable string.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&'static str>()
                .map(|s| (*s).to_string())
        })
        .unwrap_or_else(|| "<non-string panic payload>".to_string())
}

/// Compares one generated program across the interpreter and the native
/// LLVM backend at `opt_level`.
fn compare_program(
    program: &SmithProgram,
    label: &str,
    opt_level: u8,
    compiler: &PipelineCompiler,
    source_path: &Path,
) -> Outcome {
    let mut outcome = Outcome::new();

    if let Err(err) = std::fs::write(source_path, &program.source) {
        outcome.disagree(
            "write-error",
            format!("{label}: cannot stage source: {err}"),
        );
        return outcome;
    }

    let flags = vec![format!("--opt-level={opt_level}")];
    let file_id = glyim_span::FileId::from_usize(0);
    let compile_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        compiler.compile(&program.source, source_path, file_id, &flags)
    }));
    let out = match compile_result {
        Ok(out) => out,
        Err(payload) => {
            let msg = panic_message(payload.as_ref());
            outcome.disagree(
                "llvm-compile-panic",
                format!(
                    "{label}: LLVM backend panicked at -O{opt_level}: {}",
                    msg.lines().next().unwrap_or("")
                ),
            );
            return outcome;
        }
    };

    let errs: Vec<String> = out
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| d.message.clone())
        .collect();
    if !errs.is_empty() {
        outcome.disagree(
            "compile-error",
            format!("{label}: compile errors at -O{opt_level}: {errs:?}"),
        );
        return outcome;
    }

    let Some(ty_ctx) = out.ty_ctx.clone() else {
        outcome.disagree("no-ty-ctx", format!("{label}: no ty_ctx produced"));
        return outcome;
    };

    let interp = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        InterpRunner::new(out.mir_bodies.clone(), ty_ctx, out.entry_main).run(TIMEOUT)
    })) {
        Ok(r) => r,
        Err(payload) => {
            let msg = panic_message(payload.as_ref());
            outcome.disagree(
                "interp-panic",
                format!(
                    "{label}: interpreter panicked: {}",
                    msg.lines().next().unwrap_or("")
                ),
            );
            return outcome;
        }
    };

    let Some(exe) = out.executable_path.as_deref() else {
        outcome.interp_only = true;
        return outcome;
    };

    let native = ProgramRunner::new(exe).run(TIMEOUT);

    if native.timed_out || interp.timed_out {
        outcome.disagree(
            "timeout",
            format!(
                "{label}: timeout at -O{opt_level} (interp={}, llvm={})",
                interp.timed_out, native.timed_out
            ),
        );
        return outcome;
    }

    outcome.compared = true;

    // The generated program carries its own oracle: the interpreter's exit
    // must equal the checksum smith simulated while emitting.
    let expected = masked_exit(program.expected_exit);
    if interp.exit_code != Some(expected) {
        outcome.disagree(
            "checksum-mismatch",
            format!(
                "{label}: checksum mismatch at -O{opt_level} (expected {expected}, interp={:?})",
                interp.exit_code
            ),
        );
    }
    if native.exit_code != interp.exit_code {
        outcome.disagree(
            "exit-mismatch",
            format!(
                "{label}: exit mismatch at -O{opt_level} (interp={:?}, llvm={:?})",
                interp.exit_code, native.exit_code
            ),
        );
    }
    if native.stdout != interp.stdout {
        outcome.disagree(
            "stdout-mismatch",
            format!(
                "{label}: stdout mismatch at -O{opt_level}\n    interp: {:?}\n    llvm:   {:?}",
                interp.stdout, native.stdout
            ),
        );
    }
    outcome
}

/// Appends one differential-evidence record for a generated-program slice.
fn emit_evidence(
    path: Option<&Path>,
    opt_level: u8,
    compared: usize,
    disagreements: usize,
    interp_only: usize,
) {
    let Some(path) = path else {
        return;
    };
    let record = DifferentialEvidence {
        schema: EVIDENCE_SCHEMA,
        corpus: GENERATED_CORPUS,
        opt_level,
        compared: u32::try_from(compared).unwrap_or(u32::MAX),
        disagreements: u32::try_from(disagreements).unwrap_or(u32::MAX),
        interp_only: u32::try_from(interp_only).unwrap_or(u32::MAX),
        skipped: 0,
        generated_programs: compared as u64,
        finished_at: today_iso(),
    };
    let Ok(mut line) = serde_json::to_string(&record) else {
        eprintln!("generated-differential: cannot serialize evidence record");
        return;
    };
    line.push('\n');
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, line.as_bytes()));
    if let Err(err) = written {
        eprintln!(
            "generated-differential: cannot write evidence to {}: {err}",
            path.display()
        );
    }
}

fn parse_u64(flag: &str, value: Option<String>) -> u64 {
    match value {
        Some(v) => match v.parse() {
            Ok(n) => n,
            Err(_) => {
                eprintln!("{flag} expects a non-negative integer, got {v:?}");
                std::process::exit(2);
            }
        },
        None => {
            eprintln!("{flag} requires a value");
            std::process::exit(2);
        }
    }
}

fn parse_list<T: std::str::FromStr>(flag: &str, value: Option<String>) -> Vec<T> {
    let Some(value) = value else {
        eprintln!("{flag} requires a value");
        std::process::exit(2);
    };
    let parsed: Vec<T> = value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| match part.parse() {
            Ok(v) => v,
            Err(_) => {
                eprintln!("{flag} has an invalid element: {part:?}");
                std::process::exit(2);
            }
        })
        .collect();
    if parsed.is_empty() {
        eprintln!("{flag} must name at least one value");
        std::process::exit(2);
    }
    parsed
}

fn usage() -> String {
    "usage: glyim-generated-differential [--programs N] [--seed-start S] \
     [--sizes 1,6,24,48] [--opt-levels 0,2] [--evidence PATH] [--jobs N]"
        .to_string()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut programs: u64 = 100;
    let mut seed_start: u64 = 0;
    let mut sizes: Vec<usize> = vec![1, 6, 24, 48];
    let mut opt_levels: Vec<u8> = vec![0, 2];
    let mut evidence: Option<PathBuf> = std::env::var(EVIDENCE_ENV).ok().map(PathBuf::from);
    let mut jobs: Option<usize> = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--programs" => programs = parse_u64("--programs", args.next()),
            "--seed-start" => seed_start = parse_u64("--seed-start", args.next()),
            "--sizes" => sizes = parse_list("--sizes", args.next()),
            "--opt-levels" => opt_levels = parse_list("--opt-levels", args.next()),
            "--evidence" => match args.next() {
                Some(p) => evidence = Some(PathBuf::from(p)),
                None => {
                    eprintln!("--evidence requires a path");
                    std::process::exit(2);
                }
            },
            "--jobs" => {
                let n = parse_u64("--jobs", args.next());
                jobs = Some(usize::try_from(n).unwrap_or(1));
            }
            "--help" | "-h" => {
                println!("{}", usage());
                return Ok(());
            }
            other => {
                eprintln!("unknown argument: {other}\n{}", usage());
                std::process::exit(2);
            }
        }
    }

    if let Some(max) = sizes.iter().max() {
        if *max > MAX_SIZE || *max == 0 {
            eprintln!("--sizes must lie within 1..={MAX_SIZE}");
            std::process::exit(2);
        }
    }
    if let Some(n) = jobs {
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build_global();
    }

    let workdir = tempfile::tempdir()?;
    let compiler = PipelineCompiler::new(Arc::new(MockCodegen::new())).with_real_llvm();

    for opt_level in opt_levels {
        let started = Instant::now();
        let outcomes: Result<Vec<Outcome>, String> = (0..programs)
            .into_par_iter()
            .map(|i| {
                let profile = GeneratorProfile::ALL[(i % 5) as usize];
                let size = sizes[(i as usize) % sizes.len()];
                let seed = seed_start + i;
                let program = generate(profile, seed, size).map_err(|err| {
                    format!(
                        "generate {} seed={seed} size={size}: {err}",
                        profile.as_str()
                    )
                })?;
                let label = format!("{} seed={seed} size={size}", profile.as_str());
                let source_path = workdir.path().join(format!("gen_{opt_level}_{i}.g"));
                Ok(compare_program(
                    &program,
                    &label,
                    opt_level,
                    &compiler,
                    &source_path,
                ))
            })
            .collect();
        let outcomes = outcomes?;

        let mut compared = 0usize;
        let mut interp_only = 0usize;
        let mut disagreements: Vec<String> = Vec::new();
        let mut buckets: BTreeMap<String, usize> = BTreeMap::new();
        for outcome in outcomes {
            if outcome.compared {
                compared += 1;
            }
            if outcome.interp_only {
                interp_only += 1;
            }
            for (signature, detail) in outcome.disagreements {
                *buckets.entry(signature).or_insert(0) += 1;
                disagreements.push(detail);
            }
        }

        let elapsed = started.elapsed();
        let rate = if elapsed.as_secs_f64() > 0.0 {
            compared as f64 / elapsed.as_secs_f64()
        } else {
            0.0
        };
        let eta_hours = if rate > 0.0 {
            1_000_000.0 / rate / 3600.0
        } else {
            f64::INFINITY
        };
        eprintln!(
            "generated-differential[-O{opt_level}]: programs={programs} compared={compared} \
             disagreements={} interp_only={interp_only} elapsed={:.1}s rate={rate:.1}/s \
             1M_eta={eta_hours:.1}h",
            disagreements.len(),
            elapsed.as_secs_f64()
        );
        for (signature, count) in &buckets {
            eprintln!("  bucket[{signature}] x{count}");
        }
        for d in &disagreements {
            eprintln!("  disagreement: {d}");
        }
        emit_evidence(
            evidence.as_deref(),
            opt_level,
            compared,
            disagreements.len(),
            interp_only,
        );
    }
    Ok(())
}
