//! Incremental-compilation measurement harness (RG-05 / RG-14).
//!
//! Two subcommands, each printing one JSON object on stdout:
//!
//! * `soundness` — the seeded incremental ≡ clean oracle. Drives a random
//!   edit sequence through a persistent `Database` (carrying the query cache
//!   forward) and a fresh `Database`, compiling both to LLVM object bytes
//!   after every edit and comparing diagnostics and object bytes. Prints a
//!   `glyim.incremental-soundness/1` record.
//! * `check-latency` — measures body-only-edit check latency on a generated
//!   large crate through a warm `Database`, printing the p95/max check
//!   microseconds plus the crate's LOC count.
//!
//! The harness is deterministic for a given seed; the wall-clock latency
//! numbers are the only non-deterministic output.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use glyim_codegen_llvm::LlvmBackend;
use glyim_db::{CrateConfig, Database};
use glyim_diag::GlyimDiagnostic;
use glyim_pipeline::{Pipeline, compile_stats};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

const N_ITEMS: usize = 8;

struct Model {
    consts: Vec<u32>,
    ops: Vec<char>,
    names: Vec<String>,
    leading_blanks: usize,
    broken: Option<usize>,
}

impl Model {
    fn new() -> Self {
        Self {
            consts: (0..N_ITEMS as u32).collect(),
            ops: vec!['+'; N_ITEMS],
            names: (0..N_ITEMS).map(|i| format!("f{i}")).collect(),
            leading_blanks: 0,
            broken: None,
        }
    }

    fn render(&self) -> String {
        let mut s = "\n".repeat(self.leading_blanks);
        for i in 0..N_ITEMS {
            if self.broken == Some(i) {
                let _ = std::fmt::Write::write_fmt(
                    &mut s,
                    format_args!("fn {}(x: i32) -> i32 {{ true }}\n", self.names[i]),
                );
            } else {
                let _ = std::fmt::Write::write_fmt(
                    &mut s,
                    format_args!(
                        "fn {}(x: i32) -> i32 {{ x {} {} }}\n",
                        self.names[i], self.ops[i], self.consts[i]
                    ),
                );
            }
        }
        s.push_str("fn main() -> i32 {\n    let mut t: i32 = 0;\n");
        for (i, name) in self.names.iter().enumerate() {
            let _ = std::fmt::Write::write_fmt(&mut s, format_args!("    t = t + {name}({i});\n"));
        }
        s.push_str("    t\n}\n");
        s
    }

    fn apply_edit(&mut self, rng: &mut StdRng, step: usize) {
        let idx = rng.random_range(0..N_ITEMS);
        match rng.random_range(0..5u32) {
            0 => {
                self.broken = None;
                self.consts[idx] = rng.random_range(0..100_000);
            }
            1 => {
                self.broken = None;
                self.ops[idx] = if self.ops[idx] == '+' { '-' } else { '+' };
            }
            2 => {
                self.leading_blanks = rng.random_range(0..4);
                self.broken = None;
            }
            3 => {
                self.broken = if self.broken.is_some() {
                    None
                } else {
                    Some(idx)
                };
            }
            _ => {
                self.broken = None;
                self.names[idx] = format!("f{idx}_{step}");
            }
        }
    }
}

fn config() -> CrateConfig {
    CrateConfig {
        name: "incremental-oracle".to_string(),
        target_triple: "x86_64-unknown-linux-gnu".to_string(),
        opt_level: 0,
    }
}

fn set_source(db: &Database, path: &Path, src: &str) {
    let content: Arc<str> = Arc::from(src);
    match db.vfs().file_id(path) {
        Some(id) => {
            let _ = db.vfs().set_file_content(id, content);
        }
        None => {
            let _ = db.vfs().add_file_content(path, content);
        }
    }
}

fn diagnostics(items: &[GlyimDiagnostic]) -> Vec<String> {
    items.iter().map(|d| format!("{d:?}")).collect()
}

struct Outcome {
    diagnostics: Vec<String>,
    object: Option<Vec<u8>>,
}

