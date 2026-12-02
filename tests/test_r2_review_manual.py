"""R2.2c · 非作者复核手册 + 只读复核工具 的回归测试。

锁定四件事：

1. 仓内 `CF-001-P-2S` 三件套跑 `tools/review_book.py` → rc 0、全部复核项 PASS；
2. 七类篡改（result/ratio、summary、控制行、max_ratio、governing 标记、
   条款复核元数据、line_hash/book_hash）→ rc 1 且能定位到具体 check；
   重封后（只改中间量）仍被独立数值对账抓住；
3. 输入缺失/未知参数/schema 非法/期望表自相矛盾 → rc 2；
4. 工具与手册命令只读：`samples/**` 与复核目录哈希不变；手册里的复现命令
   与期望哈希和仓内实际一致。

测试只读写仓库根（只读）与 pytest `tmp_path`；不改任何历史产物。
"""

from __future__ import annotations

import contextlib
import ast
import hashlib
import io
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "src"
TOOL = ROOT / "tools" / "review_book.py"
MANUAL = ROOT / "docs" / "r2-book-review-manual.md"
EXPECTED = ROOT / "docs" / "r2-cfrp-expected-values.json"
SAMPLE_DIR = ROOT / "samples" / "r2-member-strengthening-2s"
SOURCE_CARD = "samples/member-strengthening/cfrp-case-cf-001-p-2s.json"

CASE_ID = "CF-001-P-2S"
CASE = SAMPLE_DIR / ("%s.case.json" % CASE_ID)
BOOK = SAMPLE_DIR / ("%s.book.json" % CASE_ID)
VERIFY = SAMPLE_DIR / ("%s.verify.json" % CASE_ID)
MARKDOWN = SAMPLE_DIR / ("%s.book.md" % CASE_ID)

# 手册 §2/§3 必须写明的四个文件哈希（R2.2b 已发布产物）。
EXPECTED_FILE_SHAS = {
    "case": "e25cf48149da24dd1b9c1c2338dab632bbcd35f79b8630bc4020ce8459963308",
    "book": "98cc75e716e3bbbf830d544c56e4cfba8b27995cda92c655a649777711af658e",
    "verify": "29dd16beba3406c19fc00c1b10d56c2b611cc77df9de259d3ccd26f33a5989af",
    "md": "6eb2f2fe3eb5899f3b81c4edbd9a588fc224110aadec1ba14851961e6677879a",
}

if str(SRC) not in sys.path:
    sys.path.insert(0, str(SRC))

from speccalc import cli  # noqa: E402
from speccalc.core import book as book_core  # noqa: E402
from speccalc.core import book_verify  # noqa: E402
from speccalc.engines import registry as organ_registry  # noqa: E402
from speccalc.io import book as book_io  # noqa: E402
from speccalc.io import verify as verify_io  # noqa: E402

FLEX_C1 = "C1-CF1.cfrp_flexure@GB 50367-2013:10.2.3"
XI_C1 = "C1-CF1.cfrp_xi_limit@GB 50367-2013:10.2.2"
CAP_C1 = "C1-CF1.cfrp_capacity_increase@GB 50367-2013:10.2.10"
FLEX_C2 = "C2-CF1.cfrp_flexure@GB 50367-2013:10.2.3"


# ---------------------------------------------------------------------------
# helpers
# ---------------------------------------------------------------------------
def _read(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def _write(path, payload):
    Path(path).write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n",
                          encoding="utf-8")


def _sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def _manifest(root):
    root = Path(root)
    return {
        path.relative_to(root).as_posix(): _sha256(path)
        for path in sorted(root.rglob("*")) if path.is_file()
    }


def _run_tool(*args):
    return subprocess.run(
        [sys.executable, str(TOOL), *[str(arg) for arg in args]],
        capture_output=True, text=True, encoding="utf-8")


def _payload(result):
    assert result.stdout.strip(), "工具无输出；stderr=%s" % result.stderr
    return json.loads(result.stdout)


def _failed_ids(payload):
    return [check["id"] for check in payload["checks"] if check["status"] != "pass"]


