"""R2.2a · member-strengthening（CFRP CF-001-P）计算册垂直切片。

锁定本切片：case init（SI-mm-kN / CF-1+CF-2 / C1）→ book build（4 行，
numeric=0 的诚实口径）→ book verify（独立重算 + 四门 + 发布）。

负控 A–G 各至少一条：单位错、错版、缺条款、篡改中间量、跨模块混算、
M-1 三哈希回归、确定性。测试只读写仓库根（只读）与 pytest tmp_path。
"""

from __future__ import annotations

import copy
import hashlib
import io
import json
import contextlib
from pathlib import Path

import jsonschema
import pytest

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "src"
CASE_SCHEMA = ROOT / "docs" / "schemas" / "calculation-case.schema.json"
BOOK_SCHEMA = ROOT / "docs" / "schemas" / "calculation-book.schema.json"
VERIFY_SCHEMA = ROOT / "docs" / "schemas" / "book-verify.schema.json"
SOURCE_CARD = ROOT / "samples" / "member-strengthening" / "cfrp-case-cf-001-p.json"
SOURCE_BASIS = ROOT / "samples" / "member-strengthening" / "basis.json"
M1_CASE = ROOT / "samples" / "r2-book" / "EX-lizhigan-nw-001.case.json"
M1_BOOK = ROOT / "samples" / "r2-book" / "EX-lizhigan-nw-001.book.json"
M1_BASIS = ROOT / "samples" / "formwork-scaffold" / "basis.json"
MEMBER_DATA = ROOT / "src" / "speccalc" / "data" / "member-strengthening.json"
CASE_ID = "CF-001-P"

M1_BOOK_HASH = ("sha256:0466cc24f8656d9edb657aac7d8f143348683b506fbc222d43d0e175ee6e12f3")
M1_CASE_HASH = ("sha256:fcad30cbda3884e8d0302386331d9fd4eea9ed939f3802b0bfce645a437740f1")
M1_CHECK_SHA = ("9bc5e318d7954d983e93c85f064a4a280b56c49e3d22fa04c88a89f5ab58567c")
M1_CHECK_LF_SHA = ("c323885a17781336bd13238ec9610ebe9b6781641b08742acc924ad6a9fc8307")
MEMBER_CHECK_SHA = ("e77d1d52747f05a4ef925dec129547a9d697c0f6b8debeec9850612b63477714")
MEMBER_CHECK_LF_SHA = ("c4b351cb8fb891d82b03655cf098555bd8b348dd3df45ce9415492199b26d646")

FLEXURE_KEY = "CF-1.cfrp_flexure@GB 50367-2013:10.2.3"
XI_KEY = "CF-1.cfrp_xi_limit@GB 50367-2013:10.2.2"
CAPACITY_KEY = "CF-1.cfrp_capacity_increase@GB 50367-2013:10.2.10"
SECONDARY_KEY = "CF-2.cfrp_secondary_strain@GB 50367-2013:10.2.8"

import sys  # noqa: E402

if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from speccalc import cli  # noqa: E402
from speccalc.core import book as book_core  # noqa: E402
from speccalc.core import book_verify  # noqa: E402
from speccalc.core.ledger import (  # noqa: E402
    EXIT_BLOCKED,
    EXIT_CONTRACT,
    EXIT_INPUT,
    EXIT_OK,
)
from speccalc.engines import registry as organ_registry  # noqa: E402
from speccalc.io import book as book_io  # noqa: E402
from speccalc.io import verify as verify_io  # noqa: E402


# ---------------------------------------------------------------------------
# helpers
# ---------------------------------------------------------------------------
def _read(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def _write(path, payload):
    Path(path).write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n",
                          encoding="utf-8")
    return Path(path)


def _init_case(tmp_path, name="CF-001-P.case.json", source=SOURCE_CARD,
               module="member-strengthening"):
    out = tmp_path / name
    code = cli.main(["case", "init", "--from", str(source),
                     "--module", module, "--out", str(out)])
    return code, out


def _build(case_path, out_dir, basis=None):
    return book_io.build_book(
        str(case_path), str(out_dir),
        str(basis) if basis is not None else None)


