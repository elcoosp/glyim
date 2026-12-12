# ADR-0005: Panic model: abort only

- **ADR ID:** ADR-0005
- **Status:** Accepted (created as Proposed at M0.4; accepted below)
- **Date:** 2026-11-20 (proposed); **2026-12-12** (accepted)
- **Decide by:** see the master plan §8 register row ADR-0005
- **Source:** `docs/roadmaps/glyim-master-plan.md` §8 (decision register with proposed defaults)

## Evidence (2026-12-12, at acceptance)

Measured on the tree at acceptance — the abort model is already the
de-facto semantics everywhere; this ADR ratifies it and schedules the
dead-machinery deletion (M9.8, tracked as GAP-0011):

- **0 production lowering sites** set a terminator `cleanup` edge
  (`grep "cleanup: Some"` over glyim-lower/hir/typeck/opt non-test code:
  no hits; the only `Some` constructions are hand-built test MIR).
- **0 cleanup blocks** are ever created by lowering
  (`is_cleanup: false` is the only assignment in glyim-lower).
- `glyim_panic` (glyim-runtime) writes the panic message to stderr and
  calls `std::process::exit(101)` — no unwinding, no destructors.
- The interpreter's unwind path is off by default
  (`panics_unwind: false`); `with_panics_unwind(true)` is used only by
  its own unit tests.
- The LLVM SEH/Itanium machinery (personality selection, `cleanuppad`/
  `cleanupret`, invoke-with-cleanup branches, `seh_ffi.rs`) is
  unreachable in production because cleanup targets are always `None`
  and no cleanup blocks exist.

## Acceptance

Accepted by the maintainer-directed full-implementation pass
(2026-12-12) on the numbers above: implementing unwinding completely
would be net-new EH infrastructure (SEH funclets on Windows, Itanium
personality + `catch_unwind` semantics everywhere) for a semantics no
current consumer exercises — every observable behaviour today is
abort-only. GAP-0002 and GAP-0003 close by this decision; their witness
fixtures migrate to regression fixtures pinning the abort contract
(exit 101, no destructors run). Deleting the dead machinery is tracked
as GAP-0011 (M9.8) — the deletion is deliberately *not* bundled here:
the `cleanup` fields stay `None`-only until that change removes them
with a codemod.

## Context

KNOWN_GAPS §2/§4 record the current unwind story: `glyim_panic` already exits 101, SEH cleanup edges are unreachable dead code, and the interpreter's unwind path is off and breaks 14 tests. Keeping half-working unwinding means the compiler emits landing pads and cleanup edges nothing exercises, and the language semantics carry a drop-on-unwind layer the oracle cannot verify. Implementing unwinding *completely* is a large deferred project with no current user asking for it.

## Decision

**Abort only.** Panics abort the process; the unwinding machinery (landing pads, cleanup edges, drop-on-unwind semantics) is deleted. `catch_unwind`-style semantics are not part of the language. The alternative — implementing unwinding completely — stays deferred and would need its own ADR.

This was the master plan's **proposed default** recorded at M0.4,
accepted 2026-12-12 on the evidence above (maintainer-directed
full-implementation pass; see Acceptance). Dependent work (M9.8 dead
machinery deletion, GAP-0011) may now proceed.

## Consequences

A whole semantic layer (funclets, cleanup edges) leaves codegen and the GAM; the 14 broken interpreter tests lose their xfail cause. Falsified if a real requirement for `catch_unwind` semantics in std/threads appears (decide by M9.8, discussed at M4.2) — then unwinding is designed completely, not resurrected piecemeal.
