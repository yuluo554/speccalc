"""Collect the recorded evaluate() corpus from the legacy pytest suite.

Runs pytest in the legacy oracle tree (.work/oracle/speccalc) with the recording
plugin; failures of individual tests are expected (packaging / editable-install
dependent tests) and do not matter: we only harvest evaluate() inputs.
"""
from __future__ import annotations

import os
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
WORK = os.path.join(REPO, ".work")
ORACLE = os.path.join(WORK, "oracle", "speccalc")
OUT = os.path.join(WORK, "pytest_corpus")


def main(argv=None) -> int:
    if not os.path.isdir(ORACLE):
        raise SystemExit("oracle missing: run harness/prepare_diff.py first")
    if os.path.isdir(OUT):
        shutil.rmtree(OUT)
    os.makedirs(OUT)
    env = dict(os.environ)
    env["SPECCALC_CORPUS_OUT"] = OUT
    env["PYTHONUTF8"] = "1"
    env["PYTHONIOENCODING"] = "utf-8"
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    env["PYTHONPATH"] = HERE
    cmd = [
        sys.executable, "-m", "pytest", "tests", "-q", "-p", "no:cacheprovider",
        "-p", "pytest_record_plugin", "-m", "not packaging",
        "--continue-on-collection-errors",
    ]
    proc = subprocess.run(cmd, cwd=ORACLE, env=env, capture_output=True, timeout=1800)
    tail = proc.stdout.decode("utf-8", "replace").splitlines()[-12:]
    for line in tail:
        print(line)
    manifest = os.path.join(OUT, "manifest.jsonl")
    if not os.path.exists(manifest):
        print("no manifest produced", file=sys.stderr)
        return 1
    with open(manifest, "r", encoding="utf-8") as fh:
        count = sum(1 for _ in fh if _.strip())
    print("recorded corpus entries:", count)
    return 0


if __name__ == "__main__":
    sys.exit(main())
