"""R2.1a · ``book build``（M-1 formwork-scaffold，只写暂存区）。

正例锁：1 条 M-1 check 行、公式 IR/inputs/intermediates/limit/review 完整、
ratio=0.2813756557812933、summary 1 check/ok、status=computed、最终书不存在。
负例锁：rejected（rc 1，仍暂存）、缺 basis（rc 3，不产半本）、未核对（rc 1，
不产半本）、不支持模块/模式（rc 2）、版本不符（rc 3）。

测试只读写两个受控根：仓库根（只读）与 pytest 的 tmp_path（只写）。
"""

from __future__ import annotations

import copy
import hashlib
import importlib
import json
import sys
import unicodedata
from pathlib import Path

import jsonschema
import pytest

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "src"
if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from speccalc import cli  # noqa: E402
from speccalc.core import book as book_core  # noqa: E402
from speccalc.core.basis import ClauseMissing  # noqa: E402
from speccalc.core.ledger import (  # noqa: E402
    EXIT_BLOCKED,
    EXIT_CONTRACT,
    EXIT_INPUT,
    EXIT_OK,
    ContractError,
)
from speccalc.engines import registry as organ_registry  # noqa: E402
from speccalc.io import book as book_io  # noqa: E402

SAMPLE_CASE_REL = "samples/r2-book/EX-lizhigan-nw-001.case.json"
FAIL_CARD_REL = "samples/formwork-scaffold/calc-fail-example.json"
BOOK_SCHEMA_REL = "docs/schemas/calculation-book.schema.json"
DATA_REL = "src/speccalc/data/formwork-scaffold.json"
IR_KINDS = {
    "num", "param", "intermediate", "line", "table",
    "const", "op", "convert", "compare",
}
IR_OPS = {"+", "-", "*", "/", "pow", "max", "min", "abs", "ceil", "round"}


def _under(root, path):
    root = Path(root).resolve()
    target = Path(path).resolve()
    if target != root and root not in target.parents:
        raise AssertionError("path escapes controlled root: %s" % target)
    return target


def _read_under(root, path):
    return json.loads(_under(root, path).read_text(encoding="utf-8"))


def _read_repo(relative_path):
    return _read_under(ROOT, ROOT / relative_path)


def _write_under(root, name, payload):
    target = _under(root, Path(root) / name)
    target.write_text(json.dumps(payload, ensure_ascii=False, indent=2),
                      encoding="utf-8")
    return target


def _base_case():
    return _read_repo(SAMPLE_CASE_REL)


def _build(tmp_path, case_name=None, basis_name=None, name="out"):
    if case_name is None:
        case_path = SAMPLE_CASE_REL
    else:
        case_path = _under(tmp_path, Path(tmp_path) / case_name)
    basis_path = (_under(tmp_path, Path(tmp_path) / basis_name)
                  if basis_name else None)
    return book_io.build_book(
        str(case_path), str(_under(tmp_path, Path(tmp_path) / name)),
        str(basis_path) if basis_path else None)


def _staged(tmp_path, result):
    assert result.staged_path is not None
    return _read_under(tmp_path, result.staged_path)


def _line(book):
    assert len(book["lines"]) == 1
    return book["lines"][0]


def _intermediate(book, intermediate_id):
    for entry in _line(book)["intermediates"]:
        if entry["id"] == intermediate_id:
            return entry
    raise AssertionError("missing intermediate %s" % intermediate_id)


def _walk(node):
    if isinstance(node, dict):
        yield node
        for value in node.values():
            yield from _walk(value)
    elif isinstance(node, list):
        for item in node:
            yield from _walk(item)


def _canonical(data):
    text = json.dumps(data, ensure_ascii=False, sort_keys=True,
                      separators=(",", ":"))
    return unicodedata.normalize("NFC", text)


def _expected_case_hash(case):
    return "sha256:" + hashlib.sha256(
        _canonical(case).encode("utf-8")).hexdigest()


