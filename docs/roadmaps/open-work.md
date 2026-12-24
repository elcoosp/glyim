# HANDOFF - what is left to do

> Maintainer-requested TODO ledger (2026-12-21). The readiness ledger
> (`STATUS.md`, `ledger next`, `ledger gates`) remains the authoritative
> source of truth; this file is a human-readable index of open work that the
> ledger cannot yet express (unfiled defects, design decisions, blocked
> features). Delete or fold into the ledger when the gap protocol covers it.

## 1. Compiler defects (root-caused, not fixed)

### 1.1 `Rc` ICE on the LLVM backend (top priority)
- Fixed (2026-12-24). Root cause was the opposite of the earlier note: the
  path-call resolver re-registered the impl's signature with *fresh inference
  vars*, so the second call's `FnDef` substitution could never align with the
  stale template and zonked to `[UNKNOWN]`. It now only re-registers when the
  substituted parameters are fully concrete (`crates/glyim-typeck/src/unify.rs`).
  Three further latent bugs surfaced once the ICE was gone and are fixed with
  it: generic-body `mem::size_of`/`align_of`/`needs_drop` folding in
  monomorphization, one-argument builtin `new` constructors (`Cell::new` /
  `UnsafeCell::new`) storing their argument instead of zeroing the destination,
  and `Rc` strong-count/deref reads on the native backend.
- Witnesses: `swarm_ad_alloc_rc_run.g` (now passes on the LLVM backend too),
  `lang_generic_layout_intrinsics.g`, `std_cell_new_value.g`, `std_rc_deref.g`.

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
- Fixed (2026-12-24). The builtin's error parameter is now concrete (`Result<&str, ()>`),
  so the destination no longer zonks to `Result<&str, UNKNOWN>` (the `dst={}` shape).
  The LLVM intrinsic table gained a slice-shaped `(str AdtId, "from_utf8")` arm:
  it extracts the `{ptr, len}` fat pointer, validates via `glyim_str_is_utf8`, and
  builds `Result::Ok(&str)` / `Result::Err(())`. Witness
  `run-pass/behavior/swarm_ad_str_from_utf8.g` now exits 42 on GAM and LLVM.

### 1.4 Overloaded `Deref` as a place
- Fixed (2026-12-24) for reads and writes. `place_deref` now lowers the real
  `Deref::deref(&base)` call — resolved structurally via
  `TyCtx::deref_method_for` (the dispatch table is keyed by the impl's
  `Rc<Param(0)>` template) — and reads through the returned reference. The
  unary `*base` rvalue path goes through it too. Witness `std_rc_deref.g`
  (`*rc + 23` = 42 on GAM and LLVM).
- Writes (`*base = v`, `*base += 1`) lower their LHS with a write flag; when
  the type has an overloaded `DerefMut`, `place_deref` calls
  `DerefMut::deref_mut(&mut base)` (resolved via
  `TyCtx::deref_mut_method_for`) and writes through the returned `&mut`
  place. The interpreter's `write_place_frame` now appends the reference's
  own projection when writing through a `Ref`, so `*r = v` on a field
  reference (`&mut self.value`) lands in the field. Witness
  `std_core_derefmut_write.g` (`*w = 40; *w += 1` = 42 on GAM and LLVM).

### 1.5 HRTB syntax is wired; region variance is still erased
- `for<'a>` now parses in type and bound positions, lowers to
  `TypeRef::For`/`TraitBound::lifetimes`, resolves to the inner `FnPtr`, and
  the higher-ranked `Fn` bound is registered for call typing.
- Typeck validates HRTB lifetime scopes (`T0001` for an out-of-scope lifetime,
  e.g. `for<'a> Fn(&'a i32) -> &'b i32`) and checks concrete
  `fn(..) : for<'a> Fn(..)` signature shapes. Positive witness:
  `compile-pass/compiler_solve_hrtb_for_binder.g`; negative witness:
  `compile-fail/swarm_t_solve_hrtb_negative.g` (now a real `T0001`).
- Remaining: regions are erased in HIR `Ty`, so a true higher-ranked lifetime
  *variance* mismatch (a signature that mentions only in-scope lifetimes but
  cannot satisfy the bound for all instantiations) is still not diagnosed;
  `glyim-solve::hrtb::check_hrtb` remains unit-test-only.

### 1.6 `&F` call-through-reference at runtime
- Fixed (2026-12-24). The interpreter derefs a `Ref` callee before unpacking
  the closure; LLVM codegen peels the reference with a `Deref` projection; and
  the call site now records `F := closure` for a `&F` formal (previously the
  generic substitution was dropped, leaving `Param(0)` in the monomorphized
  body). Witness `lang_closure_ref_call.g` (GAM and LLVM exit 3).

