# Open work — what is left to do

> Maintainer-requested TODO index (started 2026-12-21, refreshed 2026-12-26
> after PR #371). The readiness ledger (`STATUS.md`, `STATUS.json`,
> `ledger next`, `ledger gates`) remains the authoritative source of truth;
> this file is a human-readable index of work the ledger cannot yet express
> (design decisions, blocked features, infrastructure notes). Delete or fold
> into the ledger when the gap protocol covers it.

## 1. Fixed in PR #300 (2026-12-24)

All compiler defects that used to live at the top of this file are fixed and
witnessed. Kept as one-line pointers so the history is searchable:

- **`Rc` ICE on the LLVM backend** — the path-call resolver now only
  re-registers an impl's signature when its substitution is fully concrete
  (`crates/glyim-typeck/src/unify.rs`). Along the way: generic-body
  `size_of`/`align_of`/`needs_drop` folding, one-argument builtin `new`
  constructors (`Cell::new`, `UnsafeCell::new`), and `Rc` strong-count/deref
  reads. Witnesses: `swarm_ad_alloc_rc_run.g`,
  `lang_generic_layout_intrinsics.g`, `std_cell_new_value.g`,
  `std_rc_deref.g`.
- **`Box<T>` modelled by value** — `Box<T>`'s field is a real `*mut T`;
  LLVM `Box::new` allocates via `glyim_alloc` and the interpreter stores the
  payload in a heap slot. By-value cycles still report `T0001 recursive type
  has infinite size`, checked before LLVM type lowering. Witnesses:
  `box_pointer_recursive.g`, `box_heap_slot.g`.
- **`str::from_utf8` LLVM lowering** — concrete error type plus a
  slice-shaped LLVM intrinsic arm building `Result::Ok(&str)` /
  `Result::Err(())`. Witness: `swarm_ad_str_from_utf8.g` (exit 42, GAM + LLVM).
- **Overloaded `Deref`/`DerefMut` as a place** — reads and writes both lower
  the real `deref`/`deref_mut` call (`TyCtx::deref_method_for` /
  `deref_mut_method_for`); interpreter `write_place_frame` keeps the reference
  projection when writing through a `Ref`. Witnesses: `std_rc_deref.g`,
  `std_core_derefmut_write.g`.
- **HRTB syntax** — `for<'a>` parses, lowers to `TypeRef::For`, resolves and
  type-checks lifetime scopes and `fn(..) : for<'a> Fn(..)` shapes. Positive
  witness `compile-pass/compiler_solve_hrtb_for_binder.g`, negative witness
  `compile-fail/swarm_t_solve_hrtb_negative.g`.
- **`&F` call-through-reference** — interpreter peels `Ref` callees, LLVM
  codegen adds a `Deref` projection, and the call site records the generic
  substitution for a `&F` formal. Witness: `lang_closure_ref_call.g`.
- **Blocked stdlib modules restored** — `net`, `thread`, `sync`, and `task`
  are back in both `MINIMAL_PUBS` and `FULL_PUBS`, with a `std_source` arm for
  `task`. Run-pass witnesses: `std_net_addr_run.g`, `std_thread_ids_run.g`,
  `std_sync_mutex_run.g`, `std_task_block_on_run.g`.
- **Native/interpreter divergences fixed** — `STD-STD-PROCESS` (fat-pointer
  coercion for `&Vec<T>`/`&String` → `&[T]`/`&str`) and `STD-STD-FS`
  (`fs::OpenOptions::to_flags` bits plus the same coercion for
  `Error::message()`); backend-agnostic witnesses `swarm_y_std_process_run.g`
  and `swarm_af_std_fs_run.g` are `gam, llvm`.

## 2. Landed in PR #300..#327 (2026-12-24)

- **Readiness gates wired** (#311, #313, #324, #325, #327): RG-06 (diagnostics
  quality), RG-12 (scaling), RG-16 (IDE latency), RG-17 (reproducible
  release), RG-20 (spec coverage), RG-23 (stability), RG-24 (continuous
  fuzzing) pass; RG-18 and RG-22 are wired and fail on the remaining
  clauses below.
