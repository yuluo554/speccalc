# -*- coding: utf-8 -*-
"""R3.1 器官端到端 CLI 门：6 个旧器官各一条 + 主链路一条。

只用真实 samples/ 输入和 ``cli.main([...])``；不使用 parametrize（本仓测试计数
口径按 ``def test_`` 函数数，参数化会让函数数与收集数不一致）。
"""
from __future__ import annotations

import contextlib
import io
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "src"
if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from speccalc import cli  # noqa: E402

RATIO = 0.2813756557812933
CASE_ID = "EX-lizhigan-nw-001"
_ABS_PATH = re.compile(r"[A-Za-z]:\\|/(?:d|home|tmp|Users)/", re.I)


def _rel(path):
    return Path(path).relative_to(ROOT).as_posix()


def _run_check(slug, input_rel, basis_rel, monkeypatch):
    """在仓库根跑 ``check --json``，返回 (rc, report, stdout)。"""
    monkeypatch.chdir(ROOT)
    argv = ["check", slug, "--input", _rel(input_rel),
            "--basis", _rel(basis_rel), "--json"]
    buffer = io.StringIO()
    with contextlib.redirect_stdout(buffer):
        rc = cli.main(argv)
    text = buffer.getvalue()
    return rc, json.loads(text), text


def _assert_report(rc, expected_rc, report, text, slug):
    assert rc == expected_rc, text[:500]
    assert report["organ"] == slug
    records = report["records"]
    assert len(records) > 0, "端到端用例必须产出计算记录"
    for index, record in enumerate(records):
        ref = record["basis_ref"]
        assert isinstance(ref, dict), "第 %d 条记录缺 basis_ref" % index
        for field in ("code", "clause", "version"):
            assert ref.get(field), "第 %d 条记录 basis_ref.%s 为空" % (index, field)
    assert ROOT.as_posix() not in text, "输出含仓库绝对路径"
    assert not _ABS_PATH.search(text), "输出含绝对路径：%s" % text[:500]


def test_e2e_excavation_monitor(monkeypatch):
    rc, report, text = _run_check(
        "excavation-monitor",
        ROOT / "samples" / "excavation-monitor" / "zhdq.json",
        ROOT / "samples" / "basis.json", monkeypatch)
    _assert_report(rc, 1, report, text, "excavation-monitor")


def test_e2e_formwork_scaffold(monkeypatch):
    rc, report, text = _run_check(
        "formwork-scaffold",
        ROOT / "samples" / "formwork-scaffold" / "calc-example.json",
        ROOT / "samples" / "formwork-scaffold" / "basis.json", monkeypatch)
    _assert_report(rc, 0, report, text, "formwork-scaffold")


def test_e2e_hazard_scheme_check(monkeypatch):
    rc, report, text = _run_check(
        "hazard-scheme-check",
        ROOT / "samples" / "hazard-scheme-check" / "gen-0001-deep-pit.json",
        ROOT / "samples" / "hazard-scheme-check" / "basis.json", monkeypatch)
    _assert_report(rc, 1, report, text, "hazard-scheme-check")


def test_e2e_member_strengthening(monkeypatch):
    rc, report, text = _run_check(
        "member-strengthening",
        ROOT / "samples" / "member-strengthening" / "cfrp-case-cf-001-p.json",
        ROOT / "samples" / "member-strengthening" / "basis.json", monkeypatch)
    _assert_report(rc, 0, report, text, "member-strengthening")


def test_e2e_pavement_mqi(monkeypatch):
    rc, report, text = _run_check(
        "pavement-mqi",
        ROOT / "samples" / "pavement-mqi" / "s99-2022.json",
        ROOT / "samples" / "basis.json", monkeypatch)
    _assert_report(rc, 1, report, text, "pavement-mqi")


def test_e2e_steel_member(monkeypatch):
    rc, report, text = _run_check(
        "steel-member",
        ROOT / "samples" / "steel-member" / "a2-fillet-weld.json",
        ROOT / "samples" / "basis.json", monkeypatch)
    _assert_report(rc, 1, report, text, "steel-member")


def test_e2e_main_chain_case_init_build_verify(tmp_path):
    case_path = tmp_path / ("%s.case.json" % CASE_ID)
    out_dir = tmp_path / "out"
    buffer = io.StringIO()

    with contextlib.redirect_stdout(buffer):
        assert cli.main(["case", "init", "--out", str(case_path)]) == 0
    with contextlib.redirect_stdout(buffer):
        assert cli.main(["book", "build", "--case", str(case_path),
                         "--out", str(out_dir), "--json"]) == 0
    with contextlib.redirect_stdout(buffer):
        assert cli.main(["book", "verify", "--case", str(case_path),
                         "--out", str(out_dir), "--json"]) == 0

    book = json.loads((out_dir / ("%s.book.json" % CASE_ID)).read_text(
        encoding="utf-8"))
    assert book["status"] == "verified"
    assert book["lines"][0]["ratio"] == RATIO
