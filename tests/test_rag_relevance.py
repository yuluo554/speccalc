# -*- coding: utf-8 -*-
"""条文挂载/依据契约（旧 app/test_rag_relevance.py 迁移，5 项）。

旧 ``app.rules.engine`` 的 RAG top-1 挂载策略随旧 app 退场（RAG 检索不属于主链路，
依据 r2-legacy-app-retirement §5 条件 2 / r2-module-boundaries §3.2）。
新产品的等价门是 ``speccalc.core.basis.Basis``：依据只能显式引用条款，
缺条款即 ContractError/ClauseMissing，不联网、不模糊检索、不静默挂错条文。
"""
import json
import os

import pytest

from _legacy_support import ROOT, module_absent, run_cli
from speccalc.io.files import load_basis

SAMPLES = os.path.join(ROOT, "samples", "hazard-scheme-check")
BASIS_FILE = os.path.join(SAMPLES, "basis.json")
GEN = os.path.join(SAMPLES, "gen-0001-deep-pit.json")


def _basis():
    from speccalc.core.basis import Basis
    return load_basis(BASIS_FILE)


def test_param_conflict_gets_no_clause():
    """旧：参数冲突不挂条文；新：空 Basis 不能 ref 任何条款。"""
    from speccalc.core.basis import Basis, ClauseMissing
    empty = Basis.empty("0")
    assert len(empty) == 0
    with pytest.raises(ClauseMissing):
        empty.require("GB 50010", "nonexistent")


def test_weida_finding_gets_clause_with_threshold():
    """旧：危大项挂条文且过门槛；新：样例 Basis 提供可核对条款键。"""
    basis = _basis()
    assert len(basis) > 0
    assert basis.clause_keys()


def test_below_threshold_marks_not_found():
    """旧：低于门槛标未找到；新：未核对条款不得标记为已核对。"""
    with open(os.path.join(ROOT, "src", "speccalc", "data",
                           "hazard-scheme-check.json"), encoding="utf-8") as handle:
        rules = json.load(handle)["rules"]
    assert all(r["threshold_status"] != "已核对" for r in rules)


def test_rag_off_leaves_no_clause():
    """旧：rag_off 不挂条文；新：check 完全离线，无需 LLM/RAG 环境变量。"""
    env = dict(os.environ)
    for k in ("LLM_API_KEY", "LLM_BASE_URL", "LLM_MODEL"):
        env.pop(k, None)
    rc, out = run_cli("check", "hazard-scheme-check", "--input", GEN,
                      "--basis", BASIS_FILE, env_extra=env)
    assert rc in (0, 1), out
    assert "LLM" not in out and "embedding" not in out.lower(), out


def test_min_score_is_tightened():
    """旧：RAG_MIN_SCORE 不得回退到 0.3；新：分数门槛整体退场，改由条款显式核对。"""
    assert module_absent("app.rules.engine") and module_absent("speccalc.rag")
