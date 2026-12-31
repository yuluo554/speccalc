"""Deterministic differential corpus for speccalc.

Sources
  * repo samples/ JSON files that are valid subjects (classified by shape)
  * .work/pytest_corpus/*.subject.json recorded from the legacy test suite
    (harness/collect_test_corpus.py writes them)
  * a few hand-written invalid inputs

Outputs
  * .work/py/corpus/<id>.json + <id>.basis.json (also .work/rs/corpus/...)
  * harness/cases/speccalc-corpus.json (diff harness config over the corpus)
"""
from __future__ import annotations

import json
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
WORK = os.path.join(REPO, ".work")
PY = os.path.join(WORK, "py")
RS = os.path.join(WORK, "rs")

ORGAN_BASIS = {
    "steel-member": "samples/basis.json",
    "formwork-scaffold": "samples/formwork-scaffold/basis.json",
    "member-strengthening": "samples/member-strengthening/basis.json",
    "hazard-scheme-check": "samples/hazard-scheme-check/basis.json",
    "excavation-monitor": "samples/basis.json",
    "pavement-mqi": "samples/basis.json",
}


def classify(relpath: str, data: dict):
    """Return organ slug or None."""
    name = relpath.replace("\\", "/")
    if not isinstance(data, dict):
        return None
    if name.startswith("samples/steel-member/") or name.startswith("samples/formwork-scaffold/examples/"):
        # formwork examples are review/calc subjects
        pass
    if name.startswith("samples/steel-member/"):
        if "module" in data and "design_values" in data and "params" in data:
            return "steel-member"
        return None
    if name.startswith("samples/pavement-mqi/"):
        if "coefficients" in data and "segments" in data:
            return "pavement-mqi"
        return None
    if name.startswith("samples/hazard-scheme-check/"):
        if "cards" in data and "category" in data:
            return "hazard-scheme-check"
        return None
    if name.startswith("samples/excavation-monitor/"):
        if "points" in data and "project" in data:
            return "excavation-monitor"
        return None
    if name.startswith("samples/formwork-scaffold/"):
        if name.endswith("examples/") or "/examples/" in name:
            if "mode" in data and "case_id" in data:
                return "formwork-scaffold"
            return None
        if "mode" in data and "case_id" in data and ("calc" in data or "grading" in data or "review" in data):
            return "formwork-scaffold"
        return None
    if name.startswith("samples/member-strengthening/"):
        if "mode" in data and "case_id" in data and "calc" in data:
            return "member-strengthening"
        return None
    return None


def collect_entries():
    """List of (organ, subject_path_abs, basis_path_abs, origin)."""
    entries = []
    seen = set()

    def add(organ, subj_abs, basis_abs, origin):
        with open(subj_abs, "rb") as fh:
            subj = fh.read()
        with open(basis_abs, "rb") as fh:
            basis = fh.read()
        key = (organ, subj, basis)
        if key in seen:
            return
        seen.add(key)
        entries.append((organ, subj, basis, origin))

    samples_root = os.path.join(REPO, "samples")
    for root, _dirs, files in os.walk(samples_root):
        for fn in sorted(files):
            if not fn.endswith(".json"):
                continue
            abs_path = os.path.join(root, fn)
            rel = os.path.relpath(abs_path, REPO).replace("\\", "/")
            try:
                with open(abs_path, "r", encoding="utf-8") as fh:
                    data = json.load(fh)
            except Exception:
                continue
            organ = classify(rel, data)
            if organ is None:
                continue
            basis = os.path.join(REPO, ORGAN_BASIS[organ])
            add(organ, abs_path, basis, rel)

    # recorded legacy test corpus
    rec_dir = os.path.join(WORK, "pytest_corpus")
    if os.path.isdir(rec_dir):
        with open(os.path.join(rec_dir, "manifest.jsonl"), "r", encoding="utf-8") as fh:
            for line in fh:
                line = line.strip()
                if not line:
                    continue
                row = json.loads(line)
                add(row["organ"], os.path.join(rec_dir, row["subject"]),
                    os.path.join(rec_dir, row["basis"]), "pytest:" + row["test"])
    return entries


def main(argv=None) -> int:
    entries = collect_entries()
    cases = []
    for side in (PY, RS):
        corpus = os.path.join(side, "corpus")
        if os.path.isdir(corpus):
            shutil.rmtree(corpus)
        os.makedirs(corpus)
    for idx, (organ, subj, basis, origin) in enumerate(entries):
        cid = "c%04d" % idx
        for side in (PY, RS):
            corpus = os.path.join(side, "corpus")
            with open(os.path.join(corpus, cid + ".json"), "wb") as fh:
                fh.write(subj)
            with open(os.path.join(corpus, cid + ".basis.json"), "wb") as fh:
                fh.write(basis)
        cases.append({
            "id": "%s %s %s" % (cid, organ, origin),
            "args": ["check", organ, "--input", "{corpus}/" + cid + ".json",
                     "--basis", "{corpus}/" + cid + ".basis.json", "--json"],
        })
    cfg = {
        "product": "speccalc-corpus",
        "description": "generated differential corpus (samples + recorded legacy test inputs)",
        "workspace": "../..",
        "legacy_repos": "../../.work/oracle",
        "timeout_s": 60,
        "env": {"PYTHONIOENCODING": "utf-8", "PYTHONUTF8": "1"},
        "impls": {
            "python": {
                "cwd": "{workspace}/.work/py",
                "cmd": ["python", "-m", "speccalc.cli"],
                "env": {"PYTHONPATH": "{legacy_repos}/speccalc/src"},
                "tokens": {"samples": "samples", "corpus": "corpus"},
            },
            "rust": {
                "cwd": "{workspace}/.work/rs",
                "cmd": ["{workspace}/target/release/speccalc"],
                "env": {},
                "tokens": {"samples": "samples", "corpus": "corpus"},
            },
        },
        "cases": cases,
    }
    out_dir = os.path.join(REPO, "harness", "cases")
    os.makedirs(out_dir, exist_ok=True)
    with open(os.path.join(out_dir, "speccalc-corpus.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(cfg, fh, ensure_ascii=False, indent=2)
        fh.write("\n")
    print("corpus entries:", len(entries))
    return 0


if __name__ == "__main__":
    sys.exit(main())
