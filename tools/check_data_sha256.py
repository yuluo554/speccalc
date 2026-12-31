"""Verify the frozen organ data packs are byte-identical to the legacy branch.

Compares:
  crates/speccalc-core/data/<slug>.json  <->  src/speccalc/data/<slug>.json  (legacy branch)
  crates/speccalc-core/data/packs.json   ->  frozen sha256 table below
"""
from __future__ import annotations

import argparse
import hashlib
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)

SLUGS = [
    "steel-member", "formwork-scaffold", "member-strengthening",
    "excavation-monitor", "hazard-scheme-check", "pavement-mqi",
]
FROZEN_SHA256 = {
    "steel-member": "6834f385f82aacac2504a94b809721694cdd3c6619d26f5b21269a4f81eb39c1",
    "formwork-scaffold": "6b478fd87e53d96f2785ecfad50bc2badd25b477e6585abf291626c60b4f5e2a",
    "member-strengthening": "eed61fa40398174046fc83db04f3988e5493081ce65694134f3c1e35036e123d",
    "excavation-monitor": "c3f50d94c9239ad82fb1ed4d6f7a43a3ca5a7ad1e9d82b60a84258601d74b690",
    "hazard-scheme-check": "7553c4eebe19989236544d6a32143afd739d0e1419d6fd77d09b0c1f76aeed7f",
    "pavement-mqi": "614fae065d3ac10659b3481fddf30d33b9a2692f1e87d1c171aeb4e40cde64ed",
    "packs.json": "b92b33dd1870e48a111d3aaa950584e7f2a7c4b0ccb481f6f5694c32a58c3e25",
}


def sha256(path: str) -> str:
    with open(path, "rb") as fh:
        return hashlib.sha256(fh.read()).hexdigest()


def main(argv=None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--legacy-src", help="legacy checkout root (contains src/speccalc/data)")
    args = ap.parse_args(argv)
    bad = 0
    for name, expected in FROZEN_SHA256.items():
        fname = name if name.endswith(".json") else name + ".json"
        path = os.path.join(REPO, "crates", "speccalc-core", "data", fname)
        actual = sha256(path)
        if actual != expected:
            print("data drift:", name, actual, "!=", expected, file=sys.stderr)
            bad = 1
        if args.legacy_src and name != "packs.json":
            legacy = os.path.join(args.legacy_src, "src", "speccalc", "data", fname)
            if os.path.exists(legacy) and sha256(legacy) != actual:
                print("legacy mismatch:", name, file=sys.stderr)
                bad = 1
    # keep top-level src/speccalc/data copies in lockstep (data pack freeze in-tree)
    for slug in SLUGS:
        a = os.path.join(REPO, "crates", "speccalc-core", "data", slug + ".json")
        b = os.path.join(REPO, "src", "speccalc", "data", slug + ".json")
        if os.path.exists(b) and sha256(a) != sha256(b):
            print("in-tree copy drift:", slug, file=sys.stderr)
            bad = 1
    if bad:
        return 1
    print("data packs frozen: %d files match" % len(FROZEN_SHA256))
    return 0


if __name__ == "__main__":
    sys.exit(main())
