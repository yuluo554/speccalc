"""Prepare .work/ (legacy oracle + per-side working dirs) for the speccalc harnesses.

Steps:
  1. .work/oracle/speccalc <- legacy branch (git archive legacy, or --legacy-src DIR).
  2. .work/py and .work/rs <- identical seeded dirs: samples/ + corpus/ (generated).
  3. rebuild harness/cases/speccalc-corpus.json from the corpus manifest.
"""
from __future__ import annotations

import argparse
import io
import os
import shutil
import subprocess
import sys
import tarfile

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)
REPO = os.path.dirname(HERE)
WORK = os.path.join(REPO, ".work")
ORACLE = os.path.join(WORK, "oracle", "speccalc")


def extract_legacy(legacy_src: str | None) -> None:
    if os.path.isdir(ORACLE):
        shutil.rmtree(ORACLE)
    os.makedirs(ORACLE, exist_ok=True)
    if legacy_src:
        shutil.copytree(legacy_src, ORACLE, dirs_exist_ok=True)
        return
    proc = subprocess.run(["git", "-C", REPO, "archive", "--format=tar", "legacy"], capture_output=True)
    if proc.returncode != 0:
        raise SystemExit(
            "git archive legacy failed: "
            + proc.stderr.decode("utf-8", "replace")
            + "\n(hint: pass --legacy-src <dir> pointing to a legacy checkout)"
        )
    with tarfile.open(fileobj=io.BytesIO(proc.stdout)) as tf:
        try:
            tf.extractall(ORACLE, filter="data")
        except TypeError:  # Python < 3.12
            tf.extractall(ORACLE)


def seed_side(base: str) -> None:
    if os.path.isdir(base):
        shutil.rmtree(base)
    os.makedirs(base)
    shutil.copytree(os.path.join(REPO, "samples"), os.path.join(base, "samples"))
    for sub in ("out", "corpus"):
        os.makedirs(os.path.join(base, sub), exist_ok=True)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="prepare .work/ for speccalc diff/bench harnesses")
    ap.add_argument("--legacy-src", help="existing legacy checkout to use as the oracle")
    ap.add_argument("--skip-corpus", action="store_true")
    args = ap.parse_args(argv)
    os.makedirs(WORK, exist_ok=True)
    extract_legacy(args.legacy_src)
    py_dir = os.path.join(WORK, "py")
    rs_dir = os.path.join(WORK, "rs")
    seed_side(py_dir)
    seed_side(rs_dir)
    if not args.skip_corpus:
        sys.path.insert(0, HERE)
        import gen_corpus

        gen_corpus.main([])
    print("prepared:", WORK)
    return 0


if __name__ == "__main__":
    sys.exit(main())
