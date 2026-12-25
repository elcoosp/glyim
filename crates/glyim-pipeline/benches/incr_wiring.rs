//! M6 wiring bench: body-only-edit check latency, incremental vs clean.
//!
//! The M6.0 spike measured the query-cache seams in isolation; this bench
//! measures what the *wired* pipeline does. It generates a deterministic
//! `N_FUNCS`-function crate, then for each of `N_EDITS` body-only edits (one
//! arithmetic constant in `f0`, digit width varying so later items' byte
//! offsets move) runs `compile_stats` on:
//!
//! * a persistent `Database` — the incremental path: `def_map`,
//!   `thir_body`, and the per-body `mir_check` query reuse everything except
//!   the edited body;
//! * a fresh `Database` — the clean path: every phase recomputes.
//!
//! It prints total check latency, the phase breakdown, and the `mir_check`
//! hit/miss counts, so the incremental win (and what remains — typeck, hir,
//! and mono are not yet query-memoized) is visible instead of asserted.
//!
//! Run with:
//!
//! ```text
//! cargo bench -p glyim-pipeline --no-default-features --bench incr_wiring
//! ```
//!
//! Dependency-free (`harness = false`), mirroring the other pipeline benches.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use glyim_db::{CrateConfig, Database, QueryKind, RebuildOutcome};
use glyim_pipeline::{Phase, compile_stats};

/// Functions in the generated crate.
const N_FUNCS: usize = 96;
/// Body-only edits measured.
const N_EDITS: usize = 10;

/// A deterministic medium crate: `N_FUNCS` functions with a mutable
/// accumulator and a branch, plus a `main` calling each once.
fn medium_crate() -> String {
    let mut src = String::new();
    for i in 0..N_FUNCS {
        let _ = std::fmt::Write::write_fmt(
            &mut src,
            format_args!(
                "fn f{i}(a: i32, b: i32) -> i32 {{\n\
                 \x20   let mut acc: i32 = a + b;\n\
                 \x20   acc = acc + {};\n\
                 \x20   acc = acc * 3 - 2;\n\
                 \x20   if acc < 0 {{ acc = 0 - acc; }}\n\
                 \x20   acc\n\
                 }}\n",
                i % 17
            ),
        );
    }
    src.push_str("fn main() -> i32 {\n    let mut t: i32 = 0;\n");
    for i in 0..N_FUNCS {
        let _ = std::fmt::Write::write_fmt(
            &mut src,
            format_args!("    t = t + f{i}({}, {});\n", i % 5, i % 7),
        );
    }
    src.push_str("    t\n}\n");
    src
}

/// `f0` with its constant replaced by `value` (body-only edit; the digit
/// width varies with `value`, shifting every later item's byte offsets).
fn edited(source: &str, value: u32) -> String {
    source.replacen("acc = acc + 0;", &format!("acc = acc + {value};"), 1)
}

fn config() -> CrateConfig {
    CrateConfig {
        name: "medium".to_string(),
        target_triple: "x86_64-unknown-linux-gnu".to_string(),
        opt_level: 0,
    }
}

fn config_str() -> &'static str {
    "x86_64-unknown-linux-gnu"
}

fn set_source(db: &Database, src: &str) -> Result<(), Box<dyn std::error::Error>> {
    let path = Path::new("medium-incremental.g");
    let content: Arc<str> = Arc::from(src);
    match db.vfs().file_id(path) {
        Some(id) => db.vfs().set_file_content(id, content)?,
        None => {
            let _ = db.vfs().add_file_content(path, content)?;
        }
    }
    Ok(())
}

fn check(
    db: &mut Database,
    src: &str,
) -> Result<glyim_pipeline::StatsReport, Box<dyn std::error::Error>> {
    let path = Path::new("medium-incremental.g");
    set_source(db, src)?;
    compile_stats(db, path, None, 0)
        .map_err(|diags| format!("medium crate compile failed: {} diagnostics", diags.len()).into())
}

fn mean_us(samples: &[u64]) -> f64 {
    samples.iter().sum::<u64>() as f64 / samples.len().max(1) as f64
}

fn min_us(samples: &[u64]) -> u64 {
    samples.iter().copied().min().unwrap_or(0)
}

