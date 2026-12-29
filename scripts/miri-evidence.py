#!/usr/bin/env python3
"""Run the RG-07 Miri-clean evidence check and append records to
`ledger/evidence/miri.jsonl`.

RG-07 (`ledger/gates.toml`): "unwrap/expect/panic outside allow-list = 0;
unsafe only in allow-listed modules, each Miri-clean". The panic and unsafe
ratchets are measured by `glyim-metrics`; this script produces the third
leg — one `glyim.miri-evidence/1` record per crate listed in
`ledger/unsafe-allowlist.toml`.

Miri interprets programs rather than running them natively, so the
selection per crate is the targeted subset of tests that exercises the
allow-listed unsafe surface:

  - glyim-runtime: alloc / dealloc / drop_in_place (the allocator + FFI
    drop helpers).
  - glyim-proc-macro: the C-ABI token-stream round-trip (pm_ts_alloc /
    pm_ts_push / pm_to_tokens / pm_ts_free).
  - glyim-codegen-llvm: a pure-Rust ABI-classification test (the LLVM C
    API itself cannot be interpreted by Miri).
  - glyim-bench: a CLI parse test run under the crate's counting
    `GlobalAlloc` (which every lib test exercises).

Usage:
  scripts/miri-evidence.py [--out ledger/evidence/miri.jsonl]
      [--crate NAME ...] [--dry-run]
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import pathlib
import re
import socket
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ALLOWLIST = ROOT / "ledger" / "unsafe-allowlist.toml"
DEFAULT_OUT = ROOT / "ledger" / "evidence" / "miri.jsonl"
SCHEMA = "glyim.miri-evidence/1"

# Targeted test selections per allow-listed crate (passed to libtest as
# filters). Chosen to exercise the crate's unsafe surface without tripping
# Miri's unsupported-operation limits (process spawning, dlopen, LLVM FFI).
TEST_SELECTION: dict[str, list[str]] = {
    "glyim-runtime": ["tests::alloc::", "tests::dealloc::", "tests::drop_in_place::"],
    "glyim-proc-macro": ["abi_alloc_push_free_roundtrip"],
    "glyim-codegen-llvm": ["test_classify_scalar_i32"],
    "glyim-bench": ["run_defaults_match_the_m2_2_gate_shape"],
}


def run(args: list[str], *, env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        args,
        cwd=ROOT,
        env=env,
        check=False,
        capture_output=True,
        text=True,
    )


def allowlisted_crates() -> list[str]:
    return re.findall(
        r'^crate\s*=\s*"([^"]+)"', ALLOWLIST.read_text(encoding="utf-8"), re.MULTILINE
    )


def parse_passed(output: str) -> int:
    for line in output.splitlines():
        if line.startswith("test result:") and " passed;" in line:
            result = line.split("test result:")[1].strip()
            if result.startswith("ok. "):
                result = result[len("ok. ") :]
            return int(result.split(" passed;")[0])
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=pathlib.Path, default=DEFAULT_OUT)
    parser.add_argument("--crate", action="append", dest="crates", default=None)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    crates = args.crates or allowlisted_crates()
    unknown = [name for name in crates if name not in TEST_SELECTION]
    if unknown:
        print(
            f"no targeted Miri test selection for: {', '.join(unknown)} "
            f"(add one to TEST_SELECTION in {pathlib.Path(__file__).name})",
            file=sys.stderr,
        )
        return 2

    sysroot = run(["rustc", "+nightly", "--print", "sysroot"])
    if sysroot.returncode != 0:
        print(sysroot.stderr, file=sys.stderr)
        return 1
    toolchain = pathlib.Path(sysroot.stdout.strip()).name
    rustc_version = run(["rustc", "+nightly", "--version"]).stdout.strip()
    miri_version = run(["cargo", "+nightly", "miri", "--version"]).stdout.strip()
    if not miri_version:
        print("cargo +nightly miri is not available", file=sys.stderr)
        return 1
    host = socket.gethostname()
    finished_at = datetime.date.today().isoformat()

    records: list[dict] = []
    failed = False
    for crate in crates:
        filters = TEST_SELECTION[crate]
        cmd = ["cargo", "+nightly", "miri", "test", "-p", crate, "--lib", "--", *filters]
        print(f"Miri: {crate} [{', '.join(filters)}] ...", file=sys.stderr)
        env = dict(os.environ)
        env.setdefault("MIRIFLAGS", "-Zmiri-disable-isolation")
        proc = run(cmd, env=env)
        combined = proc.stdout + proc.stderr
        if proc.returncode == 0:
            tests_run = parse_passed(combined)
            if tests_run == 0:
                print(
                    f"Miri: {crate} ran 0 tests for filters {filters}; refusing to record",
                    file=sys.stderr,
                )
                return 1
            ub_errors = 0
        else:
            # A real Miri UB report fails the test binary with "Undefined
            # Behavior"; any other non-zero exit (unit Miri cannot
            # interpret) aborts without writing a record.
            if "Undefined Behavior" in combined:
                ub_errors = combined.count("Undefined Behavior")
                tests_run = max(parse_passed(combined), 1)
                print(f"Miri: {crate} reported UB ({ub_errors} error(s))", file=sys.stderr)
                failed = True
            else:
                print(combined, file=sys.stderr)
                print(
                    f"Miri: {crate} failed without an Undefined Behavior report; "
                    "not recording an evidence line",
                    file=sys.stderr,
                )
                return 1
        record = {
            "schema": SCHEMA,
            "crate": crate,
            "tests": " ".join(filters),
            "tests_run": tests_run,
            "ub_errors": ub_errors,
            "toolchain": toolchain,
            "rustc": rustc_version,
            "miri": miri_version,
            "host": host,
            "finished_at": finished_at,
        }
        records.append(record)

    if args.dry_run:
        for record in records:
            print(json.dumps(record, separators=(",", ":")))
        return 1 if failed else 0

    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("a", encoding="utf-8") as handle:
        for record in records:
            handle.write(json.dumps(record, separators=(",", ":")) + "\n")
    print(f"wrote {len(records)} Miri record(s) to {args.out}", file=sys.stderr)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