def _expected_book_hash(book):
    payload = {
        "lines": sorted(book["lines"], key=lambda item: item["line_key"]),
        "sections": book["sections"],
        "summary": book["summary"],
        "scenarios": book["scenarios"],
    }
    return "sha256:" + hashlib.sha256(
        _canonical(payload).encode("utf-8")).hexdigest()


def test_book_build_positive_rc0_and_staging_file(tmp_path):
    result = _build(tmp_path)
    assert result.exit_code == EXIT_OK
    assert result.book is not None
    assert result.staged_path is not None
    assert result.staged_path.exists()
    assert result.staged_path.name == "EX-lizhigan-nw-001.book.json"
    assert result.staged_path.parent.name == ".staging"
    assert not (tmp_path / "out" / "EX-lizhigan-nw-001.book.json").exists()


def test_book_build_line_fields_complete(tmp_path):
    book = _staged(tmp_path, _build(tmp_path))
    line = _line(book)
    for key in ("line_key", "section_id", "item_id", "title", "kind",
                "basis", "inputs", "formula", "intermediates", "result",
                "limit", "ratio", "verdict", "depends_on", "governing"):
        assert key in line, key
    assert line["line_key"] == "M-1.lizhigan_stability@JGJ 130-2011:5.2.6"
    assert line["section_id"] == "M-1"
    assert line["item_id"] == "lizhigan_stability"
    assert line["kind"] == "check"


def test_book_build_formula_ir_whitelist_and_units(tmp_path):
    book = _staged(tmp_path, _build(tmp_path))
    line = _line(book)
    nodes = list(_walk(line["formula"]["ir"]))
    for intermediate in line["intermediates"]:
        nodes.extend(_walk(intermediate["expr"]))
    assert nodes
    for node in nodes:
        if "kind" in node:
            assert node["kind"] in IR_KINDS, node
        if node.get("kind") == "op":
            assert node["op"] in IR_OPS, node
    tables = [node for node in nodes if node.get("kind") == "table"]
    assert {table["table_id"] for table in tables} == {
        "JGJ130-5.2.8-mu", "JGJ130-A.0.6-phi"}
    phi_table = [table for table in tables
                 if table["table_id"] == "JGJ130-A.0.6-phi"][0]
    assert phi_table["lookup_mode"] == "ceil"
    converts = [node for node in nodes if node.get("kind") == "convert"]
    assert any(node["factor"] == 1000.0 and node["from_unit"] == "kN"
               for node in converts)


def test_book_build_inputs_match_case_params(tmp_path):
    case = _base_case()
    book = _staged(tmp_path, _build(tmp_path))
    line = _line(book)
    assert len(line["inputs"]) == 10
    params = {param["id"]: param for param in case["params"]}
    for entry in line["inputs"]:
        param = params[entry["param_id"]]
        assert entry["value"] == param["value"]
        assert entry["unit"] == param["unit"]
        assert entry["dimension"] == param["dimension"]
        assert entry["source"] == "case"


def test_book_build_intermediate_chain(tmp_path):
    book = _staged(tmp_path, _build(tmp_path))
    assert _intermediate(book, "NG1k")["value"] == pytest.approx(1.554)
    assert _intermediate(book, "NG2k")["value"] == pytest.approx(1.1325)
    assert _intermediate(book, "NQk")["value"] == pytest.approx(1.575)
    assert _intermediate(book, "N_design")["value"] == pytest.approx(5.4288)
    assert _intermediate(book, "mu")["value"] == 1.5
    assert _intermediate(book, "l0")["value"] == 3118.5
    assert _intermediate(book, "lambda")["value"] == pytest.approx(
        196.1320754716981)
    assert _intermediate(book, "phi")["value"] == 0.186
    assert _intermediate(book, "sigma")["value"] == pytest.approx(
        57.68200943516513)