def _line(book, line_key):
    for line in book["lines"]:
        if line["line_key"] == line_key:
            return line
    raise AssertionError("missing line %s" % line_key)


def _intermediate(line, intermediate_id):
    for item in line["intermediates"]:
        if item["id"] == intermediate_id:
            return item
    raise AssertionError("missing intermediate %s" % intermediate_id)


def _reseal(book, verify=None):
    """按契约重算逐行哈希与 book_hash，并同步重封 verify（模拟会重封的篡改者）。

    重封后：
    - book 内部自洽（line_hashes/book_hash 与新内容一致）；
    - verify 记录的 book 哈希、integrity 结论与 verify_id 一并改写为「自洽」；
    - 唯一的破绽只剩「与已发布期望表不一致」与独立数值对账。
    """
    book["integrity"]["line_hashes"] = [
        {"line_key": line["line_key"], "sha256": book_core.line_hash(line)}
        for line in book["lines"]
    ]
    digest = book_core.book_hash(book)
    book["integrity"]["book_hash"] = digest
    if verify is not None:
        verify["integrity"]["book_hash_expected"] = digest
        verify["integrity"]["book_hash_actual"] = digest
        verify["integrity"]["status"] = "match"
        verify["integrity"]["mismatched_line_keys"] = []
        verify["book_ref"]["book_hash"] = digest
        verify["verify_id"] = "verify:%s@sha256:%s" % (CASE_ID, digest[7:19])
        verify["case_ref"]["current_case_hash"] = book["case_ref"]["case_content_hash"]
    return book


def _stage(tmp_path, book_tamper=None, verify_tamper=None, case_tamper=None,
           reseal=False, drop_book_keys=()):
    """把仓内三件套拷进 tmp_path（解析后重写），可选择性篡改。"""
    book = _read(BOOK)
    verify = _read(VERIFY)
    case = _read(CASE)
    if book_tamper is not None:
        book_tamper(book)
    if verify_tamper is not None:
        verify_tamper(verify)
    if case_tamper is not None:
        case_tamper(case)
    for key in drop_book_keys:
        book.pop(key, None)
    if reseal:
        _reseal(book, verify)
    case_path = tmp_path / CASE.name
    book_path = tmp_path / BOOK.name
    verify_path = tmp_path / VERIFY.name
    _write(case_path, case)
    _write(book_path, book)
    _write(verify_path, verify)
    shutil.copyfile(MARKDOWN, tmp_path / MARKDOWN.name)
    return case_path, book_path, verify_path


def _review(tmp_path, **kwargs):
    case_path, book_path, verify_path = _stage(tmp_path, **kwargs)
    result = _run_tool("--case", case_path, "--book", book_path,
                       "--verify", verify_path, "--json")
    return result, _payload(result)


# ---------------------------------------------------------------------------
# A. 干净三件套 → rc 0 且全部 PASS
# ---------------------------------------------------------------------------
def test_repo_triplet_passes_every_check():
    result = _run_tool("--case", CASE, "--book", BOOK, "--verify", VERIFY,
                       "--expected", EXPECTED, "--json")
    assert result.returncode == 0, result.stdout + result.stderr
    payload = _payload(result)
    assert payload["status"] == "pass"
    assert payload["exit_code"] == 0
    assert payload["read_only"] is True
    assert payload["reviewer"] == ""
    failed = _failed_ids(payload)
    assert failed == [], "不应有失败项：%s" % failed
    ids = [check["id"] for check in payload["checks"]]
    for required in ("identity.case", "identity.published_hashes",
                     "integrity.case_content_hash",
                     "integrity.book_hash", "integrity.line_hashes",
                     "integrity.verify_id", "status.book_verified",
                     "status.verify_passed", "gate.clauses", "gate.units",
                     "gate.coverage", "gate.scenarios", "not_checks.set",
                     "structure.summary", "structure.sections",
                     "structure.line_keys", "structure.narrative",
                     "structure.scenarios", "structure.governing_lines",
                     "clauses.review_metadata", "clauses.forbidden_absent",
                     "numeric.C1.cfrp_flexure", "numeric.C1.cfrp_xi_limit",
                     "numeric.C1.cfrp_capacity_increase", "numeric.C2.cfrp_flexure",
                     "intermediates.C1.cfrp_flexure", "hygiene.markdown",
                     "hygiene.directory", "readonly.self"):
        assert required in ids, "缺复核项 %s" % required
    assert len(payload["checks"]) == len(ids) == 36


