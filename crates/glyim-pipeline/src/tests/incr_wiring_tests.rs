//! M6 wiring: incremental pipeline ≡ clean pipeline over random edit sequences.
//!
//! The pipeline now consults the query cache in three places: the `def_map`
//! query (`DefMapPhase`), the `thir_body` query (`TypeckPhase`), and the per-body
//! `mir_check` query (`LowerPhase`). This test drives the *whole* front half
//! (`compile_file_to_mir`) over a seeded edit sequence and asserts that:
//!
//! * the incremental `Database` (cache carried forward) produces the same
//!   diagnostics and the same MIR bodies as a clean `Database` after every
//!   edit — edits that keep the crate valid and edits that make it fail;
//! * a body-only edit — and even an edit that shifts every byte offset in the
//!   file — leaves every unchanged body a `mir_check` cache hit (skipped
//!   lower/borrowck/opt), proving the early cutoff actually fires.
//!
//! MIR bodies are compared through a span-stripped fingerprint: a cached body
//! keeps the spans from the compile that built it, so raw `Debug` differs when
//! an edit shifts byte offsets. Span-stripping is exactly the equivalence the
//! early cutoff is allowed to assume.

use crate::compile_file_to_mir_with_proc_registry;
use glyim_core::{Fingerprint, StableHasher};
use glyim_db::{Database, QueryKind, RebuildOutcome};
use glyim_diag::GlyimDiagnostic;
use glyim_mir::Body;
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use std::path::Path;
use std::sync::Arc;

const N_ITEMS: usize = 4;
const N_EDITS: usize = 60;

/// A model crate: `N_ITEMS` functions `fn fN(x: i32) -> i32 { x OP C }` plus a
/// `main` that calls each once. Edits mutate one body, shift byte offsets with
/// blank lines, or break/fix a body's type.
struct Model {
    consts: Vec<u32>,
    ops: Vec<char>,
    leading_blanks: usize,
    broken: Option<usize>,
}

impl Model {
    fn new() -> Self {
        Self {
            consts: (0..N_ITEMS as u32).collect(),
            ops: vec!['+'; N_ITEMS],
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
                    format_args!("fn f{i}(x: i32) -> i32 {{ true }}\n"),
                );
            } else {
                let _ = std::fmt::Write::write_fmt(
                    &mut s,
                    format_args!(
                        "fn f{i}(x: i32) -> i32 {{ x {} {} }}\n",
                        self.ops[i], self.consts[i]
                    ),
                );
            }
        }
        s.push_str("fn main() -> i32 {\n    let mut t: i32 = 0;\n");
        for i in 0..N_ITEMS {
            let _ = std::fmt::Write::write_fmt(&mut s, format_args!("    t = t + f{i}({i});\n"));
        }
        s.push_str("    t\n}\n");
        s
    }

    /// Apply a seeded edit and return whether it is a *body-only* edit (all
    /// item signatures and item order stay identical).
    fn apply_edit(&mut self, rng: &mut StdRng) -> bool {
        let idx = rng.random_range(0..N_ITEMS);
        match rng.random_range(0..4u32) {
            // Body-only: change a literal (digit width varies → byte offsets
            // of later items shift).
            0 => {
                self.broken = None;
                self.consts[idx] = rng.random_range(0..100_000);
                true
            }
            // Body-only: change the operator, same length.
            1 => {
                self.broken = None;
                self.ops[idx] = if self.ops[idx] == '+' { '-' } else { '+' };
                true
            }
            // Layout-only: insert/remove blank lines at the top — every byte
            // offset in the file moves, no signature or body changes.
            2 => {
                self.leading_blanks = rng.random_range(0..4);
                self.broken.is_none()
            }
            // Break (or fix) a body: exercises the diagnostic path where the
            // incremental cache must not mask a fresh type error.
            _ => {
                self.broken = if self.broken.is_some() {
                    None
                } else {
                    Some(idx)
                };
                false
            }
        }
    }
}

/// The compile outcome compared between the incremental and clean databases.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    diagnostics: Vec<String>,
    bodies: Vec<(String, String)>,
    ok: bool,
}

