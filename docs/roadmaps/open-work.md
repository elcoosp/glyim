# HANDOFF - what is left to do

> Maintainer-requested TODO ledger (2026-12-21). The readiness ledger
> (`STATUS.md`, `ledger next`, `ledger gates`) remains the authoritative
> source of truth; this file is a human-readable index of open work that the
> ledger cannot yet express (unfiled defects, design decisions, blocked
> features). Delete or fold into the ledger when the gap protocol covers it.

## 1. Compiler defects (root-caused, not fixed)

### 1.1 `Rc` ICE on the LLVM backend (top priority)
- Symptom: `[X0000] fn type lowering failed: fn_abi_of failed: UnknownType(Ty(0))`
  compiling `Rc::new`/`Cell::new` on the LLVM backend (`--with-stdlib`).
- Confirmed chain: trait-method registration stores `Ty::UNKNOWN` as the self
  parameter (`crates/glyim-typeck/src/lib.rs:663`, by design - it records the
  receiver kind only) -> the value is interned into `Substitution(96) = [UNKNOWN]`
  -> mono enqueues `FnDefId(707)`/`FnDefId(654)` with it -> `fn_abi_of` ICEs.
- Ruled out by experiment: blanket-impl fallback guards, index-0 restriction,
  fresh inference fill for unconstrained call params, receiver-preference in
  the devirtualizer, `place_deref` UNKNOWN fallback.
- Suggested fix: never intern an unresolved type into a callee substitution -
  sanitize at the point a `MethodDef` signature becomes a `FnDef` substitution
  (replace unresolved entries with the concrete receiver or a fresh variable).
- Witness to keep: `swarm_ad_alloc_rc_run.g` under `GLYIM_TEST_REAL_LLVM=1`,
  plus `swarm_aa_solve_auto_traits_run.g` (fixed).

### 1.2 `Box<T>` is modelled by value — FIXED (2026-12-24)
- `Box<T>`'s field is now a real `*mut T` (layout pointer-sized).
- Lowering: `*box` is `[Field(0), Deref]`; LLVM `Box::new` allocates via
  `glyim_alloc` and stores the payload, with the box value lowered as a pointer;
  the interpreter `Box::new` stores the payload in a heap slot (`StaticPtr`).
- By-value cycles (`struct N { next: N }`) still report `T0001 recursive type
  has infinite size`; the infinite-size check now happens before structural
  LLVM type lowering so it does not stack-overflow.
- Run-pass witnesses: `run-pass/behavior/box_pointer_recursive.g` (`Option<Box<N>>`
  recursive type) and `box_heap_slot.g`; layout unit test in `glyim-layout`.

### 1.3 `str::from_utf8` LLVM lowering
- `X0000 unsupported intrinsic from_utf8 receiver/destination shape
  (recv={ptr,i64}, dst={})`.
- The builtin returns `Result<&str, E>` with `E` unconstrained; it zonks to an
  error type. The intrinsic gate (`crates/glyim-codegen-llvm/src/lower.rs:7843`)
  keys only on `(String AdtId, "from_utf8")` and reads a Vec header.
- Done so far: typeck freshens output-only params; interpreter models the call
  (`(1061, "from_utf8")`), witness `run-pass/behavior/swarm_ad_str_from_utf8.g`.
- Remaining: give the builtin a concrete error type and implement slice-shaped
  lowering (or decline cleanly and give the stub a real body).

### 1.4 Overloaded `Deref` as a place
- `place_deref` now evaluates non-Box/non-Vec ADTs into a temporary
  (`crates/glyim-lower/src/lower_rvalue.rs`), removing the malformed
  `Place{ADT,[Deref]}` that made `Place::ty` log and the LLVM backend ICE.
- Still wrong semantically: the temporary holds the raw pointer field, not the
  pointee (`*rc` on `Rc<i32>` yields the pointer, not the value). Needs
  lowering of the real `Deref::deref` call (the deref registry stores only the
  target type, not the impl method `DefId`).
