"""Verify the frozen organ data packs are byte-identical to the legacy branch.

Compares:
  crates/speccalc-core/data/<slug>.json  <->  src/speccalc/data/<slug>.json  (legacy branch)
  crates/speccalc-core/data/packs.json   ->  frozen sha256 table below

All hashes are over LF-normalised bytes (\r\n -> \n) so the guard is identical
on Windows (core.autocrlf=true working tree) and Linux CI checkouts; git stores
these blobs with LF, which is the canonical byte form.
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
    "steel-member": "b400dcb0973da5dc4d9caad3c672f246b5d3c015b63a5f8201e03a424472b7f9",
    "formwork-scaffold": "33633b05c0119e66e6c139c496d85398c81ff03f161045581f443a7b87506d22",
    "member-strengthening": "60cc13eeff2557bc5ba123d49fbfba4a7ab02c3b88128caded7df191f2218ab4",
    "excavation-monitor": "480676ac3fffa326a71f997afdc6666f6d0b89550b8f7e3eddcdfd479f130944",
    "hazard-scheme-check": "11f07c4e168c2a189f078b14c8eed6b2b44db80f125c330cfedf36ebbfea26b3",
    "pavement-mqi": "1851eb83294889f6430cb3719fcef8f7649e21f075ea2ea3cbed90a6f1546edb",
    "packs.json": "e3317ca45f2394165616dd1c2c15d1ab160b052ae94dc4ed11431abf1c0ad6c0",
}


def sha256(path: str) -> str:
    with open(path, "rb") as fh:
        data = fh.read().replace(b"\r\n", b"\n")
    return hashlib.sha256(data).hexdigest()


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
