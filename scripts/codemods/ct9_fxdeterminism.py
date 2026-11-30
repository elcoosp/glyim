#!/usr/bin/env python3
"""CT-9 (plan M3.9) codemod: drive std HashMap/HashSet out of compiler crates.

Rule (master plan §5.2 CT-9 / M3.9 DoD "HashMap in compiler crates = 0"):
every `std::collections::HashMap`/`HashSet` in `crates/*/src` becomes the
deterministic `rustc_hash::FxHashMap`/`FxHashSet` (fixed FxHash keys —
iteration order stops depending on the per-process `RandomState` seed).
Test-only directories (a `tests` path component, e.g. `src/tests/`) are
skipped to mirror the `glyim-metrics` `HashMap_hot_sites` ratchet exactly.

Also adds `rustc-hash = { workspace = true }` to every crate manifest that
gains a new Fx type usage.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CRATES = ROOT / "crates"

FX_MAP = {"HashMap": "FxHashMap", "HashSet": "FxHashSet"}


def is_test_path(p: Path) -> bool:
    return any(c == "tests" for c in p.parts)


def balanced_with_capacity(text: str, kind: str) -> tuple[str, int]:
    """Rewrite `Kind::with_capacity(expr)` -> `Kind::with_capacity_and_hasher(expr, FxBuildHasher::default())`."""
    token = f"{'Fx' + kind}::with_capacity_and_hasher("
    out = []
    i = 0
    count = 0
    needle = f"{kind}::with_capacity("
    while True:
        j = text.find(needle, i)
        if j < 0:
            out.append(text[i:])
            break
        # skip Fx-prefixed occurrences (already rewritten) and other idents
        before = text[j - 1] if j > 0 else ""
        if before.isalnum() or before == "_":
            out.append(text[i : j + len(needle)])
            i = j + len(needle)
            continue
        open_paren = j + len(needle) - 1
        depth = 0
        k = open_paren
        while k < len(text):
            if text[k] == "(":
                depth += 1
            elif text[k] == ")":
                depth -= 1
                if depth == 0:
                    break
            k += 1
        if k >= len(text):
            out.append(text[i:])
            break
        inner = text[open_paren + 1 : k]
        out.append(text[i:j])
        out.append(f"Fx{kind}::with_capacity_and_hasher({inner}, rustc_hash::FxBuildHasher)")
        count += 1
        i = k + 1
    return "".join(out), count


def rewrite(path: Path) -> tuple[bool, int]:
    src = path.read_text(encoding="utf-8")
    orig = src
    n = 0

    # 1. imports (combined and single): map each member
    #    HashMap->FxHashMap, HashSet->FxHashSet, keep the rest in
    #    std::collections.
    def map_use_block(m: re.Match) -> str:
        members = [x.strip() for x in m.group(1).split(",") if x.strip()]
        fx = sorted({FX_MAP[x] for x in members if x in FX_MAP})
        rest = sorted({x for x in members if x not in FX_MAP})
        out = []
        if fx:
            out.append("use rustc_hash::{" + ", ".join(fx) + "};")
        if rest:
            out.append("use std::collections::{" + ", ".join(rest) + "};")
        return "\n".join(out)

    src, c = re.subn(
        r"use std::collections::\{([^{}]*)\};",
        map_use_block,
        src,
    )
    n += c
    src, c = re.subn(r"use std::collections::HashMap;", "use rustc_hash::FxHashMap;", src)
    n += c
    src, c = re.subn(r"use std::collections::HashSet;", "use rustc_hash::FxHashSet;", src)
    n += c

    # 2. fully-qualified paths
    src, c = re.subn(r"std::collections::HashMap\b", "rustc_hash::FxHashMap", src)
    n += c
    src, c = re.subn(r"std::collections::HashSet\b", "rustc_hash::FxHashSet", src)
    n += c

    # 3. constructors
    src, c = re.subn(r"\bHashMap::new\(\)", "FxHashMap::default()", src)
    n += c
    src, c = re.subn(r"\bHashSet::new\(\)", "FxHashSet::default()", src)
    n += c
    src, c = re.subn(r"\bHashMap::default\(\)", "FxHashMap::default()", src)
    n += c
    src, c = re.subn(r"\bHashSet::default\(\)", "FxHashSet::default()", src)
    n += c

    # 4. with_capacity (balanced parens)
    src, c1 = balanced_with_capacity(src, "HashMap")
    src, c2 = balanced_with_capacity(src, "HashSet")
    n += c1 + c2

    # 5. remaining bare words (type positions, annotations, comments)
    src, c = re.subn(r"(?<![A-Za-z0-9_])HashMap(?![A-Za-z0-9_])", "FxHashMap", src)
    n += c
    src, c = re.subn(r"(?<![A-Za-z0-9_])HashSet(?![A-Za-z0-9_])", "FxHashSet", src)
    n += c

    if src != orig:
        path.write_text(src, encoding="utf-8")
        return True, n
    return False, 0


def add_dep(crate: str) -> bool:
    manifest = CRATES / crate / "Cargo.toml"
    text = manifest.read_text(encoding="utf-8")
    if "rustc-hash" in text:
        return False
    m = re.search(r"^\[dependencies\]\s*$", text, re.M)
    if not m:
        print(f"WARN: no [dependencies] in {manifest}")
        return False
    insert_at = m.end()
    text = text[:insert_at] + "\nrustc-hash = { workspace = true }" + text[insert_at:]
    manifest.write_text(text, encoding="utf-8")
    return True


def main() -> int:
    touched_crates: set[str] = set()
    total = 0
    files = 0
    for path in sorted(CRATES.rglob("*.rs")):
        if is_test_path(path):
            continue
        if "HashMap" not in path.read_text(encoding="utf-8") and "HashSet" not in path.read_text(encoding="utf-8"):
            continue
        changed, n = rewrite(path)
        if changed:
            files += 1
            total += n
            touched_crates.add(path.parts[1])
    for crate in sorted(touched_crates):
        if add_dep(crate):
            print(f"dep added: {crate}")
    print(f"files rewritten: {files}, rewrites: {total}, crates touched: {len(touched_crates)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
