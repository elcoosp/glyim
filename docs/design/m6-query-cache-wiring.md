# M6 query-cache pipeline wiring (first increment)

- **Status:** implemented (M6 wiring step; RG-05 / RG-14 remain open)
- **Date:** 2026-12-25
- **Related:** ADR-0017 (query engine — accepted), ADR-0002, plan §6 M6.4/M6.8
- **Branch:** `wi/m6-query-cache`

## What the spike left open

ADR-0017 measured the query-cache seams in isolation (a `mir_build` hit is
~11 000× cheaper than a cold check) but noted that **the pipeline never called
the cache**: a body-only edit recomputed the whole crate. This increment wires
the existing `glyim-db::QueryCache` into the phase chain so unchanged items
are reused while diagnostics stay byte-identical to a clean compile.

## What changed

1. **Def-map query (`DefMapPhase`)** — `build_def_map` runs through
   `def_map_query_with_diags`, keyed on the body-agnostic
   `item_tree_fingerprint`. A body-only edit reuses the cached map **and** its
   diagnostics (stable-sorted before caching, replayed verbatim on the hit).
   A signature change (or item reorder) moves the fingerprint, rebuilds, and
   drops the per-body `mir_build`/`mir_check` entries (a body's lowering can
   fold type layout that its own THIR does not show).
2. **THIR body query (`TypeckPhase`)** — every type-checked body is fed into
   `thir_body_query`. Unchanged bodies backdate; a changed body's fingerprint
   invalidates its downstream `mir_build` and `mir_check` entries.
   The fingerprint is now **span-insensitive**
   (`glyim_typeck::thir_fingerprint::body_fingerprint`): it walks the THIR
   body with exhaustive matches and hashes every non-span field. The previous
   `Debug`-of-`Body` hash included spans, so a one-byte edit earlier in the
   file shifted every later item's offsets and made every body look changed.
3. **Per-body check query (`LowerPhase`)** — `lower_body` → `borrowck` →
   `optimize` for one body is cached under `QueryKind::MirCheck`, keyed on
   the span-insensitive THIR fingerprint, the opt level, and a fingerprint of
   the resolved const-value map (lowering folds consts into the MIR body). On
   a hit the cached pre-opt body, post-opt body, optimized closure bodies,
   and lowering diagnostics are reused and the three phases are skipped for
   that body. The query is bypassed under `--opt-bisect-limit` (which must
   collect per-pass stats). Validation and all diagnostic replay stay
   byte-identical.

`QueryKind::MirCheck` is a new cache family (label `mir_check` in
`--explain-rebuild`), so it does not collide with the M6.4 `mir_build`
payloads.

## Correctness tests (incremental ≡ clean)

`crates/glyim-pipeline/src/tests/incr_wiring_tests.rs` drives the full front
half (`compile_file_to_mir`) over a seeded random edit sequence (body edits
with varying digit widths, operator edits, layout-only blank-line edits, and
type-error break/fix edits). After every edit it compares an incremental
`Database` against a clean `Database`: diagnostics and MIR bodies (compared
through a span-stripped fingerprint) must match exactly. It also asserts that
a body-only edit recomputes exactly the edited body (`mir_check` misses ≤ 1)
and that a layout-only edit recomputes none.

## Benchmark numbers

`cargo bench -p glyim-pipeline --no-default-features --bench incr_wiring`
(96 functions + main, 772 LOC, opt-level 0, device host with concurrent
builds — two runs shown; absolute millisecond values drift with host load,
the ratios and the hit counts are the signal):

| Measurement | Run 1 | Run 2 |
|---|---|---|
| Clean check total (fresh DB), mean | 2388 ms | 1843 ms |
| Incremental check total (reused DB), mean | 2573 ms | 1694 ms |
| Total check speedup | 0.93× | 1.09× |
| Front half excluding mono (load → opt), clean mean | 113.0 ms | 101.7 ms |
| Front half excluding mono, incremental mean | 92.2 ms | 54.4 ms |
| Front-half speedup | 1.23× | 1.87× |
| Memoized phases (defmap+lower+borrowck+opt), clean mean | 38.3 ms | 18.9 ms |
| Memoized phases, incremental mean | 5.26 ms | 2.74 ms |
| Memoized-phase reduction | 7.29× | 6.88× |
| `mir_check` hits / misses over 10 body-only edits | 960 / 10 | 960 / 10 |

The check total is dominated by `mono` (~1.6–2.2 s here; the spike measured
97–99% on a quieter host), which this wiring does not touch — that is the
M6.6 CGU/object-cache step. What the wiring removes is the per-body
lower+borrowck+opt work (31.7 ms → ~50 µs in the phase-level breakdown of a
10-edit pass) and the def-map rebuild.

## Follow-ups

- **Per-body typeck memoization** (`typeck_crate` is still whole-crate; the
  `thir_body_query` call records backdating but the body was already checked).
- **HIR and mono queries** — both still recompute per crate; `mono` dominates
  check latency. This is M6.6 (CGU/object cache).
- **Persisting the `Database` across CLI invocations** — the cache lives in a
  reused `Database` (LSP / driver session / bench). A fresh CLI process starts
  cold; the whole-crate `CompileCache` remains the persisted path.
- **Refreshing spans in cached MIR bodies** — a reused body keeps the span
  offsets from the compile that built it (byte offsets shift on unrelated
  edits). Diagnostics on the check path are produced from fresh typeck/mono
  data, and the oracle compares span-stripped bodies; object debug-info spans
  should be refreshed before RG-05's object-byte comparison is claimed.
- **RG-05 / RG-14** — still unmeasured at gate scope: the 10k-sequence nightly
  oracle and the 50k-LOC latency budget are not claimed by this increment.