def test_book_build_ratio_and_limit_comparator(tmp_path):
    book = _staged(tmp_path, _build(tmp_path))
    line = _line(book)
    assert line["ratio"] == 0.2813756557812933
    assert line["limit"]["value"] == 205.0
    assert line["limit"]["comparator"] == "<="
    assert line["limit"]["dimension"] == "stress"
    assert line["result"]["value"] == pytest.approx(57.68200943516513)
    assert line["result"]["decimals"] == 3
    assert line["verdict"] == "ok"


def test_book_build_review_fields_from_organ_data(tmp_path):
    book = _staged(tmp_path, _build(tmp_path))
    line = _line(book)
    basis = line["basis"]
    assert basis["review_status"] == "verified"
    assert "JGJ130-5.2.6" in basis["review_ref"]
    assert "reviewed_on=2026-10-19" in basis["review_ref"]
    assert "fetched=2026-10-06" in basis["review_ref"]
    assert basis["reviewed_on"] == "2026-10-19"
    assert len(line["clause_refs"]) == 6
    assert book["standard_versions"] == [{
        "code": "JGJ 130-2011",
        "version": "2011",
        "clause_count": 6,
        "verified_clause_count": 6,
    }]


def test_book_build_reviewed_on_and_fetched_are_distinct(tmp_path):
    book = _staged(tmp_path, _build(tmp_path))
    assert _line(book)["basis"]["reviewed_on"] == "2026-10-19"
    data = _read_repo(DATA_REL)
    keys = ("m1.stability", "m1.axial", "m1.slenderness",
            "m1.phi", "m1.steel", "m1.section")
    for key in keys:
        entry = data["clauses"][key]
        assert entry["reviewed_on"] == "2026-10-19"
        assert entry["review_source"]["reviewed_on"] == "2026-10-19"
        assert entry["review_source"]["fetched"] == "2026-10-06"
        assert "reviewed_on=2026-10-19" in entry["review_ref"]
        assert "fetched=2026-10-06" in entry["review_ref"]


def test_book_build_summary_and_status_computed(tmp_path):
    book = _staged(tmp_path, _build(tmp_path))
    assert book["status"] == "computed"
    assert book["refusals"] == []
    assert book["summary"] == {
        "lines_total": 1, "numeric": 0, "check": 1, "narrative": 0,
        "ok": 1, "rejected": 0, "blocked": 0,
    }
    assert book["scenarios"] == [{
        "scenario_id": "C1",
        "label": "不组合风：永久荷载 + 施工活荷载",
        "active": True,
        "governing": True,
        "controlling_line_key": "M-1.lizhigan_stability@JGJ 130-2011:5.2.6",
        "max_ratio": 0.2813756557812933,
        "verdict": "ok",
    }]


def test_book_build_no_final_file_and_only_staging(tmp_path):
    result = _build(tmp_path)
    out = tmp_path / "out"
    files = sorted(path.relative_to(out).as_posix()
                   for path in out.rglob("*") if path.is_file())
    assert files == [".staging/EX-lizhigan-nw-001.book.json"]
    assert not (out / "EX-lizhigan-nw-001.book.json").exists()
    assert not (out / "EX-lizhigan-nw-001.verify.json").exists()
    assert result.staged_path.parent == out / ".staging"


def test_book_build_byte_deterministic(tmp_path):
    first = _build(tmp_path, name="out-a")
    second = _build(tmp_path, name="out-b")
    assert first.staged_path.read_bytes() == second.staged_path.read_bytes()


def test_book_build_book_hash_recomputable(tmp_path):
    case = _base_case()
    book = _staged(tmp_path, _build(tmp_path))
    assert book["case_ref"]["case_content_hash"] == _expected_case_hash(case)
    assert book["integrity"]["book_hash"] == _expected_book_hash(book)
    expected_line_hash = hashlib.sha256(
        _canonical(_line(book)).encode("utf-8")).hexdigest()
    assert book["integrity"]["line_hashes"] == [{
        "line_key": "M-1.lizhigan_stability@JGJ 130-2011:5.2.6",
        "sha256": expected_line_hash,
    }]
    assert book["integrity"]["scope"] == "tamper_detection_only"


