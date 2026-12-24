# Open work — what is left to do

> Maintainer-requested TODO index (started 2026-12-21, refreshed 2026-12-24
> after PR #300). The readiness ledger (`STATUS.md`, `STATUS.json`,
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

## 2. Remaining compiler and stdlib work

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
  condvar/env/fs/sync/thread/time. Remaining GAM-only fixtures:
  `swarm_ac_std_fs_run.g` (keeps metadata and zero-substitution assertions;
  metadata values genuinely differ natively); net/reactor runtime fixtures
  still need LLVM forms.

## 3. Readiness gates (plan §3.10)

`ledger gates .`: **1 pass, 1 fail, 22 unmeasured**.

- Passing: RG-10 (gap closure — 0 open class-a/class-b gaps, 0 witness debt).
- Failing: RG-09 (feature closure) — **14 core/std features below L4**:
  `COMPILER-PROC-MACRO-ABI`, `COMPILER-PROC-MACRO-LOADER`,
  `COMPILER-TI-OCCURS`, `LANG-MACRO-PROC-DECL`, `RUNTIME-FFI-NET`,
  `RUNTIME-FFI-REACTOR`, `STD-ALLOC-GLOBALALLOC`, `STD-ALLOC-RC`,
  `STD-STD-FS`, `STD-STD-NET`, `STD-STD-PROCESS`, `STD-STD-SYNC`,
  `STD-STD-TASK`, `STD-STD-THREAD`.
- Unmeasured (22): RG-01..08, 11..24 — fuzzing CPU-hours, differential
  agreement, optimizer translation validation, determinism, incremental
  soundness, diagnostics quality, panic/unsafe surface, test strength,
  compile-time budgets, scaling, RSS, incremental latency, generated-code
  performance, IDE latency, reproducible release, supply chain, platform
  matrix, spec coverage, stdlib, tooling, stability, continuous fuzzing.

## 4. Feature ladder

`STATUS.json` snapshot: **253** features, **1674** evidence records —
L0 6, L1 16, L2 62, L3 9, L4 160, L5 0. None at L5: L5 needs fuzz
CPU-hours, mutation kill rate, translation validation and spec coverage, all
unmeasured.

- **L0 (6)**: `STD-STD-NET`, `STD-STD-SYNC`, `STD-STD-TASK`,
  `STD-STD-THREAD` — restored in source with `gam, llvm` run-pass fixtures,
  but no evidence records tagged to those features are in
  `ledger/evidence/test.jsonl` yet, so they stay at L0 until
  `ledger compute` sees them; plus `TOOL-METRICS-RATCHET` and
  `TOOL-TEST-MOCKS`.
- **L1 (16)**: `STD-ALLOC-GLOBALALLOC`, `TOOL-BENCH-COUNTING-ALLOC`,
  `TOOL-CLI-DEBUG-INFO`, `TOOL-CLI-OPT-LEVEL`, `TOOL-GLYIP-RUN`,
  `TOOL-GLYIP-TEST`, `TOOL-LSP-CODE-ACTIONS`, `TOOL-LSP-DIAG`,
  `TOOL-LSP-FOLDING`, `TOOL-LSP-FORMAT`, `TOOL-LSP-GOTO-DEF`,
  `TOOL-LSP-HOVER`, `TOOL-LSP-REFERENCES`, `TOOL-TEST-COMPILE-PASS`,
  `TOOL-TEST-PROP`, `TOOL-TEST-SNAPSHOT`.
- Recent advances: LSP 17 features to L2, glyip 8 to L2, bench 4 to L2, and
  the LSP/ledger/CLI tooling scenarios (22 features to L2, 6 to L1; scenarios
  in `tools/glyim-ledger/src/run.rs`). The tooling L1 entries have positive
  coverage only and need negative scenarios to reach L2.

## 5. Test infrastructure

- The `no-ice` corpus (31 fixtures) carries `//@ feature:`/`//@ backends:`
  tags and its runner emits one `glyim.evidence/1` record per fixture when
  `GLYIM_TEST_EVIDENCE` is set (`compile-fail`, backend `gam`).
- The default fixture timeout is 180 s (`DEFAULT_TIMEOUT_SECS`, was 60 s,
  which flaked on heavy `--with-stdlib` cases under full-suite load);
  `//@ timeout:` still overrides.
- LSP L3: `tests::end_to_end_tests` drives initialize/didOpen/request dispatch
  through the built router with a live analysis driver; the ledger scenario
  `lsp-end-to-end` records it as `run-pass`. The `tests::conformance` group
  is mapped through the `lsp-conformance` scenario.
- `--with-stdlib` diagnostics are rebased onto fixture lines by the harness
  (`rebase_from_stdlib_prefix`); the CLI itself still compiles stdlib+fixture
  as one shifted file.

## 6. Performance workstream (master plan M6-M8)

- Query-based incremental compiler, parallel phases, separate compilation,
  precompiled stdlib, `glyip` v2 DAG scheduler, verified optimizer tiers — the
  bulk of the performance plan is not started.
- Forge is now the build backend (`forge build`), with the shared store.

## 7. Process

- 193-findings audit register: 138/193 closed-or-witnessed (71.5%).
- The defects fixed in PR #300 are not in the gap registry (they were
  closed by the fix); new defects must be filed as witnessed gaps via
  `ledger gaps open`.
