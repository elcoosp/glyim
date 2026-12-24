# Glyim edition and stability policy

This document is the normative policy behind readiness gate **RG-23**
("Edition policy written; public language surface tagged stable/unstable").
It defines how Glyim names its language editions, what the compiler promises
for a stable feature, how features are deprecated or removed, and how the
promise is recorded in the feature registry.

## 1. Edition naming

A Glyim **edition** is a named snapshot of the language surface (syntax,
name resolution, type and ownership rules, and the standard library items
that the compiler treats specially). Editions are named by the four-digit
year of the snapshot, e.g. `2024`, following the same convention as Rust.

- The current edition is **`2024`**.
- A package selects its edition with `edition = "2024"` under `[package]` in
  `Glyip.toml`. This is the default emitted by `glyip new` (see
  `crates/glyip/src/config.rs`), so existing projects need no change to keep
  their current semantics.
- The compiler supports the current edition and the immediately preceding
  one. It rejects an unknown edition name with a diagnostic naming the
  supported set.
- An edition name appears in a package manifest, never in source files:
  the same `.g` source may be compiled under different editions, and
  diagnostics report the edition in effect.
- The compiler release version (the workspace version, currently `0.10.0`)
  is independent of the edition. Minor compiler releases may add features
  and deprecate surfaces within an edition; they do not change edition
  semantics implicitly.

### When an edition boundary is required

A change requires a new edition (and therefore a new edition name) when it
would change the meaning of existing, previously-valid source without a
diagnostic. Examples: repurposing a keyword, changing operator precedence,
changing default trait resolution, or changing drop/evaluation order.

Additive changes (new syntax, new stdlib items, new trait impls) land in
the current edition. An edition is introduced only together with a
migration: `docs/migrations/NNNN-title.md`, the codemod under
`scripts/codemods/`, and the `ledger diff` in the same change, per AGENTS.md
rule 4.

## 2. Stability classes

Every feature entry in `ledger/features/**/*.toml` with tier `core` or `std`
carries a `stability` field with one of two values:

| Tag | Meaning |
|---|---|
| `stable` | The feature is part of the edition's promise-protected surface. Its syntax, semantics, and public item signatures may only change through the deprecation process in §3. |
| `unstable` | The feature has no compatibility guarantee. It may change, be renamed, or be removed in any minor release, and code depending on it must not expect source compatibility across releases. |

The `experimental` tier is separate from this classification: those entries
(GSX views today) are opt-in work-in-progress surface, are excluded from
release gates, and are neither stable nor covered by this policy. `tooling`
and internal compiler entries outside the public language surface are not
tagged unless they expose a promise to users.

### Assignment procedure

The registry tags are the source of truth that RG-23 counts. When a feature
entry is added or its tier changes to/from `core`/`std`, the same change
adds or updates its `stability` tag:

- `lang.*` and `std.*` entries at tier `core` or `std` are `stable` once
  they have reached their target evidence level; a feature that is still
  being designed should live in tier `experimental` instead of being
  labelled stable.
- `compiler.*`, `codegen.*`, and `runtime.*` entries are implementation
  surface, not language/API surface; they are tagged `unstable` because the
  compiler internals and the runtime FFI ABI may change freely.

The ledger schema enforces that the value is exactly `stable` or `unstable`
(`tools/ledger-schema`, [`Stability`]). Any other spelling is a parse error
and fails `ledger check`.

## 3. Deprecation and removal

A stable feature follows a two-step retirement:

1. **Deprecate.** The feature keeps working, but the compiler emits a
   warning diagnostic with a stable error code and a note naming the
   replacement. The warning appears for at least one minor release and in
   at least one shipped edition before removal. The feature's registry entry
   is annotated in the spec/changelog with the release that introduced the
   warning.
2. **Remove or migrate at an edition boundary.** Removal lands only with a
   new edition (or a major compiler version): the deprecated form stops
   being accepted under the new edition while the previous edition keeps
   accepting it for at least one more edition cycle. The change ships a
   migration note under `docs/migrations/`, a codemod under
   `scripts/codemods/`, and the updated `ledger diff`.

Removal without a deprecation warning is reserved for unsound or
security-critical defects and must be called out in the release notes with
the replacement. Deprecating or removing an `unstable` feature needs no
edition bump or deprecation cycle, though it still gets a release note.

## 4. Compatibility promise

Within an edition and across minor releases the compiler guarantees:

- previously valid stable syntax continues to parse and type-check;
- the meaning of stable constructs does not change silently;
- public stdlib items keep their names, arities, and documented behavior,
  or go through §3.

The promise does not cover undocumented internals, the `unstable` surface,
experimental features, compiler error message wording (codes and spans are
stable, prose is not), or performance characteristics.

## 5. Enforcement

Ready gate RG-23 is evaluated mechanically by `glyim-ledger gates`:

- this file must exist and be non-empty; and
- every registry feature with tier `core` or `std` must carry
  `stability = "stable"` or `stability = "unstable"`.

The tag count is recomputed from `ledger/features/**/*.toml` on every run,
so the gate cannot be satisfied by prose alone. A new core/std feature added
without a stability tag fails RG-23 until the assignment is recorded.