def test_book_build_fail_case_rejected_rc1(tmp_path):
    case_path = _under(tmp_path, tmp_path / "fail.case.json")
    assert cli.main(["case", "init",
                     "--from", str(ROOT / FAIL_CARD_REL),
                     "--out", str(case_path)]) == EXIT_OK
    result = _build(tmp_path, case_name="fail.case.json", name="out-fail")
    assert result.exit_code == EXIT_BLOCKED
    book = _staged(tmp_path, result)
    assert book["status"] == "failed"
    assert _line(book)["verdict"] == "rejected"
    assert book["summary"]["rejected"] == 1
    assert book["summary"]["ok"] == 0
    assert book["scenarios"][0]["verdict"] == "rejected"
    assert _line(book)["ratio"] == pytest.approx(1.013267709842714)


def test_book_build_fail_case_status_failed_and_schema_valid(tmp_path):
    case_path = _under(tmp_path, tmp_path / "fail-schema.case.json")
    assert cli.main(["case", "init",
                     "--from", str(ROOT / FAIL_CARD_REL),
                     "--out", str(case_path)]) == EXIT_OK
    result = _build(tmp_path, case_name="fail-schema.case.json",
                    name="out-fail-schema")
    assert result.exit_code == EXIT_BLOCKED
    book = _staged(tmp_path, result)
    assert book["status"] == "failed"
    assert book["summary"]["rejected"] == 1
    assert book["summary"]["blocked"] == 0
    jsonschema.validate(book, _read_repo(BOOK_SCHEMA_REL))


def test_book_build_missing_basis_clause_rc3_no_staging(tmp_path):
    _write_under(tmp_path, "empty-basis.json",
                 {"version": "empty", "clauses": []})
    with pytest.raises(ClauseMissing):
        _build(tmp_path, basis_name="empty-basis.json", name="out-missing")
    assert not (tmp_path / "out-missing").exists()


def test_book_build_unverified_basis_rc1_no_staging(tmp_path, monkeypatch):
    organ = importlib.import_module("speccalc.engines.formwork_scaffold")
    data = copy.deepcopy(organ.DATA)
    data["clauses"]["m1.stability"].pop("review_status")
    monkeypatch.setattr(organ, "PACK", organ.Rules(data))
    result = _build(tmp_path, name="out-unverified")
    assert result.exit_code == EXIT_BLOCKED
    assert result.book is None
    assert result.staged_path is None
    assert not (tmp_path / "out-unverified").exists()


def test_book_build_unsupported_module_rc2(tmp_path):
    case = _base_case()
    case["discipline"] = "steel-member"
    case["module"]["slug"] = "steel-member"
    path = _write_under(tmp_path, "steel.case.json", case)
    out = tmp_path / "out-steel"
    assert cli.main(["book", "build", "--case", str(path),
                     "--out", str(out)]) == EXIT_INPUT
    assert not out.exists()


def test_book_build_unsupported_mode_rc2(tmp_path):
    case = _base_case()
    case["sections"][0]["section_id"] = "M-2"
    path = _write_under(tmp_path, "m2.case.json", case)
    out = tmp_path / "out-m2"
    assert cli.main(["book", "build", "--case", str(path),
                     "--out", str(out)]) == EXIT_INPUT
    assert not out.exists()


def test_book_build_module_version_mismatch_rc3(tmp_path):
    case = _base_case()
    case["module"]["version"] = "0.2.0"
    path = _write_under(tmp_path, "version.case.json", case)
    with pytest.raises(ContractError):
        _build(tmp_path, case_name="version.case.json", name="out-version")
    out = tmp_path / "out-version"
    assert cli.main(["book", "build", "--case", str(path),
                     "--out", str(out)]) == EXIT_CONTRACT
    assert not out.exists()


def test_book_build_basis_version_not_declared_rc3(tmp_path):
    case = _base_case()
    case["standard_versions"] = [{"code": "JGJ 162-2008", "version": "2008"}]
    _write_under(tmp_path, "wrong-standard.case.json", case)
    with pytest.raises(ContractError):
        _build(tmp_path, case_name="wrong-standard.case.json",
               name="out-standard")
    assert not (tmp_path / "out-standard").exists()


