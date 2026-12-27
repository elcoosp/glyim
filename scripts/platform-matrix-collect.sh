#!/usr/bin/env bash
# Collect one target's RG-19 platform-matrix evidence.
#
# Usage: scripts/platform-matrix-collect.sh <target>
#
# Runs the committed fixture slices through the corpus tests for every
# readiness rung the gate computes:
#
#   cp-gam   compile-pass, gam backend   (L1/L2 rungs, fixtures-compile.txt)
#   cp-llvm  compile-pass, llvm backend  (L1/L2 rungs, fixtures-compile.txt)
#   cf       compile-fail                (L2 rung, fixtures-compile.txt)
#   rp-gam   run-pass, gam backend       (L3 rung, fixtures-run-gam.txt)
#   rp-llvm  run-pass, llvm backend      (L4 rung, fixtures-run-llvm.txt)
#
# plus the ledger scenarios in `platform-matrix/scenarios.txt` for the core
# features that have no dedicated `.g` fixture rung, and concatenates the
# emitted `glyim.evidence/1` JSONL into `platform-matrix-out/<target>.jsonl`.
#
# The script never fabricates evidence: a failing corpus test or scenario
# aborts the job, and the caller's metadata step records the job's real
# conclusion.
set -euo pipefail

target="${1:?usage: platform-matrix-collect.sh <target>}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

out="$root/platform-matrix-out"
mkdir -p "$out"

# Pin the runtime staticlib the harness links every native fixture against:
# `find_runtime_staticlib` otherwise guesses from the working directory and
# the test binary's ancestors, which is easy to lose behind a cache restore.
runtime_lib=""
for candidate in "$root/target/debug/libglyim_runtime.a" "$root/target/debug/glyim_runtime.lib"; do
    if [ -f "$candidate" ]; then
        runtime_lib="$candidate"
        break
    fi
done
if [ -z "$runtime_lib" ]; then
    echo "platform-matrix-collect: build the runtime staticlib first (cargo build -p glyim-runtime)" >&2
    exit 1
fi
export GLYIM_RUNTIME_LIB="$runtime_lib"

compile_slice="$root/platform-matrix/fixtures-compile.txt"
gam_slice="$root/platform-matrix/fixtures-run-gam.txt"
llvm_slice="$root/platform-matrix/fixtures-run-llvm.txt"

# Each invocation writes its own JSONL; the corpus tests truncate the file
# (`write_evidence` creates it), so the rungs must not share a path.
GLYIM_TEST_FIXTURES="$compile_slice" GLYIM_TEST_EVIDENCE="$out/cp-gam.jsonl" \
    cargo test -q -p glyim-test --features glyim-test/real-llvm --test compile_pass_corpus
GLYIM_TEST_FIXTURES="$compile_slice" GLYIM_TEST_REAL_LLVM=1 GLYIM_TEST_EVIDENCE="$out/cp-llvm.jsonl" \
    cargo test -q -p glyim-test --features glyim-test/real-llvm --test compile_pass_corpus
GLYIM_TEST_FIXTURES="$compile_slice" GLYIM_TEST_REAL_LLVM=1 GLYIM_TEST_EVIDENCE="$out/cf.jsonl" \
    cargo test -q -p glyim-test --features glyim-test/real-llvm --test compile_fail_corpus
GLYIM_TEST_FIXTURES="$gam_slice" GLYIM_TEST_EVIDENCE="$out/rp-gam.jsonl" \
    cargo test -q -p glyim-test --features glyim-test/real-llvm --test run_pass_corpus
GLYIM_TEST_FIXTURES="$llvm_slice" GLYIM_TEST_REAL_LLVM=1 GLYIM_TEST_EVIDENCE="$out/rp-llvm.jsonl" \
    cargo test -q -p glyim-test --features glyim-test/real-llvm --test run_pass_corpus

scenarios="$(grep -v '^[[:space:]]*#' "$root/platform-matrix/scenarios.txt" | grep -v '^[[:space:]]*$' | paste -sd, -)"
GLYIM_LEDGER_RUN_FILTER="$scenarios" \
    cargo run -q -p glyim-ledger -- run "$root" --out "$out/scenarios.jsonl"

cat "$out"/cp-gam.jsonl \
    "$out"/cp-llvm.jsonl \
    "$out"/cf.jsonl \
    "$out"/rp-gam.jsonl \
    "$out"/rp-llvm.jsonl \
    "$out"/scenarios.jsonl > "$out/$target.jsonl"

echo "wrote $out/$target.jsonl ($(wc -l < "$out/$target.jsonl") evidence records)"