def _verify(out_dir, case_path, book_path=None):
    return verify_io.verify_book(
        str(case_path), str(out_dir),
        str(book_path) if book_path is not None else None)


def _staged(out_dir, case_id=CASE_ID):
    return Path(out_dir) / ".staging" / ("%s.book.json" % case_id)


def _line(book, item_id):
    for line in book["lines"]:
        if line["item_id"] == item_id:
            return line
    raise AssertionError("missing line %s" % item_id)


def _intermediate(line, intermediate_id):
    for item in line["intermediates"]:
        if item["id"] == intermediate_id:
            return item
    raise AssertionError("missing intermediate %s" % intermediate_id)


def _walk(node):
    if isinstance(node, dict):
        yield node
        for value in node.values():
            yield from _walk(value)
    elif isinstance(node, list):
        for item in node:
            yield from _walk(item)


def _reseal(book):
    book["integrity"]["line_hashes"] = [
        {"line_key": line["line_key"], "sha256": book_core.line_hash(line)}
        for line in book["lines"]
    ]
    book["integrity"]["book_hash"] = book_core.book_hash(book)
    return book


def _files(out_dir):
    out = Path(out_dir)
    return sorted(path.relative_to(out).as_posix()
                  for path in out.rglob("*") if path.is_file())


def _no_final(out_dir, case_id=CASE_ID):
    out = Path(out_dir)
    assert not (out / ("%s.book.json" % case_id)).exists()
    assert not (out / ("%s.book.md" % case_id)).exists()


def _stdout(argv):
    buffer = io.StringIO()
    with contextlib.redirect_stdout(buffer):
        code = cli.main(argv)
    return code, buffer.getvalue()


# ---------------------------------------------------------------------------
# 正例：case init
# ---------------------------------------------------------------------------
def test_case_init_member_schema_and_aliases(tmp_path):
    code, path = _init_case(tmp_path)
    assert code == EXIT_OK
    case = _read(path)
    jsonschema.validate(case, _read(CASE_SCHEMA))
    assert case["case_id"] == CASE_ID
    assert case["discipline"] == "member-strengthening"
    assert case["module"] == {"slug": "member-strengthening", "version": "0.1.0"}
    assert case["provenance"]["synthetic"] is True
    assert "仅作 R2.2 契约示例" in case["provenance"]["notice"]
    assert case["standard_versions"][0]["code"] == "GB 50367-2013"
    assert case["standard_versions"][0]["version"] == "2013"
    ids = [param["id"] for param in case["params"]]
    assert ids == ["b_width", "h_depth", "fc_design", "as_rebar",
                   "fy_rebar", "afe_cfrp", "ecf_cfrp", "m0_preload",
                   "m_design", "ff_cfrp", "ef_cfrp", "as_cover", "xi_b",
                   "es_rebar"]
    assert all(len(param_id) >= 2 for param_id in ids)
    assert not any(param_id in ("b", "h", "M", "As") for param_id in ids)
    assert [section["section_id"] for section in case["sections"]] == [
        "CF-1", "CF-2"]
    assert [section["kind"] for section in case["sections"]] == [
        "check", "narrative"]
    assert case["scenarios"] == [{
        "scenario_id": "C1",
        "label": "一次受力（M0=0）正向工况",
        "active": True,
    }]
    assert "m→mm" in case["params"][0]["source"]["ref"]
    assert case["params"][0]["source"]["ref"].startswith(
        "cfrp-case-cf-001-p.json#calc.params.b")


def test_case_init_member_rejects_non_calc_mode(tmp_path):
    payload = _read(SOURCE_CARD)
    payload["mode"] = "scheme"
    source = _write(tmp_path / "scheme.json", payload)
    code, out = _init_case(tmp_path, name="bad.case.json", source=source)
    assert code == EXIT_INPUT
    assert not out.exists()


