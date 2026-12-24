#!/usr/bin/env python3
"""Assemble the RG-19 platform-matrix record from per-target CI results.

`platform-matrix/evidence.json` (schema `glyim.platform-matrix/1`) is the
committed evidence input of the `platform-matrix` gate arm in
`tools/glyim-ledger/src/gates.rs`. For every required target it records the
last CI run (job name, run id, head SHA, conclusion, completion date) and the
minimum computed core-feature level on that target.

The script never invents a result: a target is recorded only when both its
run metadata and its harness evidence are supplied. The evidence for one
target is the `glyim.evidence/1` JSONL a harness pass emits with
`GLYIM_TEST_EVIDENCE` on that target; its core levels are computed by the
ledger's own `compute` engine.

Usage:
  scripts/platform-matrix-evidence.py --evidence-dir DIR --runs RUNS.json [--out PATH]
  scripts/platform-matrix-evidence.py --check

`RUNS.json` maps a target name to the CI run metadata:
  {"linux-x86_64": {"ci_job": "test-ubuntu", "run_id": 123,
   "head_sha": "<40 hex>", "conclusion": "success",
   "completed_at": "2026-12-24"}}
"""

from __future__ import annotations

import argparse
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EVIDENCE_PATH = ROOT / "platform-matrix" / "evidence.json"
SCHEMA = "glyim.platform-matrix/1"

# Mirror of PLATFORM_MATRIX_REQUIREMENTS in tools/glyim-ledger/src/gates.rs.
REQUIREMENTS = [
    ("linux-x86_64", "test-ubuntu", "L4"),
    ("linux-aarch64", "test-linux-aarch64", "L4"),
    ("macos-aarch64", "test-macos", "L4"),
    ("windows-x86_64", "test-windows", "L3"),
]


def run(args: list[str]) -> tuple[int, str, str]:
    proc = subprocess.run(
        args,
        cwd=ROOT,
        check=False,
        capture_output=True,
        text=True,
    )
    return proc.returncode, proc.stdout, proc.stderr


def core_levels(evidence: pathlib.Path) -> tuple[int, str]:
    code, stdout, stderr = run(
        [
            "cargo",
            "run",
            "-q",
            "-p",
            "glyim-ledger",
            "--",
            "compute",
            ".",
            "--evidence",
            str(evidence),
            "--format",
            "json",
        ]
    )
    if code != 0:
        raise RuntimeError(
            f"ledger compute failed for {evidence}: {(stderr or stdout).strip()}"
        )
    document = json.loads(stdout)
    cores = [entry for entry in document.get("entries", []) if entry.get("tier") == "core"]
    if not cores:
        raise RuntimeError(f"no core features computed from {evidence}")
    levels = [entry["computed_level"] for entry in cores]
    return len(cores), min(levels)


def build_document(evidence_dir: pathlib.Path, runs_path: pathlib.Path) -> tuple[dict, list[str]]:
    runs = json.loads(runs_path.read_text(encoding="utf-8"))
    targets = []
    missing = []
    for target, ci_job, _floor in REQUIREMENTS:
        meta = runs.get(target)
        evidence = evidence_dir / f"{target}.jsonl"
        if meta is None or not evidence.is_file():
            missing.append(target)
            continue
        core_features, core_min_level = core_levels(evidence)
        targets.append(
            {
                "target": target,
                "ci_job": meta.get("ci_job", ci_job),
                "run_id": meta["run_id"],
                "head_sha": meta["head_sha"],
                "conclusion": meta["conclusion"],
                "completed_at": meta["completed_at"],
                "core_features": core_features,
                "core_min_level": core_min_level,
            }
        )
    return {"schema": SCHEMA, "targets": targets}, missing


def render(document: dict) -> str:
    return json.dumps(document, indent=2, sort_keys=True) + "\n"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--evidence-dir", type=pathlib.Path, help="per-target <target>.jsonl files")
    parser.add_argument("--runs", type=pathlib.Path, help="per-target CI run metadata JSON")
    parser.add_argument("--out", type=pathlib.Path, default=EVIDENCE_PATH)
    parser.add_argument("--check", action="store_true", help="verify the committed record is current")
    args = parser.parse_args(argv)

    if args.check:
        if args.evidence_dir is None or args.runs is None:
            parser.error("--check needs --evidence-dir and --runs")
        document, missing = build_document(args.evidence_dir, args.runs)
        if missing:
            print("platform-matrix evidence is incomplete: " + ", ".join(missing), file=sys.stderr)
            return 1
        try:
            if args.out.read_text(encoding="utf-8") != render(document):
                print(
                    "platform-matrix evidence is stale: " + str(args.out.relative_to(ROOT)),
                    file=sys.stderr,
                )
                return 1
        except OSError:
            print("platform-matrix evidence is missing: " + str(args.out), file=sys.stderr)
            return 1
        return 0

    if args.evidence_dir is None or args.runs is None:
        parser.error("--evidence-dir and --runs are required")

    document, missing = build_document(args.evidence_dir, args.runs)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(render(document), encoding="utf-8")
    if missing:
        print("platform-matrix targets without evidence: " + ", ".join(missing), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
