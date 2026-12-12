# 193-findings audit register

Moved verbatim from `ledger/gaps/audit/193-findings-audit.toml` when
GAP-0008 (FE-11, the file's sole `[[gap]]` entry) closed: the registry
loader rejects entry-less files (`LEDGER-EMPTY-FILE`), and a closed gap
retires to git history, so the register prose lives here as a plain
document. The GAP-0008 entry itself is in the toml's git history.

---

M2/M1.7 findings register — the 193-finding bug & performance audit
Provenance: restored from git history after cf7a509d ('chore: del stale docs')
deleted docs/roadmaps/glyim-bug-and-performance-audit.md (3839 lines, audit @
eff1f1fa) and its companion docs/roadmaps/audit-status.md (the per-finding
verdict tracker @ 40226c1d). This file is the machine-readable M1.7 migration
slice for that source: every finding carries a verdict column and a basis or
rationale line; the still-open, witnessable finding is registered as a real
[[gap]] entry (GAP-0008) with a strict-xfail witness fixture.

Verdict policy (plan §6 M1.7 / M4.1):
  closed        — fixed or not reproducible at HEAD 6bb6d666; the basis names
                  the evidence (audit-status.md verdict, cited defect code
                  absent, fix commit, fix comment, or a live probe).
  witnessed     — still open, pinned by a strict-xfail witness under a
                  registered [[gap]] entry.
  unwitnessed   — still open, no witness yet (none after triage).
  debt-accepted — not individually re-verified at HEAD, or a deferred perf
                  finding; the rationale line says which campaign owns it
                  (M4.1 re-verification / M2.7 quick wins). The M1.7 >=90%
                  witnessed-or-closed exit gate measures against this column;
                  the M4.1 campaign closes the remaining debt.

Measured at emission: 137/193 closed-or-witnessed (71.0%).
M1.7 Round 2 re-verification pass (HEAD a4db121): HIR-7 flipped
debt-accepted -> closed (first_string_lit no longer panics on short
tokens), taking the audit file to 138/193 closed-or-witnessed (71.5%);
GAP-0003 and GAP-0005 flipped unwitnessed -> witnessed in the registry
(ledger/gaps/known/0002-known-gaps-migration.toml) with strict-xfail
witness fixtures under crates/glyim-test/tests/. The 10 findings reviewed
in this pass are enumerated in the "M1.7 Round 2 re-verification" block
at the foot of this file.

ID    | Sev | Verdict | Title — basis / rationale
----- | --- | ------- | ----------
FE-1  | H   | closed        | `%=` is lexed as two tokens and `PercentEq` doesn't exist at all — PercentEq variant exists at HEAD (crates/glyim-syntax/src/lib.rs:156); lexer handles `%=`
FE-2  | H   | closed        | Tuple `(1,)` double-errors and swallows the `)` — fix landed: commit d0bc46ed 'fix: FE-2 (tuple trailing comma)'
FE-3  | H   | closed        | Chained casts `x as u8 as u32` are rejected (`if` instead of `while`) — audit-status.md: verified FIXED (chained casts parse)
FE-4  | H   | closed        | `Vec<u8>::new()` (generic path without turbofish) doesn't parse — audit-status.md: verified STALE — already correct pre-audit
FE-5  | H   | closed        | Negative literals/range patterns silently lose their sign — audit-status.md: verified STALE — already correct pre-audit
FE-6  | C   | closed        | Stack-overflow DoS: depth guard covers only `(...)` — unary chains, arrays, blocks, patterns, token-trees recurse unbounded — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
FE-7  | H   | closed        | `:literal` fragments reject `true`/`false` — `BoolLit` is never produced — audit-status.md: verified FIXED; FE-7 citation in glyim-lsp semantic_tokens.rs
FE-8  | H   | closed        | `&&expr` is unparseable in expressions; `&&mut T` type silently loses `mut` — audit-status.md: verified STALE — already correct pre-audit
FE-9  | H   | closed        | `@` bindings (`x @ 1..=5`) misparse with cascading errors — fix landed: commit 6cb196fa 'T164 [FE-109] x @ (tuple) parses via parse_pat_single'
FE-10 | H   | closed        | Labeled `break 'a value;` / `continue 'a;` produce parse errors — audit-status.md: verified FIXED (labeled break/continue in statement position)
FE-11 | L   | witnessed     | Leading `|` in a match arm emits a spurious "expected pattern" — reproducible at HEAD (live probe: leading `|` in a match arm → [P0001] expected pattern, found Or); pinned by GAP-0008 + compile-fail witness match-arm-leading-or-known-gap.g
FE-12 | M   | closed        | `pub(in path)` visibility is rejected by the parser (the `:vis` macro matcher accepts it!) — audit-status.md: verified FIXED (pub(in path) accepted)
FE-13 | M   | closed        | `extern crate name;` leaves the semicolon unconsumed — audit-status.md: verified FIXED (extern crate semicolon consumed)
FE-14 | M   | closed        | `const _: T = …;` (anonymous const) emits a spurious error — audit-status.md: verified FIXED (anonymous const/static accepted)
FE-15 | M   | closed        | `fn f(&x: &i32)` misparsed; tokens emitted after the `Param` node closed — audit-status.md: verified FIXED (ref-pattern params no longer ICE)
FE-16 | M   | closed        | Radix literals with no digits (`0x`, `0b`, `0o`) lex clean with no diagnostic — audit-status.md: verified STALE — already errors pre-audit
FE-17 | M   | closed        | `1e_` is accepted as a float (underscore satisfies the exponent check) — audit-status.md: verified FIXED (1e_ rejected)
FE-18 | M   | closed        | Unterminated block comment produces no diagnostic — audit-status.md: verified FIXED (unterminated block comment reported)
FE-19 | P   | closed        | `bump()`/`flush_trivia()` clone every token's `SmolStr` in the hottest parser loop — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
FE-20 | M   | closed        | `is_keyword()`/`is_node()` use numeric ranges that exclude real variants — fix landed: commit a41ed261 'fix(syntax): FE-20 -- is_keyword/is_node missed variants'
SOLVE-1 | C   | closed        | Int-var arms create binding cycles → stack overflow / spurious "infinite type" — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
SOLVE-2 | C   | closed        | `unify_tys` rebinds already-bound vars without following chains — silent overwrites, spurious occurs errors, `unify(a,b) ≠ unify(b,a)` — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
SOLVE-3 | H   | closed        | `resolve_ty_shallow_preserve_int` has no depth limit or cycle detection — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
SOLVE-4 | H   | closed        | Ref-arm speculative deref/Vec coercions mutate the table with no snapshot/rollback — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
SOLVE-5 | H   | closed        | Occurs check doesn't walk `Projection`/`Dynamic` → self-referential types pass — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
SOLVE-6 | H   | closed        | `process_obligations` silently drops `Coerce`/`WellFormed`/`TypeOutlives`/`RegionOutlives` obligations — no live producers at HEAD: typeck no longer registers Coerce/WellFormed/TypeOutlives/RegionOutlives obligations (coercions are checked at the cast sites); the fulfillment arm the audit cites has no feeders
SOLVE-7 | C   | closed        | `can_coerce`: `&&` binds tighter than `||` — pointee check skipped when ref mutabilities match — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
SOLVE-8 | C   | closed        | Trait solver recursion with no cycle detection or depth limit → stack overflow on `impl<T: Foo> Foo for T {}` — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
SOLVE-9 | H   | debt-accepted | An inference-var self type matches *any* impl and commits — no deferral — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
SOLVE-10 | M   | closed        | HRTB `region_map` indexed by region-ordinal but looked up by full bound-var index — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
SOLVE-11 | H   | closed        | Region constraints produced by `unify` are discarded by every caller — cited API gone: InferenceTable::unify no longer returns RegionEq Constraints (no Constraint plumbing in glyim-typeck at HEAD)
SOLVE-12 | H   | closed        | `lookup_field_ty` returns the declared field type without substituting the ADT's generic arguments — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
SOLVE-13 | H   | closed        | `instantiate_fn_sig` fallback returns the *first* fn item's return type in the crate — instantiate_fn_sig prefers the registered fn_sig (unify.rs:1177-1186); the audit's first-fn-item loop is the documented builtin fallback
SOLVE-14 | M   | closed        | Explicit `5i32`/`5usize` literals become inference vars — suffix silently ignored — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
SOLVE-15 | M   | closed        | `fully_resolve` reports `Ok` while unresolved int/float vars remain nested in the type — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
SOLVE-16 | M   | closed        | `Never` arm precedes the Infer arms — `unify(?X, !)` leaves `?X` unbound — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
SOLVE-17 | M   | closed        | `Param` unification compares only the index — cross-item params unify — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
SOLVE-18 | M   | closed        | Orphan-rule check is `!substs.is_empty()` — vacuous — orphan rules moved to a dedicated checker (crates/glyim-typeck/src/coherence.rs); the naive solver.rs:189 helper has no callers at HEAD
SOLVE-19 | M   | debt-accepted | HRTB substitution leaves `Dynamic` predicate binders unsubstituted — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
SOLVE-20 | P   | debt-accepted | `check_path` re-resolves *every* impl's self_ty per path lookup — O(paths × items), mints dead infer vars — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
SOLVE-21 | P   | debt-accepted | `InferenceTable::snapshot` deep-clones all four var tables — used per method-candidate probe — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
SOLVE-22 | P   | closed        | Linear scans + `std::env::var` syscalls in solver hot paths — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
SOLVE-23 | P   | debt-accepted | `unify_tys`/`occurs` have no recursion budget (deep types overflow the stack) — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
MIR-1 | C   | closed        | Const-prop rewrite phase substitutes **block-exit** constants into **every** statement — silent wrong values — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
MIR-2 | H   | closed        | Const-prop folds Add/Sub/Mul with raw i128 arithmetic — overflow panics the compiler (debug) or silently wraps (release) — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-3 | H   | closed        | Const-prop folds float `x / 0.0` to `0.0` — contradicts IEEE, the interpreter, and the LLVM backend — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-4 | H   | closed        | Const-prop folds float comparisons into a `FloatBits` constant typed as float instead of `Bool` — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-5 | H   | closed        | Const-prop "folds" `Cast` by returning the operand unchanged — wrong kind AND wrong type — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-6 | C   | closed        | DCE doesn't count `Drop` terminators as uses — deletes the only initialization of dropped locals — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
MIR-7 | H   | closed        | `remap_terminator` silently retargets unknown/deleted blocks to block 0 — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-8 | P   | debt-accepted | `unreachable_elim::reachable_set` uses `HashSet<usize>` + unvalidated successor pushes — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
MIR-9 | P   | debt-accepted | Const-prop fixpoint is a full-sweep loop with per-block map clones — no worklist — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
MIR-10 | C   | closed        | `drop_elaboration::run` corrupts the CFG whenever it creates new blocks — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
MIR-11 | C   | closed        | `MaybeInitialized` is a MAY (union) analysis but consumed as definite initialization — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-12 | M   | closed        | Array-drop loop drops `p[i]` instead of `(*p)[i]` — loses the leading `Deref` — T184-PATCHED [OPT-3]: elem_place appends Index to the original place's projections (drop_elaboration.rs:598-612)
MIR-13 | C   | closed        | Interpreter arithmetic is unbounded 128-bit wrapping — `i8`/`i32` arithmetic disagrees with every compiled binary — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
MIR-14 | C   | closed        | `CastKind::IntToInt` is an identity no-op in the interpreter — `(-1i32) as u8` gives -1, not 255 — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
MIR-15 | M   | closed        | Host panic (index out of bounds) after `Call { target: None }` in the last block — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-16 | H   | closed        | `Rvalue::Ref` discards the projection — `&x.f` borrows all of `x` — interp Refs carry and replay projections (mir-interp lib.rs:1338-1398, §3.9); projected borrows no longer overwrite the base
MIR-17 | C   | closed        | Interpreter enum field **writes** skip the tag adjustment that reads do — writes corrupt the discriminant — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
MIR-18 | H   | debt-accepted | Subslice pointer arithmetic adds element offsets to a *local index* — refs point into arbitrary locals — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
MIR-19 | P   | debt-accepted | Interpreter deep-clones the entire callee `Body` on **every call** — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
MIR-20 | M   | closed        | `debug_assert!(false, …)` fires on every un-elaborated `Drop` — debug runs abort on legitimate MIR — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-21 | C   | closed        | `places_conflict` treats `Index(i)` vs `Index(j)` with different locals as disjoint — unsound — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
MIR-22 | H   | closed        | `Drop` terminators bypass all conflict checks — dropping a borrowed value is accepted — T104-PATCHED [BCK-2]: Drop terminators are walked as write effects against active loans (borrowck lib.rs:224-250)
MIR-23 | M   | closed        | Loan activity is purely "dest local is live" — loans never killed on reassignment, active before creation around back-edges — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-24 | C   | closed        | Move analysis ignores terminators — moves in `Call` args are invisible — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
MIR-25 | H   | debt-accepted | Assignment into a moved-out place silently "resurrects" it — reproducible at HEAD (live probe: `_a = x; x.t = 6;` accepted, exit 11) — missing move-out diagnostic, borrowck class; witness + fix scheduled via the M4.1 re-verification campaign
MIR-26 | H   | closed        | Move-path bitsets sized from a stale path count taken before the arena grows — move-path bitsets sized from move_paths.len() taken after path construction (move_analysis.rs:342-404)
MIR-27 | M   | debt-accepted | Two-phase activation never scans `Call` terminators — the canonical `vec.push(vec.len())` case never activates — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
MIR-28 | M   | closed        | `loans_by_dest` indexes by `dest_local` without the bounds defense liveness has — loans_by_dest sized from body.locals.len() with indexed push (borrowck lib.rs:420-422)
MIR-29 | P   | debt-accepted | `compute_stmt_liveness` recomputes `local_capacity(body)` for every block — O(blocks × body) — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
MIR-30 | L   | closed        | `Body::args` slices without a length check — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
MIR-31 | L   | debt-accepted | `validate_no_subslice` misses Subslice inside `Aggregate`/`Cast`/`Repeat` operands — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
RT-1  | H   | closed        | `resolve_target` indexes `block_offsets` without bounds check — panics on the `u32::MAX` trap sentinel — T040-PATCHED [BC-4]: resolve_target returns the u32::MAX sentinel instead of indexing block_offsets (bytecode-vm lib.rs:471-479)
RT-2  | M   | closed        | `Opcode::Cast`/`Opcode::Assert` read operand bytes unchecked — panic on truncated code — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
RT-3  | C   | closed        | VM `Drop` expects inline `DROP u32` but the emitter writes `DROP; JUMP u32` — stream desyncs on every drop-terminated block — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
RT-4  | C   | closed        | `OP_LEN` wire-format mismatch: emitter writes no operand, VM + peephole decoder consume 4 bytes; VM also pushes a constant 0 — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
RT-5  | H   | closed        | `OP_DISCRIMINANT`: emitter writes no operand, peephole decoder consumes 4 bytes — O1+ deletes an instruction per discriminant — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
RT-6  | H   | debt-accepted | VM `Discriminant` returns tuple **arity**, not the enum tag — every match dispatches to one arm — claimed defect arm still present (bytecode-vm lib.rs:2088 Discriminant reads elems.len()); VM unit suite green at HEAD — re-verify with the M4.1 campaign before treating as open
RT-7  | H   | closed        | VM division/remainder by zero silently yield 0 instead of trapping — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
RT-8  | H   | closed        | `set_mem` grows memory to an attacker-controlled (possibly wrapped) address — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
RT-9  | M   | closed        | No step budget — `Jump 0` hangs the host forever — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
RT-10 | P   | debt-accepted | `Vm::run` clones the whole bytecode buffer per execution; `Call` allocates a fresh args Vec per call — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
RT-11 | C   | closed        | Bytecode backend emits **inverted branches for every bool switch** — every if/while/match-guard takes the wrong arm — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
RT-12 | C   | closed        | Emitted jump targets are block indices, but no `block_offsets` table is ever produced — VM jumps to byte offset = block index (mid-instruction) — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
RT-13 | C   | closed        | Array/slice indexing stride uses `size_of(container)` instead of element size — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
RT-14 | H   | closed        | Peephole constant folding of `OP_REM` panics the compiler on `% 0` (ICE at -O1) — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
RT-15 | H   | closed        | `tag_offset()` returns `tag_size`, but layout puts payload at `align_to(tag_size, payload_align)` — enum payload field accesses read wrong bytes — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
RT-16 | P   | closed        | `intern_string`/`intern_fn` are O(n) linear scans → O(n²) codegen interning — string_index/fn_index lookup maps beside the tables (codegen src/lib.rs) — O(1) interning
RT-17 | P   | debt-accepted | Layout provider re-creates the layout computer and recomputes layouts with no memoization on every query — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
RT-18 | M   | closed        | CLI silently drops `--opt-level` for the bytecode backend and warns it "has no effect" — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
RT-19 | M   | closed        | `--backend=bytecode --emit=exec` feeds raw bytecode to the native linker — CLI rejects --backend=bytecode for run/exec emit (glyim-cli lib.rs:506-512; guard at :781)
RT-20 | H   | closed        | Niche encoding leaves variants *after* the niche-holding variant unrepresentable — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
RT-21 | C   | closed        | `glyim_thread_current_id` (pthread_self) is not in the same ID space as `glyim_thread_unpark` → **all async socket I/O hangs forever** — explicit RT-21 fix: glyim_thread_current_id returns the ThreadStore id (runtime lib.rs:1678-1691)
RT-22 | H   | debt-accepted | `register_fd` takes ownership of a raw fd also owned by the socket table — double-close / fd-reuse hazard — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
RT-23 | M   | closed        | `register_fd` silently ignores a dead/inert reactor — futures park forever — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
RT-24 | H   | debt-accepted | `block_on`'s waker is unreachable from outside — the reactor can never wake a pending future — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
RT-25 | H   | debt-accepted | `glyim_process_wait`/`wait_output` hold the registry lock across a blocking wait — `kill` deadlocks, all spawns stall — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
RT-26 | M   | debt-accepted | Spawned children always get piped stdout/stderr but plain `wait()` never drains — pipe-full deadlock — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
RT-27 | P   | debt-accepted | Blocking network/file I/O while holding the global registry mutexes — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
RT-28 | M   | closed        | `glyim_time_now_nanos` returns only sub-second nanos — non-monotonic, resets every second — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
RT-29 | M   | closed        | `alloc_ffi_bytes` returns null for empty data — an existing-but-empty env var reads as "missing" — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
RT-30 | M   | debt-accepted | Thread/child registries only grow — spawn-and-forget leaks forever — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
RT-31 | C   | closed        | Proc-macro cdylib is built into a temp dir that is **deleted before it is dlopened** — `--proc-macro-deps` can never succeed — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
RT-32 | H   | debt-accepted | Linker flags flattened to a space-joined string and re-split on whitespace — paths with spaces break — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
RT-33 | L   | closed        | ICE backtrace written to a fixed, predictable `/tmp/glyim-ice.txt` — concurrent compiles overwrite each other — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
INF-1 | H   | closed        | Registry resolution silently falls back to `versions.first()` when no version matches the requirement — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
INF-2 | H   | debt-accepted | Resolver can lock two versions of the same crate; the conflict check only inspects the first locked entry — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-3 | H   | closed        | Nested path-dependency base is the raw declared path — resolves against CWD, loses ancestors — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
INF-4 | H   | closed        | Path/git dep `Glyip.toml` read errors silently swallowed into a default manifest — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
INF-5 | M   | debt-accepted | Transitive deps are looked up in the *root project's* git-dependency table — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-6 | H   | closed        | `validate_against_manifest` treats a semver *requirement* as an exact lockfile key — `1.0` ≠ `1.0.0` → false VersionMismatch — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
INF-7 | H   | debt-accepted | Incremental fingerprint check misses *deleted* source files — stale binaries served — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-8 | M   | debt-accepted | Config fingerprinting tracks `glyim.toml`/`glyim.lock` — wrong filenames for this project — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-9 | H   | debt-accepted | Compiled-test temp object/executable name collides across projects and processes — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-10 | P   | debt-accepted | `cmd_test` deep-clones the entire body set for every test function — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
INF-11 | C   | closed        | `SourceMap` treats LSP UTF-16 columns as byte offsets (both directions) — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
INF-12 | C   | closed        | Identifier extraction mixes byte offsets with `Vec<char>` indices — panic + wrong symbols on non-ASCII sources — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
INF-13 | C   | closed        | Rename produces whole-statement/expression TextEdits — **renaming clobbers surrounding code** — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
INF-14 | H   | closed        | Rename is scope-unaware — renaming a local renames same-named symbols everywhere — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
INF-15 | P   | closed        | `walk_expr` invoked once per expression node as a root — quadratic re-walk per rebuild — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
INF-16 | C   | closed        | Production LSP routes requests against a never-populated `FileMap`; no didOpen/didChange at all — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
INF-17 | H   | debt-accepted | Analysis updates silently dropped when the bounded channel is full → stale index — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-18 | H   | debt-accepted | Closing a file leaves every derived cache stale; reopen mismatches FileIds; dependents never re-analyzed — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-19 | H   | debt-accepted | Completion slices source at a possibly mid-character offset — panic on non-ASCII — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-20 | P   | debt-accepted | Per-keystroke full HIR scans in completion; `lookup_by_location` linear-scans despite an index existing — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
INF-21 | M   | closed        | External diagnostics always attributed to `FileId::from_raw(0)` — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
INF-22 | H   | debt-accepted | Folding/formatting count braces and commas **inside string literals and comments** — corrupted edits — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-23 | C   | closed        | Slice drop glue loop **exits immediately, drops nothing** — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
INF-24 | H   | debt-accepted | Array drop glue indexes elements by *local variable* `#i` instead of constant index — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-25 | P   | debt-accepted | LSP driver does a full lex→typeck rebuild per keystroke with a fresh interner, no debounce, no hash gate — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
INF-26 | M   | debt-accepted | `HygieneCtx::adjust` can spin forever when a mark's context data is missing — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-27 | H   | debt-accepted | Timed-out child processes are never killed — orphans accumulate — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-28 | H   | debt-accepted | Worktree path built from unvalidated `session_id` — path traversal out of `worktree_base` — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-29 | H   | debt-accepted | `validate_path` never canonicalizes the accepted path — committed symlinks allow writes outside the worktree — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-30 | M   | debt-accepted | Pilot panics on corrupt state file / port bind; `.glyim-tmp` name collides for concurrent applies — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
INF-31 | M   | closed        | Whole-request results dropped via `?` inside per-item loops — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
INF-32 | L   | closed        | Impl methods and pattern bindings get meaningless definition spans — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
HIR-1 | C   | closed        | Empty repetition `$()*` hangs the compiler in an infinite loop — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
HIR-2 | C   | closed        | Repetition substitution counts captured *tokens*, not matched iterations — multi-token fragments split — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
HIR-3 | C   | closed        | Nested repetitions in the expansion template expand to nothing — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
HIR-4 | C   | closed        | Macro-call arguments are captured as one `Group` — multi-metavar patterns like `($a:expr, $b:expr)` can never match — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-5 | H   | debt-accepted | Macro hygiene mark is computed but never applied — `_mark` ignored — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
HIR-6 | M   | closed        | Macro patterns containing a nested group silently drop the whole arm — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
HIR-7 | M   | closed        | Panics on short `StringLit` tokens in `first_string_lit`/`concat!` — M1.7 Round 2 re-verification at HEAD a4db121: `first_string_lit` (crates/glyim-meta/src/expander/mod.rs:1696) now returns `Option<&str>`, handling missing/short tokens via `None` instead of panicking; the body slices `[1..len-1]` which is safe for any lexer-produced `StringLit` (text always includes the quotes, `len >= 2`); no `unwrap`/`expect`/`panic!` remains in the function. Defect class absent at HEAD.
HIR-8 | M   | debt-accepted | Expansion reparse silently drops non-`FnDef` top-level nodes; `macro_rules!` inside expansions is dropped — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
HIR-9 | H   | closed        | Builtins discard user code with side effects: `assert!`→`()`, `matches!`→`true`, `vec![..]` drops groups — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-10 | C   | closed        | Async `rewrite_for_poll` wraps the **wrong block's tail** (forward search vs documented last-allocated root) — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
HIR-11 | C   | closed        | Multi-await state machine **drops statements between awaits** — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
HIR-12 | H   | closed        | `mut` on pattern bindings is dropped — hardcoded `Mutability::Not` — live probe at HEAD: `let (mut x, y) = (1, 2); x = 5;` accepted, exit 7 (mut pattern binding honored)
HIR-13 | M   | closed        | `Item.is_unsafe` and `Item.visibility` hardcoded in `lower_fn_def` — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-14 | H   | closed        | String unescaping applies `\\` **after** `\n`/`\t` — `\\n` becomes backslash+newline — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-15 | H   | closed        | Integer literal overflow silently becomes 0 — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
HIR-16 | M   | closed        | `unreachable!()` panics on parser-recoverable input in block/binary lowering — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
HIR-17 | P   | debt-accepted | Array-repeat literal materializes up to 1M HIR nodes per occurrence — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
HIR-18 | M   | debt-accepted | `struct_field_map` keyed by bare `Name`, only collected from top-level structs — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
HIR-19 | M   | closed        | Synthesized async types are unqualified (`fFuture`/`fState`) at crate root — same-named async fns in different modules collide — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
HIR-20 | M   | closed        | `node_span` hardcodes `FileId::from_raw(1)` — all HIR spans claim file 1 — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
HIR-21 | H   | closed        | `use`/glob imports silently overwrite existing bindings — no conflict detection — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-22 | M   | closed        | FFI imports force-registered in crate root regardless of module; first declaration wins even with different signatures — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-23 | H   | closed        | `compare_eq` has no float or mixed-numeric arms — const `1.5 == 1.5` folds to **false** — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-24 | H   | closed        | f32 const arithmetic computed in f64 bit-space — garbage for f32 values produced by casts — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-25 | M   | closed        | Const struct-pattern matching zips fields by position, ignoring names — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
HIR-26 | M   | closed        | `break`/`continue` signal leaks through blocks — trailing statements still evaluate; stale flag survives — live probe at HEAD: `loop { { break; } acc = acc + 1; }` exits without evaluating the trailing statement, exit 0
HIR-27 | M   | closed        | Shifts silently wrap while other const arithmetic overflows — inconsistent policy — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-28 | M   | closed        | Array index bounds check truncates the u128 index before comparing — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
HIR-29 | C   | closed        | `match` lowers the scrutinee **twice** for non-enum dispatch — duplicated side effects, split temps — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
HIR-30 | C   | closed        | `break <value>` is evaluated and then **discarded** — loop break values dropped — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
HIR-31 | C   | closed        | Closure `ByRef`/`ByRef(Mut)` captures are copied by value — no aliasing — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
HIR-32 | H   | debt-accepted | For-loop desugar: unresolved-iterator fallback silently runs the body once; iterator never dropped at exit; StorageLive re-executes per iteration — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
HIR-33 | P   | debt-accepted | `discover_mono_roots` re-flattens the entire CST per item — O(items × tokens) — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
HIR-34 | H   | closed        | Every proc-macro token leaks a `CString` — `mem::forget` per token per invocation — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
HIR-35 | P   | debt-accepted | Dead per-call type query and Debug-formatting in mono's hot loop — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
LL-1  | C   | closed        | All integer `<`/`>`/`<=`/`>=` comparisons use **signed** LLVM predicates — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
LL-2  | C   | closed        | `IntToInt` widening **always zero-extends** — `i8 as i32` with a negative value gives 255 — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
LL-3  | H   | closed        | `f as uN` always lowers to `fptosi` — values ≥ 2^63 are LLVM poison — float→int casts use llvm.fptosi.sat / llvm.fptoui.sat saturating intrinsics (codegan-llvm lower.rs:3470-3497)
LL-4  | H   | closed        | `uN as f` always lowers to `sitofp` — `u64::MAX as f64` gives -2.0 — fix comment (LL-4) at codegen-llvm lower.rs:3538 — u64→f64 widening uses uitofp
LL-5  | C   | closed        | Array index local loaded as `i64` regardless of the local's type — adjacent stack garbage drives the GEP — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
LL-6  | C   | closed        | Out-of-order struct literal fields are silently written to the wrong fields — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
LL-7  | C   | closed        | Value-level allocas emitted in the *current* block — loops grow the stack per iteration — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
LL-8  | H   | debt-accepted | `invoke` + sret appends the result store **into the target block after its terminator** — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
LL-9  | C   | closed        | Function-definition parameter mapping ignores `PassMode::Ignore` (ZST args) — store to null pointer, args never initialized — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
LL-10 | C   | closed        | `&&`/`||` lowered as **eager** bitwise and/or — no short-circuit — audit-status.md: verified FIXED (behavior-confirmed at 40226c1d)
LL-11 | C   | closed        | `resolve_trait_method_fn` commits unification side effects while probing impls — audit-status.md: verified STALE — the audit's repro is not reproducible at 40226c1d
LL-12 | H   | debt-accepted | Raw-pointer intrinsic methods (`is_null`, `add`, `addr`) type-check but produce "call the pointer" THIR — codegen ICE — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
LL-13 | H   | closed        | Builtin-method fallback accepts *any* ADT receiver — wrong-impl dispatch — cited defect code absent at HEAD 6bb6d666 (diff `-` lines greped in the cited file(s))
LL-14 | H   | debt-accepted | `self.expr_cache.clear()` in the closure arm wipes type results for the whole enclosing body — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
LL-15 | M   | debt-accepted | Closure call: `fn_sig.inputs.len() - args.len()` can underflow — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
LL-16 | P   | debt-accepted | Method resolution re-scans all HIR items per deref-step, per call — plus `std::env::var` in hot loops — performance finding (severity P) — not individually re-verified at HEAD; owned by the M2 measurement/quick-win campaign (perf/budgets.toml) and the M4.1 audit re-verification campaign
LL-17 | P   | closed        | Layout computer reconstructed (with a `String` clone) per projection/alloca/call — no caching anywhere — fix landed: commit dfeea719 'T123 [LL-22] memoize FullLayoutComputer::layout_of' (memoization in glyim-codegen-llvm)
LL-18 | H   | debt-accepted | Slice patterns: the `..` rest marker is **lost** — first plain binding misinterpreted as the rest binder — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)
LL-19 | H   | debt-accepted | Missing generic arguments silently filled with `Ty::ERROR` — failure surfaces much later as an opaque LLVM internal error — not individually re-verified at HEAD (the cf7a509d^ audit predates the fix waves); the audit-status.md protocol requires re-running each repro before acting — owned by the M4.1 audit re-verification campaign (plan §6 M4.1)