def test_book_build_case_content_hash_matches_contract(tmp_path):
    case = _base_case()
    book = _staged(tmp_path, _build(tmp_path))
    text = _canonical(case)
    assert book["case_ref"]["case_content_hash"] == (
        "sha256:" + hashlib.sha256(text.encode("utf-8")).hexdigest())
    assert book["book_id"] == "book:%s" % case["case_id"]


def test_book_build_invalid_case_rc2(tmp_path):
    case = _base_case()
    del case["params"]
    path = _write_under(tmp_path, "invalid.case.json", case)
    out = tmp_path / "out-invalid"
    assert cli.main(["book", "build", "--case", str(path),
                     "--out", str(out)]) == EXIT_INPUT
    assert not out.exists()


def test_book_cli_help_and_verify_missing_args(capsys):
    help_text = cli.build_parser().format_help()
    assert "case" in help_text
    assert "book" in help_text
    for argv in (["case", "init", "--help"], ["book", "build", "--help"],
                 ["book", "verify", "--help"]):
        with pytest.raises(SystemExit) as excinfo:
            cli.main(argv)
        assert excinfo.value.code == 0
    with pytest.raises(SystemExit) as excinfo:
        cli.main(["book", "verify"])
    assert excinfo.value.code == 2


def test_book_build_cli_json_exit_codes(tmp_path, capsys):
    positive = tmp_path / "positive-out"
    assert cli.main(["book", "build", "--case", str(ROOT / SAMPLE_CASE_REL),
                     "--out", str(positive), "--json"]) == EXIT_OK
    payload = json.loads(capsys.readouterr().out)
    assert payload["exit_code"] == EXIT_OK
    assert payload["status"] == "computed"
    assert payload["staged"] == ".staging/EX-lizhigan-nw-001.book.json"

    fail_case = _under(tmp_path, tmp_path / "fail-cli.case.json")
    assert cli.main(["case", "init", "--from", str(ROOT / FAIL_CARD_REL),
                     "--out", str(fail_case)]) == EXIT_OK
    capsys.readouterr()
    assert cli.main(["book", "build", "--case", str(fail_case),
                     "--out", str(tmp_path / "fail-out"),
                     "--json"]) == EXIT_BLOCKED
    fail_payload = json.loads(capsys.readouterr().out)
    assert fail_payload["exit_code"] == EXIT_BLOCKED
    assert fail_payload["status"] == "failed"
    assert fail_payload["summary"]["rejected"] == 1


def test_book_build_sample_bytes_hash_is_stable(tmp_path):
    """R2.1b 不改 build：同一 case/basis 的暂存书字节哈希保持不变。"""
    result = _build(tmp_path, name="out-r21b-hash")
    digest = hashlib.sha256(result.staged_path.read_bytes()).hexdigest()
    assert digest == (
        "e8ef03efb9062f0f8d8758348a18cc8a913191b19d4ea07ec954b6bdc673bcf4")


def test_single_organ_check_semantics_unchanged(capsys):
    """R2.1b 新增 book verify 不得改变既有单器官 check 的 rc/输出。"""
    assert cli.main([
        "check", "formwork-scaffold",
        "--input", str(ROOT / "samples/formwork-scaffold/calc-example.json"),
        "--basis", str(ROOT / "samples/formwork-scaffold/basis.json"),
    ]) == EXIT_OK
    assert "合计 1 条，阻断 0 条" in capsys.readouterr().out
    assert cli.main([
        "check", "formwork-scaffold",
        "--input", str(ROOT / "samples/formwork-scaffold/calc-fail-example.json"),
        "--basis", str(ROOT / "samples/formwork-scaffold/basis.json"),
    ]) == EXIT_BLOCKED
    assert "合计 1 条，阻断 1 条" in capsys.readouterr().out