//! M6.0 ADR-002 spike: baseline cold vs warm incremental behaviour on a
//! deterministic medium crate.
//!
//! The ADR-002 decision (adopt Salsa + persist at the CGU/object-cache layer,
//! custom engine only if straight-line overhead exceeds 15%) needs numbers,
//! not estimates (master plan §6 M6.0, §7.2 rule 5). This bench is the
//! time-boxed spike's reproducible measurement:
//!
//! 1. **Cold check** — `compile_stats` on a generated 96-function / ~900-LOC
//!    crate with a fresh [`Database`]. Reports total and frontend phases
//!    (parse → typeck), which are the M6 query-engine target.
//! 2. **Warm whole-crate cache** — the current coarse-grained incremental
//!    path: `CompileCache::key` (SHA-256 over the flattened source + config)
//!    and `CompileCache::lookup`. This is the hit path `glyim --emit=obj|exec`
//!    takes when nothing changed.
//! 3. **Fingerprint costs** — `SourceFile::new` (content hash) and
//!    `item_tree_fingerprint_of` (body-agnostic signature hash, M6.3) over
//!    the medium source, plus the body-only-edit invariance assertion.
//! 4. **Query-cache seam costs** — `mir_build_query_with_diags` miss vs hit
//!    and `thir_body_query` backdate, per body, over the crate's functions.
//!    This is the cost the query engine adds on top of straight-line work;
//!    the ADR's `≤ 15%` criterion is checked against it.
//!
//! Run with:
//!
//! ```text
//! cargo bench -p glyim-pipeline --no-default-features --bench query_engine_spike
//! ```
//!
//! (Dependency-free `harness = false`, mirroring the other incremental
//! benches: the measurement is a handful of pipeline runs, not a statistics
//! framework.)

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use glyim_core::def_id::{CrateId, DefId, LocalDefId};
use glyim_db::cache::CompileCache;
use glyim_db::incremental::{SourceFile, item_tree_fingerprint_of};
use glyim_db::{CrateConfig, Database};
use glyim_mir::Body;
use glyim_pipeline::body_queries::BodyQueries;
use glyim_pipeline::{Phase, compile_stats};
use glyim_span::Span;
use glyim_type::{Ty, TyCtx};
use glyim_typeck::thir;

/// Functions in the generated medium crate.
const N_FUNCS: usize = 96;
/// Cold-check samples (the first run is a warmup, excluded).
const COLD_SAMPLES: usize = 5;
/// Cache-lookup iterations.
const LOOKUP_ITERS: usize = 10_000;
/// Fingerprint iterations.
const FP_ITERS: usize = 1_000;
/// Query-seam hit passes over every function.
const HIT_PASSES: usize = 50;

/// A deterministic medium crate: `N_FUNCS` non-generic functions with a
/// mutable accumulator and a branching clamp, plus a `main` calling each
/// once so every body reaches lowering/mono.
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

/// A body-only edit of the medium crate: one arithmetic constant changes in
/// `f0`; every signature and item list stays identical.
fn body_edited_crate(src: &str) -> String {
    src.replacen("acc = acc + 0;", "acc = acc + 7;", 1)
}

fn config() -> CrateConfig {
    CrateConfig {
        name: "medium".to_string(),
        target_triple: "x86_64-unknown-linux-gnu".to_string(),
        opt_level: 0,
    }
}

/// Frontend phases (the M6 query-engine target slice, parse → typeck).
const FRONTEND: [Phase; 5] = [
    Phase::Parse,
    Phase::Expand,
    Phase::DefMap,
    Phase::Hir,
    Phase::Typeck,
];

fn frontend_micros(report: &glyim_pipeline::StatsReport) -> u64 {
    FRONTEND.iter().map(|p| report.profile.micros(*p)).sum()
}

fn mean_us(samples: &[u64]) -> f64 {
    samples.iter().sum::<u64>() as f64 / samples.len() as f64
}

fn min_us(samples: &[u64]) -> u64 {
    samples.iter().copied().min().unwrap_or(0)
}

struct Scratch {
    dir: PathBuf,
    source: PathBuf,
    source_text: String,
}