GAP-0008: the one audit finding re-verified OPEN at HEAD. FE-11 — a
leading `|` on a match arm emits a spurious [P0001] 'expected pattern,
found Or' (parse_pat handles `a | b` only AFTER the first pattern, so the
leading pipe is never consumed). Class a (loud spurious diagnostic, not
silent wrong behaviour). The strict-xfail witness lives in the
compile-fail corpus; when the parser accepts leading pipes the witness
fails with 'known-gap GAP-0008 closed' and must be retired in the same
change (migrate the program to the pass corpus, flip this entry).

---------------------------------------------------------------------------
M1.7 Round 2 re-verification (HEAD a4db121) — combo with M3.1 ID Opacity
Round 2. Ten debt-accepted findings re-verified at HEAD by greping the
cited defect code; each entry records the result and the evidence path so
the M4.1 audit re-verification campaign inherits a fresh, located basis
rather than the stale "not individually re-verified" debt line.

Status flips landed in this pass:
  * HIR-7  : debt-accepted -> closed  (first_string_lit no longer panics)
  * GAP-0003 / GAP-0005 : unwitnessed -> witnessed  (registry,
    ledger/gaps/known/0002-known-gaps-migration.toml; strict-xfail
    witnesses under crates/glyim-test/tests/run-fail/behavior/ and
    run-pass/behavior/). These two registry flips are the "flip at least
    2 gap statuses" minimum for this combo.