def test_json_fields_are_stable():
    result = _run_tool("--case", CASE, "--book", BOOK, "--verify", VERIFY, "--json")
    payload = _payload(result)
    assert set(payload) >= {"status", "checks", "reviewer", "not_checks",
                            "read_only", "exit_code"}
    assert payload["not_checks"] == ["structural_safety", "code_text_authenticity",
                                     "engineering_judgement"]
    for check in payload["checks"]:
        assert set(check) == {"id", "status", "expected", "actual", "note"}
        assert check["status"] in ("pass", "fail")


def test_reviewer_name_is_echoed_not_signed():
    result = _run_tool("--case", CASE, "--book", BOOK, "--verify", VERIFY,
                       "--json", "--reviewer", "张三")
    payload = _payload(result)
    assert payload["reviewer"] == "张三"
    assert payload["status"] == "pass"


# ---------------------------------------------------------------------------
# B. 七类篡改 → rc 1 且定位到具体 check
# ---------------------------------------------------------------------------
def _tamper_result(book):
    _line(book, FLEX_C1)["result"]["value"] = 250.0


def _tamper_ratio(book):
    _line(book, FLEX_C1)["ratio"] = 0.75


def _tamper_summary(book):
    book["summary"]["check"] = 5


def _tamper_controlling(book):
    book["scenarios"][0]["controlling_line_key"] = FLEX_C1


def _tamper_max_ratio(book):
    book["scenarios"][1]["max_ratio"] = 0.9


def _tamper_governing(book):
    _line(book, XI_C1)["governing"]["is_governing"] = False


def _tamper_clause_ref(book):
    _line(book, FLEX_C1)["basis"]["review_ref"] = (
        "gb50367-2013.json#GB50367-2013-10.2.9（status=已核对，"
        "checked_date=2026-10-05，channel=建标库(jianbiaoku.com)）")


def _tamper_clause_status(book):
    for line in book["lines"]:
        line["basis"]["review_status"] = "unverified"


def _tamper_line_hash(book):
    book["integrity"]["line_hashes"][0]["sha256"] = "0" * 64


def _tamper_book_hash(book):
    book["integrity"]["book_hash"] = "sha256:" + "0" * 64


def _assert_tamper(tmp_path, tamper, check_id, label):
    result, payload = _review(tmp_path, book_tamper=tamper)
    assert result.returncode == 1, "篡改 %s 未失败：%s" % (label, result.stdout)
    assert payload["status"] == "fail"
    assert check_id in _failed_ids(payload), "%s 未定位到 %s" % (label, check_id)


def test_result_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_result, "numeric.C1.cfrp_flexure", "result.value")


def test_ratio_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_ratio, "numeric.C1.cfrp_flexure", "ratio")


def test_summary_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_summary, "structure.summary", "summary")


def test_controlling_line_key_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_controlling, "structure.scenarios",
                   "controlling_line_key")


def test_max_ratio_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_max_ratio, "structure.scenarios", "max_ratio")


def test_is_governing_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_governing, "structure.governing_lines",
                   "is_governing")


def test_clause_review_ref_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_clause_ref, "clauses.review_metadata",
                   "clause.review_ref")


def test_clause_review_status_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_clause_status, "clauses.review_metadata",
                   "clause.review_status")


def test_line_hash_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_line_hash, "integrity.line_hashes", "line_hash")


def test_book_hash_tamper_is_caught(tmp_path):
    _assert_tamper(tmp_path, _tamper_book_hash, "integrity.book_hash", "book_hash")


