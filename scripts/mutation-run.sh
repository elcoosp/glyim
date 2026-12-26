#!/usr/bin/env bash
# RG-08 mutation-run recorder.
#
# Runs `cargo mutants` per crate and appends one `glyim.mutation-run/1`
# record to `ledger/evidence/mutation.jsonl`. The record holds the real
# counts from `mutants.out/{caught,missed,timeout,unviable}.txt`; nothing
# here invents a score. A crate whose baseline build fails writes no
# record and fails the script.
#
# Usage:
#   scripts/mutation-run.sh [CRATE...]
# Defaults to the plan M4.10 core crates (RG-08). Set MUTATION_SHARD
# (e.g. 1/64) for a small sample; a sampled record is marked `sample`
# and cannot satisfy the RG-08 gate on its own.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STORE="${MUTATION_RUN_STORE:-$ROOT/ledger/evidence/mutation.jsonl}"
RUN_ID="${MUTATION_RUN_ID:-$(date -u +%Y-%m-%d)-main}"
FINISHED_AT="$(date -u +%Y-%m-%d)"
SHARD="${MUTATION_SHARD:-}"

if [ "$#" -gt 0 ]; then
  CRATES=("$@")
else
  CRATES=(glyim-frontend glyim-solve glyim-typeck glyim-lower glyim-borrowck glyim-opt glyim-layout)
fi

count_lines() {
  if [ -f "$1" ]; then
    grep -c . "$1" || true
  else
    echo 0
  fi
}

append_record() {
  local crate="$1" caught="$2" missed="$3" timeout="$4" unviable="$5"
  local line
  line="$(python3 - "$RUN_ID" "$crate" "$caught" "$missed" "$timeout" "$unviable" "$FINISHED_AT" "$SHARD" <<'PY'
import json, sys
run, crate, caught, missed, timeout, unviable, finished, shard = sys.argv[1:]
record = {
    "schema": "glyim.mutation-run/1",
    "run": run,
    "crate": crate,
    "mutants": int(caught) + int(missed) + int(timeout),
    "caught": int(caught),
    "missed": int(missed),
    "timeout": int(timeout),
    "unviable": int(unviable),
    "finished_at": finished,
}
if shard:
    record["sample"] = shard
print(json.dumps(record, separators=(",", ":")))
PY
)"
  mkdir -p "$(dirname "$STORE")"
  if [ -s "$STORE" ] && [ "$(tail -c 1 "$STORE" | wc -l | tr -d ' ')" -eq 0 ]; then
    printf '\n' >> "$STORE"
  fi
  printf '%s\n' "$line" >> "$STORE"
}

for crate in "${CRATES[@]}"; do
  out="$(mktemp -d)"
  args=(-p "$crate" --no-times -o "$out")
  if [ -n "$SHARD" ]; then
    args+=(--shard "$SHARD")
  fi
  if [ -n "${MUTATION_JOBS:-}" ]; then
    args+=(--jobs "$MUTATION_JOBS")
  fi
  if [ -n "${MUTATION_IN_PLACE:-}" ]; then
    args+=(--in-place)
  fi
  set +e
  (cd "$ROOT" && cargo mutants "${args[@]}") >/tmp/mutation-run-"$crate".log 2>&1
  status=$?
  set -e
  dir="$out/mutants.out"
  if [ ! -d "$dir" ]; then
    tail -20 /tmp/mutation-run-"$crate".log >&2
    rm -rf "$out"
    echo "cargo mutants for $crate produced no mutants.out (status $status); no record written" >&2
    exit 1
  fi
  caught="$(count_lines "$dir/caught.txt")"
  missed="$(count_lines "$dir/missed.txt")"
  timeout="$(count_lines "$dir/timeout.txt")"
  unviable="$(count_lines "$dir/unviable.txt")"
  if [ $((caught + missed + timeout)) -eq 0 ]; then
    rm -rf "$out"
    echo "cargo mutants for $crate tested zero mutants; no record written" >&2
    exit 1
  fi
  expected="$(mktemp)"
  cargo mutants --list -p "$crate" > "$expected" 2>/dev/null || true
  expected_n="$(grep -c . "$expected" || true)"
  rm -f "$expected"
  total=$((caught + missed + timeout + unviable))
  if [ "$total" -lt "$expected_n" ]; then
    rm -rf "$out"
    echo "cargo mutants for $crate tested only $total of $expected_n mutants; no record written" >&2
    exit 1
  fi
  append_record "$crate" "$caught" "$missed" "$timeout" "$unviable"
  echo "$crate: $caught caught, $missed missed, $timeout timeout, $unviable unviable"
  rm -rf "$out"
done