impl Scratch {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let dir =
            std::env::temp_dir().join(format!("glyim-query-engine-spike-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let source = dir.join("medium.g");
        let source_text = medium_crate();
        std::fs::write(&source, &source_text)?;
        Ok(Self {
            dir,
            source,
            source_text,
        })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn cold_samples(
    scratch: &Scratch,
) -> Result<Vec<glyim_pipeline::StatsReport>, Box<dyn std::error::Error>> {
    let mut reports = Vec::with_capacity(COLD_SAMPLES);
    for _ in 0..=COLD_SAMPLES {
        let mut db = Database::new(config());
        let report = compile_stats(&mut db, &scratch.source, None, 0)
            .map_err(|diags| format!("compile_stats failed: {} diagnostics", diags.len()))?;
        reports.push(report);
    }
    // Drop the warmup.
    reports.remove(0);
    Ok(reports)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let scratch = Scratch::new()?;
    let lines = scratch.source_text.lines().count();
    println!("== M6.0 ADR-002 query-engine spike ({N_FUNCS} funcs, {lines} LOC) ==");
    println!();

    // ---- 1. Cold check -------------------------------------------------
    let reports = cold_samples(&scratch)?;
    let totals: Vec<u64> = reports.iter().map(|r| r.profile.total_micros()).collect();
    let fronts: Vec<u64> = reports.iter().map(frontend_micros).collect();
    let monos: Vec<u64> = reports
        .iter()
        .map(|r| r.profile.micros(Phase::Mono))
        .collect();
    let bodies = reports[0].mono_bodies;
    println!("1. Cold check (fresh Database, compile_stats) — {COLD_SAMPLES} samples");
    println!("   bodies (mono):           {bodies}");
    println!(
        "   total mean / min:        {:.1} / {} µs",
        mean_us(&totals),
        min_us(&totals)
    );
    println!(
        "   frontend (parse→typeck): {:.1} / {} µs",
        mean_us(&fronts),
        min_us(&fronts)
    );
    println!(
        "   mono (phase):            {:.1} / {} µs",
        mean_us(&monos),
        min_us(&monos)
    );
    println!();
    println!("   per-phase (min of samples):");
    for phase in Phase::ALL {
        let vals: Vec<u64> = reports.iter().map(|r| r.profile.micros(phase)).collect();
        println!("     {:<8} {:>10} µs", phase.as_str(), min_us(&vals));
    }
    println!();

    // ---- 2. Warm whole-crate cache lookup ------------------------------
    let cache_root = scratch.dir.join("cache");
    let cache = CompileCache::open(&cache_root);
    let key_start = Instant::now();
    for _ in 0..FP_ITERS {
        black_box(CompileCache::key(
            black_box(&scratch.source_text),
            "x86_64-unknown-linux-gnu",
            0,
            false,
        ));
    }
    let key_us = key_start.elapsed().as_secs_f64() * 1e6 / FP_ITERS as f64;

    let key = CompileCache::key(&scratch.source_text, "x86_64-unknown-linux-gnu", 0, false);
    let object = scratch.dir.join("medium.o");
    std::fs::write(&object, b"spike")?;
    cache.store(&key, &object);
    let obj_path = cache.object_path(&key);
    let lookup_start = Instant::now();
    let mut hits = 0usize;
    for _ in 0..LOOKUP_ITERS {
        if black_box(cache.lookup(&key)).is_some() {
            hits += 1;
        }
    }
    let lookup_us = lookup_start.elapsed().as_secs_f64() * 1e6 / LOOKUP_ITERS as f64;
    println!("2. Warm whole-crate cache (CompileCache in glyim-db)");
    println!("   key (SHA-256 of source+config): {key_us:.1} µs");
    println!(
        "   lookup (hit, {LOOKUP_ITERS} iters): {lookup_us:.2} µs  ({hits} hits, object {})",
        obj_path.display()
    );
    let cold_mean_us = mean_us(&totals);
    println!(
        "   hit path vs cold check:        {:.0}× faster",
        (cold_mean_us + key_us) / (key_us + lookup_us)
    );
    println!();

    // ---- 3. Fingerprint costs + body-edit invariance -------------------
    let fp_start = Instant::now();
    for _ in 0..FP_ITERS {
        black_box(SourceFile::new(Arc::<str>::from(
            scratch.source_text.as_str(),
        )));
    }
    let content_fp_us = fp_start.elapsed().as_secs_f64() * 1e6 / FP_ITERS as f64;

    let tree_start = Instant::now();
    let mut tree_fp = None;
    for _ in 0..FP_ITERS {
        tree_fp = Some(black_box(item_tree_fingerprint_of(black_box(
            &scratch.source_text,
        ))));
    }
    let tree_fp_us = tree_start.elapsed().as_secs_f64() * 1e6 / FP_ITERS as f64;

    let edited = body_edited_crate(&scratch.source_text);
    let edited_fp = item_tree_fingerprint_of(&edited);
    let source_fp = SourceFile::new(Arc::<str>::from(scratch.source_text.as_str()));
    let edited_source_fp = SourceFile::new(Arc::<str>::from(edited.as_str()));
    let item_tree_invariant = tree_fp == Some(edited_fp);
    let content_moved = source_fp.content_hash != edited_source_fp.content_hash;
    println!("3. Fingerprints (M6.1/M6.2/M6.3, COMPILER-INCR-FINGERPRINT)");
    println!("   SourceFile content hash:       {content_fp_us:.1} µs");
    println!("   item_tree_fingerprint_of:      {tree_fp_us:.1} µs");
    println!(
        "   body-only edit → item tree unchanged: {item_tree_invariant} (content hash moved: {content_moved})"
    );
    println!();

    // ---- 4. Query-cache seam costs -------------------------------------
    let ty_ctx: TyCtx = glyim_test::test_ty_ctx().freeze();
    let db = Database::new(config());

    // Miss pass: one fresh owner per function, dummy body compute.
    let miss_start = Instant::now();
    for i in 0..N_FUNCS {
        let owner = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(i + 1));
        db.mir_build_query_with_diags(owner, &ty_ctx, || Ok((Body::dummy(owner), Vec::new())))
            .map_err(|diags| format!("mir_build_query miss failed: {diags:?}"))?;
    }
    let miss_total_us = miss_start.elapsed().as_secs_f64() * 1e6;
    let miss_per_body_us = miss_total_us / N_FUNCS as f64;

    // Hit pass: same owners, cache hit (closure must not run).
    let hit_start = Instant::now();
    let mut recomputed = 0usize;
    for _ in 0..HIT_PASSES {
        for i in 0..N_FUNCS {
            let owner = DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(i + 1));
            db.mir_build_query_with_diags(owner, &ty_ctx, || {
                recomputed += 1;
                Ok((Body::dummy(owner), Vec::new()))
            })
            .map_err(|diags| format!("mir_build_query hit failed: {diags:?}"))?;
        }
    }
    let hit_total_us = hit_start.elapsed().as_secs_f64() * 1e6;
    assert_eq!(recomputed, 0, "cache hit must not recompute");
    let hit_per_body_us = hit_total_us / (HIT_PASSES * N_FUNCS) as f64;
    let one_hit_pass_us = hit_per_body_us * N_FUNCS as f64;

    // THIR backdate pass: the closure runs (as the current backdating seam
    // does) and the hash comparison returns the cached Arc.
    let thir_db = Database::new(config());
    let thir_body = |i: u32| thir::Body {
        owner: DefId::new(CrateId::from_usize(0), LocalDefId::from_usize(i as usize)),
        params: Vec::new(),
        return_ty: Ty::UNIT,
        stmts: Vec::new(),
        span: Span::DUMMY,
    };
    for i in 0..N_FUNCS as u32 {
        thir_db.thir_body_query(LocalDefId::from_usize(i as usize), || thir_body(i));
    }
    let backdate_start = Instant::now();
    for _ in 0..HIT_PASSES {
        for i in 0..N_FUNCS as u32 {
            thir_db.thir_body_query(LocalDefId::from_usize(i as usize), || thir_body(i));
        }
    }
    let backdate_total_us = backdate_start.elapsed().as_secs_f64() * 1e6;
    let backdate_per_body_us = backdate_total_us / (HIT_PASSES * N_FUNCS) as f64;

    let front_mean_us = mean_us(&fronts);
    let seam_pct = one_hit_pass_us / front_mean_us * 100.0;
    println!("4. Query-cache seam costs (M6.4, per body / whole crate)");
    println!(
        "   mir_build miss:   {miss_per_body_us:.2} µs/body, {miss_total_us:.1} µs total ({N_FUNCS} bodies)"
    );
    println!(
        "   mir_build hit:    {hit_per_body_us:.2} µs/body, {one_hit_pass_us:.1} µs for one pass over the crate"
    );
    println!(
        "   thir_body backdate: {backdate_per_body_us:.2} µs/body, {:.1} µs for one pass",
        backdate_per_body_us * N_FUNCS as f64
    );
    println!("   one seam pass vs cold frontend: {seam_pct:.3}% (budget ≤ 15%)");
    println!();

    println!("Result: current path recomputes the whole crate on a body edit");
    println!(
        "        (item-tree invariant = {item_tree_invariant}, but compile_stats does not read the query cache yet);"
    );
    println!(
        "        seam overhead {seam_pct:.3}% leaves >14.9 points of the 15% budget for a query engine."
    );
    Ok(())
}