def test_resealed_intermediate_tamper_is_caught_by_numeric_reconciliation(tmp_path):
    def tamper(book):
        _intermediate(_line(book, FLEX_C1), "x")["value"] += 0.01

    result, payload = _review(tmp_path, book_tamper=tamper, reseal=True)
    assert result.returncode == 1
    failed = _failed_ids(payload)
    # 重封后哈希内部自洽：integrity 项必须通过，失败只能来自独立数值对账
    # 与「已不是期望表所描述的那本册子」的身份判据。
    assert "integrity.book_hash" not in failed
    assert "integrity.line_hashes" not in failed
    assert "identity.published_hashes" in failed
    assert "intermediates.C1.cfrp_flexure" in failed


def test_resealed_ratio_tamper_is_caught(tmp_path):
    def tamper(book):
        _line(book, FLEX_C1)["ratio"] = 0.75

    result, payload = _review(tmp_path, book_tamper=tamper, reseal=True)
    assert result.returncode == 1
    assert "numeric.C1.cfrp_flexure" in _failed_ids(payload)


def test_clause_tamper_with_reseal_still_fails(tmp_path):
    def tamper(book):
        _line(book, FLEX_C1)["basis"]["reviewed_on"] = "2026-10-06"

    result, payload = _review(tmp_path, book_tamper=tamper, reseal=True)
    assert result.returncode == 1
    assert "clauses.review_metadata" in _failed_ids(payload)


def _manual_python_snippet():
    """取出手册 §7.2 的 python 代码块（复核人要原样执行的那段）。"""
    text = MANUAL.read_text(encoding="utf-8")
    section = text[text.index("### 7.2"):]
    fence = section.index("```python")
    body_start = section.index("\n", fence) + 1
    body_end = section.index("```", body_start)
    return section[body_start:body_end]


def test_manual_tamper_procedure_blocks_publication(tmp_path, monkeypatch):
    """按手册 §7 原样执行：改中间量 +0.01、重封、重验 → 不发布。"""
    snippet = _manual_python_snippet()
    assert 'item["value"] += 0.01' in snippet, "手册 §7.2 代码块已漂移"

    monkeypatch.chdir(ROOT)
    case_path = tmp_path / CASE.name
    with contextlib.redirect_stdout(io.StringIO()):
        assert cli.main(["case", "init", "--from", SOURCE_CARD,
                         "--module", "member-strengthening",
                         "--out", str(case_path)]) == 0
    assert book_io.build_book(str(case_path), str(tmp_path)).exit_code == 0
    staging = tmp_path / ".staging" / ("%s.book.json" % CASE_ID)

    script = tmp_path / "reseal.py"
    script.write_text(snippet, encoding="utf-8")
    proc = subprocess.run([sys.executable, "-I", str(script), str(staging)],
                          capture_output=True, text=True, encoding="utf-8")
    assert proc.returncode == 0, proc.stderr

    with contextlib.redirect_stdout(io.StringIO()):
        result = verify_io.verify_book(str(case_path), str(tmp_path))
    assert result.exit_code == 1
    assert result.published.get("book") is None
    assert not (tmp_path / BOOK.name).exists()
    assert not (tmp_path / MARKDOWN.name).exists()

    verify = _read(tmp_path / VERIFY.name)
    assert verify["integrity"]["status"] == "match"       # 重封成功，篡改检测不报
    assert verify["recompute"]["status"] == "mismatch"    # 独立求算抓住
    messages = [reason["message"] for reason in verify["reasons"]
                if reason["code"] == "recompute_mismatch"]
    assert messages and "first_divergence=intermediates.x.value" in messages[0]
    assert FLEX_C1 in verify["recompute"]["mismatched_line_keys"]


# ---------------------------------------------------------------------------
# C. verify 侧篡改 → rc 1
# ---------------------------------------------------------------------------
def _verify_verdict(verify):
    verify["verdict"] = "failed"


def _verify_exit(verify):
    verify["exit_code"] = 1


def _verify_gate(verify):
    verify["units"]["status"] = "fail"


def _assert_verify_tamper(tmp_path, tamper, check_id, label):
    result, payload = _review(tmp_path, verify_tamper=tamper)
    assert result.returncode == 1, "verify 篡改 %s 未失败" % label
    assert check_id in _failed_ids(payload)


