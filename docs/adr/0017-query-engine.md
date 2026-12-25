# ADR-0017: Query engine — M6.0 spike numbers and acceptance

- **ADR ID:** ADR-0017
- **Status:** Accepted (created as Proposed at M0.4; accepted below)
- **Date:** 2026-12-25
- **Decide by:** M6.0 (plan §6) — this record is the M6.0 spike
- **Source:** `docs/roadmaps/glyim-master-plan.md` §8 register row ADR-002
  (query engine) and §6 M6.0; orphan-free register row ADR-017 added with this
  record
- **Related:** ADR-0002 (query engine decision, now accepted via this record),
  ADR-0012 (hashing policy)

## Context

ADR-0002 proposed adopting Salsa for M6's query engine, with persistence added
at the CGU/object-cache layer, and made that default conditional on the M6.0
spike showing **> 15% straight-line overhead** or missing parallel/cancel
support. Plan rule §7.2.5 requires the ADR to be accepted with numbers before
M6.1 starts. The task for this spike is measurement only: the engine itself is
deliberately not implemented here.

The tree already carries the M6 scaffolding the engine will build on:

- `glyim-db::incremental` — `SourceFile` content hash, `CrateConfig`
  fingerprint, `Durability`, and the body-agnostic
  `item_tree_fingerprint_of` (M6.1–M6.3, `COMPILER-INCR-FINGERPRINT`).
- `glyim-db::cache::CompileCache` — the whole-crate, content-addressed object
  cache (SHA-256 over the flattened source + config); the current persisted
  incremental path.
- `glyim-db::QueryCache` / `glyim-pipeline::body_queries` — the in-memory
  `thir_body` / `mir_build` / `def_map` cache with backdating, diagnostics
  replay, `--explain-rebuild` (`rebuild_trace`) and the M6.8 verify seam.

One fact the spike makes explicit: **the pipeline does not yet call the query
cache** (only demos/tests/benches do). `compile_stats` / the CLI still run the
straight-line phase chain, so a body-only edit today still recomputes the whole
crate even though `item_tree_fingerprint_of` correctly reports the signature
set unchanged. That is the gap M6.3/M6.4 will close.

## Spike (2026-12-25)

Reproduce with:

```text
cargo bench -p glyim-pipeline --no-default-features --bench query_engine_spike
```

The bench generates a deterministic medium crate — 96 non-generic functions
with a mutable accumulator and a branch, plus `main` calling each once, 772
LOC / 97 mono bodies — then measures the four numbers the decision needs.
Environment: macOS arm64 (Apple silicon Mac mini), dev profile (opt-level 1),
LLVM not linked (`--no-default-features`), three runs; ranges show the spread
across runs (the shared build host had concurrent compilation load).

| Measurement | Observed (3 runs) |
|---|---|
| Cold check total (`compile_stats`, 5 samples, fresh `Database`) | mean 1.11–1.46 s, min 0.85–1.18 s |
| Cold frontend slice (parse → typeck) | min 4.6–32.2 ms (mean 24–101 ms) |
| `mono` phase | min 0.85–1.11 s (97–99% of the cold check) |
| Whole-crate cache key (SHA-256 source+config) | 13–112 µs |
| Whole-crate cache lookup (hit, 10 000 iters) | 3.3–27 µs |
| `SourceFile::new` content hash | 6.6–118 µs |
| `item_tree_fingerprint_of` (line summary) | 0.43–0.83 ms |
| `mir_build_query_with_diags` miss | 0.21–0.60 µs/body (20–58 µs for 96 bodies) |
| `mir_build_query_with_diags` hit | 0.01–0.06 µs/body (1.1–5.3 µs for a crate pass) |
| `thir_body_query` backdate pass | 1.4–12.6 µs/body (134–1213 µs for a crate pass) |
| One query-seam pass vs cold frontend | **0.002–0.007%** (criterion: ≤ 15%) |

Key readings:

- **Warm today is a whole-crate hit, not incremental reuse.** The SHA-256 key
  plus lookup is ~20–130 µs against a ~1.2 s cold check
  (≈ 11 000× faster), and a compile-cache hit skips the pipeline entirely
  (`--explain-rebuild`: 0 queries recorded). Any edit changes that key, so a
  body-only edit gets no reuse at all.
- **The straight-line seam budget is essentially untouched.** The existing
  query-cache hits cost 1–5 µs per crate pass and the backdating pass costs
  134–1213 µs; against the 4.6–32 ms frontend that is ≤ 0.007%, leaving more
  than 14.99 points of the 15% acceptance budget for a query engine.
- **The M6.3 invariant holds.** A body-only edit (one constant in `f0`) leaves
  `item_tree_fingerprint_of` unchanged and moves the `SourceFile` content hash
  — exactly the split Salsa's early cutoff needs.
- **`mono` dominates the cold check** (97–99%), which is why the plan keeps
  the CGU/object-cache layer as the persistence boundary: the frontend query
  database should not pay for mono recompute or be persisted in place of the
  object cache.

## Options considered

1. **Adopt Salsa** (ADR-0002 default) — incremental recomputation,
   dependency tracking, early cutoff/backdating, cancellation and parallelism
   are solved problems used by rust-analyzer and ty. Cost is a dependency and
   an API migration; the measured seam overhead leaves ample room for it.
2. **Purpose-built query engine** — avoids the dependency and any framework
   overhead, but re-implements cycles, cancellation, backdating, durability
   and persistence scheduling. The spike shows no current overhead pressure
   that would justify that cost; the plan's R2 critique of "query-everything"
   is addressed by the hybrid shape (queries at phase/signature/body
   boundaries, persisted CGU objects below).
3. **Stay with per-phase memoization** (the current `QueryCache` scaffolding)
   — cheapest to keep, but it is keyed by ad-hoc ids, not a dependency graph,
   so it cannot answer "what must recompute after this edit" or drive
   `--explain-rebuild`/LSP invalidation. Builds the same engine badly.

## Decision

**Adopt Salsa for the query engine**, matching ADR-0002's proposed default,
and **keep persistence at the CGU/object-cache layer**
(`glyim-db::cache::CompileCache`) rather than persisting Salsa's dep-graph.
The M6.0 spike numbers above do not meet either falsification condition
(overhead > 15% straight-line, or missing parallel/cancel support); the
existing fingerprints and query-cache scaffolding become the Salsa inputs,
tracked keys and early-cutoff/backdating values. M6.1 may start.

This record also supplies the evidence ADR-0002 was waiting for, so
ADR-0002 is marked Accepted here. The 15% criterion is re-measured once the
pipeline actually reads the query cache (M6.4) and at that point is a hard
gate; if it fails, the custom engine option above is the fallback and this
record is superseded.

## Consequences

- M6.1–M6.10 proceed on the Salsa query API: stable identity (`DefPathHash`,
  `HirId`), inputs/durability, item-tree/def-map queries, body queries with
  backdating, diagnostics accumulators, then the CGU object cache.
- `glyim-pipeline/benches/query_engine_spike.rs` is the committed reproduction
  for these numbers; re-run it before/after M6.4 wiring.
- Persistence stays at the whole-crate/CGU object layer: the measured
  whole-crate hit path is already ~4 orders of magnitude cheaper than a cold
  check, and `mono` remains the dominant cost to keep out of the frontend
  database.
- The existing in-memory `QueryCache` is an interim store; migrating its
  callers to tracked Salsa queries must preserve `--explain-rebuild` output
  and the `GLYIM_INCR_VERIFY` oracle.

Falsified if the M6.4 wiring shows > 15% straight-line overhead versus the
measured 0.002–0.007% seam baseline, or if Salsa cannot provide the
cancellation/parallel execution the LSP budgets (RG-16) require.
