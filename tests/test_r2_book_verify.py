"""R2.1b · ``book verify``：独立重算、四门与最终发布。

锁定 42 条测试（AST ``def test_`` = 42；无 parametrize）：

- 正例：最终 book status=verified + verify schema VALID + Markdown；
  哈希自洽、同输入两次字节一致、无时间戳/绝对路径；
- 失败书：不发布最终 book/md，只写 failed verify；
- 篡改矩阵：result / intermediate / formula / const / limit / verdict / input
  重封 line_hash+book_hash 后仍被 recompute 抓出；不改哈希时 integrity 抓出；
- 四门：clauses / units / coverage / scenarios 各自负控；
- stale、契约违约（模块版本/重复行号/summary 不一致）；
- 独立求值器：不 import 器官、不用 book 数值当输入、查表四模式；
- CLI help/rc/正例；samples/r2-book 演示产物自洽。

测试只读写仓库根（只读）与 pytest tmp_path（只写）。
"""

from __future__ import annotations

import ast
import copy
import json
import re
from pathlib import Path

import jsonschema
import pytest

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "src"
CASE_REL = "samples/r2-book/EX-lizhigan-nw-001.case.json"
BASIS_REL = "samples/formwork-scaffold/basis.json"
FAIL_CARD_REL = "samples/formwork-scaffold/calc-fail-example.json"
SAMPLE_DIR = ROOT / "samples" / "r2-book"
VERIFY_SCHEMA_REL = "docs/schemas/book-verify.schema.json"
BOOK_SCHEMA_REL = "docs/schemas/calculation-book.schema.json"

import sys  # noqa: E402

if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from speccalc import cli  # noqa: E402
from speccalc.core import book as book_core  # noqa: E402
from speccalc.core import book_verify  # noqa: E402
from speccalc.data import load as load_data  # noqa: E402
from speccalc.engines import registry as organ_registry  # noqa: E402
from speccalc.io import book as book_io  # noqa: E402
from speccalc.io import case as case_io  # noqa: E402
from speccalc.io import verify as verify_io  # noqa: E402

CASE_ID = "EX-lizhigan-nw-001"
BOOK_VALUE = 57.68200943516513
RATIO = 0.2813756557812933


def _read_repo(relative_path):
    return json.loads((ROOT / relative_path).read_text(encoding="utf-8"))


def _schema(relative_path):
    return _read_repo(relative_path)


def _write_json(path, payload):
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n",
                    encoding="utf-8")


def _prepare(tmp_path, case_obj=None):
    case = case_obj if case_obj is not None else _read_repo(CASE_REL)
    case_path = tmp_path / ("%s.case.json" % case["case_id"])
    _write_json(case_path, case)
    out = tmp_path / "out"
    result = book_io.build_book(str(case_path), str(out),
                                str(ROOT / BASIS_REL))
    return case_path, out, result


def _staged(out, case_id=CASE_ID):
    return Path(out) / ".staging" / ("%s.book.json" % case_id)


def _load_book(out, case_id=CASE_ID):
    return json.loads(_staged(out, case_id).read_text(encoding="utf-8"))


def _write_book(out, book, case_id=CASE_ID):
    _write_json(_staged(out, case_id), book)


def _reseal(book):
    book["integrity"]["line_hashes"] = [
        {"line_key": line["line_key"], "sha256": book_core.line_hash(line)}
        for line in book["lines"]
    ]
    book["integrity"]["book_hash"] = book_core.book_hash(book)


def _verify(out, case_path, book_path=None):
    return verify_io.verify_book(
        str(case_path), str(out),
        str(book_path) if book_path is not None else None)


def _files(out):
    return sorted(path.relative_to(out).as_posix()
                  for path in Path(out).rglob("*") if path.is_file())


def _first_recompute_reason(verify):
    for reason in verify["reasons"]:
        if reason["code"] == "recompute_mismatch":
            return reason
    raise AssertionError("没有 recompute_mismatch：%r" % (verify["reasons"],))


def _assert_no_publish(result, out, case_id=CASE_ID):
    assert result.exit_code != 0
    assert not (Path(out) / ("%s.book.json" % case_id)).exists()
    assert not (Path(out) / ("%s.book.md" % case_id)).exists()
    assert (Path(out) / ("%s.verify.json" % case_id)).exists()