def test_verify_verdict_tamper_is_caught(tmp_path):
    _assert_verify_tamper(tmp_path, _verify_verdict, "status.verify_passed", "verdict")


def test_verify_exit_code_tamper_is_caught(tmp_path):
    _assert_verify_tamper(tmp_path, _verify_exit, "status.verify_passed", "exit_code")


def test_verify_gate_tamper_is_caught(tmp_path):
    _assert_verify_tamper(tmp_path, _verify_gate, "gate.units", "gate.units")


def test_reason_present_is_caught(tmp_path):
    def tamper(verify):
        verify["reasons"] = [{"code": "recompute_mismatch", "where": FLEX_C1,
                              "message": "first_divergence=ratio"}]

    result, payload = _review(tmp_path, verify_tamper=tamper)
    assert result.returncode == 1
    assert "status.verify_passed" in _failed_ids(payload)


def test_forbidden_pending_clause_is_caught(tmp_path):
    def tamper(book):
        book["lines"][0]["clause_refs"].append("JGJ145-2013-6.3")

    result, payload = _review(tmp_path, book_tamper=tamper, reseal=True)
    assert result.returncode == 1
    assert "clauses.forbidden_absent" in _failed_ids(payload)


def test_markdown_hygiene_is_checked(tmp_path):
    case_path, book_path, verify_path = _stage(tmp_path)
    md = tmp_path / MARKDOWN.name
    md.write_text(md.read_text(encoding="utf-8") + "\n运行时间: 2026-11-30 13:02\n",
                  encoding="utf-8")
    result = _run_tool("--case", case_path, "--book", book_path,
                       "--verify", verify_path, "--json")
    payload = _payload(result)
    assert result.returncode == 1
    assert "hygiene.markdown" in _failed_ids(payload)


def test_directory_hygiene_is_checked(tmp_path):
    case_path, book_path, verify_path = _stage(tmp_path)
    (tmp_path / "scratch.txt").write_text("clean", encoding="utf-8")
    result = _run_tool("--case", case_path, "--book", book_path,
                       "--verify", verify_path, "--json")
    payload = _payload(result)
    assert result.returncode == 1
    assert "hygiene.directory" in _failed_ids(payload)


# ---------------------------------------------------------------------------
# D. 输入层 → rc 2
# ---------------------------------------------------------------------------
def test_missing_file_returns_2(tmp_path):
    result = _run_tool("--case", CASE, "--book", BOOK,
                       "--verify", tmp_path / "nope.verify.json", "--json")
    assert result.returncode == 2
    payload = _payload(result)
    assert payload["status"] == "invalid"
    assert payload["checks"][0]["id"] == "input.files"


def test_unknown_argument_returns_2():
    result = _run_tool("--case", CASE, "--book", BOOK, "--verify", VERIFY,
                       "--nope", "1")
    assert result.returncode == 2


def test_schema_invalid_returns_2(tmp_path):
    result, payload = _review(tmp_path, drop_book_keys=("module",))
    assert result.returncode == 2
    assert payload["checks"][0]["id"] == "input.schema"


def test_case_schema_invalid_returns_2(tmp_path):
    result, payload = _review(tmp_path, case_tamper=lambda case: case.pop("params"))
    assert result.returncode == 2
    assert payload["checks"][0]["id"] == "input.schema"


def test_expected_table_missing_returns_2(tmp_path):
    result = _run_tool("--case", CASE, "--book", BOOK, "--verify", VERIFY,
                       "--expected", tmp_path / "nope.json", "--json")
    assert result.returncode == 2
    assert _payload(result)["checks"][0]["id"] == "input.expected"


def test_expected_table_inconsistency_returns_2(tmp_path):
    table = _read(EXPECTED)
    table["lines"][0]["ratio"] = 0.75
    path = tmp_path / "expected.json"
    _write(path, table)
    result = _run_tool("--case", CASE, "--book", BOOK, "--verify", VERIFY,
                       "--expected", path, "--json")
    assert result.returncode == 2
    payload = _payload(result)
    assert payload["checks"][0]["id"] == "input.expected"
    assert "自相矛盾" in payload["checks"][0]["note"]


