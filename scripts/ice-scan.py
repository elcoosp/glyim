#!/usr/bin/env python3
"""Run the RG-01 ICE scan and append a record to
`ledger/evidence/ice.jsonl`.

RG-01 (`ledger/gates.toml`): "0 ICEs over the full fuzz corpus + generated
programs; >= 1000 cumulative CPU-hours of fuzzing, last 100 CPU-hours
clean". This script produces the scan leg — it compiles every file in the
fuzz corpus (`fuzz/corpus/`) and a deterministic `glyim-smith` batch
through the shared front half (`crates/glyim-smith/examples/ice_scan.rs`),
counting internal compiler errors (panics or `internal compiler error`
diagnostics). The CPU-hour leg is read from the fuzz campaign records in
`ledger/evidence/fuzz.jsonl` by the gate (and summarized here).

Usage:
  scripts/ice-scan.py [--out ledger/evidence/ice.jsonl]
      [--corpus fuzz/corpus] [--seeds 16]
      [--fuzz-store ledger/evidence/fuzz.jsonl] [--dry-run]
"""

from __future__ import annotations

import argparse
import datetime
import json
import pathlib
import socket
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_OUT = ROOT / "ledger" / "evidence" / "ice.jsonl"
DEFAULT_CORPUS = ROOT / "fuzz" / "corpus"
DEFAULT_FUZZ_STORE = ROOT / "ledger" / "evidence" / "fuzz.jsonl"
SCHEMA = "glyim.ice-scan/1"


def run(args: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        args,
        cwd=ROOT,
        check=False,
        capture_output=True,
        text=True,
    )


def cumulative_fuzz_cpu_hours(store: pathlib.Path) -> float:
    if not store.exists():
        return 0.0
    total_seconds = 0.0
    for line in store.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        record = json.loads(line)
        if record.get("schema") == "glyim.fuzz-campaign/1":
            total_seconds += float(record.get("cpu_seconds", 0.0))
    return total_seconds / 3600.0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=pathlib.Path, default=DEFAULT_OUT)
    parser.add_argument("--corpus", type=pathlib.Path, default=DEFAULT_CORPUS)
    parser.add_argument("--seeds", type=int, default=16)
    parser.add_argument("--fuzz-store", type=pathlib.Path, default=DEFAULT_FUZZ_STORE)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    cmd = [
        "cargo",
        "run",
        "-q",
        "-p",
        "glyim-smith",
        "--example",
        "ice_scan",
        "--",
        str(args.corpus),
        "--seeds",
        str(args.seeds),
    ]
    print("ICE scan: compiling fuzz corpus + smith batch ...", file=sys.stderr)
    proc = run(cmd)
    if proc.returncode != 0:
        print(proc.stdout, file=sys.stderr)
        print(proc.stderr, file=sys.stderr)
        print("ICE scan failed to run; no evidence record written", file=sys.stderr)
        return 1
    lines = [line for line in proc.stdout.splitlines() if line.strip()]
    if not lines:
        print("ICE scan produced no summary; no evidence record written", file=sys.stderr)
        return 1
    summary = json.loads(lines[-1])
    if proc.stderr.strip():
        print(proc.stderr, file=sys.stderr)

    rustc_version = run(["rustc", "--version"]).stdout.strip()
    if not rustc_version:
        print("rustc --version failed; no evidence record written", file=sys.stderr)
        return 1
    fuzz_hours = cumulative_fuzz_cpu_hours(args.fuzz_store)
    record = {
        "schema": SCHEMA,
        "scanner": "scripts/ice-scan.py",
        "corpus_files": int(summary["corpus_files"]),
        "generated_programs": int(summary["generated_programs"]),
        "ices": int(summary["ices"]),
        "rustc": rustc_version,
        "host": socket.gethostname(),
        "finished_at": datetime.date.today().isoformat(),
    }
    print(
        f"ICE scan: {record['ices']} ICE(s) over {record['corpus_files']} corpus file(s) "
        f"+ {record['generated_programs']} generated program(s); cumulative fuzz "
        f"{fuzz_hours:.2f} CPU-hours",
        file=sys.stderr,
    )

    if args.dry_run:
        print(json.dumps(record, separators=(",", ":")))
        return 1 if record["ices"] > 0 else 0

    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(record, separators=(",", ":")) + "\n")
    print(f"wrote 1 ICE scan record to {args.out}", file=sys.stderr)
    return 1 if record["ices"] > 0 else 0


if __name__ == "__main__":
    raise SystemExit(main())
