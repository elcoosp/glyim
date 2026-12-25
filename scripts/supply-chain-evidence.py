#!/usr/bin/env python3
"""Run the RG-18 supply-chain checks and record the evidence document.

Artifacts written under `supply-chain/`:
  - `sbom.cdx.json`: deterministic manifest-derived CycloneDX 1.5 SBOM
    (produced by `scripts/gen-sbom.py`);
  - `evidence.json`: the result document consumed by the `supply-chain`
    gate arm in `tools/glyim-ledger/src/gates.rs`.

Every check is actually executed here; `clean` is set only from the tool's
exit code (and the parsed audit report). The signed-artifact half of RG-18 is
recorded separately by the release pipeline in
`supply-chain/signed-artifacts.json` (`scripts/sign-artifacts.py`): the
SBOM is signed with the repo-local Ed25519 test key and the record is only
written when the signature verifies.

Usage:
  scripts/supply-chain-evidence.py [--check]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SC_DIR = ROOT / "supply-chain"
SBOM_PATH = SC_DIR / "sbom.cdx.json"
EVIDENCE_PATH = SC_DIR / "evidence.json"
GEN_SBOM = ROOT / "scripts" / "gen-sbom.py"
SIGN_ARTIFACTS = ROOT / "scripts" / "sign-artifacts.py"
SIGNED_PATH = SC_DIR / "signed-artifacts.json"
SCHEMA = "glyim.supply-chain/1"


def run(args: list[str]) -> tuple[int, str, str]:
    proc = subprocess.run(
        args,
        cwd=ROOT,
        check=False,
        capture_output=True,
        text=True,
    )
    return proc.returncode, proc.stdout, proc.stderr


ANSI_RE = re.compile(r"\x1b\[[0-9;]*m")


def deny_results() -> dict:
    code, stdout, stderr = run(["cargo", "deny", "check"])
    lines = [
        ANSI_RE.sub("", line).strip()
        for line in (stdout + "\n" + stderr).splitlines()
        if line.strip()
    ]
    summary = next(
        (line for line in reversed(lines) if line.startswith("advisories ")),
        lines[-1] if lines else "",
    )
    return {"clean": code == 0, "summary": summary}


def audit_results() -> dict:
    code, stdout, stderr = run(["cargo", "audit", "--format", "json"])
    try:
        report = json.loads(stdout)
    except json.JSONDecodeError:
        detail = (stderr or stdout).strip().splitlines()
        return {
            "clean": False,
            "vulnerabilities": 0,
            "warnings": 0,
            "error": detail[-1] if detail else f"cargo audit exited {code}",
        }
    vulnerabilities = int(report.get("vulnerabilities", {}).get("count", 0))
    warnings = sum(
        len(entries) for entries in report.get("warnings", {}).values() if isinstance(entries, list)
    )
    return {
        "clean": bool(report.get("vulnerabilities", {}).get("found") is False) and code == 0,
        "vulnerabilities": vulnerabilities,
        "warnings": warnings,
    }


def sbom_results(write: bool = True) -> dict:
    if write:
        code, stdout, stderr = run([sys.executable, str(GEN_SBOM), "--out", str(SBOM_PATH)])
        if code != 0:
            return {"path": "supply-chain/sbom.cdx.json", "error": (stderr or stdout).strip()}
    try:
        data = SBOM_PATH.read_bytes()
    except OSError as err:
        return {"path": "supply-chain/sbom.cdx.json", "error": f"cannot read SBOM: {err}"}
    document = json.loads(data)
    return {
        "path": "supply-chain/sbom.cdx.json",
        "format": document.get("bomFormat", ""),
        "spec_version": document.get("specVersion", ""),
        "components": len(document.get("components", [])),
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def build_evidence(write_sbom: bool = True) -> dict:
    return {
        "schema": SCHEMA,
        "deny": deny_results(),
        "audit": audit_results(),
        "sbom": sbom_results(write_sbom),
    }


def render(document: dict) -> str:
    return json.dumps(document, indent=2, sort_keys=True) + "\n"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="verify committed artifacts are current")
    args = parser.parse_args(argv)

    SC_DIR.mkdir(parents=True, exist_ok=True)

    if args.check:
        stale = []
        code, _, _ = run([sys.executable, str(GEN_SBOM), "--check", str(SBOM_PATH)])
        if code != 0:
            stale.append(str(SBOM_PATH.relative_to(ROOT)))
        code, _, _ = run(
            [sys.executable, str(SIGN_ARTIFACTS), "--check", "--out", str(SIGNED_PATH)]
        )
        if code != 0:
            stale.append(str(SIGNED_PATH.relative_to(ROOT)))
        text = render(build_evidence(write_sbom=False))
        try:
            if EVIDENCE_PATH.read_text(encoding="utf-8") != text:
                stale.append(str(EVIDENCE_PATH.relative_to(ROOT)))
        except OSError:
            stale.append(str(EVIDENCE_PATH.relative_to(ROOT)))
        if stale:
            print("supply-chain evidence is stale: " + ", ".join(stale), file=sys.stderr)
            return 1
        return 0

    document = build_evidence()
    text = render(document)
    EVIDENCE_PATH.write_text(text, encoding="utf-8")
    sign_code, sign_stdout, sign_stderr = run(
        [sys.executable, str(SIGN_ARTIFACTS), "--out", str(SIGNED_PATH)]
    )
    if sign_code != 0:
        detail = (sign_stderr or sign_stdout).strip()
        print(f"supply-chain: signing failed: {detail}", file=sys.stderr)
    clean = (
        document["deny"]["clean"]
        and document["audit"]["clean"]
        and "error" not in document["sbom"]
        and document["sbom"].get("components", 0) > 0
        and sign_code == 0
    )
    return 0 if clean else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