def _prepare_failed_case(tmp_path):
    case = case_io.case_from_card_file(
        str(ROOT / FAIL_CARD_REL), case_id="EX-lizhigan-nw-003")
    return _prepare(tmp_path, case_obj=case)


# ---------------------------------------------------------------------------
# 正例 / 发布 / 确定性
# ---------------------------------------------------------------------------
def test_verify_positive_publishes_verified_book(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    result = _verify(out, case_path)
    assert result.exit_code == 0
    final_book = out / ("%s.book.json" % CASE_ID)
    assert final_book.exists()
    assert (out / ("%s.verify.json" % CASE_ID)).exists()
    assert (out / ("%s.book.md" % CASE_ID)).exists()
    published = json.loads(final_book.read_text(encoding="utf-8"))
    assert published["status"] == "verified"
    assert result.book["status"] == "verified"
    assert result.verify["verdict"] == "passed"


def test_verify_positive_writes_schema_valid_verify(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    result = _verify(out, case_path)
    verify = json.loads((out / ("%s.verify.json" % CASE_ID)).read_text(
        encoding="utf-8"))
    jsonschema.validate(verify, _schema(VERIFY_SCHEMA_REL))
    jsonschema.validate(
        json.loads((out / ("%s.book.json" % CASE_ID)).read_text(
            encoding="utf-8")),
        _schema(BOOK_SCHEMA_REL))
    assert verify == result.verify


def test_verify_book_and_verify_hashes_are_self_consistent(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    _verify(out, case_path)
    book = json.loads((out / ("%s.book.json" % CASE_ID)).read_text(
        encoding="utf-8"))
    verify = json.loads((out / ("%s.verify.json" % CASE_ID)).read_text(
        encoding="utf-8"))
    recomputed = book_core.book_hash(book)
    assert verify["book_ref"]["book_hash"] == book["integrity"]["book_hash"]
    assert verify["book_ref"]["book_hash"] == recomputed
    assert verify["integrity"]["book_hash_expected"] == recomputed
    assert verify["integrity"]["book_hash_actual"] == recomputed
    assert verify["integrity"]["scope"] == "tamper_detection_only"
    assert verify["verifier"]["trusted_book_numbers"] is False
    assert verify["book_ref"]["status_at_verify"] == "computed"


def test_verify_case_ref_hashes_are_equal_for_current_case(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    _verify(out, case_path)
    verify = json.loads((out / ("%s.verify.json" % CASE_ID)).read_text(
        encoding="utf-8"))
    case = json.loads(case_path.read_text(encoding="utf-8"))
    current = book_core.case_content_hash(case)
    assert verify["case_ref"]["case_id"] == CASE_ID
    assert verify["case_ref"]["case_content_hash"] == current
    assert verify["case_ref"]["current_case_hash"] == current
    assert verify["summary"]["lines_total"] == 1
    assert verify["summary"]["ok"] == 1


def test_verify_markdown_contains_required_sections(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    _verify(out, case_path)
    text = (out / ("%s.book.md" % CASE_ID)).read_text(encoding="utf-8")
    for needle in (
        CASE_ID, "formwork-scaffold", "0.1.0", "M-1", "公式", "代入",
        "中间量", "结果", "限值", "复核状态", "越限比", "控制工况",
        "汇总", "验证结论", "未检查项", "structural_safety",
        "code_text_authenticity", "engineering_judgement",
        "passed", "trusted_book_numbers=false", "independent_evaluator",
    ):
        assert needle in text, needle


def test_verify_markdown_has_no_timestamp_or_absolute_path(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    _verify(out, case_path)
    text = (out / ("%s.book.md" % CASE_ID)).read_text(encoding="utf-8")
    assert str(tmp_path) not in text
    assert not re.search(r"[A-Za-z]:[\\/]", text)
    assert not re.search(r"\b\d{2}:\d{2}:\d{2}\b", text)
    assert not re.search(r"\d{4}-\d{2}-\d{2}T\d{2}:", text)


def test_verify_two_runs_json_and_markdown_are_byte_identical(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    _verify(out, case_path)
    names = ("%s.book.json" % CASE_ID, "%s.verify.json" % CASE_ID,
             "%s.book.md" % CASE_ID)
    first = {name: (out / name).read_bytes() for name in names}
    _verify(out, case_path)
    second = {name: (out / name).read_bytes() for name in names}
    assert first == second


def test_verify_failed_book_is_not_published(tmp_path):
    case_path, out, _ = _prepare_failed_case(tmp_path)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    _assert_no_publish(result, out, "EX-lizhigan-nw-003")


def test_verify_failed_book_writes_failed_verify(tmp_path):
    case_path, out, _ = _prepare_failed_case(tmp_path)
    result = _verify(out, case_path)
    verify = json.loads((out / "EX-lizhigan-nw-003.verify.json").read_text(
        encoding="utf-8"))
    jsonschema.validate(verify, _schema(VERIFY_SCHEMA_REL))
    assert verify["verdict"] == "failed"
    assert verify["book_ref"]["status_at_verify"] == "failed"
    assert verify["integrity"]["status"] == "match"
    assert verify["recompute"]["status"] == "match"
    codes = [reason["code"] for reason in verify["reasons"]]
    assert "line_rejected" in codes
    assert result.book is None


def test_verify_success_directory_whitelist(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    _verify(out, case_path)
    assert _files(out) == sorted([
        ".staging/%s.book.json" % CASE_ID,
        "%s.book.json" % CASE_ID,
        "%s.verify.json" % CASE_ID,
        "%s.book.md" % CASE_ID,
    ])


def test_verify_failure_directory_whitelist(tmp_path):
    case_path, out, _ = _prepare_failed_case(tmp_path)
    _verify(out, case_path)
    assert _files(out) == sorted([
        ".staging/EX-lizhigan-nw-003.book.json",
        "EX-lizhigan-nw-003.verify.json",
    ])


# ---------------------------------------------------------------------------
# 篡改矩阵（重封哈希后 recompute 仍须 mismatch）
# ---------------------------------------------------------------------------
def test_verify_tampered_result_is_caught_after_resealing(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["result"]["value"] = BOOK_VALUE + 1.0
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["integrity"]["status"] == "match"
    assert verify["recompute"]["status"] == "mismatch"
    reason = _first_recompute_reason(verify)
    assert reason["where"] == verify["recompute"]["rows"][0]["line_key"]
    assert "first_divergence=result.value" in reason["message"]
    assert verify["recompute"]["rows"][0]["book_value"] == BOOK_VALUE + 1.0
    assert verify["recompute"]["rows"][0]["recomputed_value"] == BOOK_VALUE
    _assert_no_publish(result, out)


def test_verify_tampered_intermediate_is_caught_after_resealing(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    phi = [item for item in book["lines"][0]["intermediates"]
           if item["id"] == "phi"][0]
    phi["value"] = 0.2
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["integrity"]["status"] == "match"
    assert verify["recompute"]["status"] == "mismatch"
    assert "first_divergence=intermediates.phi.value" in (
        _first_recompute_reason(verify)["message"])
    row = verify["recompute"]["rows"][0]
    assert row["recomputed_value"] == BOOK_VALUE
    assert row["within_tolerance"] is False
    _assert_no_publish(result, out)


def test_verify_tampered_formula_is_caught_after_resealing(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["formula"]["ir"]["comparator"] = ">="
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    assert "first_divergence=limit.comparator" in (
        _first_recompute_reason(result.verify)["message"])
    _assert_no_publish(result, out)


def test_verify_tampered_const_is_caught_after_resealing(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["formula"]["ir"]["rhs"]["value"] = 210.0
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["integrity"]["status"] == "match"
    assert verify["recompute"]["status"] == "mismatch"
    assert "first_divergence=formula.ir.const.f" in (
        _first_recompute_reason(verify)["message"])
    _assert_no_publish(result, out)


def test_verify_tampered_limit_is_caught_after_resealing(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["limit"]["value"] = 210.0
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    assert "first_divergence=limit.value" in (
        _first_recompute_reason(result.verify)["message"])
    _assert_no_publish(result, out)


def test_verify_tampered_verdict_is_caught_after_resealing(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["verdict"] = "rejected"
    book["summary"]["ok"] = 0
    book["summary"]["rejected"] = 1
    book["status"] = "failed"
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["integrity"]["status"] == "match"
    assert "first_divergence=verdict" in (
        _first_recompute_reason(verify)["message"])
    assert "line_rejected" in [item["code"] for item in verify["reasons"]]
    _assert_no_publish(result, out)


def test_verify_tampered_input_is_caught_after_resealing(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["inputs"][0]["value"] = 99999
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    assert "first_divergence=inputs.build_height.value" in (
        _first_recompute_reason(result.verify)["message"])
    _assert_no_publish(result, out)


def test_verify_integrity_mismatch_and_recompute_mismatch_are_reported_separately(
        tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["result"]["value"] = 1.0
    _write_book(out, book)  # 不重封
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["integrity"]["status"] == "mismatch"
    assert verify["recompute"]["status"] == "mismatch"
    codes = [reason["code"] for reason in verify["reasons"]]
    assert codes.count("integrity_mismatch") >= 1
    assert "recompute_mismatch" in codes
    assert verify["integrity"]["scope"] == "tamper_detection_only"
    _assert_no_publish(result, out)


def test_verify_declared_book_hash_tamper_is_integrity_only(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    _reseal(book)
    book["integrity"]["book_hash"] = "sha256:" + "1" * 64
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["integrity"]["status"] == "mismatch"
    assert verify["recompute"]["status"] == "match"
    assert [item["code"] for item in verify["reasons"]] == [
        "integrity_mismatch"]
    _assert_no_publish(result, out)


def test_verify_line_hash_omission_is_integrity_mismatch(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    _reseal(book)
    book["integrity"]["line_hashes"] = []
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["integrity"]["status"] == "mismatch"
    assert verify["recompute"]["status"] == "match"
    assert verify["integrity"]["mismatched_line_keys"] == [
        "M-1.lizhigan_stability@JGJ 130-2011:5.2.6"]
    _assert_no_publish(result, out)


# ---------------------------------------------------------------------------
# stale / 四门负控
# ---------------------------------------------------------------------------
def test_verify_stale_case_is_exit_one_without_publish(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    case = json.loads(case_path.read_text(encoding="utf-8"))
    step = [param for param in case["params"] if param["id"] == "step"][0]
    step["value"] = 1900
    stale_path = tmp_path / "stale.case.json"
    _write_json(stale_path, case)
    result = _verify(out, stale_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["reasons"][0]["code"] == "stale_case"
    assert (verify["case_ref"]["case_content_hash"]
            != verify["case_ref"]["current_case_hash"])
    assert verify["recompute"]["status"] == "not_run"
    _assert_no_publish(result, out)


def test_verify_clause_missing_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["basis"]["clause"] = "9.9.9"
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["clauses"]["status"] == "fail"
    assert verify["clauses"]["missing"][0]["clause"] == "9.9.9"
    assert "clause_missing" in [item["code"] for item in verify["reasons"]]
    assert verify["recompute"]["status"] == "match"
    _assert_no_publish(result, out)


def test_verify_clause_version_mismatch_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["basis"]["version"] = "2020"
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["clauses"]["status"] == "fail"
    assert verify["clauses"]["version_mismatch"][0]["declared_version"] == "2020"
    assert "clause_version_mismatch" in [
        item["code"] for item in verify["reasons"]]
    _assert_no_publish(result, out)


def test_verify_review_ref_gate_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["basis"].pop("review_ref")
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["clauses"]["status"] == "fail"
    assert verify["clauses"]["unverified_numeric_ok"] == [
        "M-1.lizhigan_stability@JGJ 130-2011:5.2.6"]
    assert "unverified_basis" in [item["code"] for item in verify["reasons"]]
    _assert_no_publish(result, out)


def test_verify_unverified_basis_status_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["basis"]["review_status"] = "unverified"
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["clauses"]["status"] == "fail"
    assert verify["clauses"]["unverified_numeric_ok"]
    _assert_no_publish(result, out)


def test_verify_units_cross_dimension_add_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    area = [item for item in book["lines"][0]["intermediates"]
            if item["id"] == "area_m2"][0]
    area["expr"]["op"] = "+"
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["units"]["status"] == "fail"
    assert verify["recompute"]["status"] == "not_run"
    assert verify["units"]["violations"]
    assert "unit_dimension_mismatch" in [
        item["code"] for item in verify["reasons"]]
    _assert_no_publish(result, out)


def test_verify_units_convert_factor_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    la = [item for item in book["lines"][0]["intermediates"]
          if item["id"] == "la_m"][0]
    la["expr"]["factor"] = 999.0
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["units"]["status"] == "fail"
    assert any("convert.factor" in reason["message"]
               for reason in verify["reasons"])
    assert verify["recompute"]["status"] == "not_run"
    _assert_no_publish(result, out)


def test_verify_units_input_unit_mismatch_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["inputs"][0]["unit"] = "kN"
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["units"]["status"] == "fail"
    assert verify["units"]["violations"][0]["node_path"] == "inputs[0]"
    _assert_no_publish(result, out)


def test_verify_coverage_missing_section_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["sections"][0]["line_keys"] = []
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["coverage"]["status"] == "fail"
    assert verify["coverage"]["missing_sections"] == ["M-1"]
    assert "section_missing" in [item["code"] for item in verify["reasons"]]
    _assert_no_publish(result, out)


def test_verify_coverage_orphan_line_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["sections"][0]["line_keys"] = [
        "M-1.orphan@JGJ 130-2011:5.2.6"]
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["coverage"]["status"] == "fail"
    assert "line_orphan" in [item["code"] for item in verify["reasons"]]
    _assert_no_publish(result, out)


def test_verify_scenario_missing_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["scenarios"] = []
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["scenarios"]["status"] == "fail"
    assert "scenario_not_computed" in [
        item["code"] for item in verify["reasons"]]
    _assert_no_publish(result, out)


def test_verify_scenario_governing_mismatch_fails(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["scenarios"][0]["max_ratio"] = RATIO + 0.1
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    verify = result.verify
    assert verify["scenarios"]["status"] == "fail"
    assert verify["scenarios"]["mismatches"]
    assert "governing_mismatch" in [
        item["code"] for item in verify["reasons"]]
    _assert_no_publish(result, out)


# ---------------------------------------------------------------------------
# 契约违约
# ---------------------------------------------------------------------------
def test_verify_contract_module_version_mismatch_is_exit_three(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["module"]["version"] = "9.9.9"
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 3
    verify = result.verify
    assert verify["verdict"] == "refused"
    assert "contract_violation" in [
        item["code"] for item in verify["reasons"]]
    assert verify["recompute"]["status"] == "not_run"
    _assert_no_publish(result, out)


def test_verify_contract_duplicate_line_key_is_exit_three(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"].append(copy.deepcopy(book["lines"][0]))
    book["summary"]["lines_total"] = 2
    book["summary"]["check"] = 2
    book["summary"]["ok"] = 2
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 3
    messages = " ".join(item["message"] for item in result.verify["reasons"])
    assert "line_key 重复" in messages
    _assert_no_publish(result, out)


def test_verify_contract_summary_inconsistency_is_exit_three(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["summary"]["ok"] = 0
    book["summary"]["rejected"] = 1
    book["status"] = "failed"
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 3
    messages = " ".join(item["message"] for item in result.verify["reasons"])
    assert "summary.ok=0" in messages or "summary.rejected=1" in messages
    _assert_no_publish(result, out)


# ---------------------------------------------------------------------------
# 独立求值器
# ---------------------------------------------------------------------------
def test_verify_does_not_import_or_call_organ():
    source = (SRC / "speccalc" / "core" / "book_verify.py").read_text(
        encoding="utf-8")
    tree = ast.parse(source)
    imported = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            imported.extend(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom):
            imported.append(node.module or "")
    assert not any(name == "speccalc.modules"
                   or name.startswith("speccalc.modules.") for name in imported)
    assert "importlib" not in imported
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute):
            assert node.func.attr != "evaluate", "不得调用器官 evaluate"
    assert ".evaluate(" not in source


def test_verify_recomputes_from_case_not_book_numbers(tmp_path):
    case_path, out, _ = _prepare(tmp_path)
    book = _load_book(out)
    book["lines"][0]["result"]["value"] = 1.0
    phi = [item for item in book["lines"][0]["intermediates"]
           if item["id"] == "phi"][0]
    phi["value"] = 999.0
    _reseal(book)
    _write_book(out, book)
    result = _verify(out, case_path)
    assert result.exit_code == 1
    row = result.verify["recompute"]["rows"][0]
    assert row["book_value"] == 1.0
    assert row["recomputed_value"] == BOOK_VALUE
    assert row["recomputed_value"] != 999.0
    fields = [item.get("field") for item in result.verify["reasons"]]
    assert "recompute_mismatch" in [
        item["code"] for item in result.verify["reasons"]]


def test_independent_evaluator_table_lookup_modes(tmp_path):
    case = _read_repo(CASE_REL)
    data = load_data("formwork-scaffold.json")

    def evaluate(mode, lam):
        line = {
            "line_key": "M-1.probe@JGJ 130-2011:5.2.6",
            "formula": {"ir": {"kind": "intermediate", "id": "phi"}},
            "intermediates": [
                {"id": "lambda",
                 "expr": {"kind": "num", "value": lam, "unit": "-",
                          "dimension": "ratio"},
                 "value": lam, "unit": "-", "dimension": "ratio"},
                {"id": "phi",
                 "expr": {"kind": "table",
                          "table_id": "JGJ130-A.0.6-phi",
                          "row": {"lambda": lam}, "column": "Q235",
                          "lookup_mode": mode},
                 "value": 0.0, "unit": "-", "dimension": "ratio"},
            ],
        }
        context = book_verify._EvalContext(
            case, data, line, {line["line_key"]: line}, 1e-9)
        context.intermediates = {item["id"]: item for item in line["intermediates"]}
        return book_verify._run_line_eval(context)

    flat = {}
    for base, values in data["tables"]["phi"]["rows"].items():
        for offset, value in enumerate(values):
            flat[int(base) + offset] = float(value)

    exact = evaluate("exact", 196.0)
    floor = evaluate("floor", 196.4)
    ceil = evaluate("ceil", 196.4)
    linear = evaluate("linear", 196.5)
    assert exact.domain_error is None
    assert exact.intermediates["phi"].value == flat[196]
    assert floor.intermediates["phi"].value == flat[196]
    assert ceil.intermediates["phi"].value == flat[197]
    assert linear.intermediates["phi"].value == pytest.approx(
        (flat[196] + flat[197]) / 2.0, rel=1e-15)
    missing = evaluate("exact", 196.4)
    assert missing.domain_error is not None


# ---------------------------------------------------------------------------
# CLI / samples
# ---------------------------------------------------------------------------
def test_verify_cli_help_and_missing_args(capsys):
    with pytest.raises(SystemExit) as exc:
        cli.main(["book", "verify", "--help"])
    assert exc.value.code == 0
    assert "book verify" in capsys.readouterr().out
    with pytest.raises(SystemExit) as exc:
        cli.main(["book", "verify"])
    assert exc.value.code == 2


def test_verify_cli_positive_end_to_end(tmp_path, capsys):
    case_path, out, _ = _prepare(tmp_path)
    code = cli.main(["book", "verify", "--case", str(case_path),
                     "--out", str(out), "--json"])
    assert code == 0
    payload = json.loads(capsys.readouterr().out)
    assert payload["verdict"] == "passed"
    assert payload["status_at_verify"] == "computed"
    assert payload["published"]["book"] == "%s.book.json" % CASE_ID
    assert payload["published"]["verify"] == "%s.verify.json" % CASE_ID
    assert payload["published"]["markdown"] == "%s.book.md" % CASE_ID


def test_sample_artifacts_self_consistent(tmp_path):
    sample_book = json.loads((SAMPLE_DIR / ("%s.book.json" % CASE_ID)).read_text(
        encoding="utf-8"))
    sample_verify = json.loads(
        (SAMPLE_DIR / ("%s.verify.json" % CASE_ID)).read_text(encoding="utf-8"))
    sample_md = (SAMPLE_DIR / ("%s.book.md" % CASE_ID)).read_text(
        encoding="utf-8")
    jsonschema.validate(sample_book, _schema(BOOK_SCHEMA_REL))
    jsonschema.validate(sample_verify, _schema(VERIFY_SCHEMA_REL))
    assert sample_book["status"] == "verified"
    assert sample_verify["verdict"] == "passed"
    assert (sample_verify["book_ref"]["book_hash"]
            == sample_book["integrity"]["book_hash"])

    case_path, out, _ = _prepare(tmp_path)
    _verify(out, case_path)
    assert (out / ("%s.book.json" % CASE_ID)).read_bytes() == (
        SAMPLE_DIR / ("%s.book.json" % CASE_ID)).read_bytes()
    assert (out / ("%s.verify.json" % CASE_ID)).read_bytes() == (
        SAMPLE_DIR / ("%s.verify.json" % CASE_ID)).read_bytes()
    assert (out / ("%s.book.md" % CASE_ID)).read_text(encoding="utf-8") == sample_md