/// Remove `Span { ... }` segments from a derived `Debug` rendering (a `Span`
/// has only scalar/tuple fields, so the first closing brace ends it).
fn strip_spans(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        if s[i..].starts_with("Span {")
            && let Some(rel) = s[i..].find('}')
        {
            out.push_str("Span");
            i += rel + 1;
            continue;
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn semantic_fp<T: std::fmt::Debug>(value: &T) -> String {
    let normalized = strip_spans(&format!("{value:?}"));
    let mut h = StableHasher::new();
    h.write_str(&normalized);
    Fingerprint::from_bytes(h.finish()).to_string()
}

fn body_fp(body: &Body) -> String {
    semantic_fp(body)
}

fn diagnostics(diags: &[GlyimDiagnostic]) -> Vec<String> {
    diags.iter().map(|d| format!("{d:?}")).collect()
}

/// Compile `src` on `db` (replacing any VFS content for the model path) and
/// reduce the result to the comparable [`Outcome`].
fn compile(db: &mut Database, src: &str) -> Outcome {
    let path = Path::new("incr-wiring.g");
    let content: Arc<str> = Arc::from(src);
    match db.vfs().file_id(path) {
        Some(id) => {
            let _ = db.vfs().set_file_content(id, content);
        }
        None => {
            let _ = db.vfs().add_file_content(path, content);
        }
    }
    match compile_file_to_mir_with_proc_registry(db, path, None, 0, None) {
        Ok(compiled) => Outcome {
            diagnostics: diagnostics(&compiled.warnings),
            bodies: compiled
                .all_bodies
                .iter()
                .map(|b| (format!("{:?}", b.owner), body_fp(b)))
                .collect(),
            ok: true,
        },
        Err(errs) => Outcome {
            diagnostics: diagnostics(&errs),
            bodies: Vec::new(),
            ok: false,
        },
    }
}

fn mir_check_counts(db: &Database) -> (usize, usize) {
    let events = db.rebuild_trace_snapshot();
    let hits = events
        .iter()
        .filter(|e| e.kind == QueryKind::MirCheck && e.outcome == RebuildOutcome::Hit)
        .count();
    let misses = events
        .iter()
        .filter(|e| e.kind == QueryKind::MirCheck && e.outcome == RebuildOutcome::Miss)
        .count();
    (hits, misses)
}

/// The core M6 wiring oracle: after every seeded edit, the incremental
/// pipeline's diagnostics and MIR bodies equal the clean pipeline's.
#[test]
fn incremental_pipeline_matches_clean_across_random_edits() {
    let mut rng = StdRng::seed_from_u64(0x4D36_0501);
    let mut model = Model::new();
    let mut incr = Database::default();

    // First compile: everything misses, and it must match a clean compile.
    let outcome = compile(&mut incr, &model.render());
    assert_eq!(outcome, compile(&mut Database::default(), &model.render()));

    for step in 0..N_EDITS {
        let body_only = model.apply_edit(&mut rng);
        let src = model.render();
        incr.clear_rebuild_trace();
        let inc = compile(&mut incr, &src);
        let clean = compile(&mut Database::default(), &src);
        assert_eq!(
            inc, clean,
            "edit {step}: incremental outcome diverged from clean (body_only={body_only})"
        );
        if body_only && inc.ok {
            let (hits, misses) = mir_check_counts(&incr);
            assert!(
                hits > 0,
                "edit {step}: body-only edit produced no mir_check cache hits"
            );
            assert!(
                misses <= 1,
                "edit {step}: body-only edit recomputed {misses} bodies (expect ≤ 1)"
            );
        }
    }
}

/// A body-only edit (same-length and length-changing) recomputes exactly the
/// edited body; every other body is a `mir_check` cache hit, and the def map
/// is backdated rather than rebuilt.
#[test]
fn body_only_edit_skips_unchanged_bodies() {
    let mut model = Model::new();
    let mut db = Database::default();
    let initial = model.render();
    assert!(compile(&mut db, &initial).ok);

    // Length-changing literal edit in f0 → byte offsets of f1..main shift.
    model.consts[0] = 12_345;
    db.clear_rebuild_trace();
    let out = compile(&mut db, &model.render());
    assert!(out.ok);
    let events = db.rebuild_trace_snapshot();
    let mir_misses = events
        .iter()
        .filter(|e| e.kind == QueryKind::MirCheck && e.outcome == RebuildOutcome::Miss)
        .count();
    let mir_hits = events
        .iter()
        .filter(|e| e.kind == QueryKind::MirCheck && e.outcome == RebuildOutcome::Hit)
        .count();
    assert_eq!(mir_misses, 1, "only the edited body should recompute");
    assert!(
        mir_hits >= N_ITEMS,
        "unchanged bodies must hit the mir_check cache (hits={mir_hits})"
    );
    let defmap_backdated = events
        .iter()
        .any(|e| e.kind == QueryKind::DefMap && e.outcome == RebuildOutcome::Backdated);
    assert!(
        defmap_backdated,
        "a body-only edit must backdate the def_map query"
    );
    // The shifted body must still equal a clean compile (spans stripped).
    assert_eq!(out, compile(&mut Database::default(), &model.render()));
}

/// A const value written on a continuation line changes no item-tree
/// signature line, but lowering folds it into every body that uses it: the
/// const-values fingerprint must invalidate those bodies so incremental MIR
/// equals clean MIR.
#[test]
fn const_value_change_invalidates_dependent_bodies() {
    fn src(c: u32) -> String {
        format!(
            "const K: i32 =\n    {c};\nfn f(x: i32) -> i32 {{ x + K }}\nfn main() -> i32 {{ f(1) }}\n"
        )
    }
    let mut db = Database::default();
    let first = compile(&mut db, &src(1));
    assert!(first.ok);
    db.clear_rebuild_trace();
    let edited = compile(&mut db, &src(12_345));
    assert!(edited.ok);
    assert_eq!(edited, compile(&mut Database::default(), &src(12_345)));
    let misses = db
        .rebuild_trace_snapshot()
        .iter()
        .filter(|e| e.kind == QueryKind::MirCheck && e.outcome == RebuildOutcome::Miss)
        .count();
    assert!(
        misses >= 1,
        "a const-value change must invalidate the dependent body (misses={misses})"
    );
    assert_ne!(
        first.bodies, edited.bodies,
        "the folded const must change the MIR body"
    );
}

/// Inserting blank lines shifts every byte offset but changes no signature or
/// body: every body stays a cache hit (span-insensitive fingerprint).
#[test]
fn layout_only_edit_is_all_cache_hits() {
    let mut model = Model::new();
    let mut db = Database::default();
    assert!(compile(&mut db, &model.render()).ok);

    model.leading_blanks = 3;
    db.clear_rebuild_trace();
    let out = compile(&mut db, &model.render());
    assert!(out.ok);
    let (hits, misses) = mir_check_counts(&db);
    assert_eq!(misses, 0, "a layout-only edit must recompute no body");
    assert!(hits > 0, "layout-only edit must hit the mir_check cache");
    assert_eq!(out, compile(&mut Database::default(), &model.render()));
}