- **Feature levels** (#310, #312, #314, #315, #316, #317, #318): every core
  and std feature is at L4 — `TI-OCCURS`, alloc
  globalalloc/rc, fs/process, net/sync/task/thread and net/reactor FFI,
  proc-macro ABI/loader/decl, plus LSP/CLI/glyip/bench/harness tooling
  scenarios to L2/L3.
- **Panic-surface reduction** (#326): LLVM-lowering panic sites converted into
  internal diagnostics.
- **Stdlib docs** (#320): 277/277 stdlib public items documented.
- **Metrics ratchet** (#317, #322): `tools/glyim-metrics` green against
  `metrics/baseline.json` (zero inline allows).
- **HIR function lifetime params** (#321): compile-pass witness for
  `swarm_ae_bck_liveness` fixed.
- **Supply-chain gate** (#324) and **edition/stability policy** (#323).

## 3. Landed in PR #328..#339 (2026-12-24..25)

- **L5 hardening axes computed** (#328): `ledger compute` derives the L5
  `fuzz_cpu_hours` and `mutation_kill_rate_pct` axes from fuzz campaign and
  mutation-run evidence; the axes are measured rather than assumed.
- **Readiness gates wired** (#329 RG-19 platform matrix, #334 RG-08 mutation,
  #335 RG-21 stdlib coverage + benchmark budgets, #336 RG-11/13/15
  performance, #339 RG-02 backend agreement): RG-13 and RG-15 now pass; the
  rest are wired and fail or stay unmeasured on the clauses below.
- **Tooling levels** (#337, #338): CLI/glyip/LSP tooling scenarios lifted 61
  features to L3 and a set to L4 (27 LSP features L2→L3; five CLI emit/flag
  features and `TOOL-GLYIP-TEST` to L4); `CODEGEN-BC-EMIT`/`CODEGEN-BC-VM`
  remain the only L2 features.
- **Panic-surface reduction** (#332): VM/LSP walkthrough and bench panic
  sites converted to error propagation; the metrics ratchet dropped from
  1267 to 671 unwrap/expect sites.
- **Ledger hygiene** (#330, #331): refresh scenario digests and the
  policy-mutation catalogue for the all-L2+ feature store.
- **Fuzz targets and docs** (#333): refreshed open-work counts and docs-site
  testing model.

## 4. Landed in PR #340..#351 (2026-12-25)

- **Supply-chain signing** (#342): RG-18 release artifacts are signed and
  verified with Ed25519; the signed-artifact clause is satisfied and the gate
  now passes.
- **Panic-surface reduction** (#343): example and bench unwrap/expect/panic
  sites converted to error propagation; the outside-tests surface dropped
  from 736 to **232** sites (188 unwrap/expect + 44 `panic!`).
- **Tooling levels** (#344): native LLVM run-pass scenarios for `glyip`
  build/new/run and `test` run-fail lift `TOOL-GLYIP-BUILD`,
  `TOOL-GLYIP-NEW`, `TOOL-GLYIP-RUN` and `TOOL-TEST-RUN-FAIL` to L4;
  **27/84** tooling features now sit at `target_level`.
- **Stdlib coverage** (#345): every previously untested stdlib public item is
  exercised by a passing fixture — **277/277** documented and referenced; RG-21
  now passes.
- **Differential sweep and fixes** (#346..#351): the run-pass sweep compares
  fixtures in parallel and honours each fixture's `//@ backends:` contract;
  `Box<dyn T>` lowers as a fat `{ptr, ptr}` pair; LLVM `Box` deref, inference
  and double-drop miscompiles fixed; stdlib atomic ADTs canonicalize to the
  builtin ids and `from_utf8_lossy(&array)` / `[T; N]::as_ptr` lower; moved-out
  result temporaries clear their drop flag (Rc double-free). RG-02 remains
  failing only on the missing corpus run-pass `-O0` record in
  `ledger/evidence/differential.jsonl`.
- **Docs refresh** (#340) and **style** (#341): prior open-work index and
  post-merge formatting.

## 5. Landed in PR #353..#371 (2026-12-25..26)

- **Panic-surface reduction** (#353, #360, #363): the outside-tests
  unwrap/expect/panic surface dropped from 232 to **67** sites (**43**
  unwrap/expect + **24** `panic!`).
- **Differential corpus** (#354, #358, #366): clean RG-02 fixture evidence
  recorded; a generated-program differential driver added, now **5,000**
  generated programs compared at `-O0` and `-O2` (**10,030** compared programs
  in total, 0 disagreements); throughput work cut per-program link overhead.
  RG-02 still requires 1M generated programs per release candidate.
- **Translation validation** (#359): RG-03 measured — 0 violations over 374
  fixture bodies and **1,000,000** generated MIR bodies, unknown rate within
  5%; the gate now passes.
- **Compile-time budgets** (#356): RG-11 now measures LLVM IR instruction
  counts for 12 benchmarks and passes.
- **Fuzz campaigns** (#361, #367): 16 campaign records totalling 5849.8
  CPU-seconds (**1.6249 CPU-hours**) — still short of the 24 CPU-hours L5
  axis. The newest campaign (round 2, 2026-12-25) is clean across 5 targets,
  so RG-24 passes.
- **Mutation runs** (#362, #368, #369, #371): full unsampled `cargo-mutants`
  runs recorded for all 7 core crates. `glyim-solve` (81.4%) and `glyim-opt`
  (89.6%) clear the 75% bar; five remain below it (`glyim-frontend` 65.4%,
  `glyim-typeck` 19.3%, `glyim-lower` 34.7%, `glyim-borrowck` 69.9%,
  `glyim-layout` 74.1%). The L5 mutation axis is 48.0% (2668 of 5559 mutants
  killed); RG-08 fails.
- **Query cache wiring** (#365; ADR-0017 accepted in #357): `glyim-db` query
  cache wired into the def-map, THIR body and per-body check phases, with
  incremental ≡ clean tests and follow-ups in
  `docs/design/m6-query-cache-wiring.md`. RG-05/RG-14 remain unmeasured.
- **Platform matrix CI** (#355) and **CI repairs** (#364, #370): per-target
  RG-19 evidence artifacts are emitted by CI, but no
  `platform-matrix/evidence.json` has been committed yet, so RG-19 stays
  unmeasured.

## 6. Remaining compiler and stdlib work

- **HRTB region variance**: regions are erased in HIR `Ty`, so a true
  higher-ranked lifetime *variance* mismatch (a signature that mentions only
  in-scope lifetimes but cannot satisfy the bound for all instantiations) is
  still not diagnosed; `glyim-solve::hrtb::check_hrtb` remains
  unit-test-only.
- **Item-scoped bound map**: `task::block_on`'s generic parameter is named
  `Fut` to dodge the crate-wide name-keyed `param_bounds` collision with
  `thread`'s `F: FnOnce` bounds. An item-scoped bound map is future work.
- **Native vs interpreter FFI**: runtime FFI fixtures still pin interpreter
  zero-substitution; native returns real handles/values (condvar, env, fs,
  net, reactor, sync, thread, time). Backend-agnostic replacements exist for
  condvar/env/fs/sync/thread/time, and net/reactor now have LLVM-only native
  fixtures (`swarm_ae_runtime_net_native.g`,
  `swarm_ae_runtime_reactor_native.g`). Remaining GAM-only fixture:
  `swarm_ac_std_fs_run.g` (keeps metadata and zero-substitution assertions;
  metadata values genuinely differ natively).

## 7. Test infrastructure

- The `no-ice` corpus (31 fixtures) carries `//@ feature:`/`//@ backends:`
  tags and its runner emits one `glyim.evidence/1` record per fixture when
  `GLYIM_TEST_EVIDENCE` is set (`compile-fail`, backend `gam`).
- The default fixture timeout is 180 s (`DEFAULT_TIMEOUT_SECS`, was 60 s,
  which flaked on heavy `--with-stdlib` cases under full-suite load);
  `//@ timeout:` still overrides.
- LSP L3: `tests::end_to_end_tests` drives initialize/didOpen/request dispatch
  through the built router with a live analysis driver; the ledger scenario
  `lsp-end-to-end` records it as `run-pass`. The `tests::conformance` group
  is mapped through the `lsp-conformance` scenario. Sixty-six tooling features
  sit at L3 (LSP request/notification routes, ledger, glyip, bench, test
  harness), with sixteen tooling features at L4; 27/84 tooling features are at
  their `target_level`.
- `--with-stdlib` diagnostics are rebased onto fixture lines by the harness
  (`rebase_from_stdlib_prefix`); the CLI itself still compiles stdlib+fixture
  as one shifted file.
- Fuzzing: five cargo-fuzz targets in `fuzz/fuzz_targets/` (`fuzz_parse`,
  `fuzz_parse_tokens`, `fuzz_compile`, `fuzz_compile_smith`,
  `fuzz_mir_passes`); campaign records live in
  `ledger/evidence/fuzz.jsonl` (16 records, 1.6249 CPU-hours) and drive RG-24
  and the L5 fuzz axis.
- Mutation testing: full unsampled runs for the 7 core crates live in
  `ledger/evidence/mutation.jsonl` and drive RG-08 and the L5 mutation axis.

## 8. Readiness gates (plan §3.10)

`ledger gates .`: **14 pass, 5 fail, 5 unmeasured** (24 declared, 0
diagnostics).

- Passing (14): RG-03 optimizer validity, RG-06 diagnostics quality, RG-10 gap
  closure, RG-11 compile-time budgets, RG-12 scaling, RG-13 memory, RG-15
  generated-code performance, RG-16 IDE latency, RG-17 reproducible release,
  RG-18 supply chain, RG-20 spec coverage, RG-21 stdlib, RG-23 stability,
  RG-24 continuous fuzzing.
- Failing (5):
  - **RG-02 backend agreement** — 0 disagreements over 10,030 compared
    programs (fixtures + generated, run-pass + run-fail at `-O0` and `-O2`),
    but only 5,000 generated programs compared against the 1,000,000 required
    per release candidate.
  - **RG-07 panic/unsafe surface** — 67 unwrap/expect/panic sites outside
    tests and the 0-entry panic allow-list (**43** unwrap/expect + **24**
    `panic!`); 0 unsafe items outside the 4-crate unsafe allow-list;
    Miri-clean status is not recorded by any ledger evidence source.
  - **RG-08 test strength** — five core crates below the 75% mutation score
    bar: `glyim-frontend` 65.4%, `glyim-typeck` 19.3%, `glyim-lower` 34.7%,
    `glyim-borrowck` 69.9%, `glyim-layout` 74.1% (`glyim-solve` 81.4% and
    `glyim-opt` 89.6% clear it). The L5 hardening mutation axis is 48.0%
    (2668 of 5559 mutants killed).
  - **RG-09 feature closure** — all core/std features are at L4, but all
    **110** core features are below L5 because the L5 hardening axes are
    unmet: 24 fuzz CPU-hours required vs 1.6249 recorded (5849.8 CPU-seconds
    across 16 campaign records), and 75% mutation kill rate required vs 48.0%
    recorded.
  - **RG-22 tooling** — **27/84** tooling features at `target_level`; **57**
    below (examples: `CODEGEN-BC-EMIT`, `CODEGEN-BC-VM`,
    `TOOL-BENCH-CORPUS-GEN`).
- Unmeasured (5):
  - RG-01 (no ICE — no evidence source records cumulative fuzz CPU-hours for
    this gate), RG-05 (incremental soundness), RG-14 (incremental latency) —
    no evidence source records these gates yet.
  - RG-04 (determinism — measured over 60 cases; missing: two machines).
  - RG-19 (platform matrix — 4/4 required targets have no CI record; CI emits
    per-target artifacts, but no `platform-matrix/evidence.json` is committed
    — produce it with `scripts/platform-matrix-evidence.py`).

## 9. Feature ladder

`STATUS.json` snapshot: **253** features, **1828** evidence records —
L0 0, L1 0, L2 2, L3 67, L4 184, L5 0. L0 and L1 are empty; every core and
std feature is at L4. None at L5: the two hardening axes are still unmet
(fuzz CPU-hours 1.6249 of 24; mutation kill rate 48.0% against 75%).

- **L4 (184)**: 110 core, 49 std, 9 experimental, 16 tooling — the tooling set
  is the CLI emit/flag features, `TOOL-GLYIP-{BUILD,NEW,RUN,TEST}`,
  `TOOL-TEST-DIFFERENTIAL`, `TOOL-TEST-RUN-FAIL` and `TOOL-TEST-RUN-PASS`.
- **L3 (67)**: `LANG-VIEW-TEST-HOST` plus 66 tooling — bench, glyip, ledger,
  LSP and test-harness scenarios.
- **L2 (2, both tooling)**: `CODEGEN-BC-EMIT` and `CODEGEN-BC-VM` — positive
  path recorded, negative/end-to-end scenarios still needed (RG-22).

## 10. Performance workstream (master plan M6-M8)

- Measured and passing: RG-03 optimizer validity (0 translation-validation
  violations over 374 fixture bodies and 1,000,000 generated MIR bodies), RG-11
  compile-time budgets (12 benchmarks within instruction budget), RG-12
  scaling (max fitted exponent 0.358), RG-13 memory (12 corpus programs within
  RSS budget, peak 27760 KiB), RG-15 generated-code performance (10 runtime
  benchmarks vs `cc -O2`, geo-mean ratio 1.655 against a 3.400 budget), RG-16
  IDE latency (p95 diagnostics 2.2 ms, completion 0.1 ms), RG-17 reproducible
  release (2 artifacts bit-identical across 2 builds).
- Partially measured: RG-04 determinism over 60 cases (two-machine check
  missing).
- Measured and failing: RG-08 mutation score (five of seven core crates below
  75%; L5 mutation axis 48.0%), RG-09 L5 fuzz axis (1.6249 of 24 CPU-hours).
- Unmeasured: RG-01 cumulative fuzz CPU-hours, RG-05 incremental soundness,
  RG-14 incremental latency.
- Incremental compiler: query engine accepted in ADR-0017 and the first query
  cache wiring landed (#365; `docs/design/m6-query-cache-wiring.md`).
  Remaining: per-body typeck memoization, HIR/mono queries, persisted
  `Database`, parallel phases, separate compilation, precompiled stdlib,
  `glyip` v2 DAG scheduler, verified optimizer tiers.
- Forge is now the build backend (`forge build`), with the shared store.

## 11. Process

- 193-findings audit register: 138/193 closed-or-witnessed (71.5%).
- Gap registry: 0 open gaps (RG-10 pass); new defects must be filed as
  witnessed gaps via `ledger gaps open`.