# ---------------------------------------------------------------------------
# E. 只读：工具与手册命令都不写产品仓
# ---------------------------------------------------------------------------
def test_tool_is_read_only(tmp_path):
    before_samples = _manifest(ROOT / "samples")
    before_docs = _manifest(ROOT / "docs")
    case_path, book_path, verify_path = _stage(tmp_path)
    before_review = _manifest(tmp_path)

    result = _run_tool("--case", case_path, "--book", book_path,
                       "--verify", verify_path, "--json")
    assert result.returncode == 0

    assert _manifest(ROOT / "samples") == before_samples
    assert _manifest(ROOT / "docs") == before_docs
    assert _manifest(tmp_path) == before_review


def test_tool_does_not_import_product_or_call_build_verify():
    tree = ast.parse(TOOL.read_text(encoding="utf-8"))
    imported = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            imported.extend(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom):
            imported.append(node.module or "")
        elif isinstance(node, ast.Call):
            func = node.func
            name = getattr(func, "id", None) or getattr(func, "attr", None)
            assert name not in ("build_book", "verify_book", "evaluate", "impact_report"), \
                "复核工具不得调用 %s" % name
        elif isinstance(node, ast.Name):
            assert node.id != "speccalc", "复核工具不得引用产品包"
    top_level = {name.split(".")[0] for name in imported if name}
    assert "speccalc" not in top_level, "复核工具不得 import 产品包：%s" % sorted(imported)


# ---------------------------------------------------------------------------
# F. 手册命令可复现：case init → build → verify，四个文件哈希与手册一致
# ---------------------------------------------------------------------------
def test_manual_commands_reproduce_published_hashes(tmp_path, monkeypatch):
    monkeypatch.chdir(ROOT)
    case_path = tmp_path / CASE.name
    buffer = io.StringIO()
    with contextlib.redirect_stdout(buffer):
        code = cli.main(["case", "init", "--from", SOURCE_CARD,
                         "--module", "member-strengthening",
                         "--out", str(case_path)])
    assert code == 0, buffer.getvalue()
    assert _sha256(case_path) == EXPECTED_FILE_SHAS["case"]

    built = book_io.build_book(str(case_path), str(tmp_path))
    assert built.exit_code == 0, built.message
    assert (tmp_path / ".staging" / ("%s.book.json" % CASE_ID)).is_file()

    with contextlib.redirect_stdout(buffer):
        verified = verify_io.verify_book(str(case_path), str(tmp_path))
    assert verified.exit_code == 0, verified.message

    assert _sha256(tmp_path / BOOK.name) == EXPECTED_FILE_SHAS["book"]
    assert _sha256(tmp_path / VERIFY.name) == EXPECTED_FILE_SHAS["verify"]
    assert _sha256(tmp_path / MARKDOWN.name) == EXPECTED_FILE_SHAS["md"]

    # 复现产物与仓内已发布产物逐字节一致，且本工具对其 rc 0。
    result = _run_tool("--case", case_path, "--book", tmp_path / BOOK.name,
                       "--verify", tmp_path / VERIFY.name, "--json")
    assert result.returncode == 0, result.stdout


def test_expected_table_artifacts_match_repo_and_manual():
    table = _read(EXPECTED)
    artifacts = table["artifacts"]
    assert artifacts["case_sha256"] == EXPECTED_FILE_SHAS["case"] == _sha256(CASE)
    assert artifacts["book_sha256"] == EXPECTED_FILE_SHAS["book"] == _sha256(BOOK)
    assert artifacts["verify_sha256"] == EXPECTED_FILE_SHAS["verify"] == _sha256(VERIFY)
    assert artifacts["markdown_sha256"] == EXPECTED_FILE_SHAS["md"] == _sha256(MARKDOWN)

    manual = MANUAL.read_text(encoding="utf-8")
    for key, digest in EXPECTED_FILE_SHAS.items():
        assert digest in manual, "手册未写 %s 的期望哈希" % key
    assert "sha256:96e728c25691eefec97888d1be84af6f6628240d8b2c5b356198ce048513a248" in manual
    assert "sha256:9cf86a44c8ae6011c0c063212c788a89a78873dc72d4acf13a4fdafd219f7f8e" in manual
    assert "verify:CF-001-P-2S@sha256:96e728c25691" in manual