/// Phases the query cache can now skip for unchanged bodies.
const MEMOIZED: [Phase; 4] = [Phase::DefMap, Phase::Lower, Phase::Borrowck, Phase::Opt];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let base = medium_crate();
    let lines = base.lines().count();
    println!("== M6 wiring: body-only-edit check latency ({N_FUNCS} funcs, {lines} LOC) ==");
    println!();

    // ---- Interleaved: clean (fresh Database) vs incremental (reused) ----
    // Interleaving the two paths per edit matters: this is a shared build
    // host, and running all clean samples before all incremental samples would
    // make any drift in background load look like a cache regression.
    const ALL_PHASES: [Phase; 10] = [
        Phase::Load,
        Phase::Parse,
        Phase::Expand,
        Phase::DefMap,
        Phase::Hir,
        Phase::Typeck,
        Phase::Lower,
        Phase::Borrowck,
        Phase::Opt,
        Phase::Mono,
    ];
    let mut clean_phase = [0u64; 10];
    let mut incr_phase = [0u64; 10];
    let mut clean_totals = Vec::with_capacity(N_EDITS);
    let mut clean_memoized = Vec::with_capacity(N_EDITS);
    let mut clean_front = Vec::with_capacity(N_EDITS);
    let mut incr_totals = Vec::with_capacity(N_EDITS);
    let mut incr_memoized = Vec::with_capacity(N_EDITS);
    let mut incr_front = Vec::with_capacity(N_EDITS);
    let mut hits_total = 0usize;
    let mut misses_total = 0usize;

    // Fill the incremental database's cache before measuring edits.
    let mut incr = Database::new(config());
    check(&mut incr, &base)?;

    for e in 0..N_EDITS {
        let src = edited(&base, 1 + (7u32.pow(e as u32) % 100_000));

        // Clean sample.
        let mut fresh = Database::new(config());
        let start = Instant::now();
        let report = check(&mut fresh, &src)?;
        clean_totals.push(start.elapsed().as_micros() as u64);
        clean_memoized.push(
            MEMOIZED
                .iter()
                .map(|p| report.profile.micros(*p))
                .sum::<u64>(),
        );
        clean_front.push(
            [
                Phase::Parse,
                Phase::Expand,
                Phase::DefMap,
                Phase::Hir,
                Phase::Typeck,
                Phase::Lower,
                Phase::Borrowck,
                Phase::Opt,
            ]
            .iter()
            .map(|p| report.profile.micros(*p))
            .sum::<u64>(),
        );
        for (i, p) in ALL_PHASES.iter().enumerate() {
            clean_phase[i] += report.profile.micros(*p);
        }

        // Incremental sample.
        incr.clear_rebuild_trace();
        let start = Instant::now();
        let report = check(&mut incr, &src)?;
        incr_totals.push(start.elapsed().as_micros() as u64);
        incr_memoized.push(
            MEMOIZED
                .iter()
                .map(|p| report.profile.micros(*p))
                .sum::<u64>(),
        );
        incr_front.push(
            [
                Phase::Parse,
                Phase::Expand,
                Phase::DefMap,
                Phase::Hir,
                Phase::Typeck,
                Phase::Lower,
                Phase::Borrowck,
                Phase::Opt,
            ]
            .iter()
            .map(|p| report.profile.micros(*p))
            .sum::<u64>(),
        );
        for (i, p) in ALL_PHASES.iter().enumerate() {
            incr_phase[i] += report.profile.micros(*p);
        }
        for ev in incr.rebuild_trace_snapshot() {
            if ev.kind == QueryKind::MirCheck {
                match ev.outcome {
                    RebuildOutcome::Hit => hits_total += 1,
                    RebuildOutcome::Miss => misses_total += 1,
                    RebuildOutcome::Backdated => {}
                }
            }
        }
    }

    let clean_total_mean = mean_us(&clean_totals);
    let incr_total_mean = mean_us(&incr_totals);
    let clean_total_min = min_us(&clean_totals);
    let incr_total_min = min_us(&incr_totals);
    let clean_front_mean = mean_us(&clean_front);
    let incr_front_mean = mean_us(&incr_front);
    let clean_memo_mean = mean_us(&clean_memoized);
    let incr_memo_mean = mean_us(&incr_memoized);
    println!("Body-only edit → check (compile_stats), {N_EDITS} edits");
    println!(
        "  clean (fresh DB) mean / min:         {clean_total_mean:10.1} / {clean_total_min} µs"
    );
    println!("  incremental (reused DB) mean / min:  {incr_total_mean:10.1} / {incr_total_min} µs");
    println!(
        "  total check speedup:                 {:10.2}×",
        clean_total_mean / incr_total_mean.max(1.0)
    );
    println!();
    println!("Front half excluding mono (load → opt)");
    println!("  clean mean:                          {clean_front_mean:10.1} µs");
    println!("  incremental mean:                    {incr_front_mean:10.1} µs");
    println!(
        "  front-half speedup:                  {:10.2}×",
        clean_front_mean / incr_front_mean.max(1.0)
    );
    println!();
    println!("Query-memoized phases (defmap + lower + borrowck + opt)");
    println!("  clean mean:                          {clean_memo_mean:10.1} µs");
    println!("  incremental mean:                    {incr_memo_mean:10.1} µs");
    println!(
        "  memoized-phase reduction:            {:10.2}×",
        clean_memo_mean / incr_memo_mean.max(1.0)
    );
    println!();
    println!("Per-phase mean over {N_EDITS} edits (µs)");
    for (i, p) in ALL_PHASES.iter().enumerate() {
        println!(
            "  {:<9} clean {:>10}   incremental {:>10}",
            p.as_str(),
            clean_phase[i] / N_EDITS as u64,
            incr_phase[i] / N_EDITS as u64
        );
    }
    println!();
    println!(
        "mir_check query outcomes over {N_EDITS} body-only edits ({} bodies/edit)",
        N_FUNCS + 1
    );
    println!(
        "  hits: {hits_total}   misses: {misses_total}  (misses ≈ {N_EDITS} edited body + main warmups)"
    );
    println!("  config: {} opt={}", config_str(), config().opt_level);
    println!();
    println!(
        "Result: unchanged bodies skip lower+borrowck+opt; typeck, hir, and mono still recompute \
         per crate (M6.4/M6.6 follow-up)."
    );
    Ok(())
}
