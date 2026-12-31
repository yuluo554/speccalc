"""pytest plugin: record every successful organ evaluate(subject, basis) input."""
from __future__ import annotations

import hashlib
import itertools
import json
import os
import sys


def pytest_configure(config):
    out_dir = os.environ.get("SPECCALC_CORPUS_OUT")
    if not out_dir:
        return
    os.makedirs(out_dir, exist_ok=True)
    src = os.path.join(os.getcwd(), "src")
    if os.path.isdir(src) and src not in sys.path:
        sys.path.insert(0, src)
    try:
        from speccalc.engines import registry
        from speccalc.core.pack import Pack
    except Exception:
        return
    counter = itertools.count()
    state = {"rows": [], "seen": set()}

    def wrap(slug, fn):
        def inner(subject, basis):
            try:
                result = fn(subject, basis)
            finally:
                pass
            try:
                subj_text = json.dumps(subject, ensure_ascii=False, sort_keys=True)
                try:
                    basis_obj = basis.as_dict()
                except Exception:
                    basis_obj = {"version": "0", "clauses": []}
                basis_text = json.dumps(basis_obj, ensure_ascii=False, sort_keys=True)
                key = hashlib.sha256((slug + "\0" + subj_text + "\0" + basis_text).encode("utf-8")).hexdigest()
                if key not in state["seen"]:
                    state["seen"].add(key)
                    i = next(counter)
                    sname = "subject_%06d.json" % i
                    bname = "basis_%06d.json" % i
                    with open(os.path.join(out_dir, sname), "w", encoding="utf-8", newline="\n") as fh:
                        fh.write(subj_text)
                    with open(os.path.join(out_dir, bname), "w", encoding="utf-8", newline="\n") as fh:
                        fh.write(basis_text)
                    nodeid = ""
                    try:
                        nodeid = os.environ.get("PYTEST_CURRENT_TEST", "")
                    except Exception:
                        pass
                    state["rows"].append({
                        "organ": slug, "subject": sname, "basis": bname,
                        "test": nodeid.split(" ")[0] if nodeid else "?",
                    })
            except Exception:
                pass
            return result
        return inner

    import importlib
    wrapped = {}
    for modname in ("excavation_monitor", "formwork_scaffold", "hazard_scheme_check",
                    "member_strengthening", "pavement_mqi", "steel_member"):
        mod = importlib.import_module("speccalc.engines." + modname)
        slug = getattr(mod, "SLUG", modname.replace("_", "-"))
        fn = mod.evaluate
        wrapped[slug] = wrap(slug, fn)
        mod.evaluate = wrapped[slug]
    packs = dict(registry._REGISTRY)
    for slug, pack in packs.items():
        new_pack = Pack(
            slug=pack.slug, version=pack.version, summary=pack.summary,
            input_fields=pack.input_fields, evaluate=wrapped.get(slug, wrap(slug, pack.evaluate)),
            default_basis=pack.default_basis,
        )
        registry._REGISTRY[slug] = new_pack

    def _finish(session, exitstatus):
        manifest_path = os.path.join(out_dir, "manifest.jsonl")
        with open(manifest_path, "w", encoding="utf-8", newline="\n") as fh:
            for row in state["rows"]:
                fh.write(json.dumps(row, ensure_ascii=False) + "\n")
        print("\n[corpus] recorded %d unique evaluate() inputs" % len(state["rows"]))

    config.add_cleanup = config.add_cleanup  # no-op
    _ = _finish
    # register session finish via pytest hook on the plugin object
    config._speccalc_corpus_finish = _finish


def pytest_sessionfinish(session, exitstatus):
    finish = getattr(session.config, "_speccalc_corpus_finish", None)
    if finish is not None:
        finish(session, exitstatus)
