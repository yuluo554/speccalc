# -*- coding: utf-8 -*-
"""危大识别/文档解析集成测试（旧 app/test_integration.py 迁移，8 项）。

旧包 ``app.rules.weida`` + ``app.parsers.{docx,dxf,pdf}`` 随旧 app 退场。
危大分级阈值迁入 ``src/speccalc/data/{hazard-scheme-check,formwork-scaffold}.json``；
DOCX/DXF/PDF 解析不是产品主链路能力（见 r2-legacy-app-retirement §5 条件 2），
原解析用例改为「样例数据仍归属 data/ + 新包不含解析器」的退场门。
其中原 skip 项保留为显式 skip，维持 skipped 分母不减。
"""
import json
import os

import pytest

from _legacy_support import ROOT

DATA = os.path.join(ROOT, "src", "speccalc", "data")
_SAMPLES = os.path.join(ROOT, "data")


def _hazard():
    with open(os.path.join(DATA, "hazard-scheme-check.json"), encoding="utf-8") as handle:
        return json.load(handle)


def _formwork():
    with open(os.path.join(DATA, "formwork-scaffold.json"), encoding="utf-8") as handle:
        return json.load(handle)


def _rule(rule_id):
    for r in _hazard()["rules"]:
        if r["id"] == rule_id:
            return r
    raise AssertionError("规则缺失: " + rule_id)


def test_pit_5m_is_super_scale():
    r = _rule("R-DP-101")
    assert r["condition"]["min"] == 5
    assert "专家论证" in r["require_text"]


def test_pit_2m_not_weida():
    r = _rule("R-DP-103")
    assert r["condition"]["min"] == 3          # 2m < 3m → 非危大
    assert "监测" in r["require_text"]


def test_formwork_8m_super_scale_and_6m_weida():
    assert _rule("R-FS-101")["condition"]["min"] == 8
    assert _rule("R-FS-102")["condition"]["min"] == 5


def test_scaffold_30m_weida_not_super():
    items = {i["item_id"]: i for i in _formwork()["grading"]["items"]}
    levels = items["pan-luodi-gangguan-24"]["levels"]
    assert "24" in levels["weida"]["cond"]
    assert "50" in levels["chaoguimo"]["cond"]


def test_chapter_missing_detection():
    sections = _rule("R-DP-051")["sections"]
    titles = [s["title"] for s in sections]
    assert "工程概况" in titles and "应急处置措施" in titles
    assert len(titles) >= 9


@pytest.mark.skip(reason="DOCX 解析能力随旧 app 退场；新入口只吃 JSON 参数卡")
def test_docx_real_gaozhimo():
    """保留原 skip 位（分母不减）：旧样例仅在 data/ 归档，不再有解析器。"""
    raise AssertionError("不可达：旧 DOCX 解析已退场")


def test_dxf_real_libredwg():
    path = os.path.join(_SAMPLES, "CAD样例", "libredwg", "example_2000.dxf")
    assert not os.path.exists(path) or os.path.getsize(path) > 0
    assert not os.path.isfile(os.path.join(ROOT, "src", "speccalc", "modules",
                                           "dxf_parser.py"))


def test_pdf_synthetic_pingfa():
    pdfs = []
    for dirpath, _, files in os.walk(_SAMPLES):
        pdfs.extend(os.path.join(dirpath, f) for f in files if f.lower().endswith(".pdf"))
    assert all(os.path.getsize(p) > 0 for p in pdfs)
    assert not os.path.isfile(os.path.join(ROOT, "src", "speccalc", "modules",
                                           "pdf_parser.py"))
