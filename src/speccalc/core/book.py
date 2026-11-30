"""R2.1a 产品层：计算算例（case）与计算册（book）构建。

本模块只做产品层职责：case 读写、单位/精度、行组装（章节 / 稳定行号 /
控制工况汇总）、完整性哈希与 staging 输出。**公式、查表数值、条款映射与
公式 IR 由器官提供**（``CalculationRecord.evidence["book_line"]``），
产品层只搬移、不计算。

本切片只支持 ``formwork-scaffold`` 器官的 M-1（不组合风立杆稳定）+ calc 模式。
``book build`` 只写 ``<out>/.staging/<case_id>.book.json``，不写最终
``<out>/<case_id>.book.json``，也不提供 verified/accepted/final 状态；
最终发布由 R2.1b 的 :mod:`speccalc.core.book_verify` 在独立重算通过后完成。
"""

from __future__ import annotations

import hashlib
import importlib
import json
import math
import os
import re
import unicodedata
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Mapping, Optional, Sequence

from speccalc.core.basis import Basis
from speccalc.core.ledger import (
    EXIT_BLOCKED,
    EXIT_OK,
    ContractError,
)
from speccalc.core.registry import get

CASE_SCHEMA_VERSION = "speccalc.r2.case/1"
BOOK_SCHEMA_VERSION = "speccalc.r2.book/1"

SUPPORTED_SLUG = "formwork-scaffold"
SUPPORTED_SLUGS = ("formwork-scaffold", "member-strengthening")
SUPPORTED_SECTION = "M-1"
SUPPORTED_SCENARIO = "C1"
SUPPORTED_MODULES = ("M-1",)

MEMBER_PARAM_ALIASES = {
    "b": "b_width",
    "h": "h_depth",
    "fc": "fc_design",
    "As": "as_rebar",
    "fy": "fy_rebar",
    "Afe": "afe_cfrp",
    "Ecf": "ecf_cfrp",
    "M0": "m0_preload",
    "M": "m_design",
    "ff": "ff_cfrp",
    "ef": "ef_cfrp",
    "as": "as_cover",
    "xi_b": "xi_b",
    "Es": "es_rebar",
}
MEMBER_REQUIRED_PARAMS = tuple(MEMBER_PARAM_ALIASES.values())
MEMBER_SECTIONS = {
    "CF-1": "check",
    "CF-2": "narrative",
}
MEMBER_MODULE = "cfrp_beam_flexure"

DIMENSIONS = (
    "length", "area", "force", "stress", "moment",
    "line_load", "surface_load", "ratio", "count",
)
DIMENSION_UNITS = {
    "length": "mm",
    "area": "mm2",
    "force": "kN",
    "stress": "N/mm2",
    "moment": "kN.m",
    "line_load": "kN/m",
    "surface_load": "kN/m2",
    "ratio": "-",
    "count": "-",
}

MEMBER_SCENARIO_SECTION_SUFFIX = {"CF-1": "CF1", "CF-2": "CF2"}

CASE_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{2,63}$")
PARAM_ID_RE = re.compile(r"^[a-z][a-z0-9_]{1,63}$")
SECTION_RE = re.compile(r"^[A-Z][A-Z0-9-]{0,15}$")
SEMVER_RE = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+$")
_RESERVED_STEMS = frozenset(
    ["CON", "PRN", "AUX", "NUL"]
    + ["COM%d" % index for index in range(1, 10)]
    + ["LPT%d" % index for index in range(1, 10)]
)

M1_REQUIRED_PARAMS = (
    "build_height", "step", "long_spacing", "cross_spacing",
    "rows", "wall_tie", "pipe_spec", "gk_struct",
    "board_load", "board_layers", "rail_load",
    "safety_net_load", "live_load",
)

_DEFAULT_SAMPLE = Path("samples") / "formwork-scaffold" / "calc-example.json"


class BookDeliveryFailed(Exception):
    """交付不通过（rc 1），且本切片不写半本。"""


@dataclass(frozen=True)
class BuildResult:
    exit_code: int
    book: Optional[dict]
    staged_path: Optional[Path]
    message: str


# ---------------------------------------------------------------------------
# 通用：确定性 JSON / 哈希
# ---------------------------------------------------------------------------
def canonical_json(data: Any) -> str:
    """契约统一序列化：UTF-8、NFC、键排序、无空白。"""
    text = json.dumps(data, ensure_ascii=False, sort_keys=True,
                      separators=(",", ":"))
    return unicodedata.normalize("NFC", text)


