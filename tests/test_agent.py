# -*- coding: utf-8 -*-
"""端到端编排测试（旧 app/test_agent.py 迁移）。

旧包 ``app.agent.orchestrator.run_pipeline``（DOCX/PDF/DXF 解析 → 校核 → DOCX 报告）
随旧 app 退场。产品主链路改为 ``speccalc case init → book build → book verify``：
只吃 JSON 参数卡、只出可复算计算册，不解析 Office/CAD、不出 DOCX。

映射：
- test_pipeline_end_to_end      → 新主链路三段式，产出 verified 计算册 + verify + md；
- test_pipeline_missing_drawing → case init 输入不存在 → rc 2。
"""
import json

from _legacy_support import run_cli


def test_pipeline_end_to_end(tmp_path):
    case = tmp_path / "case.json"
    out = tmp_path / "out"
    rc, o = run_cli("case", "init", "--out", str(case))
    assert rc == 0, o
    rc, o = run_cli("book", "build", "--case", str(case), "--out", str(out))
    assert rc == 0, o
    rc, o = run_cli("book", "verify", "--case", str(case), "--out", str(out))
    assert rc == 0, o
    books = list(out.glob("*.book.json"))
    assert len(books) == 1, o
    book = json.loads(books[0].read_text(encoding="utf-8"))
    assert book["integrity"]["book_hash"].startswith("sha256:")
    assert book["lines"], "计算册应有计算行"
    verify = json.loads(list(out.glob("*.verify.json"))[0].read_text(encoding="utf-8"))
    assert verify["recompute"]["status"] == "match"
    assert verify["verdict"] == "passed"
    assert list(out.glob("*.book.md")), "应发布 Markdown 计算册"


def test_pipeline_missing_drawing(tmp_path):
    rc, o = run_cli("case", "init", "--from", str(tmp_path / "不存在.json"),
                    "--out", str(tmp_path / "case.json"))
    assert rc == 2, o
    assert "输入不合法" in o, o
