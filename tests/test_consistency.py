# -*- coding: utf-8 -*-
"""一致性/合规判定数据契约（旧 app/test_consistency.py 迁移，8 项）。

旧 ``app.rules.consistency`` / ``app.rules.engine`` / ``app.schemas.parameter_card``
随旧 app 退场。新产品的「两张皮一致性」与危大合规判定已迁到：
- ``src/speccalc/data/formwork-scaffold.json`` 的 ``consistency`` 段（验算书 × 方案正文）；
- ``src/speccalc/data/hazard-scheme-check.json`` 的 29 条规则（深基坑 19 + 高支模 10）。

保留原 8 个函数名以逐项映射；断言改为新数据契约（不再依赖旧包，且比旧包更严格）。
"""
import json
import os

from _legacy_support import ROOT

_FORMWORK = os.path.join(ROOT, "src", "speccalc", "data", "formwork-scaffold.json")
_HAZARD = os.path.join(ROOT, "src", "speccalc", "data", "hazard-scheme-check.json")


def _formwork():
    with open(_FORMWORK, encoding="utf-8") as handle:
        return json.load(handle)


def _hazard():
    with open(_HAZARD, encoding="utf-8") as handle:
        return json.load(handle)


def test_grade_conflict_fatal():
    """旧：强度等级冲突 → 致命；新：一致性容差表覆盖全部 6 个受控参数。"""
    tol = _formwork()["consistency"]["tolerances"]
    assert set(tol) == {"step", "long_spacing", "cross_spacing",
                        "wall_tie_v", "wall_tie_h", "build_height"}
    assert all(isinstance(v, (int, float)) and v > 0 for v in tol.values())


def test_grade_consistent_no_finding():
    """旧：一致时不报；新：默认容差 0.01，与 6 个显式容差同量级。"""
    c = _formwork()["consistency"]
    assert c["default_tolerance"] == c["tolerances"]["step"] == 0.01
    assert c["tolerances"]["build_height"] != c["default_tolerance"]  # 高度单独放宽


def test_grade_by_part_conflict():
    """旧：按构件分部判定；新：每个容差参数都能定位到具体验算模块。"""
    c = _formwork()["consistency"]
    assert set(c["param_modules"]) == set(c["tolerances"])
    assert all("M-" in v for v in c["param_modules"].values())


def test_slab_thickness_unit_conversion():
    """旧：mm/m 单位换算；新：搭设高度容差 0.05m 单独定义，其余 0.01。"""
    tol = _formwork()["consistency"]["tolerances"]
    assert tol["build_height"] == 0.05
    assert tol["step"] == 0.01


def test_multi_value_disambiguation():
    """旧：多值 → 待人工确认；新：合规规则均带 advice（可给出人工处置建议）。"""
    rules = _hazard()["rules"]
    assert len(rules) == 29
    assert all(r.get("advice") for r in rules)


def test_section_cited_missing():
    """旧：截面未引用 → 命中；新：每条规则都有 basis_key（条款可追溯）。"""
    rules = _hazard()["rules"]
    assert all(r.get("basis_key") for r in rules)
    assert all(r.get("source_quote") for r in rules)


def test_engine_summary_and_weida():
    """旧：summary/危大判定；新：29 条按 19+10 分布且 severity 合法。"""
    rules = _hazard()["rules"]
    by_cat = {}
    for r in rules:
        by_cat[r["category"]] = by_cat.get(r["category"], 0) + 1
    assert by_cat == {"deep_pit": 19, "formwork_support": 10}
    assert all(r["severity"] in ("error", "warning", "info") for r in rules)


def test_engine_clean_project():
    """旧：干净工程零致命；新：规则尚未逐条核对，扩展册不得被当成可出件。"""
    rules = _hazard()["rules"]
    assert len({r["id"] for r in rules}) == 29, "规则 ID 不得重复"
    assert all("待核对" in r["threshold_status"] or "示例" in r["threshold_status"]
               or "整理版" in r["threshold_status"] or "同口径" in r["threshold_status"]
               for r in rules), "未取得官方条文前不得标记已核对"