# ---------------------------------------------------------------------------
# 正例：book build
# ---------------------------------------------------------------------------
def test_book_build_member_structure_and_summary(tmp_path):
    code, case_path = _init_case(tmp_path)
    assert code == EXIT_OK
    out = tmp_path / "out"
    result = _build(case_path, out)
    assert result.exit_code == EXIT_OK
    assert result.staged_path == out / ".staging" / "CF-001-P.book.json"
    book = _read(result.staged_path)
    jsonschema.validate(book, _read(BOOK_SCHEMA))
    assert book["status"] == "computed"
    assert book["summary"] == {
        "lines_total": 4, "numeric": 0, "check": 3, "narrative": 1,
        "ok": 4, "rejected": 0, "blocked": 0,
    }
    assert [line["line_key"] for line in book["lines"]] == [
        FLEXURE_KEY, XI_KEY, CAPACITY_KEY, SECONDARY_KEY]
    assert [line["item_id"] for line in book["lines"]] == [
        "cfrp_flexure", "cfrp_xi_limit", "cfrp_capacity_increase",
        "cfrp_secondary_strain"]
    assert [section["line_keys"] for section in book["sections"]] == [
        [FLEXURE_KEY, XI_KEY, CAPACITY_KEY],
        [SECONDARY_KEY],
    ]
    assert book["scenarios"] == [{
        "scenario_id": "C1",
        "label": "一次受力（M0=0）正向工况",
        "active": True,
        "governing": True,
        "controlling_line_key": XI_KEY,
        "max_ratio": 0.8763530801108214,
        "verdict": "ok",
    }]
    governing = {line["item_id"]: line["governing"]["is_governing"]
                 for line in book["lines"]}
    assert governing == {
        "cfrp_flexure": False,
        "cfrp_xi_limit": True,
        "cfrp_capacity_increase": False,
        "cfrp_secondary_strain": False,
    }
    assert all(line["governing"]["scenario_id"] == "C1"
               for line in book["lines"])
    assert not (out / "CF-001-P.book.json").exists()
    assert _files(out) == [".staging/CF-001-P.book.json"]


def test_book_build_member_values_and_chain(tmp_path):
    _, case_path = _init_case(tmp_path)
    book = _read(_build(case_path, tmp_path / "out").staged_path)
    flexure = _line(book, "cfrp_flexure")
    assert flexure["result"]["value"] == 244.02356775216916
    assert flexure["result"]["unit"] == "kN.m"
    assert flexure["result"]["dimension"] == "moment"
    assert flexure["limit"]["value"] == 180.0
    assert flexure["limit"]["comparator"] == ">="
    assert flexure["ratio"] == 0.7376336706248323
    assert _intermediate(flexure, "x")["value"] == 179.42409144534952
    assert _intermediate(flexure, "psi_f")["value"] == 0.4056871584895591
    assert _intermediate(flexure, "h0")["value"] == 465.0
    assert _intermediate(flexure, "a_fc_b")["value"] == 3575.0
    assert _intermediate(flexure, "t_net")["value"] == 547200.0
    assert _intermediate(flexure, "k_coupling")["value"] == 23230000.0
    assert _intermediate(flexure, "b_coef")["value"] == 470541.0
    assert _intermediate(flexure, "c_coef")["value"] == 30663600.0
    assert _intermediate(flexure, "disc")["value"] == 51632.71066015943
    assert _intermediate(flexure, "x_uncapped")["value"] == 179.42409144534952
    assert _intermediate(flexure, "psi_raw")["value"] == 0.4056871584895591
    assert _intermediate(flexure, "mu")["value"] == 244023567.75216916

    xi = _line(book, "cfrp_xi_limit")
    assert xi["result"]["value"] == 179.42409144534952
    assert xi["limit"]["value"] == 204.73950000000002
    assert xi["limit"]["comparator"] == "<="
    assert xi["ratio"] == 0.8763530801108214
    # IR 自含 x 链：不引用上游行，只引用本行中间量。
    assert not any(node.get("kind") == "line"
                   for node in _walk(xi["formula"]["ir"]))

    capacity = _line(book, "cfrp_capacity_increase")
    assert capacity["result"]["value"] == 0.14796815274905795
    assert capacity["limit"]["value"] == 0.4
    assert capacity["ratio"] == 0.36992038187264487
    assert FLEXURE_KEY in capacity["depends_on"]
    line_nodes = [node for node in _walk(capacity["formula"]["ir"])
                  if node.get("kind") == "line"]
    assert [node["line_key"] for node in line_nodes] == [FLEXURE_KEY]