def test_expected_table_traces_to_source_manual_sheet():
    table = _read(EXPECTED)
    source = table["values_source"]
    assert source["manual_calc_book"]["path"] == "data/cases/workings/flexure_workings.md"
    assert source["case_data"]["path"] == "data/cases/flexure_cases.json"
    assert source["clause_data"]["path"] == "data/knowledge/clauses/gb50367-2013.json"
    # 源仓手工真值：Mu=244.02 / x=179.42 / ψf=0.4057 / tol=0.005（独立复算须落在此容差内）
    assert table["manual_check"]["Mu_kNm"] == 244.02
    assert table["manual_check"]["x_mm"] == 179.42
    assert table["manual_check"]["psi_f"] == 0.4057
    assert table["manual_check"]["rel_tolerance"] == 0.005
    # 期望表的发布值不得与独立公式链求值分叉
    computed = table["derivation"]["computed"]
    assert abs(computed["mu_kNm"] - table["lines"][0]["result"]["value"]) < 1e-9
    assert abs(computed["x"] - table["lines"][0]["intermediates"]["x"]) < 1e-9
    assert abs(computed["ratio_flexure_C1"] - table["lines"][0]["ratio"]) < 1e-9
    assert abs(computed["ratio_flexure_C2"] - _line(_read(BOOK), FLEX_C2)["ratio"]) < 1e-9


def test_expected_table_values_match_book_numbers():
    table = _read(EXPECTED)
    book = _read(BOOK)
    for spec in table["lines"]:
        if spec["kind"] != "check":
            continue
        line = _line(book, spec["line_key"])
        assert abs(line["result"]["value"] - spec["result"]["value"]) <= 1e-9
        assert abs(line["limit"]["value"] - spec["limit"]["value"]) <= 1e-9
        assert line["limit"]["comparator"] == spec["limit"]["comparator"]
        assert abs(line["ratio"] - spec["ratio"]) <= 1e-9
        for key, value in spec["intermediates"].items():
            assert abs(_intermediate(line, key)["value"] - value) <= 1e-9, \
                "%s.%s 与期望表不符" % (spec["line_key"], key)


# ---------------------------------------------------------------------------
# G. 手册本身：八节齐全、明确「不等于复核通过」、命令与边界如实
# ---------------------------------------------------------------------------
MANUAL_SECTIONS = (
    "## 1.", "## 2.", "## 3.", "## 4.", "## 5.", "## 6.", "## 7.", "## 8.",
)


def test_manual_has_required_sections_and_commands():
    text = MANUAL.read_text(encoding="utf-8")
    for heading in MANUAL_SECTIONS:
        assert heading in text, "手册缺章节 %s" % heading
    for command in (
        "case init --from samples/member-strengthening/cfrp-case-cf-001-p-2s.json",
        "book build --case",
        "book verify --case",
        "tools/review_book.py",
    ):
        assert command in text, "手册缺命令 %s" % command
    for phrase in ("不等于复核通过", "非作者", "not_checks", "structural_safety",
                   "code_text_authenticity", "engineering_judgement",
                   "JGJ145-2013-6.3", "M0=0"):
        assert phrase in text, "手册缺口径 %s" % phrase


def test_manual_does_not_claim_completed_review():
    text = MANUAL.read_text(encoding="utf-8")
    for forbidden in ("复核已通过", "复核完成，签字", "已由非作者复核"):
        assert forbidden not in text


def test_manual_mentions_all_checks():
    text = MANUAL.read_text(encoding="utf-8")
    payload = _payload(_run_tool("--case", CASE, "--book", BOOK, "--verify", VERIFY,
                                 "--json"))
    for check in payload["checks"]:
        assert check["id"] in text, "手册未列复核项 %s" % check["id"]