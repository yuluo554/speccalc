"""R2.1a · ``case init``（M-1 formwork-scaffold）。

正例锁：样例 → schema 合法 case、m→mm、M-1 章节、C1 工况、确定性字节。
负例锁：不支持的模块 / 模式 / 缺文件 / 非法参数卡均为输入不合法（rc 2），
且失败时不留下输出文件。
"""

from __future__ import annotations

import json
import os
import sys

import jsonschema

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "src")
if SRC not in sys.path:
    sys.path.insert(0, SRC)

from speccalc import cli  # noqa: E402
from speccalc.core.ledger import EXIT_INPUT, EXIT_OK  # noqa: E402

SAMPLE = os.path.join(ROOT, "samples", "formwork-scaffold", "calc-example.json")
CASE_SCHEMA = os.path.join(ROOT, "docs", "schemas",
                           "calculation-case.schema.json")


def _run_init(tmp_path, source=SAMPLE, extra=(), name="case.json"):
    out = tmp_path / name
    argv = ["case", "init", "--from", str(source), "--out", str(out)]
    argv.extend(extra)
    code = cli.main(argv)
    return code, out


def _read(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def _param(case, param_id):
    for param in case["params"]:
        if param["id"] == param_id:
            return param
    raise AssertionError("missing param %s" % param_id)


def test_case_init_generates_from_sample(tmp_path):
    code, out = _run_init(tmp_path)
    assert code == EXIT_OK
    assert out.exists()
    case = _read(out)
    assert case["case_id"] == "EX-lizhigan-nw-001"
    assert case["schema_version"] == "speccalc.r2.case/1"


def test_case_init_output_is_schema_valid(tmp_path):
    code, out = _run_init(tmp_path)
    assert code == EXIT_OK
    schema = _read(CASE_SCHEMA)
    jsonschema.validate(_read(out), schema)


def test_case_init_is_byte_deterministic(tmp_path):
    code_a, out_a = _run_init(tmp_path, name="a.case.json")
    code_b, out_b = _run_init(tmp_path, name="b.case.json")
    assert code_a == code_b == EXIT_OK
    assert out_a.read_bytes() == out_b.read_bytes()


def test_case_init_defaults_case_id_module_version(tmp_path):
    out = tmp_path / "default.case.json"
    assert cli.main(["case", "init", "--out", str(out)]) == EXIT_OK
    case = _read(out)
    assert case["case_id"] == "EX-lizhigan-nw-001"
    assert case["discipline"] == "formwork-scaffold"
    assert case["module"] == {"slug": "formwork-scaffold", "version": "0.1.0"}


def test_case_init_explicit_overrides(tmp_path):
    code, out = _run_init(
        tmp_path,
        extra=["--case-id", "EX-R2-OVERRIDE-001",
               "--module-version", "0.2.0"],
        name="override.case.json",
    )
    assert code == EXIT_OK
    case = _read(out)
    assert case["case_id"] == "EX-R2-OVERRIDE-001"
    assert case["module"]["version"] == "0.2.0"
    assert "EX-R2-OVERRIDE-001" in case["title"]


def test_case_init_converts_m_to_mm(tmp_path):
    code, out = _run_init(tmp_path)
    assert code == EXIT_OK
    case = _read(out)
    expected = {
        "build_height": 12000,
        "step": 1800,
        "long_spacing": 1500,
        "cross_spacing": 1050,
    }
    for param_id, value in expected.items():
        param = _param(case, param_id)
        assert param["value"] == value
        assert param["unit"] == "mm"
        assert param["dimension"] == "length"
        assert "×1000" in param["source"]["ref"]


def test_case_init_emits_m1_section_and_c1_scenario(tmp_path):
    code, out = _run_init(tmp_path)
    assert code == EXIT_OK
    case = _read(out)
    assert case["sections"] == [{
        "section_id": "M-1",
        "title": "立杆稳定性（不组合风）",
        "kind": "check",
    }]
    assert case["scenarios"] == [{
        "scenario_id": "C1",
        "label": "不组合风：永久荷载 + 施工活荷载",
        "active": True,
    }]


def test_case_init_standard_versions_reference_source_clause(tmp_path):
    code, out = _run_init(tmp_path)
    assert code == EXIT_OK
    case = _read(out)
    assert len(case["standard_versions"]) == 1
    entry = case["standard_versions"][0]
    assert entry["code"] == "JGJ 130-2011"
    assert entry["version"] == "2011"
    assert "JGJ130-5.2.6" in entry["source_ref"]
    assert "2026-10-06" in entry["source_ref"]


def test_case_init_rejects_unsupported_module(tmp_path):
    code, out = _run_init(tmp_path, extra=["--module", "steel-member"],
                          name="bad-module.json")
    assert code == EXIT_INPUT
    assert not out.exists()


def test_case_init_rejects_unsupported_mode(tmp_path):
    source = tmp_path / "grade.json"
    source.write_text(json.dumps({
        "case_id": "EX-GRADE-001",
        "mode": "grade",
    }, ensure_ascii=False), encoding="utf-8")
    code, out = _run_init(tmp_path, source=source, name="bad-mode.json")
    assert code == EXIT_INPUT
    assert not out.exists()


def test_case_init_rejects_missing_source_file(tmp_path):
    code, out = _run_init(tmp_path, source=tmp_path / "nope.json",
                          name="missing.json")
    assert code == EXIT_INPUT
    assert not out.exists()


def test_case_init_rejects_invalid_card(tmp_path):
    payload = _read(SAMPLE)
    payload["calc"]["card"]["wind"] = "组合风"
    source = tmp_path / "bad-card.json"
    source.write_text(json.dumps(payload, ensure_ascii=False), encoding="utf-8")
    code, out = _run_init(tmp_path, source=source, name="bad-card-out.json")
    assert code == EXIT_INPUT
    assert not out.exists()