def test_book_build_narrative_line_has_no_numbers(tmp_path):
    _, case_path = _init_case(tmp_path)
    book = _read(_build(case_path, tmp_path / "out").staged_path)
    line = _line(book, "cfrp_secondary_strain")
    assert line["kind"] == "narrative"
    for field in ("result", "limit", "ratio"):
        assert field not in line
    assert "εf0 = αf·M0k/(Es·As·h0)" in line["formula"]["readable"]
    assert "activated=false" in line["formula"]["readable"]
    assert line["warnings"] == [
        "activated=false：M0k=0，αf=0，εf0=0（二次受力未激活）"]
    assert {item["param_id"] for item in line["inputs"]} == {
        "m0_preload", "es_rebar", "as_rebar", "h_depth"}


def test_book_build_review_metadata_comes_from_organ_data(tmp_path):
    _, case_path = _init_case(tmp_path)
    book = _read(_build(case_path, tmp_path / "out").staged_path)
    assert book["standard_versions"] == [{
        "code": "GB 50367-2013",
        "version": "2013",
        "clause_count": 6,
        "verified_clause_count": 6,
    }]
    data = _read(MEMBER_DATA)
    for line in book["lines"]:
        basis = line["basis"]
        assert basis["review_status"] == "verified"
        assert "checked_date=2026-10-05" in basis["review_ref"]
        assert basis["reviewed_on"] == "2026-10-05"
        key = next(key for key, entry in data["clauses"].items()
                   if entry["code"] == basis["code"]
                   and entry["clause"] == basis["clause"])
        entry = data["clauses"][key]
        assert entry["review_status"] == "verified"
        assert entry["review_source"]["checked_date"] == "2026-10-05"
        assert entry["review_source"]["status"] == "已核对"
        assert "建标库" in entry["review_source"]["channel"]


def test_default_basis_covers_book_without_explicit_basis(tmp_path):
    _, case_path = _init_case(tmp_path)
    result = _build(case_path, tmp_path / "out")
    assert result.exit_code == EXIT_OK
    assert result.staged_path.exists()
    organ = __import__("importlib").import_module(
        "speccalc.engines.member_strengthening")
    basis = organ.default_basis()
    for clause in ("10.2.1", "10.2.2", "10.2.3", "10.2.4", "10.2.8",
                   "10.2.10"):
        assert basis.clause("GB 50367-2013", clause) is not None


# ---------------------------------------------------------------------------
# 正例：book verify / 确定性与发布
# ---------------------------------------------------------------------------
def test_book_verify_member_publishes_and_gates(tmp_path):
    _, case_path = _init_case(tmp_path)
    out = tmp_path / "out"
    assert _build(case_path, out).exit_code == EXIT_OK
    result = _verify(out, case_path)
    assert result.exit_code == EXIT_OK
    assert result.verify["verdict"] == "passed"
    assert result.verify["integrity"]["status"] == "match"
    assert result.verify["recompute"]["status"] == "match"
    for gate in ("clauses", "units", "coverage", "scenarios"):
        assert result.verify[gate]["status"] == "pass", gate
    assert result.verify["reasons"] == []
    assert result.verify["recompute"]["lines_checked"] == 3
    final = _read(out / "CF-001-P.book.json")
    assert final["status"] == "verified"
    jsonschema.validate(final, _read(BOOK_SCHEMA))
    jsonschema.validate(result.verify, _read(VERIFY_SCHEMA))
    assert (out / "CF-001-P.book.md").exists()
    assert (out / ".staging" / "CF-001-P.book.json").exists()


