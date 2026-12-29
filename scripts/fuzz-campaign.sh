#!/usr/bin/env bash
# RG-24 fuzz campaign runner.
#
# Runs the structured fuzz targets for a fixed budget and appends one
# `glyim.fuzz-campaign/1` record per target to `ledger/evidence/fuzz.jsonl`
# (plan §3.4: campaign id, corpus hash, target, CPU-seconds, findings).
# The records are the honest input of the RG-24 gate; nothing here invents
# a verdict, and a crash is recorded as a finding and fails the script
# after the records are written so the farm never looks clean on a crash.
#
# Budgets (override with FUZZ_CAMPAIGN_RUNS):
#   "<target>:<runs>:<max_len>[:<max_seconds>] ..."
# The optional max_seconds caps the target with libFuzzer's -max_total_time
# (a wall-clock budget; -runs stays the deterministic stop condition for the
# default spec). The default matches the PR `fuzz-smoke` tier; the scheduled
# farm may widen it.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STORE="${FUZZ_CAMPAIGN_STORE:-$ROOT/ledger/evidence/fuzz.jsonl}"
DRY_RUN=0
for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY_RUN=1 ;;
    *) echo "usage: $0 [--dry-run]" >&2; exit 2 ;;
  esac
done

CAMPAIGN="${FUZZ_CAMPAIGN_ID:-$(date -u +%Y-%m-%d)-main}"
FINISHED_AT="$(date -u +%Y-%m-%d)"
RUNS="${FUZZ_CAMPAIGN_RUNS:-fuzz_parse_tokens:5000:4096 fuzz_mir_passes:2000:64 fuzz_compile_smith:500:64}"

corpus_sha256() {
  python3 - "$1" <<'PY'
import hashlib, os, sys
root = sys.argv[1]
digest = hashlib.sha256()
if os.path.isdir(root):
    for name in sorted(os.listdir(root)):
        path = os.path.join(root, name)
        if not os.path.isfile(path):
            continue
        digest.update(name.encode("utf-8"))
        digest.update(b"\0")
        with open(path, "rb") as handle:
            digest.update(handle.read())
        digest.update(b"\0")
print(digest.hexdigest())
PY
}

now_seconds() {
  python3 -c 'import time; print(f"{time.time():.3f}")'
}

cpuseconds() {
  python3 -c "import sys; print(round(float(sys.argv[2]) - float(sys.argv[1]), 3))" "$1" "$2"
}

append_record() {
  local target="$1" sha="$2" cpu="$3" findings="$4"
  local line
  line="$(python3 - "$CAMPAIGN" "$target" "$sha" "$cpu" "$findings" "$FINISHED_AT" <<'PY'
import json, sys
campaign, target, sha, cpu, findings, finished = sys.argv[1:]
print(json.dumps({
    "schema": "glyim.fuzz-campaign/1",
    "campaign": campaign,
    "target": target,
    "corpus_sha256": sha,
    "cpu_seconds": float(cpu),
    "findings": int(findings),
    "finished_at": finished,
}, separators=(",", ":")))
PY
)"
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '%s\n' "$line"
  else
    mkdir -p "$(dirname "$STORE")"
    # Append-only. The file may not end in a newline if it was hand-edited;
    # keep records on their own lines.
    if [ -s "$STORE" ] && [ "$(tail -c 1 "$STORE" | wc -l | tr -d ' ')" -eq 0 ]; then
      printf '\n' >> "$STORE"
    fi
    printf '%s\n' "$line" >> "$STORE"
  fi
}

OVERALL_FINDINGS=0
for spec in $RUNS; do
  IFS=: read -r target runs max_len max_seconds <<<"$spec"
  args=("-runs=$runs" "-max_len=$max_len")
  if [ -n "${max_seconds:-}" ]; then
    args+=("-max_total_time=$max_seconds")
  fi
  corpus="$ROOT/fuzz/corpus/$target"
  sha="$(corpus_sha256 "$corpus")"
  artifacts="$ROOT/fuzz/artifacts/$target"
  before=0
  [ -d "$artifacts" ] && before="$(find "$artifacts" -type f -name 'crash-*' | wc -l | tr -d ' ')"

  host_target="${FUZZ_TARGET:-$(rustc -vV | awk '/^host:/ {print $2}')}"
  log="$(mktemp)"
  start="$(now_seconds)"
  set +e
  (cd "$ROOT/fuzz" && cargo fuzz run --target "$host_target" -s none "$target" -- "${args[@]}") >"$log" 2>&1
  status=$?
  set -e
  end="$(now_seconds)"
  cpu="$(cpuseconds "$start" "$end")"
  # A build failure is not a campaign: never append a fake finding for it.
  if [ "$status" -ne 0 ] && grep -q "failed to build fuzz script" "$log"; then
    tail -20 "$log" >&2
    rm -f "$log"
    echo "fuzz target $target failed to build; no campaign record written" >&2
    exit 1
  fi
  rm -f "$log"

  after=0
  [ -d "$artifacts" ] && after="$(find "$artifacts" -type f -name 'crash-*' | wc -l | tr -d ' ')"
  findings=$((after - before))
  if [ "$status" -ne 0 ] && [ "$findings" -eq 0 ]; then
    findings=1
  fi
  OVERALL_FINDINGS=$((OVERALL_FINDINGS + findings))
  append_record "$target" "$sha" "$cpu" "$findings"
done

if [ "$OVERALL_FINDINGS" -ne 0 ]; then
  echo "fuzz campaign $CAMPAIGN recorded $OVERALL_FINDINGS finding(s); triage them within 7 days" >&2
  exit 1
fi