## 2. Blocked stdlib modules (restored)
- `net`, `thread`, `sync`, and `task` are back in both assembled standard
  libraries (`MINIMAL_PUBS` / `FULL_PUBS`); `task` gained a `std_source` arm.
  Run-pass fixtures: `std_net_addr_run.g`, `std_thread_ids_run.g`,
  `std_sync_mutex_run.g`, `std_task_block_on_run.g`.
- Compiler fixes made along the way: generic-receiver trait method signatures
  resolve `Self::Assoc` through the receiver type parameter's bounds, and
  lowering peels references by the current place type for field/index chains
  (`self.field[0]`, `self.a.b`).
- Remaining: `task::block_on`'s generic parameter is named `Fut` to avoid the
  crate-wide name-keyed `param_bounds` collision with `thread`'s
  `F: FnOnce` bounds; an item-scoped bound map is still future work. Live
  FFI calls in `net`/`thread` still diverge between interpreter and native
  (see §3).

## 3. Native vs interpreter divergences
- Runtime FFI fixtures still pin interpreter zero-substitution; native
  returns real handles/values (condvar, env, fs, net, reactor, sync, thread,
  time). Backend-agnostic replacements exist for condvar/env/fs/sync/thread/time.
- `STD-STD-PROCESS` (fixed): LLVM now builds the `{ptr, len}` fat pointer when
  `Rvalue::Ref` coerces `&Vec<T>`/`&String` to `&[T]`/`&str`, so
  `Output::stdout().len()` agrees. `swarm_y_std_process_run.g` is `gam, llvm`.
- `STD-STD-FS` (fixed): `fs::OpenOptions::to_flags` now matches the runtime's
  `FS_O_*` bits (RDONLY=0, WRONLY=1, RDWR=2, APPEND=4, CREAT=8, TRUNC=16,
  EXCL=32), and the same slice/str coercion fix covers `Error::message()`.
  New backend-agnostic `swarm_af_std_fs_run.g` is `gam, llvm`.
- Remaining GAM-only fixtures: `swarm_ac_std_fs_run.g` keeps the
  metadata and zero-substitution assertions (metadata values genuinely differ
  natively); net/reactor runtime fixtures still need LLVM forms.

## 4. Test infrastructure
- The `no-ice` corpus (31 fixtures) carries `//@ feature:`/`//@ backends:` tags
  and its runner emits one `glyim.evidence/1` record per fixture when
  `GLYIM_TEST_EVIDENCE` is set (`compile-fail`, backend `gam`).
- The default fixture timeout is 180 s (was 60 s, which flaked on heavy
  `--with-stdlib` cases under full-suite load); `//@ timeout:` still overrides.
- LSP L3: `tests::end_to_end_tests` drives initialize/didOpen/request dispatch
  through the built router with a live analysis driver; the ledger scenario
  `lsp-end-to-end` records it as `run-pass` for the exercised features. The
  `tests::conformance` group is mapped through the `lsp-conformance` scenario.
- `--with-stdlib` diagnostics are now rebased onto fixture lines by the harness
  (line-based, since expansion re-serializes the token stream); the CLI itself
  still compiles stdlib+fixture as one shifted file.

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
- 6 features remain at L0: the blocked stdlib modules (`STD-STD-NET`,
  `STD-STD-SYNC`, `STD-STD-TASK`, `STD-STD-THREAD`), `TOOL-METRICS-RATCHET`
  and `TOOL-TEST-MOCKS`.
- Recent advances: LSP 17 features to L2, glyip 8 to L2, bench 4 to L2, then
  LSP/ledger/CLI tooling scenarios (22 features to L2, 6 to L1; scenarios in
  `tools/glyim-ledger/src/run.rs`). The remaining L1 tooling features
  (`TOOL-CLI-DEBUG-INFO`, `TOOL-CLI-OPT-LEVEL`, `TOOL-LSP-CODE-ACTIONS`,
  `TOOL-LSP-DIAG`, `TOOL-LSP-FOLDING`, `TOOL-LSP-FORMAT`, `TOOL-LSP-GOTO-DEF`,
  `TOOL-LSP-HOVER`, `TOOL-LSP-REFERENCES`) have positive coverage only and
  need negative scenarios to reach L2.

## 7. Performance workstream (master plan M6-M8)
- Query-based incremental compiler, parallel phases, separate compilation,
  precompiled stdlib, `glyip` v2 DAG scheduler, verified optimizer tiers - the
  bulk of the performance plan is not started.
- Forge is now the build backend (`forge build`), with the shared store.

## 8. Process
- 193-findings audit register: 138/193 closed-or-witnessed (71.5%).
- Open defects above are not yet in the gap registry; filing them requires
  witness fixtures plus `ledger gaps open` (and will cap affected features).
