#!/usr/bin/env python3
"""Codemod for GAP-0011 / ADR-0005 stage C: remove MIR terminator
`cleanup` fields and `BasicBlockData.is_cleanup`.

ADR-0005 (panic = abort only, accepted 2026-12-12) makes the cleanup
edges dead: no production lowering site ever set them. This script
performs the mechanical half of the field removal across the tree:

  * deletes single-line field initializers `cleanup: None,` /
    `cleanup: Some(...),` in `TerminatorKind::Call/Assert/Drop`
    literals (all in-tree occurrences are single-line);
  * deletes single-line `is_cleanup: true/false,` initializers in
    `BasicBlockData` literals.

Destructuring sites (`cleanup,` shorthand bindings, `cleanup: _`
patterns), the MIR text format, and the validator's cleanup families
are updated by hand in the same change (compiler-driven).

Usage: python3 scripts/codemods/gap0011_remove_terminator_cleanup.py [root]
Idempotent: a second run deletes nothing.
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".")
LINE_RE = re.compile(
    r"^\s*(cleanup:\s*(None|Some\([^)]*(\([^)]*\))?[^)]*),\s*|is_cleanup:\s*(true|false),\s*)$"
)

changed_files = 0
deleted = 0
for path in ROOT.rglob("*.rs"):
    if "target" in path.parts:
        continue
    lines = path.read_text().splitlines(keepends=True)
    kept = [ln for ln in lines if not LINE_RE.match(ln.rstrip("\n"))]
    if len(kept) != len(lines):
        deleted += len(lines) - len(kept)
        changed_files += 1
        path.write_text("".join(kept))

print(f"codemod: deleted {deleted} cleanup/is_cleanup initializer lines in {changed_files} files")
