"""R2.2b · 双工况（CF-001-P-2S）+ 只读 ``book impact``。

锁定本切片：
- ``case init`` 支持 ``calc.scenarios``（缺省仍是 R2.2a 单工况 C1，字节不变）；
- ``book build`` 逐工况套 ``overrides``、逐工况章节、同工况 ``line`` 引用；
- ``book verify`` 按行所属工况套 override 后独立重算；
- ``book impact`` 只读，按 IR 实际求值子树报受影响行。

负控 A–G 各至少一条：override 滥用、工况未算、跨工况引用、控制行篡改、
impact 只读与精度、R2.2a/M-1 哈希回归、确定性。
测试只读仓库根与写 pytest tmp_path。
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import sys
from pathlib import Path

import jsonschema
import pytest

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "src"
CASE_SCHEMA = ROOT / "docs" / "schemas" / "calculation-case.schema.json"
BOOK_SCHEMA = ROOT / "docs" / "schemas" / "calculation-book.schema.json"
VERIFY_SCHEMA = ROOT / "docs" / "schemas" / "book-verify.schema.json"

CARD_2S = ROOT / "samples" / "member-strengthening" / "cfrp-case-cf-001-p-2s.json"
CARD_1S = ROOT / "samples" / "member-strengthening" / "cfrp-case-cf-001-p.json"
OUT_2S = ROOT / "samples" / "r2-member-strengthening-2s"
OUT_1S = ROOT / "samples" / "r2-member-strengthening"
OUT_M1 = ROOT / "samples" / "r2-book"

CASE_ID = "CF-001-P-2S"
FLEXURE_1 = "C1-CF1.cfrp_flexure@GB 50367-2013:10.2.3"
XI_1 = "C1-CF1.cfrp_xi_limit@GB 50367-2013:10.2.2"
CAP_1 = "C1-CF1.cfrp_capacity_increase@GB 50367-2013:10.2.10"
SEC_1 = "C1-CF2.cfrp_secondary_strain@GB 50367-2013:10.2.8"
FLEXURE_2 = "C2-CF1.cfrp_flexure@GB 50367-2013:10.2.3"
XI_2 = "C2-CF1.cfrp_xi_limit@GB 50367-2013:10.2.2"
CAP_2 = "C2-CF1.cfrp_capacity_increase@GB 50367-2013:10.2.10"
SEC_2 = "C2-CF2.cfrp_secondary_strain@GB 50367-2013:10.2.8"

if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from speccalc import cli  # noqa: E402
from speccalc.core import book as book_core  # noqa: E402
from speccalc.core import book_verify  # noqa: E402
from speccalc.engines import registry as organ_registry  # noqa: E402
from speccalc.io import book as book_io  # noqa: E402
from speccalc.io import impact  # noqa: E402
from speccalc.io import verify as verify_io  # noqa: E402
from speccalc.core.ledger import (  # noqa: E402
    EXIT_BLOCKED,
    EXIT_CONTRACT,
    EXIT_INPUT,
    EXIT_OK,
)


# ---------------------------------------------------------------------------
# helpers
# ---------------------------------------------------------------------------
def _read(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def _write(path, payload):
    Path(path).write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n",
                          encoding="utf-8")
    return Path(path)


def _sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def _reseal(book):
    book["integrity"]["line_hashes"] = [
        {"line_key": line["line_key"], "sha256": book_core.line_hash(line)}
        for line in book["lines"]
    ]
    book["integrity"]["book_hash"] = book_core.book_hash(book)
    return book


def _count_lines(lines):
    counts = {"lines_total": len(lines), "numeric": 0, "check": 0,
              "narrative": 0, "ok": 0, "rejected": 0, "blocked": 0}
    for line in lines:
        counts[line["kind"]] += 1
        counts[line["verdict"]] += 1
    return counts


def _build(case, out_dir):
    return book_io.build_book(str(case), str(out_dir))


def _verify_case_book(tmp_path, case, book):
    case_path = _write(tmp_path / "case.json", case)
    book_path = _write(tmp_path / "book.json", book)
    out = tmp_path / "out"
    out.mkdir(parents=True, exist_ok=True)
    return verify_io.verify_book(str(case_path), str(out), str(book_path))


def _init(card_path, out_path):
    return cli.main(["case", "init", "--from", str(card_path),
                     "--module", "member-strengthening",
                     "--out", str(out_path)])


def _line(book, line_key):
    for line in book["lines"]:
        if line["line_key"] == line_key:
            return line
    raise AssertionError("missing line %s" % line_key)


def _line_nodes(node, output):
    if isinstance(node, dict):
        if node.get("kind") == "line":
            output.add(node.get("line_key"))
        for value in node.values():
            _line_nodes(value, output)
    elif isinstance(node, list):
        for item in node:
            _line_nodes(item, output)
    return output


def _snapshot(root):
    root = Path(root)
    return {path.relative_to(root).as_posix(): _sha(path)
            for path in root.rglob("*") if path.is_file()}


def _stdout(argv):
    buffer = io.StringIO()
    with contextlib.redirect_stdout(buffer):
        code = cli.main(argv)
    return code, buffer.getvalue()


# ---------------------------------------------------------------------------
# A. override 滥用
# ---------------------------------------------------------------------------
def _abuse(card, tmp_path, overrides):
    payload = _read(card)
    payload["calc"]["scenarios"][1]["overrides"] = overrides
    source = _write(tmp_path / "card.json", payload)
    out = tmp_path / "out.case.json"
    assert _init(source, out) == EXIT_INPUT
    assert not out.exists()


def test_override_unknown_param_rejected(tmp_path):
    _abuse(CARD_2S, tmp_path, {"nope_cfrp": 1.0})


def test_override_string_value_rejected(tmp_path):
    _abuse(CARD_2S, tmp_path, {"m_design": "240"})


def test_override_nan_rejected(tmp_path):
    _abuse(CARD_2S, tmp_path, {"m_design": float("nan")})


def test_override_inf_rejected(tmp_path):
    _abuse(CARD_2S, tmp_path, {"m_design": float("inf")})


def test_override_out_of_range_rejected_at_build(tmp_path):
    payload = _read(CARD_2S)
    payload["calc"]["scenarios"][1]["overrides"] = {"m_design": -5.0}
    source = _write(tmp_path / "card.json", payload)
    case_path = tmp_path / "bad.case.json"
    assert _init(source, case_path) == EXIT_OK
    out = tmp_path / "out"
    with pytest.raises(ValueError):
        book_io.build_book(str(case_path), str(out))
    assert not (out / ".staging").exists()


# ---------------------------------------------------------------------------
# 正例：case init / build / verify
# ---------------------------------------------------------------------------
def test_case_init_two_scenarios(tmp_path):
    out = tmp_path / "CF-001-P-2S.case.json"
    assert _init(CARD_2S, out) == EXIT_OK
    case = _read(out)
    jsonschema.validate(case, _read(CASE_SCHEMA))
    assert case["case_id"] == CASE_ID
    assert [section["section_id"] for section in case["sections"]] == [
        "C1-CF1", "C1-CF2", "C2-CF1", "C2-CF2"]
    assert [section["kind"] for section in case["sections"]] == [
        "check", "narrative", "check", "narrative"]
    assert case["scenarios"] == [
        {"scenario_id": "C1", "label": "一次受力基准（M=180）", "active": True},
        {"scenario_id": "C2", "label": "提高需求（M=240，override）",
         "active": True, "overrides": {"m_design": 240.0}},
    ]
    values = {param["id"]: param["value"] for param in case["params"]}
    assert values["m_design"] == 180.0
    assert values["h_depth"] == 500.0
    assert len(case["params"]) == 14


def test_single_scenario_case_init_byte_identical(tmp_path, monkeypatch):
    # R2.2a 的发布 case 用仓库相对路径生成；保持同一调用口径再逐字节比较。
    monkeypatch.chdir(ROOT)
    out = tmp_path / "CF-001-P.case.json"
    assert _init(Path("samples/member-strengthening/cfrp-case-cf-001-p.json"),
                 out) == EXIT_OK
    assert out.read_bytes() == (OUT_1S / "CF-001-P.case.json").read_bytes()


def test_two_scenario_build_numbers(tmp_path):
    case_path = _write(tmp_path / "CF-001-P-2S.case.json", _read(OUT_2S / ("%s.case.json" % CASE_ID)))
    result = _build(case_path, tmp_path)
    assert result.exit_code == EXIT_OK
    book = result.book
    jsonschema.validate(book, _read(BOOK_SCHEMA))
    assert book["summary"] == {
        "lines_total": 8, "numeric": 0, "check": 6, "narrative": 2,
        "ok": 8, "rejected": 0, "blocked": 0}
    assert [section["section_id"] for section in book["sections"]] == [
        "C1-CF1", "C1-CF2", "C2-CF1", "C2-CF2"]

    flexure = _line(book, FLEXURE_2)
    assert flexure["result"]["value"] == 244.02356775216916
    assert flexure["limit"]["value"] == 240.0
    assert flexure["limit"]["comparator"] == ">="
    assert flexure["ratio"] == 0.9835115608331098
    xi = _line(book, XI_2)
    assert xi["result"]["value"] == 179.42409144534952
    assert xi["limit"]["value"] == 204.73950000000002
    assert xi["limit"]["comparator"] == "<="
    assert xi["ratio"] == 0.8763530801108214
    capacity = _line(book, CAP_2)
    assert capacity["result"]["value"] == 0.14796815274905795
    assert capacity["limit"]["value"] == 0.4
    assert capacity["limit"]["comparator"] == "<="
    assert capacity["ratio"] == 0.36992038187264487
    assert "result" not in _line(book, SEC_2)

    rows = {row["scenario_id"]: row for row in book["scenarios"]}
    assert rows["C1"] == {
        "scenario_id": "C1", "label": "一次受力基准（M=180）", "active": True,
        "governing": False, "controlling_line_key": XI_1,
        "max_ratio": 0.8763530801108214, "verdict": "ok"}
    assert rows["C2"] == {
        "scenario_id": "C2", "label": "提高需求（M=240，override）",
        "active": True, "governing": True, "controlling_line_key": FLEXURE_2,
        "max_ratio": 0.9835115608331098, "verdict": "ok"}
    governing = {line["line_key"] for line in book["lines"]
                 if line["governing"]["is_governing"]}
    assert governing == {XI_1, FLEXURE_2}
    for line in book["lines"]:
        scenario_id = line["governing"]["scenario_id"]
        assert scenario_id == ("C1" if line["line_key"].startswith("C1-") else "C2")


def test_two_scenario_verify_publishes(tmp_path):
    case_path = _write(tmp_path / "CF-001-P-2S.case.json", _read(OUT_2S / ("%s.case.json" % CASE_ID)))
    out = tmp_path / "out"
    assert _build(case_path, out).exit_code == EXIT_OK
    result = verify_io.verify_book(str(case_path), str(out))
    assert result.exit_code == EXIT_OK
    verify = result.verify
    jsonschema.validate(verify, _read(VERIFY_SCHEMA))
    assert verify["verdict"] == "passed"
    assert verify["exit_code"] == 0
    assert verify["integrity"]["status"] == "match"
    assert verify["recompute"]["status"] == "match"
    assert len(verify["recompute"]["rows"]) == 6
    assert {name: verify[name]["status"] for name in (
        "clauses", "units", "coverage", "scenarios")} == {
        "clauses": "pass", "units": "pass",
        "coverage": "pass", "scenarios": "pass"}
    assert verify["scenarios"]["governing_expected"] == ["C2"]
    assert verify["scenarios"]["governing_observed"] == ["C2"]
    final = _read(out / ("%s.book.json" % CASE_ID))
    assert final["status"] == "verified"
    assert verify["verify_id"] == "verify:%s@sha256:%s" % (
        CASE_ID, final["integrity"]["book_hash"][7:19])


def test_capacity_line_refs_stay_in_scenario():
    book = _read(OUT_2S / ("%s.book.json" % CASE_ID))
    for line in book["lines"]:
        if line["item_id"] != "cfrp_capacity_increase":
            continue
        refs = set()
        _line_nodes(line["formula"]["ir"], refs)
        for intermediate in line["intermediates"]:
            _line_nodes(intermediate["expr"], refs)
        assert refs, line["line_key"]
        scenario_id = line["governing"]["scenario_id"]
        assert all(ref.startswith(scenario_id + "-CF1.") for ref in refs), refs


# ---------------------------------------------------------------------------
# B. 工况未算
# ---------------------------------------------------------------------------
def test_inactive_scenario_not_published(tmp_path):
    case = _read(OUT_2S / ("%s.case.json" % CASE_ID))
    case["scenarios"][1]["active"] = False
    book = _read(OUT_2S / ("%s.book.json" % CASE_ID))
    result = _verify_case_book(tmp_path, case, book)
    assert result.exit_code == EXIT_BLOCKED
    assert result.verify["verdict"] == "failed"
    assert result.verify["scenarios"]["status"] == "fail"
    codes = {reason["code"] for reason in result.verify["reasons"]}
    assert "governing_mismatch" in codes
    assert result.published["book"] is None
    assert not (tmp_path / "out" / ("%s.book.json" % CASE_ID)).exists()


def test_missing_scenario_rows_fail_scenarios_gate(tmp_path):
    case = _read(OUT_2S / ("%s.case.json" % CASE_ID))
    book = _read(OUT_2S / ("%s.book.json" % CASE_ID))
    book["lines"] = [line for line in book["lines"]
                     if line["governing"]["scenario_id"] != "C2"]
    book["sections"] = [section for section in book["sections"]
                        if not section["section_id"].startswith("C2-")]
    book["scenarios"] = [row for row in book["scenarios"]
                         if row["scenario_id"] != "C2"]
    book["summary"] = _count_lines(book["lines"])
    _reseal(book)
    result = _verify_case_book(tmp_path, case, book)
    assert result.exit_code == EXIT_BLOCKED
    assert result.verify["scenarios"]["status"] == "fail"
    codes = {reason["code"] for reason in result.verify["reasons"]}
    assert "scenario_not_computed" in codes
    assert result.published["book"] is None


# ---------------------------------------------------------------------------
# C. 跨工况引用
# ---------------------------------------------------------------------------
def test_cross_scenario_line_reference_rejected(tmp_path):
    case = _read(OUT_2S / ("%s.case.json" % CASE_ID))
    book = _read(OUT_2S / ("%s.book.json" % CASE_ID))
    capacity = _line(book, CAP_2)

    def rewrite(node):
        if isinstance(node, dict):
            if node.get("kind") == "line":
                node["line_key"] = FLEXURE_1
            for value in node.values():
                rewrite(value)
        elif isinstance(node, list):
            for item in node:
                rewrite(item)

    rewrite(capacity["formula"]["ir"])
    for intermediate in capacity["intermediates"]:
        rewrite(intermediate["expr"])
    _reseal(book)
    result = _verify_case_book(tmp_path, case, book)
    assert result.exit_code == EXIT_CONTRACT
    assert result.verify["verdict"] == "refused"
    assert any(reason["code"] == "contract_violation"
               and "跨工况" in reason["message"]
               for reason in result.verify["reasons"])
    assert result.published["book"] is None
    assert not (tmp_path / "out" / ("%s.book.json" % CASE_ID)).exists()


# ---------------------------------------------------------------------------
# D. 控制行/控制工况篡改
# ---------------------------------------------------------------------------
def _tamper_controlling(book):
    book["scenarios"][1]["controlling_line_key"] = CAP_2


def _tamper_max_ratio(book):
    book["scenarios"][1]["max_ratio"] = 0.5


def _tamper_is_governing(book):
    for line in book["lines"]:
        line["governing"]["is_governing"] = (line["line_key"] == XI_2)


def _tampered_rejected(tmp_path, mutate):
    case = _read(OUT_2S / ("%s.case.json" % CASE_ID))
    book = _read(OUT_2S / ("%s.book.json" % CASE_ID))
    mutate(book)
    _reseal(book)
    result = _verify_case_book(tmp_path, case, book)
    assert result.exit_code == EXIT_BLOCKED
    assert result.verify["verdict"] == "failed"
    assert result.verify["scenarios"]["status"] == "fail"
    assert result.verify["scenarios"]["mismatches"]
    assert result.published["book"] is None
    assert result.published["markdown"] is None


def test_tampered_controlling_line_key_rejected(tmp_path):
    _tampered_rejected(tmp_path, _tamper_controlling)


def test_tampered_max_ratio_rejected(tmp_path):
    _tampered_rejected(tmp_path, _tamper_max_ratio)


def test_tampered_is_governing_flags_rejected(tmp_path):
    _tampered_rejected(tmp_path, _tamper_is_governing)


# ---------------------------------------------------------------------------
# E. impact 只读与精度
# ---------------------------------------------------------------------------
EXPECTED_AFFECTED = {
    "m_design": [FLEXURE_1],
    "afe_cfrp": sorted([FLEXURE_1, XI_1, CAP_1, FLEXURE_2, XI_2, CAP_2]),
    "xi_b": [XI_1, XI_2],
    "h_depth": sorted([FLEXURE_1, XI_1, CAP_1, FLEXURE_2, XI_2, CAP_2]),
    "ecf_cfrp": [],
    "es_rebar": [],
}


def _assert_impact(param_id):
    report = impact.impact_report(
        str(OUT_2S / ("%s.case.json" % CASE_ID)),
        str(OUT_2S / ("%s.book.json" % CASE_ID)), param_id)
    assert report["param_id"] == param_id
    assert report["affected_line_keys"] == EXPECTED_AFFECTED[param_id]
    assert report["read_only"] is True
    assert "整册重建" in report["note"]
    return report


def test_impact_m_design():
    report = _assert_impact("m_design")
    assert report["skipped_overrides"] == [
        {"scenario_id": "C2", "param_id": "m_design"}]


def test_impact_afe_cfrp():
    _assert_impact("afe_cfrp")


def test_impact_xi_b():
    _assert_impact("xi_b")


def test_impact_h_depth():
    _assert_impact("h_depth")


def test_impact_ecf_cfrp():
    report = _assert_impact("ecf_cfrp")
    # flexure 的 depends_on 含 ecf_cfrp，但 IR 未求值它 → 不得计入 affected
    assert report["direct_line_keys"] == []
    assert report["via_upstream"] == []


def test_impact_es_rebar():
    report = _assert_impact("es_rebar")
    assert report["narrative_only"] == [SEC_1, SEC_2]
    assert report["skipped_overrides"] == []


def test_impact_direct_and_via_partition():
    report = impact.impact_report(
        str(OUT_2S / ("%s.case.json" % CASE_ID)),
        str(OUT_2S / ("%s.book.json" % CASE_ID)), "afe_cfrp")
    assert report["direct_line_keys"] == [FLEXURE_1, XI_1, FLEXURE_2, XI_2]
    assert report["via_upstream"] == [CAP_1, CAP_2]
    assert sorted(report["direct_line_keys"] + report["via_upstream"]) == \
        report["affected_line_keys"]


def test_impact_is_read_only_and_deterministic():
    before = _snapshot(OUT_2S)
    argv = ["book", "impact",
            "--case", str(OUT_2S / ("%s.case.json" % CASE_ID)),
            "--book", str(OUT_2S / ("%s.book.json" % CASE_ID)),
            "--param", "h_depth", "--json"]
    code_one, out_one = _stdout(argv)
    code_two, out_two = _stdout(argv)
    after = _snapshot(OUT_2S)
    assert (code_one, code_two) == (EXIT_OK, EXIT_OK)
    assert out_one == out_two
    assert before == after
    report = json.loads(out_one)
    assert report["param_id"] == "h_depth"
    assert len(report["affected_line_keys"]) == 6


def test_impact_rejects_stale_book_and_unknown_param(tmp_path):
    case_path = _write(tmp_path / "case.json",
                       _read(OUT_2S / ("%s.case.json" % CASE_ID)))
    book = _read(OUT_2S / ("%s.book.json" % CASE_ID))
    stale = _write(tmp_path / "stale.book.json", book)
    case = _read(case_path)
    case["params"][0]["value"] = 251.0
    case_path = _write(case_path, case)
    with pytest.raises(ValueError):
        impact.impact_report(str(case_path), str(stale), "h_depth")
    with pytest.raises(ValueError):
        impact.impact_report(str(OUT_2S / ("%s.case.json" % CASE_ID)),
                             str(OUT_2S / ("%s.book.json" % CASE_ID)),
                             "not_a_param")


# ---------------------------------------------------------------------------
# F. R2.2a / M-1 回归
# ---------------------------------------------------------------------------
EXPECTED_SHA = {
    OUT_1S / "CF-001-P.case.json":
        "b863882a0d25c373ef393cb93232129eb5d79122c67adf1d05aad9af16e79c48",
    OUT_1S / "CF-001-P.book.json":
        "98675c6e6aa8df3432ab82547866d6dcb5fb4e0af6064c005a0f418a89a41dc7",
    OUT_1S / "CF-001-P.verify.json":
        "08fc58be2b1d64e175a9266cce3181eabbd6a0f3b3aa4e869f6919e0b919eda5",
    OUT_1S / "CF-001-P.book.md":
        "7829624770a6388a0a8709731f986f60d9c98239e7076d9b0ea71fa8cd3caead",
    OUT_M1 / "EX-lizhigan-nw-001.case.json":
        "b432ae2790798736e61cba8cb21ac790072c20a3fb100d5e1caaf1eb285f4119",
    OUT_M1 / "EX-lizhigan-nw-001.book.json":
        "5c2f8b11e2e9b82246586c6231dcc62a61cb6d1cc54e6e7f88be25131df4164f",
    OUT_M1 / "EX-lizhigan-nw-001.verify.json":
        "58afcb4176642c9a588c4caa863294b16dc8a00f58976e0689aeca3ddd930de7",
    OUT_M1 / "EX-lizhigan-nw-001.book.md":
        "7a9ccb1d2d9d80992a62dbb43561deb7067b02ac6cb21365c9ed428b6a49a72d",
}


def test_r22a_and_m1_artifacts_unchanged():
    for path, expected in EXPECTED_SHA.items():
        assert _sha(path) == expected, path
    m1 = _read(OUT_M1 / "EX-lizhigan-nw-001.book.json")
    assert m1["integrity"]["book_hash"] == (
        "sha256:0466cc24f8656d9edb657aac7d8f143348683b506fbc222d43d0e175ee6e12f3")
    assert m1["case_ref"]["case_content_hash"] == (
        "sha256:fcad30cbda3884e8d0302386331d9fd4eea9ed939f3802b0bfce645a437740f1")
    member = _read(OUT_1S / "CF-001-P.book.json")
    assert member["integrity"]["book_hash"] == (
        "sha256:5a6ef7f312308c0d935fe0968ef6b2c249700c09196b1ce5c73bf912c25db865")
    assert member["case_ref"]["case_content_hash"] == (
        "sha256:7a18b546cd438817230029f79642a102cc28ada88477502edbe939239ef6d8f9")
    verify = _read(OUT_1S / "CF-001-P.verify.json")
    assert verify["verify_id"] == "verify:CF-001-P@sha256:5a6ef7f31230"


def test_single_scenario_pipeline_bytes_unchanged(tmp_path, monkeypatch):
    monkeypatch.chdir(ROOT)
    case_path = tmp_path / "CF-001-P.case.json"
    assert _init(Path("samples/member-strengthening/cfrp-case-cf-001-p.json"),
                 case_path) == EXIT_OK
    out = tmp_path / "out"
    assert _build(case_path, out).exit_code == EXIT_OK
    assert verify_io.verify_book(str(case_path), str(out)).exit_code == EXIT_OK
    for name in ("CF-001-P.case.json", "CF-001-P.book.json",
                 "CF-001-P.verify.json", "CF-001-P.book.md"):
        produced = case_path if name.endswith(".case.json") else out / name
        assert produced.read_bytes() == (OUT_1S / name).read_bytes(), name


# ---------------------------------------------------------------------------
# G. 确定性
# ---------------------------------------------------------------------------
def test_two_scenario_determinism(tmp_path):
    case_path = _write(tmp_path / "CF-001-P-2S.case.json",
                       _read(OUT_2S / ("%s.case.json" % CASE_ID)))
    outputs = []
    for index in range(2):
        out = tmp_path / ("run%d" % index)
        assert _build(case_path, out).exit_code == EXIT_OK
        assert verify_io.verify_book(str(case_path), str(out)).exit_code == EXIT_OK
        outputs.append(out)
    for name in ("%s.book.json" % CASE_ID, "%s.verify.json" % CASE_ID,
                 "%s.book.md" % CASE_ID):
        assert (outputs[0] / name).read_bytes() == (outputs[1] / name).read_bytes()
    first = impact.impact_report(
        str(OUT_2S / ("%s.case.json" % CASE_ID)),
        str(OUT_2S / ("%s.book.json" % CASE_ID)), "afe_cfrp")
    second = impact.impact_report(
        str(OUT_2S / ("%s.case.json" % CASE_ID)),
        str(OUT_2S / ("%s.book.json" % CASE_ID)), "afe_cfrp")
    assert json.dumps(first, ensure_ascii=False) == json.dumps(second, ensure_ascii=False)
    text = json.dumps(first, ensure_ascii=False)
    assert "20" + "26-11" not in text
    assert "/d/" not in text.lower()