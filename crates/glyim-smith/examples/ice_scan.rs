//! RG-01 ICE scanner: compile every fuzz-corpus file and a deterministic
//! smith batch through the shared front half, counting internal compiler
//! errors (panics or `internal compiler error` diagnostics).
//!
//! Run with:
//!
//! ```text
//! cargo run -q -p glyim-smith --example ice_scan -- [corpus-root] [--seeds N]
//! ```
//!
//! Prints one JSON summary line (`corpus_files`, `generated_programs`,
//! `ices`) on stdout and one `ICE: <label>: <detail>` line per error on
//! stderr. `scripts/ice-scan.py` turns that summary into a
//! `glyim.ice-scan/1` evidence record.

use glyim_db::{CrateConfig, Database};
use glyim_smith::{GeneratorProfile, MAX_SIZE, generate};
use std::collections::BTreeSet;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

fn collect_files(dir: &Path, out: &mut BTreeSet<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out);
        } else {
            out.insert(path);
        }
    }
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// Compiles one source file; `Some(detail)` means an ICE was observed.
fn scan_one(path: &Path) -> Option<String> {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let config = CrateConfig {
            name: "ice_scan".to_string(),
            target_triple: "x86_64-unknown-linux-gnu".to_string(),
            opt_level: 0,
        };
        let mut db = Database::new(config);
        glyim_pipeline::compile_file_to_mir(&mut db, path, 0)
    }));
    match outcome {
        Err(payload) => Some(format!("panic: {}", panic_message(payload))),
        Ok(Ok(_)) => None,
        Ok(Err(diagnostics)) => diagnostics
            .iter()
            .map(|diagnostic| format!("{diagnostic}"))
            .find(|text| {
                text.to_ascii_lowercase()
                    .contains("internal compiler error")
            })
            .map(|text| format!("ICE diagnostic: {text}")),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut corpus_root = PathBuf::from("fuzz/corpus");
    let mut seeds: u64 = 16;
    while let Some(arg) = args.next() {
        if arg == "--seeds" {
            seeds = args
                .next()
                .ok_or("--seeds needs a number")?
                .parse()
                .map_err(|err| format!("invalid --seeds: {err}"))?;
        } else {
            corpus_root = PathBuf::from(arg);
        }
    }

    std::panic::set_hook(Box::new(|_| {}));

    let mut files = BTreeSet::new();
    collect_files(&corpus_root, &mut files);
    let mut corpus_files = 0u32;
    let mut generated_programs = 0u32;
    let mut ices = 0u32;

    for path in &files {
        corpus_files += 1;
        if let Some(detail) = scan_one(path) {
            ices += 1;
            eprintln!("ICE: {}: {detail}", path.display());
        }
    }

    let scratch = std::env::temp_dir().join(format!("glyim-ice-scan-{}", std::process::id()));
    fs::create_dir_all(&scratch)?;
    let scratch_file = scratch.join("program.g");
    let sizes = [1usize, 8, MAX_SIZE];
    for profile in GeneratorProfile::ALL {
        for seed in 0..seeds {
            for size in sizes {
                let program = generate(*profile, seed, size)
                    .map_err(|err| format!("smith generate failed: {err:?}"))?;
                fs::write(&scratch_file, &program.source)?;
                generated_programs += 1;
                if let Some(detail) = scan_one(&scratch_file) {
                    ices += 1;
                    eprintln!(
                        "ICE: smith:{}:seed={seed}:size={size}: {detail}",
                        profile.as_str()
                    );
                }
            }
        }
    }
    let _ = fs::remove_dir_all(&scratch);

    println!(
        "{{\"corpus_files\":{corpus_files},\"generated_programs\":{generated_programs},\"ices\":{ices}}}"
    );
    Ok(())
}