- Same for `DerefMut`: writes land in the temporary.

### 1.5 HRTB is unwired
- `for<'a>` is rejected by the parser (P0001).
- `check_hrtb` is referenced only from `glyim-solve` tests, never from
  typeck/lower/hir.
- Lifetime mismatches are broadly accepted (see `swarm_t_solve_hrtb_negative.g`).

### 1.6 `&F` call-through-reference at runtime
- Typeck now peels `Ref` before classifying the callee, but the interpreter
  aborts when executing a call through a `Ref` receiver.

### 1.7 Extern-call argument checking holes
- Wrong pointer *types* are accepted (only ground scalar-vs-pointer and arity
  are diagnosed).
- `String` ADT spelling passed to a pointer parameter is accepted.
- `FnPtr` callee path checks arity only, never argument types.
- Unsuffixed integer literals are accepted for any integer parameter.

## 2. Blocked stdlib modules
- `net`, `thread`, `sync`, `task` are excluded from the minimal stdlib
  (`MINIMAL_PUBS`), and `--with-full-stdlib` is only a doc-comment mention.
  Their ledger features are stuck at L0/L1.
- `thread`/`task` also depend on each other, so restoring them needs the
  `from_utf8` work above.

## 3. Native vs interpreter divergences (fixtures are GAM-only)
- Runtime FFI fixtures assert interpreter zero-substitution; native returns
  real handles/values (condvar, env, fs, net, reactor, sync, thread, time).
  Backend-agnostic replacements exist for condvar/env/fs/sync/thread/time.
- `STD-STD-PROCESS`: `Output::stdout().len()` differs natively (exit 4 vs 42).
- `STD-STD-FS`: native exit 1 vs 42.

## 4. Test infrastructure
- The `no-ice` corpus has no evidence records at all (31 fixtures).
- The 60 s default fixture timeout flakes under full-suite load; consider a
  higher default or per-fixture `//@ timeout:` on heavy `--with-stdlib` cases.
- `--with-stdlib` diagnostics are now rebased onto fixture lines by the harness
  (line-based, since expansion re-serializes the token stream); the CLI itself
  still compiles stdlib+fixture as one shifted file.
- LSP L3 needs end-to-end request-execution tests; the `tests::conformance`
  group is not yet mapped to features.

## 5. Readiness gates (plan §3.10)
- Passing: RG-10 (gap closure).
- Failing: RG-09 (feature closure - 32 core/std features below L4).
- Unmeasured (22): RG-01..08, 11..24 - fuzzing CPU-hours, differential
  agreement, optimizer translation validation, determinism, incremental
  soundness, diagnostics quality, panic/unsafe surface, test strength,
  perf/RSS budgets, LSP latency, reproducible release, supply chain,
  platform matrix, spec coverage, stdlib, tooling, stability, continuous fuzzing.

## 6. Feature ladder
- 253 registered features; most target L5. None at L5: L5 needs fuzz CPU-hours,
  mutation kill rate, translation validation and spec coverage, all unmeasured.
- ~65 features remain at L0 (mostly tooling without scenarios).
- Recent advances: LSP 17 features to L2, glyip 8 to L2, bench 4 to L2
  (scenarios in `tools/glyim-ledger/src/run.rs`).

## 7. Performance workstream (master plan M6-M8)
- Query-based incremental compiler, parallel phases, separate compilation,
  precompiled stdlib, `glyip` v2 DAG scheduler, verified optimizer tiers - the
  bulk of the performance plan is not started.
- Forge is now the build backend (`forge build`), with the shared store.

## 8. Process
- 193-findings audit register: 138/193 closed-or-witnessed (71.5%).
- Open defects above are not yet in the gap registry; filing them requires
  witness fixtures plus `ledger gaps open` (and will cap affected features).
