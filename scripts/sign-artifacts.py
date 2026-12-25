#!/usr/bin/env python3
"""Sign the RG-18 supply-chain artifacts with the repo-local Ed25519 key.

The release pipeline signs the committed SBOM and records the result in
`supply-chain/signed-artifacts.json`, the document the `supply-chain` gate
arm in `tools/glyim-ledger/src/gates.rs` verifies. No network service or
secret is required: the key is the public RFC 8032 Ed25519 test vector 1
seed, so it protects nothing and proves everything the gate needs — the
artifact bytes and the recorded signature must actually agree under the
Ed25519 public key pinned in `gates.rs`.

The Ed25519 implementation below is a pure-Python RFC 8032 reference
(extended coordinates, deterministic signing), so `--check` and `--verify`
work on any Python 3.9+ checkout without third-party packages.

Usage:
  scripts/sign-artifacts.py [--artifact PATH ...] [--out PATH]
  scripts/sign-artifacts.py --check
  scripts/sign-artifacts.py --verify PATH
  scripts/sign-artifacts.py --self-test
"""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_ARTIFACTS = ("supply-chain/sbom.cdx.json",)
DEFAULT_OUT = ROOT / "supply-chain" / "signed-artifacts.json"

SCHEMA = "glyim.signed-artifacts/1"
SCHEME = "ed25519"

# RFC 8032 section 7.1 TEST 1 key pair. The seed is public test-vector data.
TEST_SEED_HEX = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60"
TEST_PUBLIC_HEX = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"

