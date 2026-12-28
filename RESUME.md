# RESUME — glyim production-readiness swarm (paused for Mac shutdown)

Written 2026-12-28 14:10 UTC before the device was shut down (Louis' pause notice).

## Exact state

- `origin/main` = `c8c38182f` (Merge PR #396 `wi/fuzz-round5`).
- Working tree clean on the jam worktree `/Users/adm/.capy/worktrees/jam_01MAM5QBXXGFXCVV2K206M5KY2/glyim`.
- Readiness gates: **17 pass / 4 fail / 3 unmeasured** (24 declared) — `glyim-ledger gates .`
  - fail: RG-02 (backend agreement), RG-07 (panic surface), RG-08 (mutation), RG-09 (L5 closure)
  - unmeasured: RG-01 (no ICE / 1000 CPU-h fuzz), RG-04 (determinism two machines), RG-19 (platform matrix)

## What was merged in the last waves (all on main)

- #389 RG-07 panic surface part 9: 23 → 14 sites (0 unwrap/expect left; 14 documented panic invariants).
- #390 RG-19 platform-matrix CI rewrite: dedicated `platform-*` jobs collect all four evidence rungs
  per target; linux-x86_64, linux-aarch64, macos-aarch64 each reported 110/110 core features at L4.
  windows-x86_64 blocked on LLVM 23 Windows packaging (upstream #240026); `platform-matrix/evidence.json`
  deliberately left empty (no fabrication).
- #391 fuzz round 4: 2.71 h → 4.43 h. #396 fuzz round 5: → 5.28 CPU-hours (32 records), 0 findings.
- #393 RG-08 typeck mutation 49.8% → 58.2%.
- #395 RG-02 differential accumulation +10k compared programs (22k total across records, 0 disagreements).
  Note: the gate requires ONE record with `generated_programs >= 1_000_000` (newest per corpus×opt-level);
  accumulating records does not move it.
- #388 metrics re-baseline; #385/#386/#387/#370/#364/#377 CI fixes (copy_ref scenario kinds, compile-fail
  fixture annotations, harness backend gate under no_skip, clippy doc_markdown, policy-mutation catalogue
  `drop-l2-rules` → `flip-l2-pass-outcome`, supply-chain SBOM regen).

## Branches parked (no PR yet, work pushed)

- `wi/rg08-typeck-mutation-part4` — WIP from subagent 91 (uncommitted work committed by me on pause:
  crates/glyim-typeck/src/tests/rg08_strength4.rs + mutation.jsonl record). Needs review/PR.
- `wi/rg19-windows-target-unblock` — subagent 94 work (`test(cli): run the proc-macro cdylib round trip
  on Windows too`, linker clippy fix). Needs review/PR.

## What to do next (when the machine is back)

1. `git fetch origin && git log --oneline -1 origin/main`; confirm head is c8c38182f or later.
2. Review the two parked branches and open PRs (`gh pr create`), merge if CI-appropriate.
3. Remaining gate work:
   - **RG-08**: typeck mutation 58.2% → 75% (survivors in `check_expr.rs`, `lib.rs` item passes,
     `unify.rs`, `zonk.rs`, `tyconv.rs`, `check_stmt.rs`, `check_pat.rs`). Run
     `scripts/mutation-run.sh glyim-typeck` (MUTATION_JOBS modest; full run 40–80 min; detached).
   - **RG-02**: needs a single differential run with `--programs >= 1_000_000` (~79 h at 3.5/s on the Mac).
   - **RG-07**: 14 remaining panic sites — all documented invariants (arena IndexVec width, ICE macro,
     error-registry compiled-in parse guard, layout pointer alignment, mono cache drop glue,
     glyim-test assertion helpers + MockLowerCtx contract, fuzz crash signals).
   - **RG-09 / L5**: fuzz 5.28 h of 24 h; mutation all core crates ≥75% (typeck still low).
   - **RG-19**: unblock windows-x86_64 (see `wi/rg19-windows-target-unblock`), then a CI run with all four
     `platform-*` jobs green → download artifacts → `scripts/platform-matrix-evidence.py` →
     commit `platform-matrix/evidence.json`.
   - **RG-04**: determinism needs a second machine (only this device is attached).
   - **RG-01**: 1000 CPU-h fuzz (out of reach locally).
4. Watch CI: GitHub Actions runners are slow to schedule (runs can sit queued 30–60 min); the CI
   workflow cancels in-progress runs on the same ref when a new push lands — avoid pushing while a run is
   in flight. Latest main CI before the pause: no code failure left; test jobs were cancelled mid-run
   (old run) — re-verify with a fresh run.
5. Tooling reminders: `export LLVM_SYS_231_PREFIX=/opt/homebrew/opt/llvm@23`; ledger binary is reachable in
   the shared target dir `/Users/adm/.capy/worktrees/jam_01MAQ19F0CKMHZSA36G8XNH6WK/glyim/target/debug/glyim-ledger`
   (or `cargo run -q -p glyim-ledger -- ...`); regenerate golden with
   `glyim-ledger verify --write-golden ledger/verify-golden.json`, handoff with `glyim-ledger handoff . --out HANDOFF.md`,
   metrics baseline with `cargo run -q -p glyim-metrics -- . --write metrics/baseline.json`,
   evidence digests: sha256 of fixture bytes in `ledger/evidence/test.jsonl` (`evidence audit` must be 0 drift).
