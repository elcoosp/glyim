#!/usr/bin/env python3
"""Measure the RG-05 (incremental soundness) and RG-14 (incremental latency)
evidence records and append them to `ledger/evidence/incremental.jsonl`.

RG-05 — `glyim.incremental-soundness/1`:
  drives the seeded incremental ≡ clean object-byte oracle
  (`crates/glyim-pipeline/examples/incremental_oracle.rs`) over the requested
  number of random edit sequences. Every edit compiles an incremental
  `Database` and a fresh clean `Database` to LLVM object bytes and compares
  diagnostics + object bytes.

RG-14 — `glyim.incremental-latency/1`:
  generates a synthetic 50k-LOC crate, measures body-only-edit check latency
  through a warm `Database` (the harness's `check-latency` subcommand), then
  times a cold debug build-to-executable with the CLI (`--emit=exec
  --debug-info`, fresh `GLYIM_CACHE_DIR` so the compile cache cannot serve a
  hit).

Usage:
  scripts/incremental-evidence.py [--out ledger/evidence/incremental.jsonl]
      [--sequences 10000] [--edits-per-sequence 1] [--seed 285000960]
      [--latency-edits 5] [--functions 250] [--body-lines 200]

The script rebuilds the harness and CLI, and requires LLVM 23
(`LLVM_SYS_231_PREFIX`). Each run appends one soundness and one latency
record; the gate picks the newest by finish date.
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_OUT = ROOT / "ledger" / "evidence" / "incremental.jsonl"
HARNESS = ROOT / "target" / "debug" / "examples" / "incremental_oracle"
CLI = ROOT / "target" / "debug" / "glyim-cli"
RUNTIME_LIB = ROOT / "target" / "debug" / "libglyim_runtime.a"
SOUNDNESS_SCHEMA = "glyim.incremental-soundness/1"
LATENCY_SCHEMA = "glyim.incremental-latency/1"


def base_env() -> dict[str, str]:
    env = dict(os.environ)
    if "LLVM_SYS_231_PREFIX" not in env:
        llvm = pathlib.Path("/opt/homebrew/opt/llvm@23")
        if llvm.is_dir():
            env["LLVM_SYS_231_PREFIX"] = str(llvm)
    return env


def run_checked(args: list[str], *, env: dict[str, str], cwd: pathlib.Path = ROOT) -> str:
    proc = subprocess.run(
        args,
        cwd=cwd,
        env=env,
        check=False,
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"{' '.join(args)} exited {proc.returncode}\n"
            f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
        )
    return proc.stdout


def build(env: dict[str, str]) -> None:
    print("building the incremental harness and CLI ...", file=sys.stderr)
    run_checked(
        ["cargo", "build", "-q", "-p", "glyim-pipeline", "--example", "incremental_oracle"],
        env=env,
    )
    run_checked(
        ["cargo", "build", "-q", "-p", "glyim-cli", "-p", "glyim-runtime"],
        env=env,
    )
    if not HARNESS.is_file() or not CLI.is_file():
        raise RuntimeError("expected harness/CLI binaries were not produced")


def generate_large_crate(path: pathlib.Path, functions: int, body_lines: int) -> int:
    """Writes a deterministic synthetic crate and returns its LOC count."""
    lines: list[str] = []
    for i in range(functions):
        lines.append(f"fn f{i}(a: i32, b: i32) -> i32 {{")
        lines.append("    let mut acc: i32 = a + b;")
        if i == 0:
            lines.append("    acc = acc + 0;")
        for j in range(body_lines):
            lines.append(f"    acc = acc + {((i * 31 + j * 7) % 19) + 1};")
        lines.append("    acc = acc * 3 - 2;")
        lines.append("    acc")
        lines.append("}")
        lines.append("")
    lines.append("fn main() -> i32 {")
    lines.append("    let mut t: i32 = 0;")
    for i in range(functions):
        lines.append(f"    t = t + f{i}({i % 5}, {i % 7});")
    lines.append("    t")
    lines.append("}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return len(lines)


def soundness_record(env: dict[str, str], args: argparse.Namespace, date: str) -> dict:
    print(
        f"RG-05: {args.sequences} random edit sequence(s) "
        f"(×{args.edits_per_sequence} edit(s)) incremental ≡ clean oracle ...",
        file=sys.stderr,
    )
    stdout = run_checked(
        [
            str(HARNESS),
            "soundness",
            "--sequences",
            str(args.sequences),
            "--edits-per-sequence",
            str(args.edits_per_sequence),
            "--seed",
            str(args.seed),
            "--date",
            date,
        ],
        env=env,
    )
    lines = [line for line in stdout.strip().splitlines() if line.strip()]
    if not lines:
        raise RuntimeError("soundness harness produced no JSON record")
    record = json.loads(lines[-1])
    if record.get("schema") != SOUNDNESS_SCHEMA:
        raise RuntimeError(f"unexpected soundness record: {record}")
    return record


def latency_record(env: dict[str, str], args: argparse.Namespace, date: str) -> dict:
    with tempfile.TemporaryDirectory(prefix="glyim-incremental-") as tmp:
        tmpdir = pathlib.Path(tmp)
        source = tmpdir / "incremental-50k.g"
        loc = generate_large_crate(source, args.functions, args.body_lines)
        if loc < 50_000:
            raise RuntimeError(
                f"synthetic crate is {loc} LOC < 50000; increase --body-lines"
            )
        print(f"RG-14: generated {loc}-LOC crate at {source}", file=sys.stderr)

        print(
            f"RG-14: measuring body-only edit check latency over {args.latency_edits} edit(s) ...",
            file=sys.stderr,
        )
        stdout = run_checked(
            [
                str(HARNESS),
                "check-latency",
                "--source",
                str(source),
                "--edits",
                str(args.latency_edits),
            ],
            env=env,
        )
        check = json.loads(stdout.strip().splitlines()[-1])
        if check.get("schema") != "glyim.incremental-latency-check/1":
            raise RuntimeError(f"unexpected check-latency record: {check}")

        exe = tmpdir / "incremental-50k.exe"
        cache_dir = tmpdir / "cache"
        build_env = dict(env)
        build_env["GLYIM_CACHE_DIR"] = str(cache_dir)
        if RUNTIME_LIB.is_file():
            build_env["GLYIM_RUNTIME_LIB"] = str(RUNTIME_LIB)
        print("RG-14: measuring cold debug build-to-exe ...", file=sys.stderr)
        start = time.monotonic()
        run_checked(
            [
                str(CLI),
                str(source),
                "--emit=exec",
                "--debug-info",
                "-o",
                str(exe),
            ],
            env=build_env,
        )
        build_ms = int(round((time.monotonic() - start) * 1000))
        if not exe.is_file():
            raise RuntimeError("debug build did not produce an executable")

    return {
        "schema": LATENCY_SCHEMA,
        "crate_loc": int(check["crate_loc"]),
        "edits": int(check["edits"]),
        "check_us_p95": int(check["check_us_p95"]),
        "check_us_max": int(check["check_us_max"]),
        "build_to_exe_ms": build_ms,
        "host": socket.gethostname(),
        "finished_at": date,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=pathlib.Path, default=DEFAULT_OUT)
    parser.add_argument("--sequences", type=int, default=10_000)
    parser.add_argument("--edits-per-sequence", type=int, default=1)
    parser.add_argument("--seed", type=int, default=0x1106_0800)
    parser.add_argument("--latency-edits", type=int, default=5)
    parser.add_argument("--functions", type=int, default=250)
    parser.add_argument("--body-lines", type=int, default=200)
    parser.add_argument("--no-build", action="store_true")
    args = parser.parse_args()

    env = base_env()
    if not args.no_build:
        build(env)
    date = datetime.date.today().isoformat()
    soundness = soundness_record(env, args, date)
    latency = latency_record(env, args, date)

    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("a", encoding="utf-8") as fh:
        fh.write(json.dumps(soundness, separators=(",", ":")) + "\n")
        fh.write(json.dumps(latency, separators=(",", ":")) + "\n")
    print("wrote:")
    print(json.dumps(soundness, indent=2))
    print(json.dumps(latency, indent=2))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except RuntimeError as exc:
        print(f"error: {exc}", file=sys.stderr)
        raise SystemExit(1)