fn compile_object(db: &mut Database, path: &Path, out: &Path) -> Outcome {
    let backend = LlvmBackend::with_db(db);
    match Pipeline::compile_file_with_artifacts(db, path, &backend, out, None, None, 0, None) {
        Ok(artifacts) => Outcome {
            diagnostics: diagnostics(&artifacts.warnings),
            object: std::fs::read(out).ok(),
        },
        Err(errors) => Outcome {
            diagnostics: diagnostics(&errors),
            object: None,
        },
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn number_arg(args: &[String], name: &str, default: u64) -> u64 {
    flag(args, name)
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn soundness(args: &[String]) {
    let sequences = number_arg(args, "--sequences", 10_000);
    let edits_per_sequence = number_arg(args, "--edits-per-sequence", 1).max(1);
    let seed = number_arg(args, "--seed", 0x1106_0800);
    let date = flag(args, "--date").unwrap_or_else(|| "2026-12-26".to_string());

    let model_path = Path::new("incremental-oracle.g");
    let tmp = std::env::temp_dir().join(format!("glyim-incr-oracle-{}", std::process::id()));
    let inc_out: PathBuf = tmp.with_extension("inc.o");
    let clean_out: PathBuf = tmp.with_extension("clean.o");

    let mut rng = StdRng::seed_from_u64(seed);
    let mut model = Model::new();
    let mut incremental = Database::new(config());
    let mut edits = 0u64;
    let mut object_comparisons = 0u64;
    let mut diagnostic_mismatches = 0u64;
    let mut object_mismatches = 0u64;

    for sequence in 0..sequences {
        for _ in 0..edits_per_sequence {
            model.apply_edit(&mut rng, sequence as usize);
            let src = model.render();
            set_source(&incremental, model_path, &src);
            let inc = compile_object(&mut incremental, model_path, &inc_out);

            let mut clean_db = Database::new(config());
            set_source(&clean_db, model_path, &src);
            let clean = compile_object(&mut clean_db, model_path, &clean_out);

            edits += 1;
            if inc.diagnostics != clean.diagnostics {
                diagnostic_mismatches += 1;
            }
            match (&inc.object, &clean.object) {
                (Some(a), Some(b)) => {
                    object_comparisons += 1;
                    if a != b {
                        object_mismatches += 1;
                    }
                }
                (None, None) => {}
                _ => {
                    object_comparisons += 1;
                    object_mismatches += 1;
                }
            }
            if diagnostic_mismatches + object_mismatches > 10 {
                break;
            }
        }
        if diagnostic_mismatches + object_mismatches > 10 {
            break;
        }
    }

    let record = serde_json::json!({
        "schema": "glyim.incremental-soundness/1",
        "sequences": sequences,
        "edits": edits,
        "object_comparisons": object_comparisons,
        "diagnostic_mismatches": diagnostic_mismatches,
        "object_mismatches": object_mismatches,
        "seed": seed,
        "finished_at": date,
    });
    println!("{record}");
}

fn percentile(samples: &[u64], pct: f64) -> u64 {
    if samples.is_empty() {
        return 0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let rank = ((pct / 100.0) * sorted.len() as f64).ceil() as usize;
    let idx = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

fn check_latency(args: &[String]) {
    let source_path = flag(args, "--source").unwrap_or_else(|| "incremental-50k.g".to_string());
    let edits = number_arg(args, "--edits", 5);
    let path = Path::new(&source_path);
    let base = std::fs::read_to_string(path).unwrap_or_else(|err| {
        eprintln!("cannot read {}: {err}", path.display());
        std::process::exit(2);
    });
    let loc = base.lines().count() as u64;
    if !base.contains("acc = acc + 0;") {
        eprintln!(
            "{}: synthetic crate must contain the `acc = acc + 0;` edit marker",
            path.display()
        );
        std::process::exit(2);
    }

    let mut db = Database::new(config());
    set_source(&db, path, &base);
    if let Err(err) = compile_stats(&mut db, path, None, 0) {
        eprintln!("warm-up compile failed with {} diagnostics", err.len());
        std::process::exit(1);
    }

    let mut samples = Vec::with_capacity(edits as usize);
    for edit in 0..edits {
        let value = 1 + (7u32.pow(edit as u32) % 100_000);
        let src = base.replacen("acc = acc + 0;", &format!("acc = acc + {value};"), 1);
        set_source(&db, path, &src);
        let start = Instant::now();
        if let Err(err) = compile_stats(&mut db, path, None, 0) {
            eprintln!("edit {edit}: compile failed with {} diagnostics", err.len());
            std::process::exit(1);
        }
        samples.push(start.elapsed().as_micros() as u64);
    }

    let p95 = percentile(&samples, 95.0);
    let max = samples.iter().copied().max().unwrap_or(0);
    let record = serde_json::json!({
        "schema": "glyim.incremental-latency-check/1",
        "crate_loc": loc,
        "edits": edits,
        "check_us_p95": p95,
        "check_us_max": max,
    });
    println!("{record}");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("soundness") => soundness(&args[1..]),
        Some("check-latency") => check_latency(&args[1..]),
        _ => {
            eprintln!(
                "usage: incremental_oracle <soundness|check-latency> [--sequences N] \
                 [--edits-per-sequence N] [--seed N] [--date YYYY-MM-DD] \
                 [--source PATH] [--edits N]"
            );
            std::process::exit(2);
        }
    }
}
