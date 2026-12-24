#!/usr/bin/env python3
"""Generate a deterministic CycloneDX 1.5 SBOM from the Cargo manifests.

The SBOM is manifest-derived (no absolute paths, no clock): every package in
the resolved workspace graph becomes a component, registry packages carry
their lockfile checksum, and the workspace crates are marked as local
components. Running the script twice on the same lockfile yields identical
bytes, on any machine.

Usage:
  scripts/gen-sbom.py [--out PATH]
  scripts/gen-sbom.py --check PATH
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
LOCKFILE = ROOT / "Cargo.lock"
MANIFEST = ROOT / "Cargo.toml"
DEFAULT_OUT = ROOT / "supply-chain" / "sbom.cdx.json"

SCHEMA = "glyim.supply-chain-sbom/1"


def workspace_version() -> str:
    text = MANIFEST.read_text(encoding="utf-8")
    section = text.split("[workspace.package]", 1)[1]
    section = section.split("\n[", 1)[0]
    match = re.search(r'^version\s*=\s*"([^"]+)"', section, re.MULTILINE)
    return match.group(1) if match else "0.0.0"


def lockfile_checksums() -> dict[tuple[str, str], str]:
    text = LOCKFILE.read_text(encoding="utf-8")
    checksums: dict[tuple[str, str], str] = {}
    for block in text.split("[[package]]")[1:]:
        name = re.search(r'^name\s*=\s*"([^"]+)"', block, re.MULTILINE)
        version = re.search(r'^version\s*=\s*"([^"]+)"', block, re.MULTILINE)
        checksum = re.search(r'^checksum\s*=\s*"([^"]+)"', block, re.MULTILINE)
        if name and version and checksum:
            checksums[(name.group(1), version.group(1))] = checksum.group(1)
    return checksums


def load_metadata() -> dict:
    proc = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    )
    return json.loads(proc.stdout)


def purl(name: str, version: str) -> str:
    return f"pkg:cargo/{name}@{version}"


def build_sbom() -> dict:
    metadata = load_metadata()
    checksums = lockfile_checksums()
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = metadata["resolve"]["nodes"]

    refs: dict[str, str] = {}
    versions = {}
    for package_id, package in packages.items():
        versions.setdefault(package["name"], []).append(package["version"])
    for package_id, package in packages.items():
        name = package["name"]
        version = package["version"]
        if versions[name].count(version) > 1:
            refs[package_id] = f"{purl(name, version)}?source={package.get('source') or 'local'}"
        else:
            refs[package_id] = purl(name, version)

    components = []
    dependencies = []
    for package_id in sorted(packages, key=lambda pid: refs[pid]):
        package = packages[package_id]
        name = package["name"]
        version = package["version"]
        source = package.get("source")
        component = {
            "type": "library",
            "bom-ref": refs[package_id],
            "name": name,
            "version": version,
            "scope": "required",
        }
        if source:
            component["purl"] = purl(name, version)
            checksum = checksums.get((name, version))
            if checksum:
                component["hashes"] = [{"alg": "SHA-256", "content": checksum}]
        else:
            component["properties"] = [{"name": "glyim:workspace-member", "value": "true"}]
        components.append(component)

    for node in nodes:
        depends_on = sorted(refs[dep] for dep in node["dependencies"])
        dependencies.append({"ref": refs[node["id"]], "dependsOn": depends_on})
    dependencies.sort(key=lambda entry: entry["ref"])

    version = workspace_version()
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "tools": [
                {
                    "name": "glyim-gen-sbom",
                    "version": version,
                }
            ],
            "component": {
                "type": "application",
                "bom-ref": f"glyim@{version}",
                "name": "glyim",
                "version": version,
                "licenses": [{"expression": "MIT"}],
            },
            "properties": [
                {"name": "glyim:sbom-schema", "value": SCHEMA},
                {"name": "glyim:lockfile-sha256", "value": lockfile_digest()},
            ],
        },
        "components": components,
        "dependencies": dependencies,
    }


def lockfile_digest() -> str:
    return hashlib.sha256(LOCKFILE.read_bytes()).hexdigest()


def render() -> str:
    return json.dumps(build_sbom(), indent=2, ensure_ascii=False) + "\n"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=pathlib.Path, default=None)
    parser.add_argument("--check", type=pathlib.Path, default=None)
    args = parser.parse_args(argv)

    text = render()
    if args.check is not None:
        try:
            existing = args.check.read_text(encoding="utf-8")
        except OSError as err:
            print(f"gen-sbom: cannot read {args.check}: {err}", file=sys.stderr)
            return 1
        if existing != text:
            print(f"gen-sbom: {args.check} is stale; regenerate it", file=sys.stderr)
            return 1
        return 0
    out = args.out or DEFAULT_OUT
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(text, encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
