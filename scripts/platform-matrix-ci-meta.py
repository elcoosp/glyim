#!/usr/bin/env python3
"""Write one target's CI run metadata for the RG-19 platform matrix.

`scripts/platform-matrix-evidence.py` assembles `platform-matrix/evidence.json`
from per-target harness evidence (`glyim.evidence/1` JSONL) and one CI run
metadata record per target. Each platform CI job runs this script so the
metadata can be uploaded next to the evidence as an artifact:

  python3 scripts/platform-matrix-ci-meta.py \\
      --target linux-x86_64 --job test-ubuntu --out platform-matrix-out/ci.json

The record is:

  {"target": ..., "ci_job": ..., "run_id": <int>, "head_sha": "<40 hex>",
   "conclusion": "success", "completed_at": "2026-12-24T00:00:00Z"}

GitHub Actions supplies `GITHUB_RUN_ID` and `GITHUB_SHA`; the job passes its
own conclusion (`${{ job.status }}`) through `PLATFORM_MATRIX_CONCLUSION` (or
`--conclusion`) so a failed job still uploads an honest record.
`completed_at` defaults to the current UTC instant; pass `--completed-at` to
pin it.
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import pathlib
import sys


def utc_now() -> str:
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def build_record(
    target: str,
    job: str,
    run_id: str,
    head_sha: str,
    conclusion: str,
    completed_at: str,
) -> dict:
    if not target.strip():
        raise ValueError("target must not be empty")
    if not job.strip():
        raise ValueError("job must not be empty")
    try:
        parsed_run_id = int(run_id)
    except (TypeError, ValueError) as exc:
        raise ValueError(f"run_id must be an integer, got {run_id!r}") from exc
    sha = head_sha.strip()
    if len(sha) != 40 or any(c not in "0123456789abcdef" for c in sha):
        raise ValueError(f"head_sha must be 40 lowercase hex chars, got {head_sha!r}")
    if conclusion not in {"success", "failure", "cancelled"}:
        raise ValueError(
            f"conclusion must be success, failure or cancelled, got {conclusion!r}"
        )
    if not completed_at.strip():
        raise ValueError("completed_at must not be empty")
    return {
        "target": target,
        "ci_job": job,
        "run_id": parsed_run_id,
        "head_sha": sha,
        "conclusion": conclusion,
        "completed_at": completed_at,
    }


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, help="matrix target name")
    parser.add_argument("--job", required=True, help="CI job id (e.g. test-ubuntu)")
    parser.add_argument("--run-id", default=os.environ.get("GITHUB_RUN_ID"))
    parser.add_argument("--head-sha", default=os.environ.get("GITHUB_SHA"))
    parser.add_argument(
        "--conclusion", default=os.environ.get("PLATFORM_MATRIX_CONCLUSION")
    )
    parser.add_argument("--completed-at", default=None)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    args = parser.parse_args(argv)

    completed_at = args.completed_at if args.completed_at else utc_now()
    try:
        record = build_record(
            args.target,
            args.job,
            args.run_id,
            args.head_sha or "",
            args.conclusion or "",
            completed_at,
        )
    except ValueError as exc:
        print(f"platform-matrix CI metadata: {exc}", file=sys.stderr)
        return 2

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(
        json.dumps(record, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
