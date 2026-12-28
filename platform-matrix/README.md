# RG-19 platform matrix evidence

`evidence.json` (schema `glyim.platform-matrix/1`) is the committed evidence
input of the `platform-matrix` gate arm in `tools/glyim-ledger/src/gates.rs`.
For each required target it records the last CI run (job, run id, head SHA,
conclusion, completion date) and the minimum computed core-feature level the
target's evidence reaches.

## How CI produces a target's evidence

Each `platform-*` job in `.github/workflows/ci.yml` runs
`scripts/platform-matrix-collect.sh <target>`, which emits the
`glyim.evidence/1` records the level ladder needs and concatenates them into
`platform-matrix-out/<target>.jsonl`:

| Rung | Evidence mode | Backend | Fixture slice |
| --- | --- | --- | --- |
| L1/L2 | `compile-pass` | `gam` and `llvm` | `fixtures-compile.txt` |
| L2 | `compile-fail` | `gam` | `fixtures-compile.txt` |
| L3 | `run-pass` | `gam` | `fixtures-run-gam.txt` |
| L4 | `run-pass` | `llvm` | `fixtures-run-llvm.txt` |

The four corpus tests filter themselves to a slice through
`GLYIM_TEST_FIXTURES` (see `resolve_fixture_slice` in
`crates/glyim-test/src/harness/plan.rs`). The ledger scenarios in
`scenarios.txt` cover the core features that have no dedicated `.g` fixture
rung; the collector passes them through `GLYIM_LEDGER_RUN_FILTER` (see
`tools/glyim-ledger/src/run.rs`).

The slices are greedy covers of every core registry feature using the
committed ledger evidence (`ledger/evidence/test.jsonl`) as the observed
fixture/feature map. They exist because every `--with-stdlib` fixture pays a
full stdlib typecheck (about 20 s CPU), so the whole corpus cannot run on
every target inside a job timeout. Regenerate them after a fixture or
feature change with:

```
python3 scripts/platform-matrix-slice.py
python3 scripts/platform-matrix-slice.py --check
```

`platform-matrix-record` downloads the four `platform-matrix-<target>`
artifacts and rebuilds `evidence.json` with
`scripts/platform-matrix-evidence.py --artifacts-dir`. Committing the rebuilt
record is a maintainer follow-up: CI only has `contents: read`, and the file
is the gate's evidence input, not a machine-mutated artifact. Commit it
together with the regenerated `STATUS.md`/`STATUS.json`/`HANDOFF.md` and
`ledger/verify-golden.json`.

## Current state

`evidence.json` holds the honest empty record (`schema` + empty `targets`)
until the first complete CI record is committed, so RG-19 reads `unmeasured`.