def test_book_verify_member_is_byte_deterministic(tmp_path):
    _, case_path = _init_case(tmp_path)
    first_out, second_out = tmp_path / "a", tmp_path / "b"
    first_build = _build(case_path, first_out)
    second_build = _build(case_path, second_out)
    assert first_build.staged_path.read_bytes() == second_build.staged_path.read_bytes()
    first = _verify(first_out, case_path)
    second = _verify(second_out, case_path)
    assert first.exit_code == second.exit_code == EXIT_OK
    assert first.verify["verify_id"] == second.verify["verify_id"]
    for name in ("CF-001-P.book.json", "CF-001-P.verify.json",
                 "CF-001-P.book.md"):
        assert (first_out / name).read_bytes() == (second_out / name).read_bytes()
    md = (first_out / "CF-001-P.book.md").read_text(encoding="utf-8")
    verify_text = (first_out / "CF-001-P.verify.json").read_text(
        encoding="utf-8")
    assert str(ROOT) not in md and str(ROOT) not in verify_text
    assert "D:\\" not in md and "D:\\" not in verify_text


def test_check_item_ids_remain_original_dotted_form(capsys):
    assert cli.main([
        "check", "member-strengthening", "--input", str(SOURCE_CARD),
        "--basis", str(SOURCE_BASIS), "--json",
    ]) == EXIT_OK
    payload = json.loads(capsys.readouterr().out)
    ids = [record["id"] for record in payload["records"]]
    assert ids == [
        "cfrp.capacity-increase@GB 50367-2013:10.2.10",
        "cfrp.flexure@GB 50367-2013:10.2.3",
        "cfrp.secondary-strain@GB 50367-2013:10.2.8",
        "cfrp.xi-limit@GB 50367-2013:10.2.2",
    ]
    assert not any("cfrp_flexure" in item for item in ids)


def test_pending_jgj145_clause_stays_out_of_clauses():
    data = _read(MEMBER_DATA)
    assert "JGJ145-2013-6.3" in data["clause_inventory"]["pending"]
    for entry in data["clauses"].values():
        if entry["code"] == "JGJ 145-2013":
            assert entry["clause"] != "6.3"
        if entry.get("review_status") == "verified":
            assert entry["status"] == "已核对"


def test_sample_artifacts_are_self_consistent_and_reproducible(tmp_path):
    sample_dir = ROOT / "samples" / "r2-member-strengthening"
    sample_case = sample_dir / "CF-001-P.case.json"
    sample_book = _read(sample_dir / "CF-001-P.book.json")
    sample_verify = _read(sample_dir / "CF-001-P.verify.json")
    jsonschema.validate(sample_book, _read(BOOK_SCHEMA))
    jsonschema.validate(sample_verify, _read(VERIFY_SCHEMA))
    assert sample_book["status"] == "verified"
    assert sample_verify["verdict"] == "passed"
    assert sample_book["integrity"]["book_hash"] == (
        sample_verify["book_ref"]["book_hash"])

    out = tmp_path / "out"
    assert _build(sample_case, out).exit_code == EXIT_OK
    assert _verify(out, sample_case).exit_code == EXIT_OK
    for name in ("CF-001-P.book.json", "CF-001-P.verify.json",
                 "CF-001-P.book.md"):
        assert (out / name).read_bytes() == (sample_dir / name).read_bytes()


# ---------------------------------------------------------------------------
# F · M-1 三哈希回归
# ---------------------------------------------------------------------------
def test_m1_three_hashes_locked(tmp_path):
    assert cli.main([
        "book", "build", "--case", str(M1_CASE),
        "--basis", str(M1_BASIS), "--out", str(tmp_path / "m1"),
    ]) == EXIT_OK
    built = _read(tmp_path / "m1" / ".staging" / "EX-lizhigan-nw-001.book.json")
    assert built["integrity"]["book_hash"] == M1_BOOK_HASH
    case = _read(M1_CASE)
    assert book_core.case_content_hash(case) == M1_CASE_HASH
    sample = _read(M1_BOOK)
    assert sample["integrity"]["book_hash"] == M1_BOOK_HASH
    assert sample["case_ref"]["case_content_hash"] == M1_CASE_HASH

    code, text = _stdout([
        "check", "formwork-scaffold",
        "--input", str(ROOT / "samples/formwork-scaffold/calc-example.json"),
        "--basis", str(ROOT / "samples/formwork-scaffold/basis.json"),
        "--json",
    ])
    assert code == EXIT_OK
    assert hashlib.sha256(text.encode("utf-8")).hexdigest() == M1_CHECK_LF_SHA
    assert hashlib.sha256(
        text.replace("\n", "\r\n").encode("utf-8")).hexdigest() == M1_CHECK_SHA

    code, text = _stdout([
        "check", "member-strengthening", "--input", str(SOURCE_CARD),
        "--basis", str(SOURCE_BASIS), "--json",
    ])
    assert code == EXIT_OK
    assert hashlib.sha256(
        text.encode("utf-8")).hexdigest() == MEMBER_CHECK_LF_SHA
    assert hashlib.sha256(
        text.replace("\n", "\r\n").encode("utf-8")).hexdigest() == MEMBER_CHECK_SHA