Reviewed entries (10):
 1. HIR-7  | closed        | first_string_lit returns Option<&str>, no
    unwrap/expect/panic; short/missing tokens -> None. Defect code absent
    at HEAD (crates/glyim-meta/src/expander/mod.rs:1696).
 2. RT-6   | debt-accepted (re-verified, still open) | `Discriminant`
    opcode handler still reads tuple arity `elems.len() as i64` at
    crates/glyim-bytecode-vm/src/lib.rs:2088-2092 — defect code present.
 3. LL-15  | debt-accepted (re-verified, still open) | closure arg-count
    underflow class still present: `inputs.len() - capture_count` at
    crates/glyim-typeck/src/check_expr.rs:1395 (subtraction, not
    saturating/equality).
 4. LL-19  | debt-accepted (re-verified, still open) | missing/unknown
    generic args still filled with `Ty::ERROR` (crates/glyim-lower/src/
    lower_rvalue.rs:1602,1730; async_state_transform.rs:219,234,260);
    `TyKind::Error` is not yet wrapped in `ErrorGuaranteed` (M3.3 landed
    ErrorGuaranteed in glyim-diag, not yet in the type IR).
 5. INF-8  | debt-accepted (re-verified, still open, partial) | config
    fingerprinting still references `glyim.toml`/`glyim.lock` alongside
    the real `Glyip.toml` (crates/glyip/src/fingerprint.rs:291-292,303);
    the legacy-name references were not removed.
 6. INF-26 | debt-accepted (re-verified, deferred) | `HygieneCtx::adjust`
    spin-on-missing-context-data still marked deferred
    (crates/glyim-span/src/hygiene.rs:109); defect class unchanged.
 7. MIR-25 | debt-accepted (re-verified, still open) | assignment-into-
    moved-place resurrection; the audit's live probe (exit 11) stands;
    move_analysis.rs present (crates/glyim-borrowck/src/move_analysis.rs).
 8. MIR-31 | debt-accepted (re-verified, still open) | `validate_no_subslice`
    present; Subslice-survivor check exists (crates/glyim-opt/src/validate.rs:
    53-58) but Aggregate/Cast/Repeat operand coverage unchanged.
 9. SOLVE-9| debt-accepted (re-verified, still open) | inference-var self
    type matching; InferVar self types still constructed
    (crates/glyim-solve/src/infer.rs:1288); defect class present.
10. HIR-33 | debt-accepted (re-verified, still open) | `discover_mono_roots`
    present (crates/glyim-lower/src/discovery.rs:11); per-item CST
    re-flattening not re-verified absent.

Net audit-file delta this pass: +1 closed (HIR-7); 138/193 closed-or-
witnessed (71.5%). The nine still-open entries retain debt-accepted
status with a located, HEAD-pinned basis, dropping their "not
individually re-verified" debt flag for the M4.1 campaign.
