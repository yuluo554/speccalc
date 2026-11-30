#!/usr/bin/env python3
"""R2.2c · 计算书只读复核工具（供**非作者**复核人使用）。

用途：让没有参与实现的人，用一个不写文件、不调用产品求值的独立工具，
把一本已发布的 R2 计算册与其独立期望表逐项对账。

本工具**只做对账**，不做定稿结论：

- 不写任何文件（含缓存/日志/临时文件）；结束时自检输入文件与目录未变。
- 不调用 ``book build`` / ``book verify`` / 器官 ``evaluate``；不 import
  ``speccalc.core.book`` / ``speccalc.core.book_verify``。
- 哈希与规范化（NFC + 键排序 + 无空白 + UTF-8 + SHA-256）在**本文件内独立
  重实现**，不复用产品层实现，因此是「第二实现」而不是「产品自证」。
- 不把待复核书里的数值当作正确性依据：数值期望一律来自
  ``docs/r2-cfrp-expected-values.json``（源仓手工计算书 + 公式链推导）。

退出码
------
0  全部复核项通过
1  任一项不通过（输出 item + expected/actual）
2  输入不合法 / 文件缺失 / schema 失败 / 期望表自相矛盾

用法
----
``python tools/review_book.py --case <case> --book <book> --verify <verify>
[--expected docs/r2-cfrp-expected-values.json] [--dir <review-dir>]
[--reviewer <name>] [--json]``

复核手册见 ``docs/r2-book-review-manual.md``。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import unicodedata
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, Iterable, List, Mapping, Optional, Sequence, Tuple

EXIT_OK = 0
EXIT_FAIL = 1
EXIT_INPUT = 2

TOOL_NAME = "speccalc-review-book"
TOOL_VERSION = "r2.2c-1"

REPO_ROOT = Path(__file__).resolve().parents[1]
SCHEMA_DIR = REPO_ROOT / "docs" / "schemas"
DEFAULT_EXPECTED = Path("docs") / "r2-cfrp-expected-values.json"

NOT_CHECKS = ("structural_safety", "code_text_authenticity", "engineering_judgement")

CASE_SCHEMA_NAME = "calculation-case.schema.json"
BOOK_SCHEMA_NAME = "calculation-book.schema.json"
VERIFY_SCHEMA_NAME = "book-verify.schema.json"

# 发布目录白名单（契约 §11）；case 是输入工件，复用同一放行名单。
ALLOWED_DIR_SUFFIXES = (".case.json", ".book.json", ".verify.json", ".book.md")
ALLOWED_DIR_ENTRIES = (".staging",)

# Markdown 卫生：禁止运行时时间戳与盘符/POSIX 绝对路径。
_TIMESTAMP_RE = re.compile(r"(?<!\d)\d{2}:\d{2}(?::\d{2})?(?!\d)")
_WIN_ABS_RE = re.compile(r"(?:^|[^A-Za-z0-9])[A-Za-z]:[\\/]")
_POSIX_ABS_RE = re.compile(r"(?:^|[\s\"'(=])/(?:home|Users|tmp|var|opt|mnt|root|etc|usr)/")
_FILE_URI_RE = re.compile(r"file://")


class InputInvalid(Exception):
    """输入层问题 → rc 2（文件缺失 / JSON 非法 / schema 失败 / 期望表矛盾）。"""

    def __init__(self, check_id: str, message: str,
                 expected: Any = None, actual: Any = None) -> None:
        super().__init__(message)
        self.check_id = check_id
        self.message = message
        self.expected = expected
        self.actual = actual


# ---------------------------------------------------------------------------
# 规范化与哈希（契约 §2.7 / §3.3 的**独立**重实现）
# ---------------------------------------------------------------------------
def canonical_json(data: Any) -> str:
    """UTF-8、NFC、键排序、无空白。与产品层同契约，但本文件自己实现。"""
    text = json.dumps(data, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return unicodedata.normalize("NFC", text)


def _sha256_hex(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def file_sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def case_content_hash(case: Mapping) -> str:
    """整份 case 的规范化哈希（含 schema_version/注释字段，不做任何剔除）。"""
    return "sha256:" + _sha256_hex(canonical_json(case))


def line_hash(line: Mapping) -> str:
    """单行哈希：裸 64 位十六进制，无 sha256: 前缀。"""
    return _sha256_hex(canonical_json(line))


def book_hash(book: Mapping) -> str:
    """lines（按 line_key 排序）+ sections + summary + scenarios。

    integrity/status 刻意不在哈希覆盖内（与契约一致）。
    """
    payload = {
        "lines": sorted(book["lines"], key=lambda item: item["line_key"]),
        "sections": book["sections"],
        "summary": book["summary"],
        "scenarios": book["scenarios"],
    }
    return "sha256:" + _sha256_hex(canonical_json(payload))


def verify_id_for(case_id: str, digest: str) -> str:
    """verify:<case_id>@sha256:<book_hash 前 12 位十六进制>。"""
    hexpart = digest[7:19] if re.match(r"^sha256:[0-9a-f]{64}$", digest) else "0" * 12
    return "verify:%s@sha256:%s" % (case_id, hexpart)


# ---------------------------------------------------------------------------
# 结果对象
# ---------------------------------------------------------------------------
@dataclass
class Check:
    id: str
    status: str  # pass / fail
    expected: Any
    actual: Any
    note: str = ""

    def as_dict(self) -> Dict[str, Any]:
        return {
            "id": self.id,
            "status": self.status,
            "expected": self.expected,
            "actual": self.actual,
            "note": self.note,
        }


def _is_number(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _diff(expected_value: float, actual_value: float) -> Tuple[float, float]:
    abs_diff = abs(actual_value - expected_value)
    rel_diff = abs_diff / max(abs(expected_value), 1e-300)
    return abs_diff, rel_diff


def _within(expected_value: float, actual_value: float, tolerance: Mapping) -> bool:
    abs_diff, rel_diff = _diff(expected_value, actual_value)
    return abs_diff <= tolerance["abs"] or rel_diff <= tolerance["rel"]


def _first_difference(expected: Mapping, actual: Mapping, tolerance: Mapping,
                      numeric_keys: Iterable[str]) -> Optional[Dict[str, Any]]:
    """按字段名逐个比对；返回第一个差异（含 abs/rel），无差异返回 None。"""
    numeric = set(numeric_keys)
    fields = list(expected)
    for key in fields + [k for k in actual if k not in expected]:
        if key not in expected:
            return {"field": key, "expected": "<absent>", "actual": actual[key],
                    "abs_diff": None, "rel_diff": None}
        if key not in actual:
            return {"field": key, "expected": expected[key], "actual": "<absent>",
                    "abs_diff": None, "rel_diff": None}
        want, got = expected[key], actual[key]
        if key in numeric:
            if not _is_number(want) or not _is_number(got):
                return {"field": key, "expected": want, "actual": got,
                        "abs_diff": None, "rel_diff": None}
            if not _within(want, got, tolerance):
                abs_diff, rel_diff = _diff(want, got)
                return {"field": key, "expected": want, "actual": got,
                        "abs_diff": abs_diff, "rel_diff": rel_diff}
        elif want != got:
            return {"field": key, "expected": want, "actual": got,
                    "abs_diff": None, "rel_diff": None}
    return None


def _note_difference(difference: Optional[Mapping], prefix: str = "") -> str:
    if difference is None:
        return prefix + "逐项一致" if prefix else "逐项一致"
    if difference.get("abs_diff") is None:
        detail = "expected=%r actual=%r" % (difference["expected"], difference["actual"])
    else:
        detail = "expected=%r actual=%r abs_diff=%.3e rel_diff=%.3e" % (
            difference["expected"], difference["actual"],
            difference["abs_diff"], difference["rel_diff"])
    return "%s第一个不一致字段 %s：%s" % (prefix, difference["field"], detail)


# ---------------------------------------------------------------------------
# 载入与校验
# ---------------------------------------------------------------------------
def _load_json(path: Path, label: str, check_id: str) -> Dict[str, Any]:
    if not path.exists():
        raise InputInvalid(check_id, "%s 文件不存在：%s" % (label, path), expected="存在", actual=str(path))
    if not path.is_file():
        raise InputInvalid(check_id, "%s 不是文件：%s" % (label, path), expected="文件", actual=str(path))
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise InputInvalid(check_id, "%s 读取失败：%s" % (label, exc)) from exc
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise InputInvalid(check_id, "%s 不是合法 JSON：%s" % (label, exc),
                           expected="JSON 对象", actual="解析失败") from exc
    if not isinstance(data, dict):
        raise InputInvalid(check_id, "%s 顶层必须是 JSON 对象" % label,
                           expected="object", actual=type(data).__name__)
    return data


EXPECTED_REQUIRED_KEYS = (
    "schema", "case_id", "book_id", "module", "module_version", "tolerance",
    "lines", "sections", "summary", "scenarios", "governing_scenario_ids",
    "governing_line_keys", "clause_reviews", "clause_ids_in_book",
    "forbidden_clause_ids", "not_checks", "artifacts", "derivation", "manual_check",
)

EXPECTED_ARTIFACT_KEYS = ("case_content_hash", "book_hash")


def load_expected(path: Path) -> Dict[str, Any]:
    data = _load_json(path, "期望表 --expected", "input.expected")
    missing = [key for key in EXPECTED_REQUIRED_KEYS if key not in data]
    if missing:
        raise InputInvalid("input.expected", "期望表缺必需键：%s" % ", ".join(missing),
                           expected=list(EXPECTED_REQUIRED_KEYS), actual=sorted(data))
    for key in ("abs", "rel"):
        if not _is_number(data["tolerance"].get(key)):
            raise InputInvalid("input.expected", "期望表 tolerance.%s 必须是数字" % key)
    lacking = [key for key in EXPECTED_ARTIFACT_KEYS
               if not isinstance(data["artifacts"].get(key), str)]
    if lacking:
        raise InputInvalid("input.expected", "期望表 artifacts 缺：%s" % ", ".join(lacking),
                           expected=list(EXPECTED_ARTIFACT_KEYS), actual=sorted(data["artifacts"]))
    _validate_expected_lines(data)
    _check_expected_self_consistency(data)
    return data


_CHECK_LINE_FIELDS = ("line_key", "section_id", "item_id", "scenario_id", "kind",
                      "result", "limit", "ratio", "verdict", "governing")
_SCENARIO_FIELDS = ("scenario_id", "label", "active", "governing",
                    "controlling_line_key", "max_ratio", "verdict")


def _validate_expected_lines(expected: Mapping) -> None:
    """期望表内部结构：缺字段会让对账静默失准，一律 rc 2。"""
    for spec in expected["lines"]:
        if not isinstance(spec, Mapping):
            raise InputInvalid("input.expected", "期望表 lines 含非对象条目")
        if spec.get("kind") == "check":
            lacking = [key for key in _CHECK_LINE_FIELDS if key not in spec]
            if lacking:
                raise InputInvalid("input.expected",
                                   "期望表 check 行 %r 缺：%s"
                                   % (spec.get("line_key"), ", ".join(lacking)))
            for side in ("result", "limit"):
                if not _is_number(spec[side].get("value")):
                    raise InputInvalid("input.expected", "期望表 %s.%s.value 必须是数字"
                                       % (spec.get("line_key"), side))
            if not _is_number(spec["ratio"]):
                raise InputInvalid("input.expected",
                                   "期望表 %s.ratio 必须是数字" % spec.get("line_key"))
        elif spec.get("kind") == "narrative":
            if not isinstance(spec.get("forbid_fields"), list):
                raise InputInvalid("input.expected",
                                   "期望表 narrative 行 %r 缺 forbid_fields"
                                   % spec.get("line_key"))
        else:
            raise InputInvalid("input.expected",
                               "期望表行 %r 的 kind 只能是 check/narrative"
                               % spec.get("line_key"))
    for scenario in expected["scenarios"]:
        lacking = [key for key in _SCENARIO_FIELDS if key not in scenario]
        if lacking:
            raise InputInvalid("input.expected", "期望表 scenarios 条目缺：%s"
                               % ", ".join(lacking))
        if not _is_number(scenario["max_ratio"]):
            raise InputInvalid("input.expected", "期望表 scenario.max_ratio 必须是数字")


# derivation.computed → 在 lines 中对应字段的定位表（key → (item 定位, 字段)）
_DERIVATION_ANCHORS: Dict[str, Tuple[str, str]] = {
    "h0": ("intermediate", "h0"),
    "a_fc_b": ("intermediate", "a_fc_b"),
    "t_net": ("intermediate", "t_net"),
    "k_coupling": ("intermediate", "k_coupling"),
    "b_coef": ("intermediate", "b_coef"),
    "c_coef": ("intermediate", "c_coef"),
    "disc": ("intermediate", "disc"),
    "x": ("intermediate", "x"),
    "psi_f": ("intermediate", "psi_f"),
    "mu_Nmm": ("intermediate", "mu"),
    "xi_limit": ("intermediate", "xi_limit"),
    "x0": ("intermediate", "x0"),
    "mu0_Nmm": ("intermediate", "mu0"),
    "increase": ("intermediate", "increase"),
    "ratio_flexure_C1": ("ratio", "C1:cfrp_flexure"),
    "ratio_flexure_C2": ("ratio", "C2:cfrp_flexure"),
    "ratio_xi": ("ratio", "C1:cfrp_xi_limit"),
    "ratio_increase": ("ratio", "C1:cfrp_capacity_increase"),
}


def _check_expected_self_consistency(expected: Mapping) -> None:
    """期望表内部：公式链独立求值 vs 发布期望值；手工真值 vs 全精度值。"""
    tolerance = expected["tolerance"]
    computed = (expected.get("derivation") or {}).get("computed") or {}
    lines = expected["lines"]
    problems: List[str] = []
    for key, (kind, anchor) in _DERIVATION_ANCHORS.items():
        if key not in computed:
            continue
        target = None
        for line in lines:
            if kind == "intermediate" and anchor in (line.get("intermediates") or {}):
                target = line["intermediates"][anchor]
                if line.get("scenario_id") == "C1":
                    break
            elif kind == "ratio" and anchor == "%s:%s" % (line.get("scenario_id"), line.get("item_id")):
                target = line.get("ratio")
                break
        if not _is_number(target):
            problems.append("%s 在 lines 中找不到锚点" % key)
            continue
        if not _within(computed[key], target, tolerance):
            problems.append("%s 公式链=%r 发布期望=%r" % (key, computed[key], target))
        if kind == "intermediate" and key in ("x", "psi_f", "mu_Nmm"):
            manual_key = {"x": "x_mm", "psi_f": "psi_f", "mu_Nmm": "Mu_kNm"}[key]
            manual_value = (expected.get("manual_check") or {}).get(manual_key)
            manual_tol = (expected.get("manual_check") or {}).get("rel_tolerance")
            published = target / 1e6 if key == "mu_Nmm" else target
            if _is_number(manual_value) and _is_number(manual_tol):
                abs_diff, rel_diff = _diff(manual_value, published)
                if abs_diff > manual_tol and rel_diff > manual_tol:
                    problems.append("手工真值 %s=%r 与全精度 %r 差值超 %.4f"
                                    % (manual_key, manual_value, published, manual_tol))
    if problems:
        raise InputInvalid("input.expected", "期望表自相矛盾：%s" % "；".join(problems),
                           expected="公式链与发布期望一致（1e-9）", actual=problems)


def _validate_schemas(case: Mapping, book: Mapping, verify: Mapping) -> None:
    try:
        import jsonschema  # 仅 dev 依赖；缺失即拒绝复核，不降级为「跳过」
    except ImportError as exc:  # pragma: no cover - 环境缺失分支
        raise InputInvalid(
            "input.schema", "缺少 jsonschema（dev 依赖）：无法做 schema 复核，拒绝放行",
            expected="jsonschema>=4.0", actual="未安装") from exc
    for name, document in ((CASE_SCHEMA_NAME, case), (BOOK_SCHEMA_NAME, book),
                           (VERIFY_SCHEMA_NAME, verify)):
        schema_path = SCHEMA_DIR / name
        if not schema_path.is_file():
            raise InputInvalid("input.schema", "schema 文件缺失：%s" % schema_path)
        try:
            schema = json.loads(schema_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:  # pragma: no cover - 仓内损坏
            raise InputInvalid("input.schema", "schema 读取失败 %s：%s" % (name, exc)) from exc
        errors = sorted(jsonschema.Draft7Validator(schema).iter_errors(document),
                        key=lambda err: list(err.path))
        if errors:
            first = errors[0]
            where = "/".join(str(part) for part in first.path) or "<root>"
            raise InputInvalid(
                "input.schema", "%s 未通过 schema：%s @ %s" % (name, first.message, where),
                expected="符合 %s" % name,
                actual={"errors": len(errors), "first": {"path": where, "message": first.message}})


# ---------------------------------------------------------------------------
# 复核器
# ---------------------------------------------------------------------------
def _project_line(line: Mapping) -> Dict[str, Any]:
    governing = line.get("governing") or {}
    return {
        "line_key": line.get("line_key"),
        "section_id": line.get("section_id"),
        "item_id": line.get("item_id"),
        "scenario_id": governing.get("scenario_id"),
        "kind": line.get("kind"),
    }


def _project_section(section: Mapping) -> Dict[str, Any]:
    return {
        "section_id": section.get("section_id"),
        "kind": section.get("kind"),
        "line_keys": list(section.get("line_keys") or []),
    }


def _project_scenario(scenario: Mapping) -> Dict[str, Any]:
    return {
        "scenario_id": scenario.get("scenario_id"),
        "label": scenario.get("label"),
        "active": scenario.get("active"),
        "governing": scenario.get("governing"),
        "controlling_line_key": scenario.get("controlling_line_key"),
        "max_ratio": scenario.get("max_ratio"),
        "verdict": scenario.get("verdict"),
    }


class Review:
    def __init__(self, case: Mapping, book: Mapping, verify: Mapping,
                 expected: Mapping, case_path: Path, book_path: Path,
                 verify_path: Path, dir_path: Path) -> None:
        self.case = case
        self.book = book
        self.verify = verify
        self.expected = expected
        self.case_path = case_path
        self.book_path = book_path
        self.verify_path = verify_path
        self.dir_path = dir_path
        self.tolerance = expected["tolerance"]
        self.case_id = expected["case_id"]
        self.checks: List[Check] = []
        self._snapshot = self._take_snapshot()

    # -- 只读自证 ---------------------------------------------------------
    def _take_snapshot(self) -> Dict[str, Any]:
        files = {}
        for path in (self.case_path, self.book_path, self.verify_path):
            stat = path.stat()
            files[str(path)] = {
                "sha256": file_sha256(path),
                "size": stat.st_size,
                "mtime_ns": stat.st_mtime_ns,
            }
        return {
            "files": files,
            "entries": sorted(item.name for item in self.dir_path.iterdir()),
        }

    def attest_read_only(self, check_id: str = "readonly.self") -> Check:
        after = self._take_snapshot()
        problems: List[str] = []
        for name, before in self._snapshot["files"].items():
            current = after["files"].get(name)
            if current != before:
                problems.append("输入文件被改动：%s" % name)
        if after["entries"] != self._snapshot["entries"]:
            problems.append("目录条目变化：%s → %s"
                            % (self._snapshot["entries"], after["entries"]))
        return Check(
            id=check_id,
            status="fail" if problems else "pass",
            expected={"inputs_unchanged": True, "no_new_files": True},
            actual={"inputs_unchanged": not any("输入文件" in p for p in problems),
                    "no_new_files": not any("目录条目" in p for p in problems)},
            note="；".join(problems) if problems else "运行前后输入文件与目录条目一致（只读自证）",
        )

    # -- 通用 -------------------------------------------------------------
    def _record(self, check: Check) -> None:
        self.checks.append(check)

    # -- 各项复核 ---------------------------------------------------------
    def check_identity(self) -> Check:
        expected = {
            "case_id": self.case_id,
            "book_id": self.expected["book_id"],
            "module": self.expected["module"],
            "module_version": self.expected["module_version"],
        }
        actual = {
            "case.case_id": self.case.get("case_id"),
            "book.book_id": self.book.get("book_id"),
            "book.case_ref.case_id": (self.book.get("case_ref") or {}).get("case_id"),
            "book.module.slug": (self.book.get("module") or {}).get("slug"),
            "book.module.version": (self.book.get("module") or {}).get("version"),
            "verify.case_ref.case_id": (self.verify.get("case_ref") or {}).get("case_id"),
            "verify.book_ref.book_id": (self.verify.get("book_ref") or {}).get("book_id"),
        }
        problems = []
        if actual["case.case_id"] != expected["case_id"]:
            problems.append("case.case_id")
        if actual["book.case_ref.case_id"] != expected["case_id"]:
            problems.append("book.case_ref.case_id")
        if actual["verify.case_ref.case_id"] != expected["case_id"]:
            problems.append("verify.case_ref.case_id")
        if actual["book.book_id"] != expected["book_id"]:
            problems.append("book.book_id")
        if actual["verify.book_ref.book_id"] != expected["book_id"]:
            problems.append("verify.book_ref.book_id")
        if actual["book.module.slug"] != expected["module"]:
            problems.append("book.module.slug")
        if actual["book.module.version"] != expected["module_version"]:
            problems.append("book.module.version")
        return Check("identity.case", "fail" if problems else "pass", expected, actual,
                     ("不一致：%s" % ", ".join(problems)) if problems else "算例/册/器官标识一致")

    def check_published_hashes(self) -> Check:
        """这本册子是否就是期望表所描述的那一本（发布物身份，不是内部自洽）。"""
        expected = {
            "case_content_hash": self.expected["artifacts"]["case_content_hash"],
            "book_hash": self.expected["artifacts"]["book_hash"],
        }
        actual = {
            "case_content_hash": case_content_hash(self.case),
            "book_hash": book_hash(self.book),
        }
        problems = [name for name in expected if expected[name] != actual[name]]
        return Check("identity.published_hashes", "fail" if problems else "pass",
                     expected, actual,
                     ("与期望表发布的哈希不一致：%s" % ", ".join(problems)) if problems
                     else "case/book 哈希 = 期望表发布的 R2.2b 产物")

    def check_case_hash(self) -> Check:
        """integrity：case 内容哈希的独立重算 vs 册/verify 内声明（内部自洽）。"""
        recomputed = case_content_hash(self.case)
        actual = {
            "recomputed": recomputed,
            "book.case_ref.case_content_hash": (self.book.get("case_ref") or {}).get("case_content_hash"),
            "verify.case_ref.case_content_hash": (self.verify.get("case_ref") or {}).get("case_content_hash"),
            "verify.case_ref.current_case_hash": (self.verify.get("case_ref") or {}).get("current_case_hash"),
        }
        problems = [name for name, value in actual.items() if value != recomputed]
        return Check("integrity.case_content_hash", "fail" if problems else "pass",
                     recomputed, actual,
                     ("不一致：%s" % ", ".join(problems)) if problems
                     else "整份 case 独立重算 = 册内声明 = verify 重算（未 stale）")

    def check_book_hash(self) -> Check:
        """integrity：book_hash 的独立重算 vs 册/verify 内声明（篡改检测）。"""
        recomputed = book_hash(self.book)
        actual = {
            "recomputed": recomputed,
            "book.integrity.book_hash": (self.book.get("integrity") or {}).get("book_hash"),
            "verify.integrity.book_hash_expected": (self.verify.get("integrity") or {}).get("book_hash_expected"),
            "verify.integrity.book_hash_actual": (self.verify.get("integrity") or {}).get("book_hash_actual"),
            "verify.book_ref.book_hash": (self.verify.get("book_ref") or {}).get("book_hash"),
        }
        problems = [name for name, value in actual.items() if value != recomputed]
        return Check("integrity.book_hash", "fail" if problems else "pass",
                     recomputed, actual,
                     ("不一致：%s" % ", ".join(problems)) if problems
                     else "book_hash（lines/sections/summary/scenarios）独立重算五处一致")

    def check_line_hashes(self) -> Check:
        lines = self.book.get("lines") or []
        declared = {}
        for entry in (self.book.get("integrity") or {}).get("line_hashes") or []:
            if isinstance(entry, Mapping):
                declared[entry.get("line_key")] = entry.get("sha256")
        expected = {str(line.get("line_key")): line_hash(line) for line in lines}
        sorted_expected = [{"line_key": key, "sha256": expected[key]} for key in sorted(expected)]
        problems = []
        for key in sorted(expected):
            if key not in declared:
                problems.append("%s 未声明哈希" % key)
            elif declared[key] != expected[key]:
                problems.append("%s 哈希不一致" % key)
        for key in sorted(set(declared) - set(expected)):
            problems.append("%s 声明了不存在的行" % key)
        actual = {
            "lines": len(lines),
            "declared": len(declared),
            "line_hashes": sorted_expected,
        }
        return Check("integrity.line_hashes", "fail" if problems else "pass",
                     {"count": len(declared), "scope": "逐行 canonical_json 重算"},
                     actual,
                     "；".join(problems[:3]) if problems else "%d 行逐行哈希全部一致" % len(expected))

    def check_verify_id(self) -> Check:
        expected = verify_id_for(self.case_id, book_hash(self.book))
        actual = self.verify.get("verify_id")
        return Check("integrity.verify_id", "fail" if actual != expected else "pass",
                     expected, actual,
                     "verify_id 由独立重算的 book_hash 前 12 位构成" if actual == expected
                     else "verify_id 与重算 book_hash 不符")

    def check_book_status(self) -> Check:
        actual = self.book.get("status")
        return Check("status.book_verified", "fail" if actual != "verified" else "pass",
                     "verified", actual,
                     "册已发布为 verified" if actual == "verified" else "册未发布为 verified")

    def check_verify_status(self) -> Check:
        expected = {"verdict": "passed", "exit_code": 0, "reasons": []}
        actual = {
            "verdict": self.verify.get("verdict"),
            "exit_code": self.verify.get("exit_code"),
            "reasons": self.verify.get("reasons"),
        }
        difference = _first_difference(expected, actual, self.tolerance, [])
        return Check("status.verify_passed", "fail" if difference else "pass",
                     expected, actual,
                     _note_difference(difference, "verify 结论：")
                     if difference else "verify 结论 passed / exit 0 / 无 reasons")

    def check_gate(self, gate: str) -> Check:
        actual = (self.verify.get(gate) or {}).get("status")
        return Check("gate.%s" % gate, "fail" if actual != "pass" else "pass",
                     "pass", actual,
                     "四门之一 %s 未 pass" % gate if actual != "pass" else "%s 门 pass" % gate)

    def check_not_checks(self) -> Check:
        raw = self.verify.get("not_checks")
        actual = list(raw or [])
        expected = list(self.expected["not_checks"])
        ok = len(actual) == len(set(actual)) and set(actual) == set(expected)
        return Check("not_checks.set", "fail" if not ok else "pass",
                     sorted(expected), sorted(actual),
                     "not_checks 三项齐全且如实" if ok else "not_checks 缺失/改写/夹带")

    def check_summary(self) -> Check:
        expected = dict(self.expected["summary"])
        actual = {"book.summary": self.book.get("summary"),
                  "verify.summary": self.verify.get("summary")}
        problems = []
        for name in ("book.summary", "verify.summary"):
            got = actual[name]
            if not isinstance(got, Mapping):
                problems.append("%s 不是对象" % name)
                continue
            difference = _first_difference(expected, got, self.tolerance, [])
            if difference:
                problems.append("%s.%s expected=%r actual=%r"
                                % (name, difference["field"], difference["expected"],
                                   difference["actual"]))
        return Check("structure.summary", "fail" if problems else "pass",
                     expected, actual,
                     "；".join(problems[:3]) if problems
                     else "册级与 verify 汇总均为 {8,0,6,2,8,0,0}")

    def check_sections(self) -> Check:
        expected = [dict(item) for item in self.expected["sections"]]
        actual = [_project_section(item) for item in self.book.get("sections") or []]
        return Check("structure.sections", "fail" if actual != expected else "pass",
                     expected, actual,
                     "4 章节（2 check + 2 narrative）与期望一致" if actual == expected
                     else "章节集合/顺序/line_keys 与期望不一致")

    def check_line_keys(self) -> Check:
        expected = [
            {"line_key": line["line_key"], "section_id": line["section_id"],
             "item_id": line["item_id"], "scenario_id": line["scenario_id"],
             "kind": line["kind"]}
            for line in self.expected["lines"]
        ]
        actual = [_project_line(line) for line in self.book.get("lines") or []]
        return Check("structure.line_keys", "fail" if actual != expected else "pass",
                     expected, actual,
                     "8 行（6 check + 2 narrative）与期望一致" if actual == expected
                     else "行键/归属/类型与期望不一致")

    def check_narratives(self) -> Check:
        by_key = {line.get("line_key"): line for line in self.book.get("lines") or []}
        expected = []
        actual = []
        problems = []
        for spec in self.expected["lines"]:
            if spec.get("kind") != "narrative":
                continue
            forbid = list(spec.get("forbid_fields") or [])
            expected.append({"line_key": spec["line_key"], "forbid_fields": forbid,
                             "warnings_contains": spec.get("warnings_contains")})
            line = by_key.get(spec["line_key"]) or {}
            present = [name for name in forbid if name in line]
            warnings = [str(item) for item in line.get("warnings") or []]
            needle = spec.get("warnings_contains")
            warning_ok = any(needle in item for item in warnings) if needle else True
            actual.append({"line_key": spec["line_key"], "present_forbidden": present,
                           "warnings_ok": warning_ok})
            if present or not warning_ok:
                problems.append("%s present=%s warnings_ok=%s"
                                % (spec["line_key"], present, warning_ok))
        return Check("structure.narrative", "fail" if problems else "pass",
                     expected, actual,
                     "；".join(problems) if problems
                     else "narrative 行无 result/limit/ratio，warnings 含 activated=false")

    def check_scenarios(self) -> Check:
        expected = [dict(item) for item in self.expected["scenarios"]]
        actual = [_project_scenario(item) for item in self.book.get("scenarios") or []]
        problems = []
        if len(actual) != len(expected):
            problems.append("工况数 %d ≠ %d" % (len(actual), len(expected)))
        for want, got in zip(expected, actual):
            if want["scenario_id"] != got["scenario_id"]:
                problems.append("工况顺序/ID：%r ≠ %r" % (got["scenario_id"], want["scenario_id"]))
                continue
            for field_name in ("label", "active", "governing", "controlling_line_key", "verdict"):
                if want[field_name] != got[field_name]:
                    problems.append("%s.%s expected=%r actual=%r"
                                    % (want["scenario_id"], field_name,
                                       want[field_name], got[field_name]))
            if not (_is_number(got["max_ratio"]) and _within(want["max_ratio"], got["max_ratio"], self.tolerance)):
                problems.append("%s.max_ratio expected=%r actual=%r"
                                % (want["scenario_id"], want["max_ratio"], got["max_ratio"]))
        verify_scenarios = self.verify.get("scenarios") or {}
        wanted_governing = sorted(self.expected["governing_scenario_ids"])
        for field_name in ("governing_expected", "governing_observed"):
            got = sorted(verify_scenarios.get(field_name) or [])
            if got != wanted_governing:
                problems.append("verify.scenarios.%s expected=%r actual=%r"
                                % (field_name, wanted_governing, got))
        return Check("structure.scenarios", "fail" if problems else "pass",
                     expected, actual,
                     "；".join(problems[:3]) if problems
                     else "C1 控制行=xi / C2 控制行=flexure / 总控制工况=C2")

    def check_governing_lines(self) -> Check:
        expected = sorted(self.expected["governing_line_keys"])
        actual = sorted(line.get("line_key") for line in self.book.get("lines") or []
                        if (line.get("governing") or {}).get("is_governing") is True)
        return Check("structure.governing_lines", "fail" if actual != expected else "pass",
                     expected, actual,
                     "governing 标记仅在 C1-xi 与 C2-flexure 两行" if actual == expected
                     else "governing 标记与期望不一致")

    def check_clause_metadata(self) -> Check:
        wanted = self.expected["clause_reviews"]
        allowed_clauses = set(self.expected["clause_ids_in_book"])
        problems = []
        seen = set()
        basis_rows = []
        for line in self.book.get("lines") or []:
            basis = line.get("basis") or {}
            refs = list(line.get("clause_refs") or [])
            seen.update(refs)
            clause = basis.get("clause")
            row = {"line_key": line.get("line_key"),
                   "basis.clause": clause,
                   "review_status": basis.get("review_status"),
                   "reviewed_on": basis.get("reviewed_on"),
                   "review_ref": basis.get("review_ref")}
            basis_rows.append(row)
            spec = None
            for candidate in wanted.values():
                if candidate["clause"] == clause:
                    spec = candidate
                    break
            if spec is None:
                problems.append("%s basis.clause=%r 不在期望 6 条内" % (line.get("line_key"), clause))
                continue
            if basis.get("review_status") != spec["review_status"]:
                problems.append("%s review_status=%r" % (line.get("line_key"), basis.get("review_status")))
            if basis.get("reviewed_on") != spec["reviewed_on"]:
                problems.append("%s reviewed_on=%r" % (line.get("line_key"), basis.get("reviewed_on")))
            ref = str(basis.get("review_ref") or "")
            if spec["review_ref_contains"] not in ref:
                problems.append("%s review_ref 未指向 %s" % (line.get("line_key"), spec["review_ref_contains"]))
            if "checked_date=2026-10-05" not in ref:
                problems.append("%s review_ref 缺 checked_date=2026-10-05" % line.get("line_key"))
            if "建标库" not in ref:
                problems.append("%s review_ref 缺 channel=建标库" % line.get("line_key"))
        if seen != allowed_clauses:
            missing = sorted(allowed_clauses - seen)
            extra = sorted(seen - allowed_clauses)
            if missing:
                problems.append("clause_refs 未覆盖：%s" % ", ".join(missing))
            if extra:
                problems.append("clause_refs 多出：%s" % ", ".join(extra))
        expected = {
            "clauses": sorted(allowed_clauses),
            "review_status": "verified",
            "reviewed_on": "2026-10-05",
            "review_ref_contains": "gb50367-2013.json#<clause_id>（status=已核对，checked_date=2026-10-05，channel=建标库…）",
        }
        return Check("clauses.review_metadata", "fail" if problems else "pass",
                     expected, {"basis": basis_rows, "clause_refs": sorted(seen)},
                     "；".join(problems[:3]) if problems
                     else "6 条入册条款的 review_status/review_ref/reviewed_on 均可回溯器官 data")

    def check_forbidden_clauses(self) -> Check:
        forbidden = list(self.expected["forbidden_clause_ids"])
        haystack = json.dumps({"book": self.book, "verify": self.verify}, ensure_ascii=False)
        hits = [name for name in forbidden if name in haystack]
        return Check("clauses.forbidden_absent", "fail" if hits else "pass",
                     {"absent": forbidden}, {"present": hits},
                     "待核对条款进入计算路径：%s" % ", ".join(hits) if hits
                     else "待核对条款（JGJ145-2013-6.3）未进入计算路径")

    def check_numeric_line(self, spec: Mapping) -> Check:
        by_key = {line.get("line_key"): line for line in self.book.get("lines") or []}
        line = by_key.get(spec["line_key"])
        expected = {
            "result.value": spec["result"]["value"],
            "limit.value": spec["limit"]["value"],
            "limit.comparator": spec["limit"]["comparator"],
            "ratio": spec["ratio"],
            "verdict": spec["verdict"],
            "governing.scenario_id": spec["governing"]["scenario_id"],
            "governing.is_governing": spec["governing"]["is_governing"],
        }
        actual: Dict[str, Any] = {}
        if line is None:
            actual = {"line": "<不存在>"}
            difference = {"field": "line_key", "expected": spec["line_key"],
                          "actual": "<不存在>", "abs_diff": None, "rel_diff": None}
        else:
            actual = {
                "result.value": (line.get("result") or {}).get("value"),
                "limit.value": (line.get("limit") or {}).get("value"),
                "limit.comparator": (line.get("limit") or {}).get("comparator"),
                "ratio": line.get("ratio"),
                "verdict": line.get("verdict"),
                "governing.scenario_id": (line.get("governing") or {}).get("scenario_id"),
                "governing.is_governing": (line.get("governing") or {}).get("is_governing"),
            }
            difference = _first_difference(
                expected, actual, self.tolerance,
                ["result.value", "limit.value", "ratio"])
        check_id = "numeric.%s.%s" % (spec["scenario_id"], spec["item_id"])
        return Check(check_id, "fail" if difference else "pass",
                     expected, actual,
                     _note_difference(difference) if difference
                     else "结果/限值/比较符/越限比/结论/归属逐项一致")

    def check_intermediates(self, spec: Mapping) -> Check:
        by_key = {line.get("line_key"): line for line in self.book.get("lines") or []}
        line = by_key.get(spec["line_key"])
        expected = dict(spec.get("intermediates") or {})
        actual: Dict[str, Any] = {}
        problems: List[str] = []
        if line is None:
            problems.append("行不存在")
        else:
            stored = {item.get("id"): item.get("value")
                      for item in line.get("intermediates") or [] if isinstance(item, Mapping)}
            for key in expected:
                actual[key] = stored.get(key, "<缺失>")
            difference = _first_difference(expected, actual, self.tolerance, list(expected))
            if difference:
                if difference.get("abs_diff") is None:
                    problems.append("%s expected=%r actual=%r"
                                    % (difference["field"], difference["expected"],
                                       difference["actual"]))
                else:
                    problems.append("%s expected=%r actual=%r rel=%.2e"
                                    % (difference["field"], difference["expected"],
                                       difference["actual"], difference["rel_diff"]))
        check_id = "intermediates.%s.%s" % (spec["scenario_id"], spec["item_id"])
        return Check(check_id, "fail" if problems else "pass",
                     expected, actual,
                     "；".join(problems[:3]) if problems
                     else "%d 个中间量与期望一致" % len(expected))

    def check_markdown(self) -> Check:
        path = self.book_path.parent / ("%s.book.md" % self.case_id)
        expected = {"exists": True, "no_timestamp": True, "no_absolute_path": True}
        if not path.is_file():
            return Check("hygiene.markdown", "fail", expected,
                         {"exists": False, "path": path.name},
                         "Markdown 缺失：%s" % path.name)
        text = path.read_text(encoding="utf-8")
        timestamps = sorted(set(_TIMESTAMP_RE.findall(text)))
        abs_paths = sorted(set(_WIN_ABS_RE.findall(text) + _POSIX_ABS_RE.findall(text)))
        file_uris = sorted(set(_FILE_URI_RE.findall(text)))
        problems = []
        if timestamps:
            problems.append("含时间戳 %r" % timestamps[:3])
        if abs_paths:
            problems.append("含绝对路径 %r" % abs_paths[:3])
        if file_uris:
            problems.append("含 file:// URI")
        actual = {
            "exists": True,
            "path": path.name,
            "sha256": file_sha256(path),
            "timestamps": timestamps[:5],
            "absolute_paths": abs_paths[:5],
            "file_uris": file_uris[:3],
        }
        return Check("hygiene.markdown", "fail" if problems else "pass",
                     expected, actual,
                     "；".join(problems) if problems
                     else "Markdown 无运行时间戳、无盘符/POSIX 绝对路径")

    def check_directory(self) -> Check:
        allowed = set()
        for suffix in ALLOWED_DIR_SUFFIXES:
            allowed.add("%s%s" % (self.case_id, suffix))
        allowed.update(ALLOWED_DIR_ENTRIES)
        entries = sorted(item.name for item in self.dir_path.iterdir())
        extras = [name for name in entries if name not in allowed]
        missing = [name for name in ("%s.book.json" % self.case_id,
                                     "%s.verify.json" % self.case_id) if name not in entries]
        problems = []
        if extras:
            problems.append("多余条目：%s" % ", ".join(extras))
        if missing:
            problems.append("缺发布件：%s" % ", ".join(missing))
        return Check("hygiene.directory", "fail" if problems else "pass",
                     {"allowed": sorted(allowed)}, {"entries": entries},
                     "；".join(problems) if problems
                     else "发布目录只有 case/book/verify/md（+ .staging），无第四种文件名")

    # -- 汇总 -------------------------------------------------------------
    def run(self) -> List[Check]:
        self._record(self.check_identity())
        self._record(self.check_published_hashes())
        self._record(self.check_case_hash())
        self._record(self.check_book_hash())
        self._record(self.check_line_hashes())
        self._record(self.check_verify_id())
        self._record(self.check_book_status())
        self._record(self.check_verify_status())
        for gate in ("clauses", "units", "coverage", "scenarios"):
            self._record(self.check_gate(gate))
        self._record(self.check_not_checks())
        self._record(self.check_summary())
        self._record(self.check_sections())
        self._record(self.check_line_keys())
        self._record(self.check_narratives())
        self._record(self.check_scenarios())
        self._record(self.check_governing_lines())
        self._record(self.check_clause_metadata())
        self._record(self.check_forbidden_clauses())
        for spec in self.expected["lines"]:
            if spec.get("kind") != "check":
                continue
            self._record(self.check_numeric_line(spec))
            self._record(self.check_intermediates(spec))
        self._record(self.check_markdown())
        self._record(self.check_directory())
        self._record(self.attest_read_only())
        return self.checks


# ---------------------------------------------------------------------------
# 输出
# ---------------------------------------------------------------------------
def _report(status: str, checks: Sequence[Check], reviewer: str,
            exit_code: int) -> Dict[str, Any]:
    return {
        "status": status,
        "checks": [check.as_dict() for check in checks],
        "reviewer": reviewer,
        "not_checks": list(NOT_CHECKS),
        "read_only": True,
        "exit_code": exit_code,
        "tool": {"name": TOOL_NAME, "version": TOOL_VERSION},
    }


def _emit(report: Mapping, as_json: bool, paths: Mapping, tolerance: Mapping) -> None:
    if as_json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
        return
    print("%s %s · 只读复核" % (TOOL_NAME, TOOL_VERSION))
    print("case  : %s" % paths.get("case"))
    print("book  : %s" % paths.get("book"))
    print("verify: %s" % paths.get("verify"))
    print("期望表: %s" % paths.get("expected"))
    print("容差  : abs=%s rel=%s" % (tolerance.get("abs", "-"), tolerance.get("rel", "-")))
    print("-" * 78)
    passed = 0
    for entry in report["checks"]:
        mark = "PASS" if entry["status"] == "pass" else "FAIL"
        if entry["status"] == "pass":
            passed += 1
        print("[%s] %-34s %s" % (mark, entry["id"], entry["note"]))
        if entry["status"] != "pass":
            print("       expected: %s" % json.dumps(entry["expected"], ensure_ascii=False))
            print("       actual  : %s" % json.dumps(entry["actual"], ensure_ascii=False))
    print("-" * 78)
    total = len(report["checks"])
    print("结论: %s（exit=%d）· %d/%d 项通过"
          % (report["status"].upper(), report["exit_code"], passed, total))
    print("未检查（not_checks）: %s" % " / ".join(report["not_checks"]))
    print("本工具只读：不写文件、不调用 book build/book verify/器官 evaluate；"
          "复核结论须由非作者复核人签署。")


def _parse_args(argv: Optional[Sequence[str]]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="review_book.py",
        description="speccalc R2.2c 只读复核工具：把已发布计算册与独立期望表逐项对账",
    )
    parser.add_argument("--case", required=True, help="calculation-case JSON（复核输入）")
    parser.add_argument("--book", required=True, help="已发布 calculation-book JSON")
    parser.add_argument("--verify", required=True, help="book-verify JSON")
    parser.add_argument("--expected", help="独立期望表；缺省=docs/r2-cfrp-expected-values.json")
    parser.add_argument("--dir", help="发布目录（缺省=book 所在目录），用于目录白名单检查")
    parser.add_argument("--reviewer", default="", help="复核人姓名（可空；工具不代签）")
    parser.add_argument("--json", action="store_true", help="机器可读输出")
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = _parse_args(argv)
    expected_path = Path(args.expected) if args.expected else REPO_ROOT / DEFAULT_EXPECTED
    case_path = Path(args.case)
    book_path = Path(args.book)
    verify_path = Path(args.verify)
    dir_path = Path(args.dir) if args.dir else book_path.resolve().parent

    paths = {"case": str(case_path), "book": str(book_path),
             "verify": str(verify_path), "expected": str(expected_path)}
    tolerance: Mapping = {}

    try:
        expected = load_expected(expected_path)
        tolerance = expected["tolerance"]
        case = _load_json(case_path, "case", "input.files")
        book = _load_json(book_path, "book", "input.files")
        verify = _load_json(verify_path, "verify", "input.files")
        if not dir_path.is_dir():
            raise InputInvalid("input.files", "发布目录不存在：%s" % dir_path,
                               expected="目录", actual=str(dir_path))
        _validate_schemas(case, book, verify)
    except InputInvalid as exc:
        checks = [Check(exc.check_id, "fail", exc.expected, exc.actual, exc.message)]
        report = _report("invalid", checks, args.reviewer, EXIT_INPUT)
        _emit(report, args.json, paths, tolerance)
        return EXIT_INPUT

    review = Review(case, book, verify, expected, case_path, book_path, verify_path, dir_path)
    checks = review.run()
    failed = [check for check in checks if check.status != "pass"]
    status = "fail" if failed else "pass"
    exit_code = EXIT_FAIL if failed else EXIT_OK
    report = _report(status, checks, args.reviewer, exit_code)
    _emit(report, args.json, paths, expected["tolerance"])
    return exit_code


if __name__ == "__main__":
    sys.exit(main())