# ---------------------------------------------------------------------------
# A · 单位错
# ---------------------------------------------------------------------------
def test_a_wrong_unit_case_is_rc2_without_book(tmp_path):
    _, case_path = _init_case(tmp_path)
    case = _read(case_path)
    for param in case["params"]:
        if param["id"] == "m_design":
            param["unit"] = "N.mm"  # dimension=moment，但契约单位是 kN.m
        if param["id"] == "b_width":
            param["unit"] = "m"     # dimension=length，但契约单位是 mm
    bad = _write(tmp_path / "bad-unit.case.json", case)
    out = tmp_path / "bad-unit-out"
    assert cli.main(["book", "build", "--case", str(bad),
                     "--out", str(out)]) == EXIT_INPUT
    assert not out.exists()


def test_a_convert_factor_tamper_fails_verify(tmp_path):
    _, case_path = _init_case(tmp_path)
    out = tmp_path / "out"
    assert _build(case_path, out).exit_code == EXIT_OK
    book = _read(_staged(out))
    flexure = _line(book, "cfrp_flexure")
    mutated = False
    for node in _walk(flexure["formula"]["ir"]):
        if node.get("kind") == "convert" and node.get("to_unit") == "kN.m":
            node["factor"] = 1e-3
            mutated = True
    assert mutated
    _write(_staged(out), _reseal(book))
    result = _verify(out, case_path)
    assert result.exit_code == EXIT_BLOCKED
    assert result.verify["verdict"] == "failed"
    assert result.verify["units"]["status"] == "fail"
    assert any("convert.factor" in reason["message"]
               for reason in result.verify["reasons"])
    _no_final(out)


# ---------------------------------------------------------------------------
# B · 错版
# ---------------------------------------------------------------------------
def test_b_standard_version_2006_is_rc3_without_staging(tmp_path):
    _, case_path = _init_case(tmp_path)
    case = _read(case_path)
    case["standard_versions"][0]["version"] = "2006"
    bad = _write(tmp_path / "v2006.case.json", case)
    out = tmp_path / "v2006-out"
    assert cli.main(["book", "build", "--case", str(bad),
                     "--out", str(out)]) == EXIT_CONTRACT
    assert not out.exists()


def test_b_module_version_mismatch_is_rc3(tmp_path):
    _, case_path = _init_case(tmp_path)
    case = _read(case_path)
    case["module"]["version"] = "0.0.9"
    bad = _write(tmp_path / "v009.case.json", case)
    out = tmp_path / "v009-out"
    assert cli.main(["book", "build", "--case", str(bad),
                     "--out", str(out)]) == EXIT_CONTRACT
    assert not out.exists()


# ---------------------------------------------------------------------------
# C · 缺条款
# ---------------------------------------------------------------------------
def test_c_missing_basis_clause_build_is_rc3(tmp_path):
    _, case_path = _init_case(tmp_path)
    basis = _read(SOURCE_BASIS)
    basis["clauses"] = [clause for clause in basis["clauses"]
                        if not (clause["code"] == "GB 50367-2013"
                                and clause["clause"] == "10.2.3")]
    basis_path = _write(tmp_path / "basis-missing.json", basis)
    out = tmp_path / "missing-out"
    assert cli.main(["book", "build", "--case", str(case_path),
                     "--basis", str(basis_path),
                     "--out", str(out)]) == EXIT_CONTRACT
    assert not out.exists()


