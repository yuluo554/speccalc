"""Compare files written by the Python and Rust sides of the diff cases.

Walks .work/py and .work/rs (below the seeded samples/corpus dirs) and checks
that every produced file exists on both sides with identical bytes.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
WORK = os.path.join(REPO, ".work")

SKIP_TOP = {"samples", "corpus"}


def collect(root: str):
    out = {}
    for dirpath, dirnames, filenames in os.walk(root):
        rel_dir = os.path.relpath(dirpath, root)
        top = rel_dir.split(os.sep)[0]
        if top in SKIP_TOP:
            dirnames[:] = []
            continue
        for fn in filenames:
            rel = os.path.relpath(os.path.join(dirpath, fn), root).replace(os.sep, "/")
            with open(os.path.join(dirpath, fn), "rb") as fh:
                out[rel] = fh.read()
    return out


def main(argv=None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--py", default=os.path.join(WORK, "py"))
    ap.add_argument("--rs", default=os.path.join(WORK, "rs"))
    ap.add_argument("--json")
    ap.add_argument("--md")
    args = ap.parse_args(argv)
    py = collect(args.py)
    rs = collect(args.rs)
    rows = []
    for rel in sorted(set(py) | set(rs)):
        a, b = py.get(rel), rs.get(rel)
        status = "pass" if a is not None and b is not None and a == b else "fail"
        rows.append({
            "path": rel,
            "status": status,
            "py_len": None if a is None else len(a),
            "rs_len": None if b is None else len(b),
            "py_sha256": None if a is None else hashlib.sha256(a).hexdigest(),
            "rs_sha256": None if b is None else hashlib.sha256(b).hexdigest(),
        })
    passed = sum(1 for r in rows if r["status"] == "pass")
    report = {
        "summary": {"total": len(rows), "passed": passed, "failed": len(rows) - passed},
        "files": rows,
    }
    md = ["# Artifact comparison (files written by both CLI sides)", "",
          "- files: **%d** · identical: **%d** · differing/missing: **%d**" % (len(rows), passed, len(rows) - passed),
          "", "| file | status | python B | rust B |", "|---|---|---|---|"]
    for r in rows:
        md.append("| %s | %s | %s | %s |" % (r["path"], r["status"], r["py_len"], r["rs_len"]))
    md.append("")
    if args.json:
        os.makedirs(os.path.dirname(os.path.abspath(args.json)), exist_ok=True)
        with open(args.json, "w", encoding="utf-8", newline="\n") as fh:
            json.dump(report, fh, ensure_ascii=False, indent=2)
            fh.write("\n")
    if args.md:
        os.makedirs(os.path.dirname(os.path.abspath(args.md)), exist_ok=True)
        with open(args.md, "w", encoding="utf-8", newline="\n") as fh:
            fh.write("\n".join(md))
    for r in rows:
        if r["status"] != "pass":
            print("DIFF", r["path"], r["py_len"], r["rs_len"])
    print("compare_workdirs: %d/%d identical" % (passed, len(rows)))
    return 0 if passed == len(rows) else 1


if __name__ == "__main__":
    sys.exit(main())
