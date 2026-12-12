# Migration 0002: terminator `cleanup` fields removed (ADR-0005 / GAP-0011)

**Breaking change** (allowed per C10): panics are abort-only
(ADR-0005, accepted 2026-12-12). The MIR unwind machinery that no
production lowering site ever populated is deleted:

| Was | Now |
|---|---|
| `TerminatorKind::Call { ..., cleanup: Option<BasicBlockIdx> }` | field removed |
| `TerminatorKind::Assert { ..., cleanup }` | field removed |
| `TerminatorKind::Drop { ..., cleanup }` | field removed |
| `BasicBlockData.is_cleanup: bool` | field removed |
| MIR text `... cleanup bb<N>` / `cleanup none` suffix | no longer printed or parsed |
| Validator family 5 (`CleanupEdgeOnCleanupBlock`), cleanup targets in family 1 | removed |
| `glyim_mir_interp::Interpreter::with_panics_unwind` / `panics_unwind` field, `InterpError::Unwind`, `unwind_step` | removed — panics abort with the original payload |
| LLVM `Personality` / landingpad / SEH funclet emission, `seh_ffi` FFI | removed — calls are always plain `call`s |

Behavioural contract (unchanged from what production code always
did): a panic writes its message to stderr and exits 101; no
destructors run on the panic path, on either backend.

## Consumer codemod

```python
# scripts/codemods/gap0011_remove_terminator_cleanup.py
# Deletes single-line `cleanup: None,` / `cleanup: Some(...),` and
# `is_cleanup: true|false,` initializers in TerminatorKind /
# BasicBlockData literals. Destructuring sites (`cleanup,` bindings)
# and the MIR text format are updated by hand (compiler-driven).
```

In-repo call sites are already migrated; run the codemod only for
out-of-tree consumers constructing or matching MIR terminators.
Hand-written MIR text fixtures must drop the `cleanup …` suffix.