def test_c_missing_clause_in_book_verify_clause_missing(tmp_path):
    _, case_path = _init_case(tmp_path)
    out = tmp_path / "out"
    assert _build(case_path, out).exit_code == EXIT_OK
    book = _read(_staged(out))
    _line(book, "cfrp_flexure")["clause_refs"] = [
        "GB50367-2013-10.2.99"]
    _write(_staged(out), _reseal(book))
    result = _verify(out, case_path)
    assert result.exit_code == EXIT_BLOCKED
    assert result.verify["clauses"]["status"] == "fail"
    codes = [reason["code"] for reason in result.verify["reasons"]]
    assert "clause_missing" in codes
    _no_final(out)


# ---------------------------------------------------------------------------
# D · 篡改中间量
# ---------------------------------------------------------------------------
def test_d_intermediate_tamper_resealed_is_recompute_mismatch(tmp_path):
    _, case_path = _init_case(tmp_path)
    out = tmp_path / "out"
    assert _build(case_path, out).exit_code == EXIT_OK
    book = _read(_staged(out))
    _intermediate(_line(book, "cfrp_flexure"), "x")["value"] += 0.01
    _write(_staged(out), _reseal(book))
    result = _verify(out, case_path)
    assert result.exit_code == EXIT_BLOCKED
    assert result.verify["integrity"]["status"] == "match"
    assert result.verify["recompute"]["status"] == "mismatch"
    first = next(reason for reason in result.verify["reasons"]
                 if reason["code"] == "recompute_mismatch")
    assert "intermediates.x.value" in first["message"]
    _no_final(out)


def test_d_intermediate_tamper_without_reseal_is_integrity_mismatch(tmp_path):
    _, case_path = _init_case(tmp_path)
    out = tmp_path / "out"
    assert _build(case_path, out).exit_code == EXIT_OK
    book = _read(_staged(out))
    _intermediate(_line(book, "cfrp_flexure"), "x")["value"] += 0.01
    _write(_staged(out), book)
    result = _verify(out, case_path)
    assert result.exit_code == EXIT_BLOCKED
    assert result.verify["integrity"]["status"] == "mismatch"
    _no_final(out)


# ---------------------------------------------------------------------------
# E · 跨模块混算
# ---------------------------------------------------------------------------
def test_e_cross_discipline_case_is_rc2(tmp_path):
    _, case_path = _init_case(tmp_path)
    case = _read(case_path)
    case["discipline"] = "formwork-scaffold"
    case["module"]["slug"] = "formwork-scaffold"
    bad = _write(tmp_path / "cross.case.json", case)
    out = tmp_path / "cross-out"
    assert cli.main(["book", "build", "--case", str(bad),
                     "--out", str(out)]) == EXIT_INPUT
    assert not out.exists()


def test_e_book_module_mismatch_is_rc3(tmp_path):
    _, case_path = _init_case(tmp_path)
    out = tmp_path / "member-out"
    assert _build(case_path, out).exit_code == EXIT_OK
    verify_out = tmp_path / "verify-out"
    assert cli.main([
        "book", "verify", "--case", str(M1_CASE),
        "--book", str(_staged(out)), "--out", str(verify_out),
    ]) == EXIT_CONTRACT
    assert not (verify_out / "EX-lizhigan-nw-001.book.json").exists()


def test_e_same_out_two_disciplines_no_cross_lines(tmp_path):
    _, member_case = _init_case(tmp_path)
    out = tmp_path / "shared-out"
    assert _build(member_case, out).exit_code == EXIT_OK
    assert _build(M1_CASE, out, basis=M1_BASIS).exit_code == EXIT_OK
    assert _verify(out, member_case).exit_code == EXIT_OK
    assert _verify(out, M1_CASE).exit_code == EXIT_OK
    member_book = _read(out / "CF-001-P.book.json")
    m1_book = _read(out / "EX-lizhigan-nw-001.book.json")
    assert member_book["module"]["slug"] == "member-strengthening"
    assert m1_book["module"]["slug"] == "formwork-scaffold"
    assert all(line["line_key"].startswith(("CF-1.", "CF-2."))
               for line in member_book["lines"])
    assert all(line["line_key"].startswith("M-1.")
               for line in m1_book["lines"])
    assert set(line["line_key"] for line in member_book["lines"]).isdisjoint(
        set(line["line_key"] for line in m1_book["lines"]))