def _sha256_hex(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def case_content_hash(case: Mapping) -> str:
    """契约 §2.7：整份 case（含注释字段）的规范化哈希。"""
    return "sha256:" + _sha256_hex(canonical_json(case))


def line_hash(line: Mapping) -> str:
    return _sha256_hex(canonical_json(line))


def book_hash(book: Mapping) -> str:
    """契约 §3.3：lines（排序）+ sections + summary + scenarios。"""
    payload = {
        "lines": sorted(book["lines"], key=lambda item: item["line_key"]),
        "sections": book["sections"],
        "summary": book["summary"],
        "scenarios": book["scenarios"],
    }
    return "sha256:" + _sha256_hex(canonical_json(payload))


# ---------------------------------------------------------------------------
# case 校验 / 构造
# ---------------------------------------------------------------------------
def _fail(message: str) -> None:
    raise ValueError(message)


def _is_reserved_stem(name: str) -> bool:
    stem = str(name).upper().split("@", 1)[0].split(".", 1)[0]
    return stem in _RESERVED_STEMS


def _validate_case_id(name: Any, where: str) -> str:
    if not isinstance(name, str) or not CASE_ID_RE.match(name):
        _fail("%s 非法（要求 ^[A-Za-z0-9][A-Za-z0-9._-]{2,63}$）：%r"
              % (where, name))
    if _is_reserved_stem(name):
        _fail("%s 是 Windows 保留设备名：%r" % (where, name))
    return name


def _finite_number(value: Any, where: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        _fail("%s 必须是数值：%r" % (where, value))
    number = float(value)
    if not math.isfinite(number):
        _fail("%s 必须是有限数值：%r" % (where, value))
    return number


def _require_mapping(value: Any, where: str) -> Mapping:
    if not isinstance(value, Mapping):
        _fail("%s 必须是对象" % where)
    return value


def _require_list(value: Any, where: str, minimum: int = 1) -> list:
    if not isinstance(value, list) or len(value) < minimum:
        _fail("%s 必须是至少 %d 项的数组" % (where, minimum))
    return value


def _scenario_sections(scenario_id: str) -> dict:
    """工况（C1）→ 该工况的章节映射（CF-1→C1-CF1、CF-2→C1-CF2）。"""
    return {base: "%s-%s" % (scenario_id, suffix)
            for base, suffix in MEMBER_SCENARIO_SECTION_SUFFIX.items()}


def _is_legacy_member_layout(sections: Sequence) -> bool:
    ids = [section.get("section_id") for section in sections
           if isinstance(section, Mapping)]
    return ids == list(MEMBER_SECTIONS)


def _validate_member_scenarios(scenarios: Sequence,
                               param_by_id: Mapping) -> None:
    """case 级工况校验：ID/标签/active/overrides 只覆盖已声明参数。"""
    seen = set()
    active = 0
    for index, scenario in enumerate(scenarios):
        scenario = _require_mapping(scenario, "scenarios[%d]" % index)
        scenario_id = scenario.get("scenario_id")
        if not isinstance(scenario_id, str) or not SECTION_RE.match(scenario_id):
            _fail("scenarios[%d].scenario_id 非法：%r" % (index, scenario_id))
        if scenario_id in seen:
            _fail("scenarios.scenario_id 重复：%s" % scenario_id)
        seen.add(scenario_id)
        for derived in _scenario_sections(scenario_id).values():
            if not SECTION_RE.match(derived):
                _fail("scenarios[%s].scenario_id 过长，派生章节 ID 非法：%r"
                      % (scenario_id, derived))
        if not isinstance(scenario.get("label"), str) or not scenario["label"].strip():
            _fail("scenarios[%s].label 不得为空" % scenario_id)
        if not isinstance(scenario.get("active"), bool):
            _fail("scenarios[%s].active 必须是布尔值" % scenario_id)
        overrides = scenario.get("overrides")
        if overrides is not None:
            overrides = _require_mapping(
                overrides, "scenarios[%s].overrides" % scenario_id)
            if not overrides:
                _fail("scenarios[%s].overrides 不得为空" % scenario_id)
            for param_id, value in overrides.items():
                if not isinstance(param_id, str):
                    _fail("scenarios[%s].overrides 参数 ID 非法：%r"
                          % (scenario_id, param_id))
                param = param_by_id.get(param_id)
                if param is None:
                    _fail("scenarios[%s].overrides 覆盖未声明参数：%r"
                          % (scenario_id, param_id))
                if param["type"] == "quantity":
                    _finite_number(
                        value, "scenarios[%s].overrides[%s]"
                        % (scenario_id, param_id))
                elif (not isinstance(value, str)
                      or value not in param["allowed_values"]):
                    _fail("scenarios[%s].overrides[%s] 必须是 allowed_values "
                          "中的字符串" % (scenario_id, param_id))
        if scenario["active"] is True:
            active += 1
    if active == 0:
        _fail("case.scenarios 至少要有 1 个 active 工况")


def _validate_member_section_entry(section: Any, index: int,
                                   expected_kind: str,
                                   expected_id: str) -> None:
    section = _require_mapping(section, "sections[%d]" % index)
    section_id = section.get("section_id")
    if not isinstance(section_id, str) or not SECTION_RE.match(section_id):
        _fail("sections[%d].section_id 非法：%r" % (index, section_id))
    if section_id != expected_id:
        _fail("sections[%d].section_id 必须为 %s，得到 %r"
              % (index, expected_id, section_id))
    if section.get("kind") != expected_kind:
        _fail("章节 %s kind 必须为 %s" % (expected_id, expected_kind))
    if not isinstance(section.get("title"), str) or not section["title"].strip():
        _fail("sections[%d].title 不得为空" % index)


def _validate_legacy_member_sections(sections: Sequence,
                                     scenarios: Sequence) -> None:
    """单工况旧布局：CF-1/CF-2，仅 C1、active、无 overrides。"""
    if len(scenarios) != 1:
        _fail("单工况 CF 章节必须恰有 1 个工况（C1），得到 %d 个"
              % len(scenarios))
    scenario = _require_mapping(scenarios[0], "scenarios[0]")
    if scenario.get("scenario_id") != SUPPORTED_SCENARIO:
        _fail("本切片只支持工况 %s，得到 %r"
              % (SUPPORTED_SCENARIO, scenario.get("scenario_id")))
    if scenario.get("active") is not True:
        _fail("工况 %s 必须 active=true" % SUPPORTED_SCENARIO)
    if scenario.get("overrides"):
        _fail("单工况 CF 章节不支持工况 overrides")
    if len(sections) != len(MEMBER_SECTIONS):
        _fail("member-strengthening 必须恰有 %d 个章节（CF-1/CF-2），得到 %d 个"
              % (len(MEMBER_SECTIONS), len(sections)))
    seen = set()
    for index, section in enumerate(sections):
        section = _require_mapping(section, "sections[%d]" % index)
        section_id = section.get("section_id")
        if section_id not in MEMBER_SECTIONS:
            _fail("本切片只支持章节 CF-1/CF-2，得到 %r" % (section_id,))
        if section_id in seen:
            _fail("sections.section_id 重复：%s" % section_id)
        seen.add(section_id)
        _validate_member_section_entry(sections[index], index,
                                       MEMBER_SECTIONS[section_id], section_id)
    if seen != set(MEMBER_SECTIONS):
        _fail("member-strengthening 章节必须为 CF-1 与 CF-2")


def _validate_member_scenario_sections(sections: Sequence,
                                       scenarios: Sequence) -> None:
    """多工况布局：每个工况分块，C<n>-CF1（check）+ C<n>-CF2（narrative）。"""
    expected = []
    for scenario in scenarios:
        scenario_id = scenario["scenario_id"]
        for base in MEMBER_SECTIONS:
            expected.append(("%s-%s" % (scenario_id,
                                        MEMBER_SCENARIO_SECTION_SUFFIX[base]),
                             MEMBER_SECTIONS[base]))
    if len(sections) != len(expected):
        _fail("多工况 case 必须恰有 %d 个章节（每工况 CF1+CF2），得到 %d 个"
              % (len(expected), len(sections)))
    for index, (section, (expected_id, expected_kind)) in enumerate(
            zip(sections, expected)):
        _validate_member_section_entry(section, index, expected_kind,
                                       expected_id)


def validate_case(case: Any) -> None:
    """R2.1a 可构建 case 的最小输入门（完整 JSON Schema 由测试独立校验）。"""
    case = _require_mapping(case, "calculation-case")
    if case.get("schema_version") != CASE_SCHEMA_VERSION:
        _fail("case.schema_version 必须为 %s" % CASE_SCHEMA_VERSION)
    _validate_case_id(case.get("case_id"), "case.case_id")

    discipline = case.get("discipline")
    if discipline not in SUPPORTED_SLUGS:
        _fail("本切片只支持 discipline=%s，得到 %r"
              % ("/".join(SUPPORTED_SLUGS), discipline))
    module = _require_mapping(case.get("module"), "case.module")
    if module.get("slug") != discipline:
        _fail("case.module.slug 必须等于 discipline")
    version = module.get("version")
    if not isinstance(version, str) or not SEMVER_RE.match(version):
        _fail("case.module.version 必须是 semver：%r" % (version,))

    standards = _require_list(case.get("standard_versions"),
                              "case.standard_versions")
    seen_standard = set()
    for index, entry in enumerate(standards):
        entry = _require_mapping(entry, "standard_versions[%d]" % index)
        code, version_text = entry.get("code"), entry.get("version")
        if not isinstance(code, str) or not code.strip():
            _fail("standard_versions[%d].code 为空" % index)
        if not isinstance(version_text, str) or not version_text.strip():
            _fail("standard_versions[%d].version 为空" % index)
        key = (code, version_text)
        if key in seen_standard:
            _fail("standard_versions 重复：%s %s" % key)
        seen_standard.add(key)

    units = _require_mapping(case.get("units"), "case.units")
    if units.get("system") != "SI-mm-kN":
        _fail("case.units.system 必须为 SI-mm-kN")
    dimension_units = _require_mapping(units.get("dimension_units"),
                                       "case.units.dimension_units")
    for dimension in DIMENSIONS:
        if dimension_units.get(dimension) != DIMENSION_UNITS[dimension]:
            _fail("case.units.dimension_units[%s] 必须为 %s"
                  % (dimension, DIMENSION_UNITS[dimension]))
    epsilon = units.get("compare_epsilon")
    epsilon = _finite_number(epsilon, "case.units.compare_epsilon")
    if not (0 < epsilon <= 1e-3):
        _fail("case.units.compare_epsilon 必须在 (0, 1e-3]")

    precision = _require_mapping(case.get("precision"), "case.precision")
    if precision.get("rounding") != "half_up":
        _fail("case.precision.rounding 必须为 half_up")
    if precision.get("display_only") is not True:
        _fail("case.precision.display_only 必须为 true")
    decimals = _require_mapping(precision.get("dimension_decimals"),
                                "case.precision.dimension_decimals")
    if not decimals:
        _fail("case.precision.dimension_decimals 不得为空")
    for dimension, places in decimals.items():
        if dimension not in DIMENSIONS:
            _fail("dimension_decimals 未知维度：%r" % (dimension,))
        if isinstance(places, bool) or not isinstance(places, int) or not (0 <= places <= 8):
            _fail("dimension_decimals[%s] 必须是 0–8 整数" % dimension)

    params = _require_list(case.get("params"), "case.params")
    seen_params = set()
    param_by_id = {}
    for index, param in enumerate(params):
        param = _require_mapping(param, "params[%d]" % index)
        param_id = param.get("id")
        if not isinstance(param_id, str) or not PARAM_ID_RE.match(param_id):
            _fail("params[%d].id 非法：%r" % (index, param_id))
        if param_id in seen_params:
            _fail("params.id 重复：%s" % param_id)
        seen_params.add(param_id)
        param_type = param.get("type")
        if param_type not in ("quantity", "selector"):
            _fail("params[%s].type 非法：%r" % (param_id, param_type))
        symbol = param.get("symbol")
        if not isinstance(symbol, str) or not (1 <= len(symbol) <= 24):
            _fail("params[%s].symbol 非法" % param_id)
        source = _require_mapping(param.get("source"), "params[%s].source" % param_id)
        if source.get("kind") not in ("input", "derived", "table", "code_default"):
            _fail("params[%s].source.kind 非法：%r"
                  % (param_id, source.get("kind")))
        if source.get("kind") == "table" and not source.get("ref"):
            _fail("params[%s].source.kind=table 必须给 ref" % param_id)
        if param_type == "quantity":
            dimension = param.get("dimension")
            if dimension not in DIMENSIONS:
                _fail("params[%s].dimension 非法：%r" % (param_id, dimension))
            if param.get("unit") != DIMENSION_UNITS[dimension]:
                _fail("params[%s].unit 必须为 %s"
                      % (param_id, DIMENSION_UNITS[dimension]))
            _finite_number(param.get("value"), "params[%s].value" % param_id)
        else:
            allowed = _require_list(param.get("allowed_values"),
                                    "params[%s].allowed_values" % param_id)
            if any(not isinstance(item, str) or not item for item in allowed):
                _fail("params[%s].allowed_values 必须是字符串数组" % param_id)
            value = param.get("value")
            if not isinstance(value, str) or value not in allowed:
                _fail("params[%s].value 不在 allowed_values：%r"
                      % (param_id, value))
        param_by_id[param_id] = param

    required = (M1_REQUIRED_PARAMS if discipline == "formwork-scaffold"
                else MEMBER_REQUIRED_PARAMS)
    missing = [name for name in required if name not in param_by_id]
    if missing:
        _fail("%s 缺少参数：%s"
              % ("M-1" if discipline == "formwork-scaffold" else discipline,
                 ", ".join(missing)))

    scenarios = _require_list(case.get("scenarios"), "case.scenarios")
    if discipline == "formwork-scaffold":
        if len(scenarios) != 1:
            _fail("本切片只支持 1 个工况（C1），得到 %d 个" % len(scenarios))
        scenario = _require_mapping(scenarios[0], "scenarios[0]")
        if scenario.get("scenario_id") != SUPPORTED_SCENARIO:
            _fail("本切片只支持工况 %s，得到 %r"
                  % (SUPPORTED_SCENARIO, scenario.get("scenario_id")))
        if scenario.get("active") is not True:
            _fail("工况 %s 必须 active=true" % SUPPORTED_SCENARIO)
        if scenario.get("overrides"):
            _fail("本切片不支持工况 overrides")

    sections = _require_list(case.get("sections"), "case.sections")
    if discipline == "formwork-scaffold":
        if len(sections) != 1:
            _fail("本切片只支持 1 个章节（M-1），得到 %d 个" % len(sections))
        section = _require_mapping(sections[0], "sections[0]")
        section_id = section.get("section_id")
        if not isinstance(section_id, str) or not SECTION_RE.match(section_id):
            _fail("sections[0].section_id 非法：%r" % (section_id,))
        if section_id != SUPPORTED_SECTION:
            _fail("本切片只支持章节 %s，得到 %r"
                  % (SUPPORTED_SECTION, section_id))
        if section.get("kind") != "check":
            _fail("M-1 章节 kind 必须为 check")
        if not isinstance(section.get("title"), str) or not section["title"].strip():
            _fail("sections[0].title 不得为空")
    else:
        _validate_member_scenarios(scenarios, param_by_id)
        if _is_legacy_member_layout(sections):
            _validate_legacy_member_sections(sections, scenarios)
        else:
            _validate_member_scenario_sections(sections, scenarios)


def load_case(path: str) -> dict:
    with open(path, "r", encoding="utf-8") as handle:
        data = json.load(handle)
    validate_case(data)
    return data


def _source_label(source: str) -> str:
    """case 内只允许相对/文件名来源，不写绝对路径。"""
    text = str(source)
    path = Path(text)
    if path.is_absolute():
        return path.name
    return text.replace("\\", "/")


def _mm_value(value: Any, where: str) -> Any:
    mm = _finite_number(value, where) * 1000.0
    if abs(mm - round(mm)) < 1e-9:
        return int(round(mm))
    return mm


def _param_source(label: str, path: str, original: Any, converted: Any) -> dict:
    if converted == original:
        ref = "%s#%s" % (label, path)
    else:
        ref = "%s#%s=%s → ×1000 → %s mm" % (label, path, original, converted)
    return {"kind": "input", "ref": ref}


def _selector(label: str, param_id: str, value: Any,
              allowed: Sequence[str]) -> dict:
    return {
        "id": param_id, "type": "selector", "symbol": param_id,
        "value": value, "allowed_values": list(allowed),
        "source": {"kind": "input", "ref": "%s#calc.card.%s" % (label, param_id)},
    }


def case_from_card(card_payload: Any, *, case_id: Optional[str] = None,
                   module: str = SUPPORTED_SLUG,
                   module_version: Optional[str] = None,
                   source_label: str = "calc-example.json") -> dict:
    """把参数卡转成 SI-mm-kN 的 calculation-case（M-1 / CFRP 两种剖面）。"""
    if module == "member-strengthening":
        return _case_from_card_member(
            card_payload, case_id=case_id, module_version=module_version,
            source_label=source_label)
    if module != SUPPORTED_SLUG:
        _fail("本切片只支持 module=%s，得到 %r"
              % ("/".join(SUPPORTED_SLUGS), module))
    payload = _require_mapping(card_payload, "输入参数卡")
    if payload.get("mode") != "calc":
        _fail("本切片只支持 mode=calc，得到 %r" % (payload.get("mode"),))
    calc = _require_mapping(payload.get("calc"), "输入参数卡.calc")
    explicit = calc.get("module") or "auto"
    if explicit not in ("auto",) + SUPPORTED_MODULES:
        _fail("本切片只支持 calc.module=%s，得到 %r"
              % ("/".join(SUPPORTED_MODULES), explicit))
    card = _require_mapping(calc.get("card"), "输入参数卡.calc.card")
    if card.get("category") != "coupler_steel_pipe_scaffold":
        _fail("M-1 参数卡 category 必须为 coupler_steel_pipe_scaffold")
    if card.get("wind") != "不组合":
        _fail("M-1 参数卡 wind 必须为 不组合")
    for unsupported in ("foundation", "member", "tie_length_m", "tie_type"):
        if card.get(unsupported) is not None:
            _fail("本切片只做 M-1，参数卡不得含 %s" % unsupported)

    if module != SUPPORTED_SLUG:
        _fail("本切片只支持 module=%s，得到 %r" % (SUPPORTED_SLUG, module))
    if module_version is None:
        module_version = get(SUPPORTED_SLUG).version
    if not SEMVER_RE.match(str(module_version)):
        _fail("module_version 必须是 semver：%r" % (module_version,))
    if case_id is None:
        case_id = payload.get("case_id")
    case_id = _validate_case_id(case_id, "case.case_id")

    label = _source_label(source_label)

    def value(path: str) -> Any:
        current = card
        for part in path.split("."):
            if not isinstance(current, Mapping) or part not in current:
                _fail("参数卡缺少 %s" % path)
            current = current[part]
        return current

    def quantity(param_id: str, path: str, dimension: str,
                 symbol: str, convert_mm: bool = False) -> dict:
        original = value(path)
        number = _finite_number(original, "calc.card.%s" % path)
        converted = _mm_value(number, path) if convert_mm else original
        return {
            "id": param_id, "type": "quantity", "symbol": symbol,
            "value": converted, "unit": DIMENSION_UNITS[dimension],
            "dimension": dimension,
            "source": _param_source(label, "calc.card." + path,
                                    original, converted),
        }

    loads = _require_mapping(value("loads"), "calc.card.loads")
    params = [
        quantity("build_height", "build_height_m", "length", "H", True),
        quantity("step", "step_m", "length", "h", True),
        quantity("long_spacing", "long_spacing_m", "length", "la", True),
        quantity("cross_spacing", "cross_spacing_m", "length", "lb", True),
        _selector(label, "rows", value("rows"), ("single", "double")),
        _selector(label, "wall_tie", value("wall_tie"),
                  ("two_step_three_span", "three_step_three_span")),
        _selector(label, "pipe_spec", value("pipe_spec"), ("48.3x3.6",)),
        quantity("gk_struct", "loads.gk_struct_kN_per_m", "line_load", "gk"),
        quantity("board_load", "loads.board_kN_per_m2", "surface_load", "g2k1"),
        quantity("board_layers", "loads.board_layers", "count", "n_board"),
        quantity("rail_load", "loads.rail_kN_per_m", "line_load", "g2k2"),
        quantity("safety_net_load", "loads.safety_net_kN_per_m2",
                 "surface_load", "g2k3"),
        quantity("live_load", "loads.live_kN_per_m2", "surface_load", "qk"),
    ]
    if "board_layers" not in loads:
        _fail("参数卡缺少 loads.board_layers")

    return {
        "schema_version": CASE_SCHEMA_VERSION,
        "case_id": case_id,
        "title": "M-1 立杆稳定性（不组合风）· %s" % case_id,
        "provenance": {
            "synthetic": True,
            "notice": "由仓内规范条文算例派生的合成算例，不是真实工程文件；"
                      "不得作为真实工程交付或送审依据。",
            "derived_from": label,
        },
        "discipline": SUPPORTED_SLUG,
        "module": {"slug": SUPPORTED_SLUG, "version": module_version},
        "standard_versions": [
            {
                "code": "JGJ 130-2011",
                "version": "2011",
                "edition_date": "2011",
                "source_ref": "jgj130_clauses.json#JGJ130-5.2.6（fetched=2026-10-06）",
            }
        ],
        "units": {
            "system": "SI-mm-kN",
            "dimension_units": dict(DIMENSION_UNITS),
            "compare_epsilon": 1e-9,
        },
        "precision": {
            "rounding": "half_up",
            "dimension_decimals": {
                "length": 1, "area": 1, "force": 4, "stress": 3,
                "moment": 2, "line_load": 4, "surface_load": 4,
                "ratio": 4, "count": 0,
            },
            "display_only": True,
        },
        "params": params,
        "sections": [
            {
                "section_id": SUPPORTED_SECTION,
                "title": "立杆稳定性（不组合风）",
                "kind": "check",
            }
        ],
        "scenarios": [
            {
                "scenario_id": SUPPORTED_SCENARIO,
                "label": "不组合风：永久荷载 + 施工活荷载",
                "active": True,
            }
        ],
    }


def _case_from_card_member(card_payload: Any, *, case_id: Optional[str],
                           module_version: Optional[str],
                           source_label: str) -> dict:
    """把 ``cfrp_beam_flexure`` 参数卡（样本已是 SI-mm-kN）转成 case。"""
    payload = _require_mapping(card_payload, "输入参数卡")
    if payload.get("mode") != "calc":
        _fail("member-strengthening 只支持 mode=calc，得到 %r"
              % (payload.get("mode"),))
    calc = _require_mapping(payload.get("calc"), "输入参数卡.calc")
    module_id = calc.get("module") or "auto"
    if module_id not in ("auto", MEMBER_MODULE):
        _fail("本切片只支持 calc.module=%s，得到 %r"
              % (MEMBER_MODULE, module_id))
    raw_params = _require_mapping(calc.get("params"), "输入参数卡.calc.params")
    extra = sorted(set(raw_params) - set(MEMBER_PARAM_ALIASES))
    if extra:
        _fail("member-strengthening 参数卡含本切片未支持字段：%s"
              % ", ".join(extra))
    missing = [name for name in MEMBER_PARAM_ALIASES
               if name not in raw_params]
    if missing:
        _fail("member-strengthening 参数卡缺少：%s" % ", ".join(missing))

    if module_version is None:
        module_version = get("member-strengthening").version
    if not SEMVER_RE.match(str(module_version)):
        _fail("module_version 必须是 semver：%r" % (module_version,))
    if case_id is None:
        case_id = payload.get("case_id")
    case_id = _validate_case_id(case_id, "case.case_id")
    label = _source_label(source_label)

    specs = {
        "b": ("b", "length", "mm"),
        "h": ("h", "length", "mm"),
        "fc": ("fc0", "stress", "N/mm2"),
        "As": ("As0", "area", "mm2"),
        "fy": ("fy0", "stress", "N/mm2"),
        "Afe": ("Afe", "area", "mm2"),
        "Ecf": ("Ecf", "stress", "N/mm2"),
        "M0": ("M0k", "moment", "kN.m"),
        "M": ("M", "moment", "kN.m"),
        "ff": ("ff", "stress", "N/mm2"),
        "ef": ("εf", "ratio", "-"),
        "as": ("as", "length", "mm"),
        "xi_b": ("ξb", "ratio", "-"),
        "Es": ("Es", "stress", "N/mm2"),
    }
    params = []
    for source_id, case_param_id in MEMBER_PARAM_ALIASES.items():
        symbol, dimension, unit = specs[source_id]
        number = _finite_number(raw_params[source_id],
                                "calc.params.%s" % source_id)
        if dimension == "length":
            note = ("%s#calc.params.%s=%s mm（样本按 SI-mm-kN 提供；"
                    "长度单位 mm，m→mm 无需换算）"
                    % (label, source_id, number))
        else:
            note = ("%s#calc.params.%s=%s %s（样本按 SI-mm-kN 提供）"
                    % (label, source_id, number, unit))
        params.append({
            "id": case_param_id, "type": "quantity", "symbol": symbol,
            "value": number, "unit": unit, "dimension": dimension,
            "source": {"kind": "input", "ref": note},
        })

    declared = calc.get("scenarios")
    if declared is None:
        sections = [
            {
                "section_id": "CF-1",
                "title": "CFRP 受弯承载力判定",
                "kind": "check",
            },
            {
                "section_id": "CF-2",
                "title": "二次受力滞后应变说明",
                "kind": "narrative",
            },
        ]
        scenarios = [
            {
                "scenario_id": SUPPORTED_SCENARIO,
                "label": "一次受力（M0=0）正向工况",
                "active": True,
            }
        ]
    else:
        sections, scenarios = _member_scenarios_from_card(declared)

    return {
        "schema_version": CASE_SCHEMA_VERSION,
        "case_id": case_id,
        "title": "CFRP 受弯加固（%s）· %s" % (MEMBER_MODULE, case_id),
        "provenance": {
            "synthetic": True,
            "notice": "自编算例/手工计算书，非真实工程，仅作 R2.2 契约示例",
            "derived_from": label,
        },
        "discipline": "member-strengthening",
        "module": {"slug": "member-strengthening",
                   "version": module_version},
        "standard_versions": [
            {
                "code": "GB 50367-2013",
                "version": "2013",
                "edition_date": "2013",
                "source_ref": "gb50367-2013.json#GB50367-2013-10.2.3"
                              "（checked_date=2026-10-05）",
            }
        ],
        "units": {
            "system": "SI-mm-kN",
            "dimension_units": dict(DIMENSION_UNITS),
            "compare_epsilon": 1e-9,
        },
        "precision": {
            "rounding": "half_up",
            "dimension_decimals": {
                "length": 1, "area": 1, "force": 4, "stress": 3,
                "moment": 2, "line_load": 4, "surface_load": 4,
                "ratio": 4, "count": 0,
            },
            "display_only": True,
        },
        "params": params,
        "sections": sections,
        "scenarios": scenarios,
    }


def _member_scenarios_from_card(declared: Any) -> tuple:
    """参数卡 ``calc.scenarios`` → case sections（按工况分块）+ scenarios。"""
    entries = _require_list(declared, "输入参数卡.calc.scenarios")
    case_param_ids = set(MEMBER_PARAM_ALIASES.values())
    sections = []
    scenarios = []
    seen = set()
    active = 0
    for index, entry in enumerate(entries):
        where = "输入参数卡.calc.scenarios[%d]" % index
        entry = _require_mapping(entry, where)
        scenario_id = entry.get("scenario_id")
        if not isinstance(scenario_id, str) or not SECTION_RE.match(scenario_id):
            _fail("%s.scenario_id 非法：%r" % (where, scenario_id))
        if scenario_id in seen:
            _fail("输入参数卡.calc.scenarios.scenario_id 重复：%s" % scenario_id)
        seen.add(scenario_id)
        label = entry.get("label")
        if not isinstance(label, str) or not label.strip():
            _fail("%s.label 不得为空" % where)
        active_flag = entry.get("active")
        if not isinstance(active_flag, bool):
            _fail("%s.active 必须是布尔值" % where)
        overrides = entry.get("overrides")
        clean_overrides = None
        if overrides is not None:
            overrides = _require_mapping(overrides, where + ".overrides")
            if not overrides:
                _fail("%s.overrides 不得为空" % where)
            clean_overrides = {}
            for param_id, value in overrides.items():
                if not isinstance(param_id, str) or param_id not in case_param_ids:
                    _fail("%s.overrides 覆盖未声明参数：%r" % (where, param_id))
                clean_overrides[param_id] = _finite_number(
                    value, "%s.overrides[%s]" % (where, param_id))
        derived = _scenario_sections(scenario_id)
        for base in MEMBER_SECTIONS:
            section_id = derived[base]
            if not SECTION_RE.match(section_id):
                _fail("%s.scenario_id 过长，派生章节 ID 非法：%r"
                      % (where, section_id))
            sections.append({
                "section_id": section_id,
                "title": ("CFRP 受弯承载力判定（%s）" % scenario_id
                          if base == "CF-1"
                          else "二次受力滞后应变说明（%s）" % scenario_id),
                "kind": MEMBER_SECTIONS[base],
            })
        scenario = {
            "scenario_id": scenario_id,
            "label": label,
            "active": active_flag,
        }
        if clean_overrides is not None:
            scenario["overrides"] = clean_overrides
        scenarios.append(scenario)
        if active_flag:
            active += 1
    if active == 0:
        _fail("输入参数卡.calc.scenarios 至少要有 1 个 active 工况")
    return sections, scenarios


def write_case(case: Mapping, out_path: str) -> Path:
    path = Path(out_path)
    if path.exists() and path.is_dir():
        _fail("case 输出路径是目录：%s" % path)
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(case, ensure_ascii=False, indent=2) + "\n"
    path.write_bytes(text.encode("utf-8"))
    return path


def case_from_card_file(source: str, **kwargs) -> dict:
    with open(source, "r", encoding="utf-8") as handle:
        payload = json.load(handle)
    if "source_label" not in kwargs:
        kwargs["source_label"] = _source_label(source)
    return case_from_card(payload, **kwargs)


# ---------------------------------------------------------------------------
# book build
# ---------------------------------------------------------------------------
def _default_basis(pack) -> Basis:
    module = importlib.import_module("speccalc.modules." + pack.slug)
    builder = getattr(module, "default_basis", None)
    if builder is None:
        raise ContractError("器官 %s 未提供 default_basis" % pack.slug)
    return builder()


def _param_by_id(case: Mapping) -> dict:
    output = {}
    for param in case["params"]:
        output[param["id"]] = param
    return output


def _book_params_from(case_params: Mapping) -> dict:
    """case 参数视图（含工况 override 后的有效值）→ 器官参数视图。"""
    source_map = {
        "input": "case",
        "derived": "derived",
        "table": "table",
        "code_default": "code_default",
    }
    output = {}
    for param in case_params.values():
        if param["type"] != "quantity":
            continue
        output[param["id"]] = {
            "value": param["value"],
            "unit": param["unit"],
            "dimension": param["dimension"],
            "source": source_map[param["source"]["kind"]],
        }
    return output


def _effective_params(case_params: Mapping, overrides: Mapping) -> dict:
    """按工况 overrides 应用有效参数值；不引入新参数、不改单位/量纲。"""
    if not overrides:
        return dict(case_params)
    views = {}
    for param_id, param in case_params.items():
        if param_id in overrides:
            view = dict(param)
            view["value"] = overrides[param_id]
            views[param_id] = view
        else:
            views[param_id] = param
    return views


def _book_params(case: Mapping) -> dict:
    """case 参数 → 器官需要的参数视图（数值+单位+量纲+来源）。"""
    return _book_params_from(_param_by_id(case))


def _mm_to_m(param: Mapping) -> float:
    if param["dimension"] != "length" or param["unit"] != "mm":
        raise ValueError("参数 %s 不是 mm 长度" % param["id"])
    return _finite_number(param["value"], param["id"]) / 1000.0


def _count_int(param: Mapping) -> int:
    value = _finite_number(param["value"], param["id"])
    if abs(value - round(value)) > 1e-9 or value < 0:
        raise ValueError("参数 %s 必须是非负整数" % param["id"])
    return int(round(value))


def _card_from_case(case: Mapping) -> dict:
    params = _param_by_id(case)
    for name in ("rows", "wall_tie", "pipe_spec"):
        if params[name]["type"] != "selector":
            raise ValueError("参数 %s 必须是 selector" % name)
        if params[name]["value"] not in params[name]["allowed_values"]:
            raise ValueError("参数 %s 取值不在 allowed_values" % name)
    card = {
        "category": "coupler_steel_pipe_scaffold",
        "rows": params["rows"]["value"],
        "build_height_m": _mm_to_m(params["build_height"]),
        "step_m": _mm_to_m(params["step"]),
        "long_spacing_m": _mm_to_m(params["long_spacing"]),
        "cross_spacing_m": _mm_to_m(params["cross_spacing"]),
        "wall_tie": params["wall_tie"]["value"],
        "pipe_spec": params["pipe_spec"]["value"],
        "wind": "不组合",
        "loads": {
            "gk_struct_kN_per_m": _finite_number(
                params["gk_struct"]["value"], "gk_struct"),
            "board_kN_per_m2": _finite_number(
                params["board_load"]["value"], "board_load"),
            "board_layers": _count_int(params["board_layers"]),
            "rail_kN_per_m": _finite_number(
                params["rail_load"]["value"], "rail_load"),
            "safety_net_kN_per_m2": _finite_number(
                params["safety_net_load"]["value"], "safety_net_load"),
            "live_kN_per_m2": _finite_number(
                params["live_load"]["value"], "live_load"),
        },
    }
    return card


def _collect_param_ids(node: Any, output: set) -> None:
    if isinstance(node, Mapping):
        if node.get("kind") == "param":
            output.add(node.get("param_id"))
        for value in node.values():
            _collect_param_ids(value, output)
    elif isinstance(node, list):
        for item in node:
            _collect_param_ids(item, output)


def _collect_line_keys(node: Any, output: set) -> None:
    if isinstance(node, Mapping):
        if node.get("kind") == "line" and isinstance(node.get("line_key"), str):
            output.add(node["line_key"])
        for value in node.values():
            _collect_line_keys(value, output)
    elif isinstance(node, list):
        for item in node:
            _collect_line_keys(item, output)


def _line_refs(line: Mapping) -> set:
    refs = set()
    _collect_line_keys(line["formula"].get("ir"), refs)
    for intermediate in line.get("intermediates") or []:
        if isinstance(intermediate, Mapping):
            _collect_line_keys(intermediate.get("expr"), refs)
    return refs


def _line_from_book_line(book_line: Mapping, case: Mapping, *,
                         allowed_sections: Sequence[str],
                         scenario_id: str,
                         is_governing: bool = False,
                         params_view: Optional[Mapping] = None) -> dict:
    basis_payload = _require_mapping(book_line.get("basis"), "book_line.basis")
    for field in ("code", "clause", "version", "text"):
        if not isinstance(basis_payload.get(field), str) or not basis_payload[field].strip():
            raise ValueError("book_line.basis.%s 不得为空" % field)
    review_status = basis_payload.get("review_status")
    if review_status not in ("verified", "unverified"):
        raise ContractError("book_line.basis.review_status 非法：%r"
                            % (review_status,))
    if review_status == "verified" and not basis_payload.get("review_ref"):
        raise ContractError("book_line.basis review_status=verified 但缺 review_ref")

    section_id = book_line.get("section_id")
    item_id = book_line.get("item_id")
    if section_id not in allowed_sections:
        raise ContractError("book_line.section_id 非本切片支持：%r"
                            % (section_id,))
    if not isinstance(item_id, str) or not PARAM_ID_RE.match(item_id):
        raise ContractError("book_line.item_id 非法：%r" % (item_id,))

    line_key = "%s.%s@%s:%s" % (
        section_id, item_id, basis_payload["code"], basis_payload["clause"])
    if not line_key.strip():
        raise ContractError("line_key 为空")

    kind = book_line.get("kind")
    if kind not in ("numeric", "check", "narrative"):
        raise ContractError("book_line.kind 非法：%r" % (kind,))

    param_by_id = (dict(params_view) if params_view is not None
                   else _param_by_id(case))
    inputs = book_line.get("inputs")
    if not isinstance(inputs, list) or (not inputs and kind != "narrative"):
        raise ContractError("book_line.inputs 为空")
    for input_entry in inputs:
        input_entry = _require_mapping(input_entry, "book_line.inputs[]")
        param = param_by_id.get(input_entry.get("param_id"))
        if param is None:
            raise ContractError("book_line.inputs 引用未知参数：%r"
                                % (input_entry.get("param_id"),))
        if (param["value"] != input_entry.get("value")
                or param["unit"] != input_entry.get("unit")
                or param["dimension"] != input_entry.get("dimension")):
            raise ContractError("book_line.inputs 与 case 参数不一致：%s"
                                % param["id"])

    formula = _require_mapping(book_line.get("formula"), "book_line.formula")
    if kind in ("numeric", "check") and "ir" not in formula:
        raise ContractError("book_line.formula 缺 ir")
    referenced = set()
    if "ir" in formula:
        _collect_param_ids(formula["ir"], referenced)
    for intermediate in book_line.get("intermediates") or []:
        if isinstance(intermediate, Mapping):
            _collect_param_ids(intermediate.get("expr"), referenced)
    for param_id in book_line.get("depends_on") or []:
        if PARAM_ID_RE.match(str(param_id)):
            referenced.add(param_id)
    unknown = sorted(param_id for param_id in referenced
                     if param_id not in param_by_id)
    if unknown:
        raise ContractError("book_line 引用未知参数：%s" % ", ".join(unknown))

    line = {
        "line_key": line_key,
        "section_id": section_id,
        "item_id": item_id,
        "title": book_line.get("title") or item_id,
        "kind": kind,
        "basis": dict(basis_payload),
        "inputs": [dict(item) for item in inputs],
        "formula": dict(formula),
        "intermediates": [dict(item) for item in book_line.get("intermediates") or []],
    }
    if kind in ("numeric", "check"):
        result = _require_mapping(book_line.get("result"), "book_line.result")
        decimals = case["precision"]["dimension_decimals"].get(
            result.get("dimension"), 0)
        line["result"] = {
            "value": result["value"],
            "unit": result["unit"],
            "dimension": result["dimension"],
            "decimals": int(decimals),
        }
    if kind == "check":
        line["limit"] = dict(_require_mapping(book_line.get("limit"),
                                              "book_line.limit"))
        line["ratio"] = _finite_number(book_line.get("ratio"), "book_line.ratio")
    if kind == "narrative":
        for field in ("result", "limit", "ratio"):
            if field in book_line:
                raise ContractError("book_line narrative 行不得带 %s" % field)
    line["verdict"] = book_line.get("verdict")
    line["depends_on"] = list(book_line.get("depends_on") or [])
    line["governing"] = {
        "scenario_id": scenario_id,
        "is_governing": bool(is_governing),
    }
    line["clause_refs"] = list(book_line.get("clause_refs") or [])
    if book_line.get("warnings"):
        line["warnings"] = list(book_line["warnings"])
    if line["verdict"] not in ("ok", "rejected", "blocked"):
        raise ContractError("book_line.verdict 非法：%r" % (line["verdict"],))
    return line


def _standard_versions(case: Mapping, clause_reviews: Sequence[Mapping]) -> list:
    declared = {(entry["code"], entry["version"])
                for entry in case["standard_versions"]}
    groups = {}
    seen_clauses = set()
    for review in clause_reviews:
        review = _require_mapping(review, "clause_reviews[]")
        code, version = review.get("code"), review.get("version")
        if (code, version) not in declared:
            raise ContractError("条款 %s %s 不在 case.standard_versions 集合内"
                                % (code, version))
        if review.get("review_status") != "verified":
            raise BookDeliveryFailed(
                "条款 %s %s 未核对，不得出数值合格结论" % (code, review.get("clause")))
        if not review.get("review_ref"):
            raise ContractError("条款 %s %s review_status=verified 但缺 review_ref"
                                % (code, review.get("clause")))
        key = (code, version)
        group = groups.setdefault(key, {
            "code": code, "version": version,
            "clause_count": 0, "verified_clause_count": 0,
        })
        clause_key = (code, review.get("clause"), version)
        if clause_key in seen_clauses:
            continue
        seen_clauses.add(clause_key)
        group["clause_count"] += 1
        group["verified_clause_count"] += 1
    return [groups[key] for key in sorted(groups)]


def _assemble_book(case: Mapping, line: dict, clause_reviews: Sequence[Mapping]) -> dict:
    summary = {
        "lines_total": 1,
        "numeric": 0,
        "check": 0,
        "narrative": 0,
        "ok": 0,
        "rejected": 0,
        "blocked": 0,
    }
    if line["kind"] in ("numeric", "check", "narrative"):
        summary[line["kind"]] = 1
    summary[line["verdict"]] = 1

    scenario = case["scenarios"][0]
    scenario_row = {
        "scenario_id": scenario["scenario_id"],
        "label": scenario["label"],
        "active": True,
        "governing": True,
        "controlling_line_key": line["line_key"],
        "max_ratio": line["ratio"],
        "verdict": line["verdict"],
    }
    sections = [{
        "section_id": case["sections"][0]["section_id"],
        "title": case["sections"][0]["title"],
        "kind": case["sections"][0]["kind"],
        "line_keys": [line["line_key"]],
    }]
    status = "failed" if (summary["rejected"] or summary["blocked"]) else "computed"
    book = {
        "schema_version": BOOK_SCHEMA_VERSION,
        "book_id": "book:%s" % case["case_id"],
        "case_ref": {
            "case_id": case["case_id"],
            "case_content_hash": case_content_hash(case),
        },
        "module": dict(case["module"]),
        "standard_versions": _standard_versions(case, clause_reviews),
        "precision": {
            "rounding": case["precision"]["rounding"],
            "dimension_decimals": dict(case["precision"]["dimension_decimals"]),
            "compare_epsilon": case["units"]["compare_epsilon"],
            "display_only": True,
        },
        "sections": sections,
        "lines": [line],
        "scenarios": [scenario_row],
        "summary": summary,
        "integrity": {
            "algorithm": "sha256",
            "canonicalization": "utf8-json-sorted-keys-no-whitespace",
            "book_hash": "",
            "line_hashes": [
                {"line_key": line["line_key"], "sha256": line_hash(line)}
            ],
            "scope": "tamper_detection_only",
        },
        "status": status,
        "refusals": [],
    }
    book["integrity"]["book_hash"] = book_hash(book)
    return book


def _assemble_book_multi(case: Mapping, lines: Sequence[dict],
                         clause_reviews: Sequence[Mapping]) -> dict:
    summary = {
        "lines_total": len(lines),
        "numeric": 0,
        "check": 0,
        "narrative": 0,
        "ok": 0,
        "rejected": 0,
        "blocked": 0,
    }
    for line in lines:
        summary[line["kind"]] += 1
        summary[line["verdict"]] += 1

    scenario_rows = []
    controls = {}
    for scenario in case["scenarios"]:
        if scenario.get("active") is not True:
            continue
        scenario_id = scenario["scenario_id"]
        candidates = [line for line in lines
                      if line["governing"]["scenario_id"] == scenario_id]
        if not candidates:
            raise ContractError("工况 %s 没有任何计算行" % scenario_id)
        ratio_lines = [line for line in candidates if "ratio" in line]
        if not ratio_lines:
            raise ContractError("工况 %s 无可比越限比" % scenario_id)
        controlling = sorted(ratio_lines,
                             key=lambda item: (-float(item["ratio"]),
                                               item["line_key"]))[0]
        controls[scenario_id] = controlling["line_key"]
        for line in candidates:
            line["governing"]["is_governing"] = (
                line["line_key"] == controlling["line_key"])
        max_ratio = float(controlling["ratio"])
        scenario_rows.append({
            "scenario_id": scenario_id,
            "label": scenario["label"],
            "active": True,
            "governing": False,
            "controlling_line_key": controlling["line_key"],
            "max_ratio": max_ratio,
            "verdict": "ok" if max_ratio <= 1.0 else "rejected",
        })
    if scenario_rows:
        top = sorted(scenario_rows,
                     key=lambda row: (-float(row["max_ratio"]),
                                      row["scenario_id"]))[0]
        top["governing"] = True

    line_by_section = {}
    for line in lines:
        line_by_section.setdefault(line["section_id"], []).append(line)
    sections = []
    for section in case["sections"]:
        section_id = section["section_id"]
        sections.append({
            "section_id": section_id,
            "title": section["title"],
            "kind": section["kind"],
            "line_keys": [line["line_key"] for line in
                          line_by_section.get(section_id, [])],
        })
    orphans = sorted(set(line_by_section) - {section["section_id"]
                                             for section in sections})
    if orphans:
        raise ContractError("行章节不在 case.sections：%s" % ", ".join(orphans))

    status = "failed" if (summary["rejected"] or summary["blocked"]) else "computed"
    book = {
        "schema_version": BOOK_SCHEMA_VERSION,
        "book_id": "book:%s" % case["case_id"],
        "case_ref": {
            "case_id": case["case_id"],
            "case_content_hash": case_content_hash(case),
        },
        "module": dict(case["module"]),
        "standard_versions": _standard_versions(case, clause_reviews),
        "precision": {
            "rounding": case["precision"]["rounding"],
            "dimension_decimals": dict(case["precision"]["dimension_decimals"]),
            "compare_epsilon": case["units"]["compare_epsilon"],
            "display_only": True,
        },
        "sections": sections,
        "lines": list(lines),
        "scenarios": scenario_rows,
        "summary": summary,
        "integrity": {
            "algorithm": "sha256",
            "canonicalization": "utf8-json-sorted-keys-no-whitespace",
            "book_hash": "",
            "line_hashes": [
                {"line_key": line["line_key"], "sha256": line_hash(line)}
                for line in lines
            ],
            "scope": "tamper_detection_only",
        },
        "status": status,
        "refusals": [],
    }
    book["integrity"]["book_hash"] = book_hash(book)
    return book


def _staging_path(out_dir: str, case_id: str) -> Path:
    out = Path(out_dir)
    if out.exists() and not out.is_dir():
        raise ValueError("输出路径不是目录：%s" % out)
    staging = out / ".staging"
    if staging.exists() and not staging.is_dir():
        raise ValueError("暂存路径不是目录：%s" % staging)
    staging.mkdir(parents=True, exist_ok=True)
    return staging / ("%s.book.json" % case_id)


def _write_json_atomic(path: Path, payload: Mapping) -> None:
    text = json.dumps(payload, ensure_ascii=False, indent=2) + "\n"
    temporary = path.with_name(".tmp-" + path.name)
    try:
        temporary.write_bytes(text.encode("utf-8"))
        os.replace(str(temporary), str(path))
    finally:
        if temporary.exists():
            try:
                temporary.unlink()
            except OSError:
                pass


def _build_book_formwork(case: Mapping, pack, out_dir: str,
                         basis_path: Optional[str]) -> BuildResult:
    basis = Basis.from_json(basis_path) if basis_path else _default_basis(pack)
    card = _card_from_case(case)
    param_views = _book_params(case)
    subject = {
        "mode": "calc",
        "case_id": case["case_id"],
        "calc": {
            "module": SUPPORTED_SECTION,
            "card": card,
            "book_params": param_views,
        },
    }
    records = tuple(pack.evaluate(subject, basis))
    if len(records) != 1:
        raise ContractError("book build 期望 1 条 M-1 记录，得到 %d 条"
                            % len(records))
    record = records[0]
    book_line = record.evidence.get("book_line")
    if not isinstance(book_line, Mapping):
        raise ContractError("器官未提供 book_line（module=%s）"
                            % case["module"]["slug"])
    expected_verdict = "ok" if record.verdict == "ok" else "rejected"
    if book_line.get("verdict") != expected_verdict:
        raise ContractError("book_line.verdict 与器官记录不一致")
    if book_line.get("verdict") == "blocked":
        return BuildResult(EXIT_BLOCKED, None, None,
                           "计算行 blocked，本切片不写半本")

    discovered = book_line.get("clause_reviews")
    if not isinstance(discovered, list) or not discovered:
        raise ContractError("book_line.clause_reviews 为空")
    try:
        line = _line_from_book_line(
            book_line, case, allowed_sections=(SUPPORTED_SECTION,),
            scenario_id=SUPPORTED_SCENARIO, is_governing=True)
        book = _assemble_book(case, line, discovered)
    except BookDeliveryFailed as exc:
        return BuildResult(EXIT_BLOCKED, None, None, str(exc))

    staged = _staging_path(out_dir, case["case_id"])
    _write_json_atomic(staged, book)
    code = EXIT_BLOCKED if book["summary"]["rejected"] else EXIT_OK
    message = ("M-1 计算行 %s；book status=%s；仅暂存，未发布"
               % (line["verdict"], book["status"]))
    return BuildResult(code, book, staged, message)


def _validate_same_scenario_refs(lines: Sequence[Mapping]) -> None:
    """同一工况的 4 行只允许 ``line`` 引用本工况行（不跨工况）。"""
    keys = {line["line_key"] for line in lines}
    for line in lines:
        stray = sorted(_line_refs(line) - keys)
        if stray:
            raise ContractError("行 %s 引用了跨工况行：%s"
                                % (line["line_key"], ", ".join(stray)))


def _build_book_member(case: Mapping, pack, out_dir: str,
                       basis_path: Optional[str]) -> BuildResult:
    basis = Basis.from_json(basis_path) if basis_path else _default_basis(pack)
    case_params = _param_by_id(case)
    legacy = _is_legacy_member_layout(case["sections"])
    declared_sections = {section["section_id"] for section in case["sections"]}
    active = [scenario for scenario in case["scenarios"]
              if scenario.get("active") is True]
    if not active:
        raise ContractError("case 没有 active 工况，无法出书")

    lines = []
    reviews = []
    for scenario in active:
        scenario_id = scenario["scenario_id"]
        overrides = scenario.get("overrides") or {}
        effective = _effective_params(case_params, overrides)
        params = {source_id: effective[case_param_id]["value"]
                  for source_id, case_param_id in MEMBER_PARAM_ALIASES.items()}
        subject = {
            "mode": "calc",
            "case_id": case["case_id"],
            "calc": {
                "module": MEMBER_MODULE,
                "params": params,
                "book_params": _book_params_from(effective),
            },
        }
        if legacy:
            allowed_sections = tuple(MEMBER_SECTIONS)
        else:
            section_map = _scenario_sections(scenario_id)
            missing = sorted(set(section_map.values()) - declared_sections)
            if missing:
                raise ContractError("case.sections 缺工况 %s 的章节：%s"
                                    % (scenario_id, ", ".join(missing)))
            allowed_sections = tuple(section_map[base]
                                     for base in MEMBER_SECTIONS)
            subject["calc"]["book_scenario"] = {
                "scenario_id": scenario_id,
                "sections": section_map,
            }
        records = tuple(pack.evaluate(subject, basis))
        if len(records) != 4:
            raise ContractError("book build 期望 4 条 CFRP 记录，得到 %d 条"
                                % len(records))
        scenario_lines = []
        for record in records:
            book_line = record.evidence.get("book_line")
            if not isinstance(book_line, Mapping):
                raise ContractError("器官未提供 book_line（module=%s）"
                                    % case["module"]["slug"])
            expected_verdict = "ok" if record.verdict == "ok" else "rejected"
            if book_line.get("verdict") != expected_verdict:
                raise ContractError("book_line.verdict 与器官记录不一致：%s"
                                    % record.item_id)
            if book_line.get("verdict") == "blocked":
                return BuildResult(EXIT_BLOCKED, None, None,
                                   "计算行 blocked，本切片不写半本")
            discovered = book_line.get("clause_reviews")
            if not isinstance(discovered, list) or not discovered:
                raise ContractError("book_line.clause_reviews 为空：%s"
                                    % record.item_id)
            line = _line_from_book_line(
                book_line, case, allowed_sections=allowed_sections,
                scenario_id=scenario_id, params_view=effective)
            scenario_lines.append(line)
            reviews.extend(discovered)
        _validate_same_scenario_refs(scenario_lines)
        lines.extend(scenario_lines)

    book = _assemble_book_multi(case, lines, reviews)
    staged = _staging_path(out_dir, case["case_id"])
    _write_json_atomic(staged, book)
    code = EXIT_BLOCKED if (book["summary"]["rejected"]
                            or book["summary"]["blocked"]) else EXIT_OK
    message = ("CFRP 计算行 %d 条（ok=%d/rejected=%d）；book status=%s；仅暂存，未发布"
               % (len(lines), book["summary"]["ok"],
                  book["summary"]["rejected"], book["status"]))
    return BuildResult(code, book, staged, message)


def build_book(case_path: str, out_dir: str,
               basis_path: Optional[str] = None) -> BuildResult:
    case = load_case(case_path)
    pack = get(case["module"]["slug"])
    if pack.version != case["module"]["version"]:
        raise ContractError(
            "case 钉死器官版本 %s，已安装 %s；不得静默换算法"
            % (case["module"]["version"], pack.version))

    if case["module"]["slug"] == "formwork-scaffold":
        return _build_book_formwork(case, pack, out_dir, basis_path)
    if case["module"]["slug"] == "member-strengthening":
        return _build_book_member(case, pack, out_dir, basis_path)
    raise ContractError("本切片只支持 %s，得到 %r"
                        % ("/".join(SUPPORTED_SLUGS),
                           case["module"]["slug"]))


__all__ = [
    "CASE_SCHEMA_VERSION",
    "BOOK_SCHEMA_VERSION",
    "SUPPORTED_SLUG",
    "SUPPORTED_SECTION",
    "BuildResult",
    "BookDeliveryFailed",
    "build_book",
    "canonical_json",
    "case_content_hash",
    "case_from_card",
    "case_from_card_file",
    "line_hash",
    "book_hash",
    "load_case",
    "validate_case",
    "write_case",
]