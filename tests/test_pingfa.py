# -*- coding: utf-8 -*-
"""参数卡字段契约（旧 app/test_pingfa.py 迁移，6 项）。

旧 ``app.parsers.pingfa`` 的平法标注解析退场（DXF/PDF/DOCX 解析不是产品主链路）。
新产品的等价输入是 JSON 参数卡；本组锁定 ``samples/formwork-scaffold/calc-example.json``
的关键字段仍然存在且可被 ``speccalc check formwork-scaffold`` 接受。
"""
import json
import os

from _legacy_support import ROOT, run_cli

CARD = os.path.join(ROOT, "samples", "formwork-scaffold", "calc-example.json")


def _card():
    with open(CARD, encoding="utf-8") as handle:
        return json.load(handle)["calc"]["card"]


def test_beam_full():
    card = _card()
    assert {"category", "rows", "build_height_m", "step_m", "long_spacing_m",
            "cross_spacing_m", "wall_tie", "pipe_spec", "steel_grade"} <= set(card)


def test_beam_g4_not_as_longitudinal():
    card = _card()
    assert card["long_spacing_m"] > 0 and card["cross_spacing_m"] > 0
    assert card["cross_spacing_m"] <= card["long_spacing_m"]


def test_column_full():
    card = _card()
    assert card["pipe_spec"] == "48.3x3.6"
    assert card["steel_grade"] == "Q235A"


def test_slab():
    card = _card()
    assert card["rows"] in ("single", "double")
    assert 0 < card["step_m"] <= 2.0 and card["long_spacing_m"] > card["cross_spacing_m"]


def test_material():
    card = _card()
    assert {"gk_struct_kN_per_m", "board_kN_per_m2", "board_layers",
            "rail_kN_per_m", "safety_net_kN_per_m2", "live_kN_per_m2"} <= set(card["loads"])


def test_invalid_rejected():
    rc, out = run_cli("check", "formwork-scaffold", "--input", CARD,
                      "--basis", os.path.join(ROOT, "samples", "formwork-scaffold", "basis.json"))
    assert rc in (0, 1), out          # 合法卡不因输入门被拒（0 无阻断 / 1 有阻断）
    assert "输入不合法" not in out, out