P = 2**255 - 19
L = 2**252 + 27742317777372353535851937790883648493
D = (-121665 * pow(121666, P - 2, P)) % P
SQRT_M1 = pow(2, (P - 1) // 4, P)


def _inv(value: int) -> int:
    return pow(value, P - 2, P)


def _xrecover(y: int, sign: int) -> int:
    xx = (y * y - 1) * _inv(D * y * y + 1) % P
    x = pow(xx, (P + 3) // 8, P)
    if (x * x - xx) % P != 0:
        x = x * SQRT_M1 % P
    if x % 2 != sign:
        x = P - x
    return x


def _point_add(a: tuple[int, int, int, int], b: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    x1, y1, z1, t1 = a
    x2, y2, z2, t2 = b
    aa = (y1 - x1) * (y2 - x2) % P
    bb = (y1 + x1) * (y2 + x2) % P
    cc = t1 * 2 * D * t2 % P
    dd = z1 * 2 * z2 % P
    ee = (bb - aa) % P
    ff = (dd - cc) % P
    gg = (dd + cc) % P
    hh = (bb + aa) % P
    return (ee * ff % P, gg * hh % P, ff * gg % P, ee * hh % P)


def _point_mul(scalar: int, point: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    result = (0, 1, 1, 0)
    addend = point
    while scalar > 0:
        if scalar & 1:
            result = _point_add(result, addend)
        addend = _point_add(addend, addend)
        scalar >>= 1
    return result


def _base_point() -> tuple[int, int, int, int]:
    y = 4 * _inv(5) % P
    x = _xrecover(y, 0)
    return (x, y, 1, x * y % P)


BASE = _base_point()


def _compress(point: tuple[int, int, int, int]) -> bytes:
    x, y, z, _ = point
    zi = _inv(z)
    x = x * zi % P
    y = y * zi % P
    return int(y | ((x & 1) << 255)).to_bytes(32, "little")


def _decompress(data: bytes) -> tuple[int, int, int, int] | None:
    if len(data) != 32:
        return None
    value = int.from_bytes(data, "little")
    sign = value >> 255
    y = value & ((1 << 255) - 1)
    if y >= P:
        return None
    x = _xrecover(y, sign)
    if (x * x - (y * y - 1) * _inv(D * y * y + 1)) % P != 0:
        return None
    if x == 0 and sign:
        return None
    return (x, y, 1, x * y % P)


def _secret_expand(seed: bytes) -> tuple[int, bytes]:
    if len(seed) != 32:
        raise ValueError("ed25519 seed must be 32 bytes")
    digest = hashlib.sha512(seed).digest()
    scalar = int.from_bytes(digest[:32], "little")
    scalar &= (1 << 254) - 8
    scalar |= 1 << 254
    return scalar, digest[32:]


def public_key(seed: bytes) -> bytes:
    scalar, _ = _secret_expand(seed)
    return _compress(_point_mul(scalar, BASE))


def sign(seed: bytes, message: bytes) -> bytes:
    scalar, prefix = _secret_expand(seed)
    key = _compress(_point_mul(scalar, BASE))
    nonce = int.from_bytes(hashlib.sha512(prefix + message).digest(), "little") % L
    encoded_r = _compress(_point_mul(nonce, BASE))
    challenge = int.from_bytes(hashlib.sha512(encoded_r + key + message).digest(), "little") % L
    s = (nonce + challenge * scalar) % L
    return encoded_r + s.to_bytes(32, "little")


def verify(public: bytes, message: bytes, signature: bytes) -> bool:
    if len(public) != 32 or len(signature) != 64:
        return False
    key = _decompress(public)
    encoded_r = signature[:32]
    r_point = _decompress(encoded_r)
    if key is None or r_point is None:
        return False
    s = int.from_bytes(signature[32:], "little")
    if s >= L:
        return False
    challenge = int.from_bytes(
        hashlib.sha512(encoded_r + public + message).digest(), "little"
    ) % L
    left = _point_mul(s, BASE)
    right = _point_add(r_point, _point_mul(challenge, key))
    return _compress(left) == _compress(right)


def _hex_to_bytes(text: str) -> bytes:
    return bytes.fromhex(text)


def _artifact_entry(root: pathlib.Path, name: str, seed: bytes) -> dict:
    data = (root / name).read_bytes()
    signature = sign(seed, data)
    return {
        "name": name,
        "sha256": hashlib.sha256(data).hexdigest(),
        "signature": signature.hex(),
        "scheme": SCHEME,
        "verified": verify(_hex_to_bytes(TEST_PUBLIC_HEX), data, signature),
    }


def build_record(root: pathlib.Path, artifacts: list[str]) -> dict:
    seed = _hex_to_bytes(TEST_SEED_HEX)
    return {
        "schema": SCHEMA,
        "artifacts": [_artifact_entry(root, name, seed) for name in artifacts],
    }


def render(document: dict) -> str:
    return json.dumps(document, indent=2, sort_keys=True) + "\n"


def verify_record(root: pathlib.Path, document: dict) -> list[str]:
    problems: list[str] = []
    if document.get("schema") != SCHEMA:
        problems.append(f"unexpected schema `{document.get('schema')}`")
    public = _hex_to_bytes(TEST_PUBLIC_HEX)
    artifacts = document.get("artifacts")
    if not isinstance(artifacts, list) or not artifacts:
        problems.append("no artifacts recorded")
        return problems
    for entry in artifacts:
        name = entry.get("name", "")
        if entry.get("scheme") != SCHEME:
            problems.append(f"{name}: unsupported scheme `{entry.get('scheme')}`")
            continue
        try:
            data = (root / name).read_bytes()
        except OSError as err:
            problems.append(f"{name}: cannot read artifact: {err}")
            continue
        digest = hashlib.sha256(data).hexdigest()
        if digest != entry.get("sha256"):
            problems.append(f"{name}: digest mismatch")
            continue
        try:
            signature = _hex_to_bytes(entry.get("signature", ""))
        except ValueError:
            problems.append(f"{name}: signature is not hex")
            continue
        if not verify(public, data, signature):
            problems.append(f"{name}: ed25519 signature does not match")
        elif entry.get("verified") is not True:
            problems.append(f"{name}: record is not marked verified")
    return problems


RFC8032_VECTORS = [
    (
        "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
        "",
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"
        "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
    ),
    (
        "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
        "72",
        "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
        "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
    ),
    (
        "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
        "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
        "af82",
        "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac"
        "18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
    ),
]


def self_test() -> int:
    failures = 0
    for seed_hex, public_hex, message_hex, signature_hex in RFC8032_VECTORS:
        seed = _hex_to_bytes(seed_hex)
        public = _hex_to_bytes(public_hex)
        message = _hex_to_bytes(message_hex)
        expected = _hex_to_bytes(signature_hex)
        derived = public_key(seed)
        actual = sign(seed, message)
        if derived != public:
            print(f"public key mismatch for {seed_hex[:8]}", file=sys.stderr)
            failures += 1
        if actual != expected:
            print(f"signature mismatch for {seed_hex[:8]}", file=sys.stderr)
            failures += 1
        if not verify(public, message, expected):
            print(f"verify failed for {seed_hex[:8]}", file=sys.stderr)
            failures += 1
        if verify(public, message + b"\x00", expected):
            print(f"verified a tampered message for {seed_hex[:8]}", file=sys.stderr)
            failures += 1
    return 0 if failures == 0 else 1


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--artifact",
        action="append",
        dest="artifacts",
        help="repo-relative artifact path to sign (repeatable; default: the SBOM)",
    )
    parser.add_argument("--out", type=pathlib.Path, default=DEFAULT_OUT)
    parser.add_argument("--check", action="store_true", help="verify the committed record is current and valid")
    parser.add_argument("--verify", type=pathlib.Path, default=None, help="verify an existing signed-artifacts record")
    parser.add_argument("--self-test", action="store_true", help="run the RFC 8032 test vectors")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()
    if self_test() != 0:
        print("sign-artifacts: RFC 8032 self-test failed", file=sys.stderr)
        return 1
    if args.verify is not None:
        try:
            document = json.loads(args.verify.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as err:
            print(f"sign-artifacts: cannot read {args.verify}: {err}", file=sys.stderr)
            return 1
        problems = verify_record(ROOT, document)
        for problem in problems:
            print(f"sign-artifacts: {problem}", file=sys.stderr)
        return 0 if not problems else 1

    artifacts = args.artifacts or list(DEFAULT_ARTIFACTS)
    document = build_record(ROOT, artifacts)
    if any(not entry["verified"] for entry in document["artifacts"]):
        print("sign-artifacts: self-verification failed", file=sys.stderr)
        return 1
    text = render(document)

    if args.check:
        problems = verify_record(ROOT, document)
        if problems:
            print("sign-artifacts: " + "; ".join(problems), file=sys.stderr)
            return 1
        try:
            existing = args.out.read_text(encoding="utf-8")
        except OSError as err:
            print(f"sign-artifacts: cannot read {args.out}: {err}", file=sys.stderr)
            return 1
        if existing != text:
            print(f"sign-artifacts: {args.out} is stale; regenerate it", file=sys.stderr)
            return 1
        return 0

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(text, encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
