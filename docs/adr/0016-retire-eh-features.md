# ADR-0016: Retire the EH/unwind registry features

- **ADR ID:** ADR-0016
- **Status:** Proposed
- **Date:** 2026-12-14
- **Decide by:** see the master plan §8 register row ADR-0016
- **Source:** consequent registry cleanup under ADR-0005 (accepted 2026-12-12)

## Context

ADR-0005 accepted **panic = abort only**: panics abort the process,
the unwinding machinery (landing pads, cleanup edges, drop-on-unwind
semantics) is deleted, and `catch_unwind`-style semantics are not part
of the language. Implementing unwinding completely was explicitly
deferred to a superseding ADR.

The evidence recorded at ADR-0005 acceptance, and since executed by
GAP-0011 (M9.8 dead-machinery deletion, including the codemod under
`scripts/codemods/gap0011_remove_terminator_cleanup.py` and
`docs/migrations/0002-terminator-cleanup-removal.md`), is:

- `glyim_panic` (glyim-runtime) writes the panic message to stderr and
  calls `std::process::exit(101)` — no unwinding, no destructors.
- No production lowering site sets a terminator `cleanup` edge and no
  cleanup blocks are created; the `cleanup`/`is_cleanup` fields have
  since been removed from MIR entirely (`grep cleanup` over
  glyim-mir finds only a removal note in `validate.rs`).
- The LLVM SEH/Itanium machinery (personality selection,
  `cleanuppad`/`cleanupret`, invoke-with-cleanup branches,
  `seh_ffi.rs`) was unreachable in production because cleanup targets
  were always `None` and no cleanup blocks existed, and has been
  deleted with GAP-0011.

Three registry entries nevertheless still commit the project to the
retired semantics:

- `LANG-UNWIND-CLEANUP` (ledger/features/lang/core-features.toml) —
  "unwind cleanup edges run Drop scopes during panic unwinding";
- `CODEGEN-LLVM-EH-ITANIUM` (ledger/features/codegen/llvm.toml) —
  "Itanium exception-handling tables and landing pads";
- `CODEGEN-LLVM-EH-SEH` (ledger/features/codegen/llvm.toml) —
  "Windows SEH unwinding support".

None of the three is listed in any surviving feature's `requires`
(every feature's `requires` list was grepped; no dependants), and none
claims any inventory item (all three entries lack an `inventory`
field), so retiring them orphans no inventory coverage. The two
ADR-0005 regression fixtures that annotated `LANG-UNWIND-CLEANUP`
(`panic_aborts_without_dropping.g`, `panic_aborts_through_frames.g`)
now attribute their abort behaviour to `STD-CORE-PANIC` instead.

## Decision

**Retire the three registry features.** `LANG-UNWIND-CLEANUP`,
`CODEGEN-LLVM-EH-ITANIUM`, and `CODEGEN-LLVM-EH-SEH` are removed from
the feature registry. Unwind support is **wontfix under abort-only
panics**: it is not planned work awaiting a slot, it is a semantics
ADR-0005 rejected. If unwinding is ever wanted, it returns via a
superseding ADR that re-decides the panic model (as ADR-0005's
Consequences state), with new registry entries created by that
decision — not by resurrecting these.

## Consequences

- The registry shrinks **256 → 253 features**; `ledger check` passes
  with no dangling references (regenerated `STATUS.*`, evidence, and
  the verify golden are refreshed centrally by the maintainer after
  review, not by this change).
- No code impact: the machinery these features described was already
  deleted under GAP-0011; this change removes only the registry
  commitments (plus the two stale fixture annotations above).
- The readiness dashboard stops reporting three permanently-L0
  features whose target levels (L5/L5/L3) are unreachable by decision
  rather than by pending work.

## Alternatives considered

- **Keep the three entries as aspirational L0 registrations —
  rejected.** Registry entries are commitments (target levels, owner
  lanes, computed readiness levels), not wishes; keeping commits to a
  rejected semantics misstates the project's obligations and pollutes
  every readiness denominator. A future unwinding decision can mint
  fresh entries with evidence, exactly as ADR-0005 requires.
- **Keep only `LANG-UNWIND-CLEANUP` (language level) and retire the
  two codegen entries — rejected.** The language feature is the
  commitment the codegen entries serve; abort-only panics falsify all
  three alike.
