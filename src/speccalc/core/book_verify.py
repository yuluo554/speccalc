"""R2.1b 产品层：计算册独立重验（integrity + recompute + 四门）与最终发布。

本模块只依赖 **case + 计算册的机器公式 IR + 模块 data（表/常量/阈值/条款）**。
独立求值器不 import 任何器官、不调用器官的 ``evaluate``，也不把计算册的
``result`` / ``intermediates[].value`` / ``ratio`` 当作输入或计算基准：
册内数值只在「重算之后逐项比较」时被读取（定位 ≠ 取值）。

发布语义（契约 §6.1 + R2.1b）：

- 通过：``<case_id>.book.json``（status=verified）+ ``<case_id>.verify.json``
  + ``<case_id>.book.md``；staging 书保留，保证同输入重跑字节一致。
- 失败：不写最终 book/md（并移除同算例既有最终 book/md），只写
  ``<case_id>.verify.json``；staging 书保留供诊断。
- 目录白名单：``*.book.json`` / ``*.verify.json`` / ``*.book.md``（+ ``.staging/``
  内同名 book 副本）；case 是输入工件，不属于发布目录。
"""

from __future__ import annotations

import copy
import json
import math
import os
import re
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Mapping, Optional, Sequence

from speccalc.core.book import (
    BOOK_SCHEMA_VERSION,
    DIMENSIONS,
    DIMENSION_UNITS,
    book_hash,
    canonical_json,
    case_content_hash,
    line_hash,
    load_case,
)
from speccalc.core.ledger import EXIT_BLOCKED, EXIT_CONTRACT, EXIT_OK

VERIFY_SCHEMA_VERSION = "speccalc.r2.verify/1"
VERIFIER_VERSION = "0.2.0"
TOLERANCE_ABS = 1e-9
TOLERANCE_REL = 1e-9
SUPPORTED_SLUG = "formwork-scaffold"

NOT_CHECKS = (
    "structural_safety",
    "code_text_authenticity",
    "engineering_judgement",
)

_ZERO_HASH = "sha256:" + "0" * 64
_SAFE_LINE_KEY = "invalid.invalid@invalid:invalid"
_SAFE_SECTION = "X"
_LINE_KEY_RE = re.compile(
    r"^\S(?:[^@]*\S)?@\S(?:[^@]*\S)?:\S(?:[^@]*\S)?$")
_SECTION_RE = re.compile(r"^[A-Z][A-Z0-9-]{0,15}$")
_INTERMEDIATE_ID_RE = re.compile(r"^[A-Za-z][A-Za-z0-9_]{0,63}$")
_BOOK_ID_RE = re.compile(
    r"^book:(?![Cc][Oo][Nn](?:$|[.@]))(?![Pp][Rr][Nn](?:$|[.@]))"
    r"(?![Aa][Uu][Xx](?:$|[.@]))(?![Nn][Uu][Ll](?:$|[.@]))"
    r"(?![Cc][Oo][Mm][1-9](?:$|[.@]))(?![Ll][Pp][Tt][1-9](?:$|[.@]))"
    r"[A-Za-z0-9][A-Za-z0-9._-]{2,63}$")

_DATA_DIR = Path(__file__).resolve().parents[1] / "data"
_LOOKUP_MODES = ("exact", "ceil", "floor", "linear")
_OPS = ("+", "-", "*", "/", "pow", "max", "min", "abs", "ceil", "round")
_COMPARATORS = ("<=", "<", ">=", ">", "==")
_STATUSES = ("computed", "verified", "failed", "refused")
_VERDICTS = ("ok", "rejected", "blocked")
_KINDS = ("numeric", "check", "narrative")


class _ContractError(Exception):
    """册子结构/IR 不成立（退出码 3）。"""

    def __init__(self, where: str, message: str) -> None:
        super().__init__(message)
        self.where = where
        self.message = message


class _DomainError(Exception):
    """合法结构下无法完成重算（退出码 1，recompute mismatch）。"""


def _is_number(value: Any) -> bool:
    return (not isinstance(value, bool)
            and isinstance(value, (int, float))
            and math.isfinite(float(value)))


def _num(value: Any, where: str) -> float:
    if not _is_number(value):
        raise _ContractError(where, "必须是有限数值：%r" % (value,))
    return float(value)


# ---------------------------------------------------------------------------
# 单位与量纲代数
# ---------------------------------------------------------------------------
# 每个 (unit, dimension) 的 factor 是「1 该单位 = factor 个该维度基准单位」。
# 基准只在本维度内有意义：length=mm、area=mm2、force=kN、stress=N/mm2、
# moment=kN.m、line_load=kN/m、surface_load=kN/m2、ratio/count=-。
_UNIT_FACTOR = {
    ("mm", "length"): 1.0,
    ("cm", "length"): 10.0,
    ("m", "length"): 1000.0,
    ("mm2", "area"): 1.0,
    ("cm2", "area"): 100.0,
    ("m2", "area"): 1.0e6,
    ("N", "force"): 0.001,
    ("kN", "force"): 1.0,
    ("N/mm2", "stress"): 1.0,
    ("MPa", "stress"): 1.0,
    ("kN/m2", "stress"): 0.001,
    ("kN/mm2", "stress"): 1000.0,
    ("N.mm", "moment"): 1.0e-6,
    ("kN.m", "moment"): 1.0,
    ("N/mm", "line_load"): 1.0,
    ("kN/m", "line_load"): 1.0,
    ("kN/m2", "surface_load"): 1.0,
    ("N/mm2", "surface_load"): 0.001,
    ("-", "ratio"): 1.0,
    ("-", "count"): 1.0,
}

_DIM_VECTORS = {
    "length": (1, 0),
    "area": (2, 0),
    "force": (0, 1),
    "stress": (-2, 1),
    "moment": (1, 1),
    "line_load": (-1, 1),
    "surface_load": (-2, 1),
    "ratio": (0, 0),
    "count": (0, 0),
}
_VECTOR_DIMS = {
    (1, 0): "length",
    (2, 0): "area",
    (0, 1): "force",
    (-2, 1): "stress",
    (1, 1): "moment",
    (-1, 1): "line_load",
}


def _unit_dimensions(unit: str) -> set:
    return {dimension for unit_key, dimension in _UNIT_FACTOR
            if unit_key == unit}


def _unit_matches(unit: Any, dimension: Any) -> bool:
    return (isinstance(unit, str) and isinstance(dimension, str)
            and (unit, dimension) in _UNIT_FACTOR)


def _dim_vector(dimension: str) -> tuple:
    if dimension not in _DIM_VECTORS:
        raise _ContractError("dimension", "未知量纲：%r" % (dimension,))
    return _DIM_VECTORS[dimension]


def _vector_dimension(vector: tuple) -> Optional[str]:
    return _VECTOR_DIMS.get(vector)


def _canonical_unit(dimension: str) -> str:
    return DIMENSION_UNITS.get(dimension, "-")


def _mul_dimension(lhs: str, rhs: str) -> str:
    if lhs in ("ratio", "count") and rhs in ("ratio", "count"):
        return "count" if (lhs == "count" and rhs == "count") else "ratio"
    if lhs in ("ratio", "count"):
        return rhs
    if rhs in ("ratio", "count"):
        return lhs
    vector = (_dim_vector(lhs)[0] + _dim_vector(rhs)[0],
              _dim_vector(lhs)[1] + _dim_vector(rhs)[1])
    name = _vector_dimension(vector)
    if name is None:
        raise _DomainError("乘积量纲不在支持表内：%s × %s" % (lhs, rhs))
    return name


def _div_dimension(lhs: str, rhs: str) -> str:
    if rhs in ("ratio", "count"):
        return lhs
    # 力/面积与面荷载在量纲指数上同为 (-2,1)，按运算语义区分：
    # 构件应力取 stress，线荷载/长度取 surface_load。
    if (lhs, rhs) == ("force", "area"):
        return "stress"
    if (lhs, rhs) == ("line_load", "length"):
        return "surface_load"
    if (lhs, rhs) == ("force", "length"):
        return "line_load"
    if (lhs, rhs) == ("moment", "length"):
        return "force"
    if (lhs, rhs) == ("area", "length"):
        return "length"
    vector = (_dim_vector(lhs)[0] - _dim_vector(rhs)[0],
              _dim_vector(lhs)[1] - _dim_vector(rhs)[1])
    if vector == (0, 0):
        return "ratio"
    name = _vector_dimension(vector)
    if name is None:
        raise _DomainError("商的量纲不在支持表内：%s ÷ %s" % (lhs, rhs))
    return name


def _mul_unit(lhs: str, lhs_dim: str, rhs: str, rhs_dim: str,
              result_dim: str) -> str:
    if lhs_dim in ("ratio", "count"):
        return rhs
    if rhs_dim in ("ratio", "count"):
        return lhs
    pair = (lhs_dim, rhs_dim)
    if pair == ("length", "length"):
        if lhs == rhs and lhs in ("mm", "cm", "m"):
            return lhs + "2"
        return _canonical_unit("area")
    if set(pair) == {"force", "length"}:
        if (lhs, rhs) in (("kN", "m"), ("m", "kN")):
            return "kN.m"
        if (lhs, rhs) in (("N", "mm"), ("mm", "N")):
            return "N.mm"
        return _canonical_unit("moment")
    if set(pair) == {"line_load", "length"}:
        if (lhs, rhs) in (("kN/m", "m"), ("m", "kN/m")):
            return "kN"
        if (lhs, rhs) in (("N/mm", "mm"), ("mm", "N/mm")):
            return "N"
        return _canonical_unit("force")
    if set(pair) in ({"surface_load", "area"}, {"stress", "area"}):
        if (lhs, rhs) in (("kN/m2", "m2"), ("m2", "kN/m2"),
                          ("N/mm2", "mm2"), ("mm2", "N/mm2")):
            return ("kN" if lhs.startswith("kN") or rhs.startswith("kN")
                    else "N")
        return _canonical_unit("force")
    return _canonical_unit(result_dim)


def _div_unit(lhs: str, lhs_dim: str, rhs: str, rhs_dim: str,
              result_dim: str) -> str:
    if rhs_dim in ("ratio", "count"):
        return lhs
    if result_dim == "ratio":
        return "-"
    if (lhs_dim, rhs_dim) == ("area", "length"):
        if (lhs, rhs) in (("m2", "m"), ("mm2", "mm"), ("cm2", "cm")):
            return lhs[:-1]
    if (lhs_dim, rhs_dim) == ("force", "area"):
        if lhs == "kN" and rhs == "mm2":
            return "kN/mm2"
        if (lhs, rhs) in (("N", "mm2"), ("kN", "m2")):
            return lhs + "/" + rhs
        return _canonical_unit("stress")
    if (lhs_dim, rhs_dim) == ("force", "length"):
        if (lhs, rhs) in (("kN", "m"), ("N", "mm")):
            return lhs + "/" + rhs
        return _canonical_unit("line_load")
    if (lhs_dim, rhs_dim) == ("moment", "length"):
        if (lhs, rhs) in (("kN.m", "m"), ("N.mm", "mm")):
            return lhs.split(".")[0]
        return _canonical_unit("force")
    if (lhs_dim, rhs_dim) == ("line_load", "length"):
        if lhs == "kN/m" and rhs == "m":
            return "kN/m2"
        if lhs == "N/mm" and rhs == "mm":
            return "N/mm2"
        return _canonical_unit("surface_load")
    return _canonical_unit(result_dim)


def _within(value: Optional[float], expected: Optional[float],
            abs_tol: float = TOLERANCE_ABS,
            rel_tol: float = TOLERANCE_REL) -> bool:
    if value is None or expected is None:
        return False
    if not (math.isfinite(value) and math.isfinite(expected)):
        return False
    diff = abs(value - expected)
    return diff <= abs_tol + rel_tol * max(abs(value), abs(expected))


def _diff(value: Optional[float], expected: Optional[float]):
    if value is None or expected is None:
        return None, None
    abs_diff = abs(value - expected)
    scale = max(abs(value), abs(expected))
    rel_diff = 0.0 if scale == 0 else abs_diff / scale
    return abs_diff, rel_diff


# ---------------------------------------------------------------------------
# 模块 data 只读访问
# ---------------------------------------------------------------------------
def _load_module_data(slug: str, version: Optional[str]) -> dict:
    path = _DATA_DIR / ("%s.json" % slug)
    if not path.exists():
        raise _ContractError("module", "缺少模块 data：%s" % path.name)
    with open(path, "r", encoding="utf-8") as handle:
        data = json.load(handle)
    if not isinstance(data, Mapping):
        raise _ContractError("module", "模块 data 必须是对象")
    data_version = data.get("version")
    if version is not None and data_version != version:
        raise _ContractError(
            "module.version",
            "case 钉死器官版本 %s，data 版本 %s；不得静默换算法"
            % (version, data_version))
    return dict(data)


# ---------------------------------------------------------------------------
# 独立 IR 求值器
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class _Q:
    value: float
    unit: str
    dimension: str


@dataclass
class _LineEval:
    line_key: str
    root: Optional[_Q] = None
    lhs: Optional[_Q] = None
    rhs: Optional[_Q] = None
    comparator: Optional[str] = None
    holds: Optional[bool] = None
    ratio: Optional[float] = None
    expected_verdict: Optional[str] = None
    intermediates: dict = field(default_factory=dict)
    unit_issues: list = field(default_factory=list)
    const_mismatches: list = field(default_factory=list)
    divergences: list = field(default_factory=list)
    contract_error: Optional[str] = None
    domain_error: Optional[str] = None


class _EvalContext:
    def __init__(self, case: Mapping, data: Mapping, line: Mapping,
                 all_lines: Mapping, compare_epsilon: float,
                 params: Optional[Mapping] = None) -> None:
        self.case = case
        self.data = data
        self.line = line
        self.all_lines = all_lines
        self.eps = compare_epsilon
        self.params = (dict(params) if params is not None
                       else {param["id"]: param
                             for param in case.get("params", [])})
        self.intermediates = {}
        self.cache = {}
        self.stack = []
        self.unit_issues = []
        self.const_mismatches = []
        self.line_stack = []

    def add_unit_issue(self, path: str, expected: str, found: str,
                       message: str) -> None:
        self.unit_issues.append({
            "node_path": path or "unknown",
            "expected_dimension": str(expected) or "?",
            "found_dimension": str(found) or "?",
            "message": message,
        })

    def require_unit(self, node: Mapping, path: str) -> _Q:
        unit = node.get("unit")
        dimension = node.get("dimension")
        value = _num(node.get("value"), path + ".value")
        if dimension not in DIMENSIONS:
            self.add_unit_issue(path, "enum", str(dimension),
                                "未知量纲：%r" % (dimension,))
        elif not _unit_matches(unit, dimension):
            self.add_unit_issue(path, str(dimension), str(unit),
                                "单位 %r 不属于量纲 %r" % (unit, dimension))
        return _Q(value, str(unit), str(dimension))

    def intermediate_value(self, intermediate_id: str, path: str) -> _Q:
        if intermediate_id in self.cache:
            return self.cache[intermediate_id]
        declaration = self.intermediates.get(intermediate_id)
        if declaration is None:
            raise _ContractError(path, "引用未声明的中间量：%s" % intermediate_id)
        if intermediate_id in self.stack:
            raise _ContractError(path, "中间量循环引用：%s" % intermediate_id)
        self.stack.append(intermediate_id)
        try:
            quantity = self.eval_node(declaration.get("expr"),
                                      "intermediates[%s].expr" % intermediate_id)
        finally:
            self.stack.pop()
        self.cache[intermediate_id] = quantity
        return quantity

    def line_value(self, line_key: str, path: str) -> _Q:
        if line_key == self.line.get("line_key"):
            raise _ContractError(path, "行不能引用自身：%s" % line_key)
        if line_key in self.line_stack:
            raise _ContractError(path, "行引用循环：%s" % line_key)
        target = self.all_lines.get(line_key)
        if target is None:
            raise _ContractError(path, "引用不存在的行：%s" % line_key)
        child = _EvalContext(self.case, self.data, target, self.all_lines,
                             self.eps, params=self.params)
        child.line_stack = list(self.line_stack) + [self.line.get("line_key")]
        child.intermediates = {
            item["id"]: item for item in target.get("intermediates") or []
            if isinstance(item, Mapping) and isinstance(item.get("id"), str)
        }
        result = _run_line_eval(child)
        self.unit_issues.extend(child.unit_issues)
        self.const_mismatches.extend(child.const_mismatches)
        if result.contract_error:
            raise _ContractError(path, result.contract_error)
        if result.domain_error:
            raise _DomainError(result.domain_error)
        if result.root is None:
            raise _ContractError(path, "上游行无可重算结果：%s" % line_key)
        return result.root

    # -- nodes ------------------------------------------------------------
    def eval_node(self, node: Any, path: str) -> _Q:
        if not isinstance(node, Mapping):
            raise _ContractError(path, "IR 节点必须是对象")
        kind = node.get("kind")
        if kind == "num":
            return self.require_unit(node, path)
        if kind == "param":
            param_id = node.get("param_id")
            param = self.params.get(param_id)
            if param is None:
                raise _ContractError(path, "引用未知参数：%r" % (param_id,))
            if param.get("type") != "quantity":
                raise _ContractError(path, "IR 只能引用 quantity 参数：%r"
                                     % (param_id,))
            value = _num(param.get("value"), "params[%s].value" % param_id)
            unit, dimension = param.get("unit"), param.get("dimension")
            if dimension not in DIMENSIONS:
                self.add_unit_issue(path, "enum", str(dimension),
                                    "参数量纲未知：%r" % (dimension,))
            elif not _unit_matches(unit, dimension):
                self.add_unit_issue(path, str(dimension), str(unit),
                                    "参数单位 %r 不属于量纲 %r"
                                    % (unit, dimension))
            return _Q(value, str(unit), str(dimension))
        if kind == "intermediate":
            intermediate_id = node.get("id")
            if not isinstance(intermediate_id, str):
                raise _ContractError(path, "intermediate.id 非法")
            return self.intermediate_value(intermediate_id, path)
        if kind == "line":
            line_key = node.get("line_key")
            if not isinstance(line_key, str) or not line_key.strip():
                raise _ContractError(path, "line.line_key 非法")
            return self.line_value(line_key, path)
        if kind == "table":
            return self._eval_table(node, path)
        if kind == "const":
            return self._eval_const(node, path)
        if kind == "op":
            return self._eval_op(node, path)
        if kind == "convert":
            return self._eval_convert(node, path)
        if kind == "compare":
            raise _ContractError(path, "compare 只能作为计算行根节点")
        raise _ContractError(path, "未知 IR kind：%r" % (kind,))

    def _eval_const(self, node: Mapping, path: str) -> _Q:
        name = node.get("name")
        source_ref = node.get("source_ref")
        resolver = _CONST_RESOLVERS.get((name, source_ref))
        if resolver is None:
            raise _ContractError(
                path, "常量 %r（source_ref=%r）无法由模块 data 独立解析"
                % (name, source_ref))
        value, unit, dimension = resolver(self.data)
        declared_unit = node.get("unit")
        declared_dimension = node.get("dimension")
        if (declared_unit != unit or declared_dimension != dimension):
            self.add_unit_issue(
                path, "%s/%s" % (unit, dimension),
                "%s/%s" % (declared_unit, declared_dimension),
                "const 单位/量纲与模块 data 不一致：%s" % name)
        declared_value = _num(node.get("value"), path + ".value")
        if not _within(declared_value, float(value), 1e-12, 1e-12):
            self.const_mismatches.append({
                "node_path": path,
                "name": name,
                "source_ref": source_ref,
                "declared": declared_value,
                "resolved": float(value),
            })
        return _Q(float(value), unit, dimension)

    def _eval_convert(self, node: Mapping, path: str) -> _Q:
        inner = self.eval_node(node.get("value"), path + ".value")
        from_unit = node.get("from_unit")
        to_unit = node.get("to_unit")
        factor = _num(node.get("factor"), path + ".factor")
        if factor <= 0:
            raise _ContractError(path, "convert.factor 必须为正")
        if from_unit != inner.unit:
            self.add_unit_issue(
                path, "unit:%s" % inner.unit, "unit:%s" % (from_unit,),
                "convert.from_unit 与操作数单位不一致")
        from_dims = _unit_dimensions(from_unit) if isinstance(from_unit, str) else set()
        to_dims = _unit_dimensions(to_unit) if isinstance(to_unit, str) else set()
        common = from_dims & to_dims
        if not common:
            self.add_unit_issue(path, str(inner.dimension), str(to_unit),
                                "convert 跨维度：%r → %r" % (from_unit, to_unit))
        elif inner.dimension not in common:
            self.add_unit_issue(path, str(inner.dimension),
                                str(sorted(common)[0]),
                                "convert 操作数量纲不在换算单位内")
            common = {inner.dimension} if (to_unit, inner.dimension) in _UNIT_FACTOR else common
        dimension = inner.dimension if inner.dimension in common else sorted(common)[0]
        try:
            expected = (_UNIT_FACTOR[(from_unit, dimension)]
                        / _UNIT_FACTOR[(to_unit, dimension)])
        except KeyError:
            expected = None
            self.add_unit_issue(path, str(dimension), "unknown",
                                "无法确定换算系数：%r → %r" % (from_unit, to_unit))
        if expected is not None and not _within(factor, expected, 1e-12, 1e-12):
            self.add_unit_issue(
                path, "factor:%r" % expected, "factor:%r" % factor,
                "convert.factor 与单位表不一致")
        return _Q(inner.value * factor, str(to_unit), dimension)

    def _eval_op(self, node: Mapping, path: str) -> _Q:
        op = node.get("op")
        args = node.get("args")
        if op not in _OPS:
            raise _ContractError(path, "非白名单运算符：%r" % (op,))
        if not isinstance(args, list) or not args:
            raise _ContractError(path, "op.args 必须是非空数组")
        _check_arity(op, len(args), path)
        quantities = [self.eval_node(arg, "%s.args[%d]" % (path, index))
                      for index, arg in enumerate(args)]
        if op in ("+", "-"):
            return self._op_add_sub(op, quantities, path)
        if op == "*":
            return self._op_mul(quantities, path)
        if op == "/":
            return self._op_div(quantities[0], quantities[1], path)
        if op == "pow":
            return self._op_pow(quantities[0], quantities[1], path)
        if op in ("max", "min"):
            return self._op_max_min(op, quantities, path)
        return self._op_unary(op, quantities[0], path)

    def _op_add_sub(self, op: str, quantities: Sequence[_Q], path: str) -> _Q:
        first = quantities[0]
        if op == "-" and len(quantities) == 1:
            return _Q(-first.value, first.unit, first.dimension)
        value = first.value
        for index, quantity in enumerate(quantities[1:], start=1):
            if (quantity.dimension != first.dimension
                    or quantity.unit != first.unit):
                self.add_unit_issue(
                    "%s.args[%d]" % (path, index), first.dimension,
                    quantity.dimension,
                    "+/- 两侧量纲/单位不一致：%s/%s vs %s/%s"
                    % (first.unit, first.dimension,
                       quantity.unit, quantity.dimension))
            value = value + quantity.value if op == "+" else value - quantity.value
        return _Q(value, first.unit, first.dimension)

    def _op_mul(self, quantities: Sequence[_Q], path: str) -> _Q:
        acc = quantities[0]
        for index, quantity in enumerate(quantities[1:], start=1):
            try:
                dimension = _mul_dimension(acc.dimension, quantity.dimension)
                unit = _mul_unit(acc.unit, acc.dimension, quantity.unit,
                                 quantity.dimension, dimension)
            except _DomainError as exc:
                self.add_unit_issue("%s.args[%d]" % (path, index),
                                    acc.dimension, quantity.dimension,
                                    str(exc))
                dimension, unit = acc.dimension, acc.unit
            acc = _Q(acc.value * quantity.value, unit, dimension)
        return acc

    def _op_div(self, lhs: _Q, rhs: _Q, path: str) -> _Q:
        if rhs.value == 0:
            raise _DomainError("除数为 0")
        try:
            dimension = _div_dimension(lhs.dimension, rhs.dimension)
            unit = _div_unit(lhs.unit, lhs.dimension, rhs.unit,
                             rhs.dimension, dimension)
        except _DomainError as exc:
            self.add_unit_issue(path, lhs.dimension, rhs.dimension, str(exc))
            dimension, unit = lhs.dimension, lhs.unit
        return _Q(lhs.value / rhs.value, unit, dimension)

    def _op_pow(self, base: _Q, exponent: _Q, path: str) -> _Q:
        if exponent.dimension not in ("ratio", "count"):
            raise _ContractError(path, "pow 指数必须无量纲")
        power = exponent.value
        if abs(power - 0.5) <= 1e-9:
            if base.value < 0:
                raise _DomainError("pow(x,0.5) 的底数不得为负")
            vector = (_dim_vector(base.dimension)[0] * 0.5,
                      _dim_vector(base.dimension)[1] * 0.5)
            if vector != (0, 0):
                if (abs(vector[0] - round(vector[0])) > 1e-9
                        or abs(vector[1] - round(vector[1])) > 1e-9):
                    raise _DomainError("pow(x,0.5) 结果量纲不在支持表内：%s"
                                       % base.dimension)
                dimension = _vector_dimension(vector)
                if dimension is None:
                    raise _DomainError("pow(x,0.5) 结果量纲不在支持表内：%s"
                                       % base.dimension)
                unit = _canonical_unit(dimension)
            else:
                dimension, unit = "ratio", "-"
            return _Q(math.sqrt(base.value), unit, dimension)
        if abs(power - round(power)) > 1e-9:
            raise _ContractError(path, "pow 指数必须为整数或 0.5：%r" % (power,))
        power = int(round(power))
        vector = (_dim_vector(base.dimension)[0] * power,
                  _dim_vector(base.dimension)[1] * power)
        if vector == (0, 0):
            dimension, unit = "ratio", "-"
        else:
            dimension = _vector_dimension(vector)
            if dimension is None:
                raise _DomainError("pow 结果量纲不在支持表内：%s^%d"
                                   % (base.dimension, power))
            if power == 2 and base.unit in ("mm", "cm", "m"):
                unit = base.unit + "2"
            else:
                unit = _canonical_unit(dimension)
        value = base.value ** power
        if not math.isfinite(value):
            raise _DomainError("pow 结果非有限")
        return _Q(value, unit, dimension)

    def _op_max_min(self, op: str, quantities: Sequence[_Q], path: str) -> _Q:
        first = quantities[0]
        for index, quantity in enumerate(quantities[1:], start=1):
            if (quantity.dimension != first.dimension
                    or quantity.unit != first.unit):
                self.add_unit_issue(
                    "%s.args[%d]" % (path, index), first.dimension,
                    quantity.dimension, "max/min 两侧量纲/单位不一致")
        values = [quantity.value for quantity in quantities]
        value = max(values) if op == "max" else min(values)
        return _Q(value, first.unit, first.dimension)

    def _op_unary(self, op: str, quantity: _Q, path: str) -> _Q:
        if op == "abs":
            value = abs(quantity.value)
        elif op == "ceil":
            value = float(math.ceil(quantity.value))
        else:
            # half-up（契约精度策略；不是 Python 的 banker's rounding）
            value = (float(math.floor(quantity.value + 0.5))
                     if quantity.value >= 0
                     else float(math.ceil(quantity.value - 0.5)))
        if not math.isfinite(value):
            raise _DomainError("一元运算结果非有限")
        return _Q(value, quantity.unit, quantity.dimension)

    def _eval_table(self, node: Mapping, path: str) -> _Q:
        table_id = node.get("table_id")
        if not isinstance(table_id, str) or not table_id:
            raise _ContractError(path, "table.table_id 非法")
        name = table_id.rsplit("-", 1)[-1]
        if name not in _TABLE_OUTPUT:
            raise _ContractError(path, "未登记的表：%s" % table_id)
        row = node.get("row")
        if not isinstance(row, Mapping) or not row:
            raise _ContractError(path, "table.row 必须是非空对象")
        column = node.get("column")
        mode = node.get("lookup_mode")
        if mode not in _LOOKUP_MODES:
            raise _ContractError(path, "lookup_mode 非法：%r" % (mode,))
        coordinates = self._resolve_row(row, path)
        value = _table_lookup(self.data, name, coordinates, column, mode, path)
        unit, dimension = _TABLE_OUTPUT[name]
        return _Q(value, unit, dimension)

    def _resolve_row(self, row: Mapping, path: str) -> dict:
        coordinates = {}
        for key, value in row.items():
            if isinstance(value, str) and value in _LOOKUP_MODES:
                if key not in self.intermediates:
                    raise _ContractError(
                        path, "table.row[%s] 的 %r 模式引用不存在的中间量"
                        % (key, value))
                quantity = self.intermediate_value(key, path)
                coordinates[key] = _apply_tick_mode(quantity.value, value, path)
            else:
                coordinates[key] = value
        return coordinates


def _check_arity(op: str, count: int, path: str) -> None:
    if op in ("+", "*", "max", "min") and not (2 <= count <= 4):
        raise _ContractError(path, "%s 需要 2–4 个参数，得到 %d" % (op, count))
    if op == "-" and not (1 <= count <= 2):
        raise _ContractError(path, "- 需要 1–2 个参数，得到 %d" % (count,))
    if op in ("/", "pow") and count != 2:
        raise _ContractError(path, "%s 需要 2 个参数，得到 %d" % (op, count))
    if op in ("abs", "ceil", "round") and count != 1:
        raise _ContractError(path, "%s 需要 1 个参数，得到 %d" % (op, count))


def _apply_tick_mode(value: float, mode: str, path: str) -> float:
    if mode == "ceil":
        return float(math.ceil(value))
    if mode == "floor":
        return float(math.floor(value))
    if mode == "exact":
        return value
    raise _ContractError(path, "table.row 模式标记不能为 linear")


# -- const resolvers ---------------------------------------------------------
def _threshold_value(data: Mapping, threshold_id: str) -> Any:
    entry = (data.get("thresholds") or {}).get(threshold_id)
    if not isinstance(entry, Mapping) or "value" not in entry:
        raise _ContractError("thresholds", "缺少阈值：%s" % threshold_id)
    return entry["value"]


def _const_k(data):
    return (float((data.get("constants") or {})["k_length_add"]), "-", "ratio")


def _const_section(name, key):
    def resolver(data):
        value = _threshold_value(data, "T-JGJ130-section-props")
        return (float(value[key]), {"A_mm2": "mm2", "i_mm": "mm"}[key],
                {"A_mm2": "area", "i_mm": "length"}[key])
    return resolver


def _const_partial(name):
    def resolver(data):
        value = _threshold_value(data, "T-JGJ130-partial-factors")
        return (float(value[name]), "-", "ratio")
    return resolver


def _const_steel(data):
    return (float(_threshold_value(data, "T-JGJ130-steel-design")),
            "N/mm2", "stress")


def _const_eps_cu(data):
    return (float((data.get("constants") or {})["eps_cu"]), "-", "ratio")


def _const_capacity_increase_max(data):
    return (float((data.get("constants") or {})["capacity_increase_max"]),
            "-", "ratio")


_CONST_RESOLVERS = {
    ("k", "JGJ130-5.2.8"): _const_k,
    ("A", "JGJ130-B.0.1"): _const_section("A", "A_mm2"),
    ("i", "JGJ130-B.0.1"): _const_section("i", "i_mm"),
    ("γG", "JGJ130-5.1.2"): _const_partial("永久荷载"),
    ("γQ", "JGJ130-5.1.2"): _const_partial("可变荷载"),
    ("f", "JGJ130-5.1.6"): _const_steel,
    ("eps_cu", "GB50367-10.2.3-eps_cu"): _const_eps_cu,
    ("capacity_increase_max", "GB50367-10.2.10-limit"):
        _const_capacity_increase_max,
}


# -- table lookup ------------------------------------------------------------
_TABLE_OUTPUT = {
    "phi": ("-", "ratio"),
    "mu": ("-", "ratio"),
    "gk": ("kN/m", "line_load"),
    "wind_phi_a05": ("-", "ratio"),
}


def _ticks(keys: Sequence[float]) -> list:
    return sorted(float(key) for key in keys)


def _pick_tick(ticks: Sequence[float], value: float, mode: str,
               path: str) -> float:
    if mode == "exact":
        for tick in ticks:
            if abs(tick - value) <= 1e-9:
                return tick
        raise _DomainError("%s：值 %r 不在离散档 %s 内" % (path, value, ticks))
    if mode == "ceil":
        for tick in ticks:
            if tick >= value - 1e-12:
                return tick
        raise _DomainError("%s：值 %r 超出查表域上界" % (path, value))
    if mode == "floor":
        for tick in reversed(ticks):
            if tick <= value + 1e-12:
                return tick
        raise _DomainError("%s：值 %r 超出查表域下界" % (path, value))
    raise _DomainError("%s：linear 模式不适用于离散档选择" % path)


def _interp_1d(ticks: Sequence[float], values: Sequence[float], value: float,
               mode: str, path: str) -> float:
    if mode != "linear":
        tick = _pick_tick(ticks, value, mode, path)
        return float(values[ticks.index(tick)])
    if value < ticks[0] - 1e-9 or value > ticks[-1] + 1e-9:
        raise _DomainError("%s：值 %r 超出查表域 [%s, %s]"
                           % (path, value, ticks[0], ticks[-1]))
    for index in range(len(ticks) - 1):
        lower, upper = ticks[index], ticks[index + 1]
        if lower - 1e-12 <= value <= upper + 1e-12:
            if upper == lower:
                return float(values[index])
            ratio = (value - lower) / (upper - lower)
            return float(values[index] + ratio * (values[index + 1] - values[index]))
    return float(values[-1])


def _table_lookup(data: Mapping, name: str, row: Mapping, column: Any,
                  mode: str, path: str) -> float:
    tables = data.get("tables") or {}
    table = tables.get(name)
    if not isinstance(table, Mapping):
        raise _ContractError(path, "模块 data 缺表：%s" % name)
    if name == "phi":
        return _lookup_phi(table, row, column, mode, path)
    if name == "mu":
        return _lookup_mu(table, row, column, mode, path)
    if name == "gk":
        return _lookup_gk(table, row, column, mode, path)
    if name == "wind_phi_a05":
        return _lookup_grid_exact(table, row, mode, path)
    raise _ContractError(path, "未实现的表：%s" % name)


def _lookup_phi(table: Mapping, row: Mapping, column: Any, mode: str,
                path: str) -> float:
    if column != "Q235":
        raise _ContractError(path, "phi 表未登记的列：%r" % (column,))
    if "lambda" not in row:
        raise _ContractError(path, "phi 表 row 缺 lambda")
    lam = _num(row["lambda"], path + ".row.lambda")
    if lam <= 0:
        raise _DomainError("长细比 λ 必须为正：%r" % (lam,))
    max_lambda = float(table.get("max_lambda"))
    if lam > max_lambda:
        return float(table["over_250_numerator"]) / (lam * lam)
    flat = {}
    for base_text, values in (table.get("rows") or {}).items():
        base = int(base_text)
        for offset, value in enumerate(values):
            flat[base + offset] = float(value)
    ticks = _ticks(flat)
    value = _interp_1d(ticks, [flat[tick] for tick in ticks], lam, mode, path)
    return value


def _lookup_mu(table: Mapping, row: Mapping, column: Any, mode: str,
               path: str) -> float:
    rows = row.get("rows")
    if not isinstance(rows, str) or rows not in table:
        raise _ContractError(path, "mu 表排数非法：%r" % (rows,))
    if "lb_mm" in row:
        coordinate = _num(row["lb_mm"], path + ".row.lb_mm") / 1000.0
    elif "lb_m" in row:
        coordinate = _num(row["lb_m"], path + ".row.lb_m")
    else:
        raise _ContractError(path, "mu 表 row 缺 lb_mm")
    entry = table[rows]
    if not isinstance(entry, Mapping) or not entry:
        raise _ContractError(path, "mu 表 %s 无双排/单排数据" % rows)
    keys = _ticks(entry)
    if rows == "single" and len(keys) == 1:
        key = keys[0]
    else:
        key = _pick_tick(keys, coordinate, mode, path)
    if str(column) not in entry[str(key)]:
        raise _ContractError(path, "mu 表未登记的列：%r" % (column,))
    return float(entry[str(key)][str(column)])


def _axis_coordinates(row: Mapping, axis: str, path: str):
    for suffix in ("_mm", "_m"):
        key = axis + suffix
        if key in row:
            value = _num(row[key], path + ".row." + key)
            return value / 1000.0 if suffix == "_mm" else value
    raise _ContractError(path, "表 row 缺 %s_mm" % axis)


def _lookup_gk(table: Mapping, row: Mapping, column: Any, mode: str,
               path: str) -> float:
    rows = row.get("rows")
    if not isinstance(rows, str) or rows not in ("single", "double"):
        raise _ContractError(path, "gk 表排数非法：%r" % (rows,))
    h = _axis_coordinates(row, "h", path)
    la = _axis_coordinates(row, "la", path)
    h_rows = _ticks(table.get("h_rows") or [])
    la_cols = _ticks(table.get("la_cols") or [])
    matrix = table.get(rows)
    if not isinstance(matrix, Mapping):
        raise _ContractError(path, "gk 表缺 %s 矩阵" % rows)
    if mode == "linear":
        columns = []
        for la_key in la_cols:
            values = [float(matrix[str(hh)][str(la_key)]) for hh in h_rows]
            columns.append(_interp_1d(h_rows, values, h, "linear", path))
        return _interp_1d(la_cols, columns, la, "linear", path)
    h_key = _pick_tick(h_rows, h, mode, path)
    la_key = _pick_tick(la_cols, la, mode, path)
    return float(matrix[str(h_key)][str(la_key)])


def _lookup_grid_exact(table: Mapping, row: Mapping, mode: str,
                       path: str) -> float:
    h = _axis_coordinates(row, "h", path)
    la = _axis_coordinates(row, "la", path)
    h_rows = _ticks(table.get("h_rows") or [])
    la_cols = _ticks(table.get("la_cols") or [])
    matrix = table.get("matrix")
    if not isinstance(matrix, list) or not matrix:
        raise _ContractError(path, "wind_phi_a05 表缺 matrix")
    if mode == "linear":
        rows_values = []
        for index, _ in enumerate(h_rows):
            rows_values.append(_interp_1d(
                la_cols, [float(value) for value in matrix[index]], la,
                "linear", path))
        return _interp_1d(h_rows, rows_values, h, "linear", path)
    h_key = _pick_tick(h_rows, h, mode, path)
    la_key = _pick_tick(la_cols, la, mode, path)
    return float(matrix[h_rows.index(h_key)][la_cols.index(la_key)])


# -- line evaluation ---------------------------------------------------------
def _run_line_eval(ctx: _EvalContext) -> _LineEval:
    line = ctx.line
    line_key = str(line.get("line_key") or "")
    result = _LineEval(line_key=line_key)
    result.intermediates = {}
    root = (line.get("formula") or {}).get("ir") if isinstance(
        line.get("formula"), Mapping) else None
    try:
        if not isinstance(root, Mapping):
            raise _ContractError("formula.ir", "numeric/check 行必须有 IR")
        if root.get("kind") == "compare":
            comparator = root.get("comparator")
            if comparator not in _COMPARATORS:
                raise _ContractError("formula.ir", "comparator 非法：%r"
                                     % (comparator,))
            lhs = ctx.eval_node(root.get("lhs"), "formula.ir.lhs")
            rhs = ctx.eval_node(root.get("rhs"), "formula.ir.rhs")
            result.lhs, result.rhs = lhs, rhs
            result.comparator = comparator
            result.root = lhs
            if lhs.dimension != rhs.dimension or lhs.unit != rhs.unit:
                ctx.add_unit_issue("formula.ir", lhs.dimension, rhs.dimension,
                                   "compare 两侧量纲/单位不一致")
                result.holds = _compare(comparator, lhs.value, rhs.value,
                                        ctx.eps)
            else:
                result.holds = _compare(comparator, lhs.value, rhs.value,
                                        ctx.eps)
            result.expected_verdict = "ok" if result.holds else "rejected"
            result.ratio = _normalize_ratio(comparator, lhs.value, rhs.value,
                                            result.holds)
        else:
            if line.get("kind") == "check":
                raise _ContractError(
                    "formula.ir", "check 行根节点必须是 compare")
            result.root = ctx.eval_node(root, "formula.ir")
            result.expected_verdict = None
            result.ratio = None
    except _ContractError as exc:
        result.contract_error = "%s: %s" % (exc.where, exc.message)
    except _DomainError as exc:
        result.domain_error = str(exc)
    except (KeyError, TypeError, ValueError, ZeroDivisionError) as exc:
        result.domain_error = "求值失败：%s" % (exc,)

    # 所有声明的中间量都重算（包括未被根节点引用的），并比较声明值。
    for intermediate in ctx.line.get("intermediates") or []:
        if not isinstance(intermediate, Mapping):
            continue
        intermediate_id = intermediate.get("id")
        if not isinstance(intermediate_id, str):
            continue
        try:
            quantity = ctx.intermediate_value(
                intermediate_id, "intermediates[%s]" % intermediate_id)
        except _ContractError as exc:
            if result.contract_error is None:
                result.contract_error = "%s: %s" % (exc.where, exc.message)
            continue
        except _DomainError as exc:
            if result.domain_error is None:
                result.domain_error = str(exc)
            continue
        except (KeyError, TypeError, ValueError, ZeroDivisionError) as exc:
            if result.domain_error is None:
                result.domain_error = "中间量求值失败：%s" % (exc,)
            continue
        result.intermediates[intermediate_id] = quantity
        if not _within(_as_float(intermediate.get("value")), quantity.value):
            result.divergences.append({
                "field": "intermediates.%s.value" % intermediate_id,
                "book": intermediate.get("value"),
                "recomputed": quantity.value,
            })
        if intermediate.get("dimension") != quantity.dimension:
            ctx.add_unit_issue(
                "intermediates[%s]" % intermediate_id, quantity.dimension,
                str(intermediate.get("dimension")),
                "中间量量纲与重算不一致：%s" % intermediate_id)
        elif intermediate.get("unit") != quantity.unit:
            ctx.add_unit_issue(
                "intermediates[%s].unit" % intermediate_id,
                "unit:%s" % quantity.unit,
                "unit:%s" % intermediate.get("unit"),
                "中间量单位与重算不一致：%s" % intermediate_id)

    result.unit_issues.extend(ctx.unit_issues)
    result.const_mismatches.extend(ctx.const_mismatches)
    return result


def _compare(comparator: str, lhs: float, rhs: float, eps: float) -> bool:
    if comparator == "<":
        return lhs < rhs
    if comparator == "<=":
        return lhs <= rhs
    if comparator == ">":
        return lhs > rhs
    if comparator == ">=":
        return lhs >= rhs
    return abs(lhs - rhs) <= eps * max(1.0, abs(lhs), abs(rhs))


def _normalize_ratio(comparator: str, lhs: float, rhs: float,
                     holds: bool) -> float:
    if comparator in ("<=", "<", "=="):
        if rhs == 0:
            if holds:
                return 0.0
            raise _DomainError("限值为 0，无法计算越限比")
        return lhs / rhs
    if lhs == 0:
        if holds:
            return 0.0
        raise _DomainError("计算值为 0，无法计算越限比")
    return rhs / lhs


# ---------------------------------------------------------------------------
# 册子结构、哈希、四门
# ---------------------------------------------------------------------------
_REASON_CODES = frozenset({
    "input_invalid", "contract_violation", "stale_case",
    "integrity_mismatch", "recompute_mismatch", "line_rejected",
    "line_blocked", "clause_missing", "clause_version_mismatch",
    "unverified_basis", "unit_dimension_mismatch", "section_missing",
    "line_orphan", "scenario_not_computed", "governing_mismatch",
    "not_run",
})


def _reason(code: str, where: Any, message: str) -> dict:
    assert code in _REASON_CODES, code
    return {
        "code": code,
        "where": str(where) or "unknown",
        "message": str(message) or code,
    }


def _safe_line_key(value: Any) -> str:
    text = str(value or "")
    return text if _LINE_KEY_RE.match(text) else _SAFE_LINE_KEY


def _safe_section(value: Any) -> str:
    text = str(value or "")
    return text if _SECTION_RE.match(text) else _SAFE_SECTION


def _safe_hash(value: Any) -> str:
    text = str(value or "")
    if re.match(r"^sha256:[0-9a-f]{64}$", text):
        return text
    return _ZERO_HASH


def _count_lines(lines: Sequence[Mapping]) -> dict:
    counts = {
        "lines_total": len(lines),
        "numeric": 0,
        "check": 0,
        "narrative": 0,
        "ok": 0,
        "rejected": 0,
        "blocked": 0,
    }
    for line in lines:
        if isinstance(line, Mapping):
            kind = line.get("kind")
            if kind in ("numeric", "check", "narrative"):
                counts[kind] += 1
            verdict = line.get("verdict")
            if verdict in ("ok", "rejected", "blocked"):
                counts[verdict] += 1
    return counts


def _find_non_finite(node: Any, path: str, output: list) -> None:
    if isinstance(node, Mapping):
        for key, value in node.items():
            _find_non_finite(value, "%s.%s" % (path, key), output)
    elif isinstance(node, list):
        for index, value in enumerate(node):
            _find_non_finite(value, "%s[%d]" % (path, index), output)
    elif isinstance(node, float) and not math.isfinite(node):
        output.append(path)


def _check_book_shape(book: Mapping, case: Mapping,
                      lines: Sequence[Mapping]) -> list:
    """结构检查。只把「无法继续验证」的问题记为契约，门问题留给四门。"""
    errors = []
    derived = _count_lines(lines)

    def fail(message: str) -> None:
        errors.append({"where": "book", "message": message})

    non_finite = []
    _find_non_finite(book, "book", non_finite)
    for path in non_finite[:5]:
        fail("书内含非有限数值（JSON 不可发布）：%s" % path)

    if book.get("schema_version") != BOOK_SCHEMA_VERSION:
        fail("book.schema_version 必须为 %s" % BOOK_SCHEMA_VERSION)
    if not isinstance(book.get("book_id"), str):
        fail("book.book_id 必须是字符串")
    case_ref = book.get("case_ref")
    if not isinstance(case_ref, Mapping):
        fail("book.case_ref 必须是对象")
    else:
        if not isinstance(case_ref.get("case_id"), str):
            fail("book.case_ref.case_id 必须是字符串")
        if not re.match(r"^sha256:[0-9a-f]{64}$",
                        str(case_ref.get("case_content_hash") or "")):
            fail("book.case_ref.case_content_hash 必须是 sha256")
    module = book.get("module")
    if not isinstance(module, Mapping):
        fail("book.module 必须是对象")
    else:
        if module.get("slug") != case.get("module", {}).get("slug"):
            fail("book.module.slug 与 case 不一致")
        if module.get("version") != case.get("module", {}).get("version"):
            fail("book.module.version 与 case 钉死版本不一致")
    if book.get("status") not in _STATUSES:
        fail("book.status 非法：%r" % (book.get("status"),))
    if not isinstance(book.get("sections"), list) or not book["sections"]:
        fail("book.sections 必须是非空数组")
    if not isinstance(book.get("scenarios"), list):
        fail("book.scenarios 必须是数组")
    if not isinstance(book.get("refusals"), list):
        fail("book.refusals 必须是数组")
    summary = book.get("summary")
    if not isinstance(summary, Mapping):
        fail("book.summary 必须是对象")
    else:
        for name, value in derived.items():
            if summary.get(name) != value:
                fail("book.summary.%s=%r 与行统计 %r 不一致"
                     % (name, summary.get(name), value))
    integrity = book.get("integrity")
    if not isinstance(integrity, Mapping):
        fail("book.integrity 必须是对象")
    elif not isinstance(integrity.get("line_hashes"), list):
        fail("book.integrity.line_hashes 必须是数组")

    status = book.get("status")
    if status in ("computed", "verified") and (derived["rejected"] or derived["blocked"]):
        fail("status=%s 但 summary.rejected/blocked 非零" % status)
    if status == "failed" and not (derived["rejected"] or derived["blocked"]):
        fail("status=failed 但没有任何 rejected/blocked 行")
    if status == "refused" and not book.get("refusals"):
        fail("status=refused 但 refusals 为空")

    seen_keys = set()
    for index, line in enumerate(lines):
        where = "lines[%d]" % index
        if not isinstance(line, Mapping):
            fail("%s 必须是对象" % where)
            continue
        line_key = line.get("line_key")
        if not isinstance(line_key, str) or not line_key:
            fail("%s.line_key 非法" % where)
        elif line_key in seen_keys:
            fail("line_key 重复：%s" % line_key)
        else:
            seen_keys.add(line_key)
        if line.get("kind") not in _KINDS:
            fail("%s.kind 非法：%r" % (where, line.get("kind")))
        if line.get("verdict") not in _VERDICTS:
            fail("%s.verdict 非法：%r" % (where, line.get("verdict")))
        if not isinstance(line.get("section_id"), str):
            fail("%s.section_id 必须是字符串" % where)
        if not isinstance(line.get("item_id"), str):
            fail("%s.item_id 必须是字符串" % where)
        basis = line.get("basis")
        if basis is not None and not isinstance(basis, Mapping):
            fail("%s.basis 必须是对象" % where)
        inputs = line.get("inputs")
        if not isinstance(inputs, list):
            fail("%s.inputs 必须是数组" % where)
        formula = line.get("formula")
        if not isinstance(formula, Mapping):
            fail("%s.formula 必须是对象" % where)
        elif line.get("kind") in ("numeric", "check") and not isinstance(
                formula.get("ir"), Mapping):
            fail("%s.formula.ir 必须是对象（numeric/check）" % where)
        if not isinstance(line.get("depends_on"), list):
            fail("%s.depends_on 必须是数组" % where)
        governing = line.get("governing")
        if not isinstance(governing, Mapping):
            fail("%s.governing 必须是对象" % where)
        intermediates = line.get("intermediates") or []
        if not isinstance(intermediates, list):
            fail("%s.intermediates 必须是数组" % where)
            intermediates = []
        seen_ids = set()
        for item in intermediates:
            if not isinstance(item, Mapping) or not isinstance(item.get("id"), str):
                fail("%s.intermediates[] 必须是带 id 的对象" % where)
                continue
            if item["id"] in seen_ids:
                fail("%s 中间量 id 重复：%s" % (where, item["id"]))
            seen_ids.add(item["id"])
        if line.get("kind") == "narrative":
            for field_name in ("result", "limit", "ratio"):
                if field_name in line:
                    fail("%s narrative 行不得带 %s" % (where, field_name))
        else:
            result = line.get("result")
            if not isinstance(result, Mapping):
                fail("%s.result 必须是对象（%s）" % (where, line.get("kind")))
            else:
                if not _is_number(result.get("value")):
                    fail("%s.result.value 必须是有限数值" % where)
                if not isinstance(result.get("unit"), str):
                    fail("%s.result.unit 必须是字符串" % where)
                if result.get("dimension") not in DIMENSIONS:
                    fail("%s.result.dimension 非法" % where)
                if not isinstance(result.get("decimals"), int):
                    fail("%s.result.decimals 必须是整数" % where)
        if line.get("kind") == "check":
            limit = line.get("limit")
            if not isinstance(limit, Mapping):
                fail("%s.limit 必须是对象（check）" % where)
            elif limit.get("comparator") not in _COMPARATORS:
                fail("%s.limit.comparator 非法" % where)
            if not _is_number(line.get("ratio")):
                fail("%s.ratio 必须是有限数值（check）" % where)
        if line.get("verdict") == "blocked" and "result" in line:
            fail("%s blocked 行不得带 result" % where)
    return errors


def _integrity_check(book: Mapping, lines: Sequence[Mapping]):
    declared = book.get("integrity") if isinstance(book.get("integrity"), Mapping) else {}
    expected_text = declared.get("book_hash")
    expected = _safe_hash(expected_text)
    actual_text = None
    try:
        actual_text = book_hash(book)
    except Exception:  # noqa: BLE001 - 结构错误已在 shape 检查中记录
        actual_text = None
    actual = _safe_hash(actual_text)
    declared_lines = {}
    for entry in declared.get("line_hashes") or []:
        if (isinstance(entry, Mapping)
                and isinstance(entry.get("line_key"), str)
                and isinstance(entry.get("sha256"), str)):
            declared_lines[entry["line_key"]] = entry["sha256"]
    mismatched = []
    actual_keys = set()
    for line in lines:
        if not isinstance(line, Mapping):
            continue
        line_key = line.get("line_key")
        if not isinstance(line_key, str):
            continue
        actual_keys.add(line_key)
        try:
            digest = line_hash(line)
        except Exception:  # noqa: BLE001
            digest = ""
        if declared_lines.get(line_key) != digest:
            mismatched.append(line_key)
    for line_key in sorted(set(declared_lines) - actual_keys):
        mismatched.append(line_key)
    mismatched = sorted(set(mismatched))
    match = (expected_text == actual_text
             and _safe_hash(expected_text) == _safe_hash(actual_text)
             and not mismatched
             and set(declared_lines) == actual_keys)
    return {
        "status": "match" if match else "mismatch",
        "book_hash_expected": expected,
        "book_hash_actual": actual,
        "lines_checked": len(lines),
        "mismatched_line_keys": [_safe_line_key(key) for key in mismatched],
        "scope": "tamper_detection_only",
        "_mismatched_raw": mismatched,
        "_expected_missing": not isinstance(expected_text, str),
    }


def _data_clause_index(data: Mapping) -> dict:
    index = {}
    for entry in (data.get("clauses") or {}).values():
        if not isinstance(entry, Mapping):
            continue
        key = (entry.get("code"), entry.get("clause"))
        index.setdefault(key, []).append(entry)
    return index


def _data_clause_ids(data: Mapping) -> set:
    ids = set()
    for entry in (data.get("clauses") or {}).values():
        if not isinstance(entry, Mapping):
            continue
        source = entry.get("review_source")
        if isinstance(source, Mapping) and source.get("clause_id"):
            ids.add(source["clause_id"])
        code, clause = entry.get("code"), entry.get("clause")
        if isinstance(code, str) and isinstance(clause, str):
            ids.add("%s-%s" % (code.replace(" ", ""), clause))
            ids.add("%s %s" % (code, clause))
            ids.add(clause)
    return ids


def _clause_gate(case: Mapping, data: Optional[Mapping],
                 lines: Sequence[Mapping]):
    missing = []
    version_mismatch = []
    unverified_ok = []
    reasons = []
    if data is None:
        return {
            "status": "not_run",
            "lines_checked": 0,
            "missing": [],
            "version_mismatch": [],
            "unverified_numeric_ok": [],
            "_reasons": [],
        }, reasons
    index = _data_clause_index(data)
    clause_ids = _data_clause_ids(data)
    declared = {(entry.get("code"), entry.get("version"))
                for entry in case.get("standard_versions") or []
                if isinstance(entry, Mapping)}
    for line in lines:
        if not isinstance(line, Mapping):
            continue
        line_key = _safe_line_key(line.get("line_key"))
        basis = line.get("basis") if isinstance(line.get("basis"), Mapping) else {}
        code = basis.get("code")
        clause = basis.get("clause")
        version = basis.get("version")
        if not (isinstance(code, str) and code.strip()
                and isinstance(clause, str) and clause.strip()
                and isinstance(version, str) and version.strip()):
            entry = {"line_key": line_key,
                     "code": str(code or "?"), "clause": str(clause or "?")}
            missing.append(entry)
            reasons.append(_reason(
                "clause_missing", line_key,
                "依据缺 code/clause/version：%r" % (basis,)))
            continue
        candidates = index.get((code, clause), [])
        if not candidates:
            missing.append({"line_key": line_key, "code": code,
                            "clause": clause})
            reasons.append(_reason(
                "clause_missing", line_key,
                "模块 data 无此条款：%s %s" % (code, clause)))
            continue
        matched = [entry for entry in candidates
                   if entry.get("version") == version]
        if not matched:
            found = ", ".join(sorted({str(entry.get("version"))
                                      for entry in candidates}))
            version_mismatch.append({
                "line_key": line_key, "code": code, "clause": clause,
                "declared_version": version, "found_version": found or "?",
            })
            reasons.append(_reason(
                "clause_version_mismatch", line_key,
                "声明的规范版本 %s 不在模块 data（找到 %s）"
                % (version, found or "?")))
            continue
        if (code, version) not in declared:
            version_mismatch.append({
                "line_key": line_key, "code": code, "clause": clause,
                "declared_version": version,
                "found_version": "<case.standard_versions 未声明>",
            })
            reasons.append(_reason(
                "clause_version_mismatch", line_key,
                "条款 %s %s 不在 case.standard_versions" % (code, version)))
        entry = matched[0]
        data_verified = (entry.get("review_status") == "verified"
                         and bool(entry.get("review_ref")))
        book_verified = (basis.get("review_status") == "verified"
                         and bool(basis.get("review_ref")))
        if not data_verified or not book_verified:
            if line.get("kind") in ("numeric", "check") and line.get("verdict") == "ok":
                unverified_ok.append(line_key)
            reasons.append(_reason(
                "unverified_basis", line_key,
                "依据未核对或缺 review_ref（data=%r book=%r）"
                % (entry.get("review_status"), basis.get("review_status"))))
        for ref in line.get("clause_refs") or []:
            if not isinstance(ref, str):
                continue
            if ref not in clause_ids:
                missing.append({"line_key": line_key, "code": code,
                                "clause": ref})
                reasons.append(_reason(
                    "clause_missing", line_key,
                    "clause_refs 无法解析：%s" % ref))
    status = "pass" if not (missing or version_mismatch or
                            any(item["code"] == "unverified_basis"
                                for item in reasons)) else "fail"
    return {
        "status": status,
        "lines_checked": len(lines),
        "missing": missing,
        "version_mismatch": version_mismatch,
        "unverified_numeric_ok": unverified_ok,
        "_reasons": reasons,
    }, reasons


def _coverage_gate(case: Mapping, book: Mapping,
                   lines: Sequence[Mapping]):
    requested = sorted({entry.get("section_id") for entry in case.get("sections") or []
                        if isinstance(entry, Mapping)
                        and _SECTION_RE.match(str(entry.get("section_id") or ""))})
    book_sections = book.get("sections") if isinstance(book.get("sections"), list) else []
    line_keys = {line.get("line_key") for line in lines
                 if isinstance(line, Mapping) and isinstance(line.get("line_key"), str)}
    section_lines = {}
    invalid_sections = []
    for section in book_sections:
        if not isinstance(section, Mapping):
            continue
        section_id = section.get("section_id")
        if not _SECTION_RE.match(str(section_id or "")):
            invalid_sections.append(section_id)
            continue
        keys = section.get("line_keys")
        keys = [key for key in keys if isinstance(key, str)] if isinstance(keys, list) else []
        section_lines.setdefault(section_id, []).extend(keys)
    produced = sorted(section_id for section_id, keys in section_lines.items() if keys)
    missing = sorted(set(requested) - set(produced))
    orphans = set()
    for section_id, keys in section_lines.items():
        for key in keys:
            if key not in line_keys:
                orphans.add(key)
    members = set()
    for keys in section_lines.values():
        for key in keys:
            if key in members:
                orphans.add(key)
            members.add(key)
    for key in line_keys:
        if key not in members:
            orphans.add(key)
    extras = sorted(set(produced) - set(requested))
    reasons = []
    for section_id in missing:
        reasons.append(_reason("section_missing", section_id,
                               "case 声明章节 %s 未被产出" % section_id))
    for section_id in extras:
        reasons.append(_reason("section_missing", section_id,
                               "书产出 case 未声明的章节 %s" % section_id))
    for section_id in invalid_sections:
        reasons.append(_reason("section_missing", _SAFE_SECTION,
                               "书章节 id 非法：%r" % (section_id,)))
    for key in sorted(orphans):
        reasons.append(_reason("line_orphan", _safe_line_key(key),
                               "行未归入唯一章节或章节行号不存在：%s" % key))
    status = "pass" if not (missing or extras or invalid_sections or orphans) else "fail"
    return {
        "status": status,
        "requested_sections": requested,
        "produced_sections": produced,
        "missing_sections": missing,
        "_reasons": reasons,
    }, reasons


def _compare_line_book(evaluation: _LineEval, line: Mapping) -> None:
    """把 book 声明值与独立重算值比较；差异写入 evaluation.divergences。"""
    result = line.get("result") if isinstance(line.get("result"), Mapping) else {}
    root = evaluation.root
    if root is not None:
        if not isinstance(result.get("unit"), str) or result.get("dimension") not in DIMENSIONS:
            evaluation.unit_issues.append({
                "node_path": "result",
                "expected_dimension": root.dimension,
                "found_dimension": str(result.get("dimension")),
                "message": "result 单位/量纲声明非法",
            })
        else:
            if result["dimension"] != root.dimension:
                evaluation.unit_issues.append({
                    "node_path": "result",
                    "expected_dimension": root.dimension,
                    "found_dimension": result["dimension"],
                    "message": "result.dimension 与重算不一致",
                })
            elif result["unit"] != root.unit:
                evaluation.unit_issues.append({
                    "node_path": "result.unit",
                    "expected_dimension": "unit:%s" % root.unit,
                    "found_dimension": "unit:%s" % result["unit"],
                    "message": "result.unit 与重算不一致",
                })
        if not _within(_as_float(result.get("value")), root.value):
            evaluation.divergences.append({
                "field": "result.value",
                "book": result.get("value"),
                "recomputed": root.value,
            })
    if line.get("kind") == "check":
        limit = line.get("limit") if isinstance(line.get("limit"), Mapping) else {}
        rhs = evaluation.rhs
        if rhs is not None:
            if limit.get("dimension") != rhs.dimension:
                evaluation.unit_issues.append({
                    "node_path": "limit",
                    "expected_dimension": rhs.dimension,
                    "found_dimension": str(limit.get("dimension")),
                    "message": "limit.dimension 与重算不一致",
                })
            elif limit.get("unit") != rhs.unit:
                evaluation.unit_issues.append({
                    "node_path": "limit.unit",
                    "expected_dimension": "unit:%s" % rhs.unit,
                    "found_dimension": "unit:%s" % limit.get("unit"),
                    "message": "limit.unit 与重算不一致",
                })
            if not _within(_as_float(limit.get("value")), rhs.value):
                evaluation.divergences.append({
                    "field": "limit.value",
                    "book": limit.get("value"),
                    "recomputed": rhs.value,
                })
        if limit.get("comparator") != evaluation.comparator:
            evaluation.divergences.append({
                "field": "limit.comparator",
                "book": limit.get("comparator"),
                "recomputed": evaluation.comparator,
            })
        if not _within(_as_float(line.get("ratio")), evaluation.ratio):
            evaluation.divergences.append({
                "field": "ratio",
                "book": line.get("ratio"),
                "recomputed": evaluation.ratio,
            })
        if line.get("verdict") != evaluation.expected_verdict:
            evaluation.divergences.append({
                "field": "verdict",
                "book": line.get("verdict"),
                "recomputed": evaluation.expected_verdict,
            })


def _scenario_param_views(case: Mapping) -> dict:
    """工况 → 生效参数视图（基础 case 参数 + 该工况 ``overrides``）。"""
    base = {param["id"]: param for param in case.get("params") or []
            if isinstance(param, Mapping) and isinstance(param.get("id"), str)}
    views = {}
    for scenario in case.get("scenarios") or []:
        if not isinstance(scenario, Mapping):
            continue
        scenario_id = scenario.get("scenario_id")
        if not isinstance(scenario_id, str):
            continue
        overrides = scenario.get("overrides")
        if not isinstance(overrides, Mapping) or not overrides:
            views[scenario_id] = dict(base)
            continue
        effective = {}
        for param_id, param in base.items():
            if param_id in overrides:
                view = dict(param)
                view["value"] = overrides[param_id]
                effective[param_id] = view
            else:
                effective[param_id] = param
        views[scenario_id] = effective
    return views


def _collect_line_refs(node: Any, output: set) -> None:
    if isinstance(node, Mapping):
        if node.get("kind") == "line" and isinstance(node.get("line_key"), str):
            output.add(node["line_key"])
        for value in node.values():
            _collect_line_refs(value, output)
    elif isinstance(node, list):
        for item in node:
            _collect_line_refs(item, output)


def _line_node_refs(line: Mapping) -> set:
    refs = set()
    formula = line.get("formula")
    if isinstance(formula, Mapping):
        _collect_line_refs(formula.get("ir"), refs)
    for intermediate in line.get("intermediates") or []:
        if isinstance(intermediate, Mapping):
            _collect_line_refs(intermediate.get("expr"), refs)
    return refs


def _as_float(value: Any) -> Optional[float]:
    if _is_number(value):
        return float(value)
    return None


def _evaluate_lines(case: Mapping, data: Mapping, lines: Sequence[Mapping]):
    """逐行独立重算 + 输入/结果/限值对账。返回 evaluations 与契约错误。

    每行按 ``governing.scenario_id`` 套用该工况 ``overrides`` 后的生效参数值；
    并把跨工况 ``line`` 引用记为契约错误（上游行只允许同工况）。
    """
    all_lines = {line["line_key"]: line for line in lines
                 if isinstance(line, Mapping)
                 and isinstance(line.get("line_key"), str)}
    params_by_scenario = _scenario_param_views(case)
    evaluations = {}
    contract_errors = []
    for line in lines:
        if not isinstance(line, Mapping) or line.get("kind") not in ("numeric", "check"):
            continue
        line_key = line.get("line_key")
        if not isinstance(line_key, str):
            continue
        governing = (line.get("governing")
                     if isinstance(line.get("governing"), Mapping) else {})
        scenario_id = governing.get("scenario_id")
        params = params_by_scenario.get(scenario_id)
        if params is None:
            contract_errors.append({
                "where": line_key,
                "message": "行所属工况未在 case.scenarios 声明：%r"
                           % (scenario_id,)})
            continue
        for ref in sorted(_line_node_refs(line)):
            target = all_lines.get(ref)
            if target is None:
                continue
            target_governing = (target.get("governing")
                                if isinstance(target.get("governing"), Mapping)
                                else {})
            if target_governing.get("scenario_id") != scenario_id:
                contract_errors.append({
                    "where": line_key,
                    "message": "跨工况 line 引用：%s → %s（行属 %r，上游属 %r）"
                               % (line_key, ref, scenario_id,
                                  target_governing.get("scenario_id"))})
                break
        ctx = _EvalContext(case, data, line, all_lines,
                           float(case.get("units", {}).get("compare_epsilon", 1e-9)),
                           params=params)
        ctx.intermediates = {
            item["id"]: item for item in line.get("intermediates") or []
            if isinstance(item, Mapping) and isinstance(item.get("id"), str)
        }
        evaluation = _run_line_eval(ctx)
        if evaluation.contract_error:
            contract_errors.append({
                "where": line_key, "message": evaluation.contract_error})
        # 输入值必须与当前 case 一致；单位/量纲必须匹配。
        for index, entry in enumerate(line.get("inputs") or []):
            if not isinstance(entry, Mapping):
                contract_errors.append({
                    "where": line_key, "message": "inputs[%d] 必须是对象" % index})
                continue
            param_id = entry.get("param_id")
            param = params.get(param_id)
            if param is None:
                contract_errors.append({
                    "where": line_key,
                    "message": "inputs[%d] 引用未知参数：%r" % (index, param_id)})
                continue
            if (entry.get("unit") != param.get("unit")
                    or entry.get("dimension") != param.get("dimension")):
                evaluation.unit_issues.append({
                    "node_path": "inputs[%d]" % index,
                    "expected_dimension": str(param.get("dimension")),
                    "found_dimension": "%s/%s" % (entry.get("unit"),
                                                  entry.get("dimension")),
                    "message": "输入单位/量纲与 case 不一致：%s" % param_id,
                })
            if not _within(_as_float(entry.get("value")),
                           _as_float(param.get("value")), 1e-12, 1e-12):
                evaluation.divergences.append({
                    "field": "inputs.%s.value" % param_id,
                    "book": entry.get("value"),
                    "recomputed": param.get("value"),
                })
        for mismatch in evaluation.const_mismatches:
            evaluation.divergences.append({
                "field": "formula.ir.const.%s" % mismatch.get("name"),
                "book": mismatch.get("declared"),
                "recomputed": mismatch.get("resolved"),
            })
        _compare_line_book(evaluation, line)
        evaluations[line_key] = evaluation
    return evaluations, contract_errors


def _units_gate(evaluations: Mapping):
    violations = []
    reasons = []
    for line_key in sorted(evaluations):
        evaluation = evaluations[line_key]
        for issue in evaluation.unit_issues:
            violations.append({
                "line_key": _safe_line_key(line_key),
                "node_path": str(issue.get("node_path")) or "unknown",
                "expected_dimension": str(issue.get("expected_dimension")) or "?",
                "found_dimension": str(issue.get("found_dimension")) or "?",
            })
        if evaluation.unit_issues:
            first = evaluation.unit_issues[0]
            reasons.append(_reason(
                "unit_dimension_mismatch", line_key,
                "单位/量纲不符（%d 处）：%s；expected=%s found=%s"
                % (len(evaluation.unit_issues), first.get("message"),
                   first.get("expected_dimension"), first.get("found_dimension"))))
    status = "pass" if not violations else "fail"
    return {
        "status": status,
        "lines_checked": len(evaluations),
        "violations": violations,
        "_reasons": reasons,
    }, reasons


def _recompute_gate(evaluations: Mapping, lines: Sequence[Mapping]):
    rows = []
    mismatched = []
    reasons = []
    for line in sorted(lines, key=lambda item: str(item.get("line_key"))):
        if not isinstance(line, Mapping) or line.get("kind") not in ("numeric", "check"):
            continue
        line_key = line.get("line_key")
        if not isinstance(line_key, str):
            continue
        evaluation = evaluations.get(line_key)
        if evaluation is None:
            continue
        result = line.get("result") if isinstance(line.get("result"), Mapping) else {}
        book_value = _as_float(result.get("value"))
        recomputed_value = evaluation.root.value if evaluation.root is not None else None
        abs_diff, rel_diff = _diff(book_value, recomputed_value)
        divergences = list(evaluation.divergences)
        if evaluation.domain_error:
            divergences.insert(0, {
                "field": "evaluation",
                "book": None,
                "recomputed": None,
                "message": evaluation.domain_error,
            })
        within = not divergences and evaluation.domain_error is None
        if not within:
            mismatched.append(line_key)
            first = divergences[0] if divergences else {
                "field": "result.value", "book": book_value,
                "recomputed": recomputed_value,
            }
            detail = first.get("message") or ""
            reasons.append(_reason(
                "recompute_mismatch", line_key,
                "first_divergence=%s: book=%r, recomputed=%r%s"
                % (first.get("field"), first.get("book"),
                   first.get("recomputed"),
                   ("；" + detail) if detail else "")))
        checked = sorted(
            intermediate_id for intermediate_id in evaluation.intermediates
            if _INTERMEDIATE_ID_RE.match(intermediate_id))
        rows.append({
            "line_key": _safe_line_key(line_key),
            "book_value": book_value,
            "recomputed_value": recomputed_value,
            "abs_diff": abs_diff,
            "rel_diff": rel_diff,
            "within_tolerance": within,
            "intermediates_checked": checked,
        })
    status = "match" if not mismatched else "mismatch"
    return {
        "status": status,
        "lines_checked": len(rows),
        "tolerance": {"abs": TOLERANCE_ABS, "rel": TOLERANCE_REL},
        "rows": rows,
        "mismatched_line_keys": [_safe_line_key(key) for key in mismatched],
        "_reasons": reasons,
    }, reasons


def _scenario_gate(case: Mapping, book: Mapping, lines: Sequence[Mapping],
                   evaluations: Mapping, recompute_ran: bool):
    active = sorted(str(entry.get("scenario_id"))
                    for entry in case.get("scenarios") or []
                    if isinstance(entry, Mapping) and entry.get("active") is True)
    book_rows = book.get("scenarios") if isinstance(book.get("scenarios"), list) else []
    by_id = {}
    invalid = []
    for row in book_rows:
        if not isinstance(row, Mapping):
            continue
        scenario_id = row.get("scenario_id")
        if not _SECTION_RE.match(str(scenario_id or "")):
            invalid.append(scenario_id)
            continue
        by_id[scenario_id] = row
    line_keys = {line.get("line_key") for line in lines
                 if isinstance(line, Mapping)}
    mismatches = []
    reasons = []
    structural_fail = False
    for scenario_id in active:
        row = by_id.get(scenario_id)
        if row is None:
            structural_fail = True
            mismatches.append({"scenario_id": scenario_id,
                               "expected": "computed", "observed": "missing"})
            reasons.append(_reason("scenario_not_computed", scenario_id,
                                   "active 工况 %s 未被计算" % scenario_id))
            continue
        if row.get("active") is not True:
            structural_fail = True
            mismatches.append({"scenario_id": scenario_id,
                               "expected": "active", "observed": "inactive"})
            reasons.append(_reason("governing_mismatch", scenario_id,
                                   "active 工况 %s 在书内标为 inactive" % scenario_id))
        controlling = row.get("controlling_line_key")
        if not isinstance(controlling, str) or controlling not in line_keys:
            structural_fail = True
            mismatches.append({"scenario_id": scenario_id,
                               "expected": "existing_controlling_line",
                               "observed": str(controlling)})
            reasons.append(_reason("governing_mismatch", scenario_id,
                                   "控制行不存在：%r" % (controlling,)))
    for scenario_id in invalid:
        structural_fail = True
        mismatches.append({"scenario_id": _SAFE_SECTION,
                           "expected": "valid_scenario_id",
                           "observed": str(scenario_id)})
        reasons.append(_reason("governing_mismatch", _SAFE_SECTION,
                               "书内工况 id 非法：%r" % (scenario_id,)))
    extras = sorted(set(by_id) - set(active))
    for scenario_id in extras:
        structural_fail = True
        mismatches.append({"scenario_id": scenario_id,
                           "expected": "not_declared", "observed": "present"})
        reasons.append(_reason("governing_mismatch", scenario_id,
                               "书内出现 case 未声明/未激活的工况"))

    if not recompute_ran:
        return {
            "status": "fail" if structural_fail else "not_run",
            "governing_expected": [],
            "governing_observed": sorted(
                scenario_id for scenario_id, row in by_id.items()
                if row.get("governing") is True),
            "mismatches": mismatches,
            "_reasons": reasons,
        }, reasons

    scenario_lines = {}
    for line in lines:
        if not isinstance(line, Mapping):
            continue
        governing = line.get("governing") if isinstance(line.get("governing"), Mapping) else {}
        scenario_id = governing.get("scenario_id")
        if scenario_id not in active:
            structural_fail = True
            mismatches.append({
                "scenario_id": _safe_section(scenario_id),
                "expected": "declared_active_scenario",
                "observed": str(scenario_id),
            })
            reasons.append(_reason(
                "governing_mismatch", _safe_line_key(line.get("line_key")),
                "行 governing.scenario_id 不是 case 的 active 工况：%r"
                % (scenario_id,)))
            continue
        scenario_lines.setdefault(scenario_id, []).append(line)

    max_by_scenario = {}
    for scenario_id in active:
        row = by_id.get(scenario_id)
        if row is None:
            continue
        candidates = scenario_lines.get(scenario_id) or []
        if not candidates:
            structural_fail = True
            mismatches.append({"scenario_id": scenario_id,
                               "expected": "computed", "observed": "no_lines"})
            reasons.append(_reason("scenario_not_computed", scenario_id,
                                   "active 工况 %s 没有任何行" % scenario_id))
            continue
        ratios = []
        for line in candidates:
            evaluation = evaluations.get(line.get("line_key"))
            if evaluation is not None and evaluation.ratio is not None:
                ratios.append((evaluation.ratio, str(line.get("line_key"))))
        if not ratios:
            structural_fail = True
            mismatches.append({"scenario_id": scenario_id,
                               "expected": "computed", "observed": "no_ratio"})
            reasons.append(_reason("scenario_not_computed", scenario_id,
                                   "active 工况 %s 无可比越限比" % scenario_id))
            continue
        best_ratio, best_line = sorted(
            ratios, key=lambda item: (-item[0], item[1]))[0]
        max_by_scenario[scenario_id] = (best_ratio, best_line)
        for line in candidates:
            governing = (line.get("governing")
                         if isinstance(line.get("governing"), Mapping) else {})
            line_key = str(line.get("line_key"))
            should_govern = line_key == best_line
            if bool(governing.get("is_governing")) != should_govern:
                structural_fail = True
                mismatches.append({
                    "scenario_id": scenario_id,
                    "expected": "is_governing=%s" % should_govern,
                    "observed": "is_governing=%s"
                                % bool(governing.get("is_governing")),
                })
                reasons.append(_reason(
                    "governing_mismatch", _safe_line_key(line_key),
                    "行 governing.is_governing 与控制行不一致（控制行 %s）"
                    % best_line))
        row = by_id.get(scenario_id) or {}
        if not _within(_as_float(row.get("max_ratio")), best_ratio):
            mismatches.append({
                "scenario_id": scenario_id,
                "expected": _fmt_number(best_ratio),
                "observed": _fmt_number(_as_float(row.get("max_ratio"))),
            })
            reasons.append(_reason(
                "governing_mismatch", scenario_id,
                "控制工况最大越限比不一致：重算 %r vs 书 %r"
                % (best_ratio, row.get("max_ratio"))))
        if row.get("controlling_line_key") != best_line:
            mismatches.append({
                "scenario_id": scenario_id,
                "expected": best_line,
                "observed": str(row.get("controlling_line_key")),
            })
            reasons.append(_reason(
                "governing_mismatch", scenario_id,
                "控制行不一致：重算 %s vs 书 %s"
                % (best_line, row.get("controlling_line_key"))))
        expected_verdict = "ok" if best_ratio <= 1.0 else "rejected"
        if row.get("verdict") != expected_verdict:
            mismatches.append({
                "scenario_id": scenario_id,
                "expected": expected_verdict,
                "observed": str(row.get("verdict")),
            })
            reasons.append(_reason(
                "governing_mismatch", scenario_id,
                "工况结论不一致：重算 %s vs 书 %s"
                % (expected_verdict, row.get("verdict"))))

    if max_by_scenario:
        top_id = sorted(max_by_scenario,
                        key=lambda sid: (-max_by_scenario[sid][0], sid))[0]
        expected_governing = [top_id]
    else:
        expected_governing = []
    observed_governing = sorted(
        scenario_id for scenario_id, row in by_id.items()
        if row.get("governing") is True)
    if expected_governing != observed_governing:
        mismatches.append({
            "scenario_id": expected_governing[0] if expected_governing else _SAFE_SECTION,
            "expected": ",".join(expected_governing) or "none",
            "observed": ",".join(observed_governing) or "none",
        })
        reasons.append(_reason(
            "governing_mismatch",
            expected_governing[0] if expected_governing else _SAFE_SECTION,
            "控制工况标记不一致：重算 %s vs 书 %s"
            % (expected_governing, observed_governing)))
    status = "pass" if not (structural_fail or mismatches) else "fail"
    return {
        "status": status,
        "governing_expected": expected_governing,
        "governing_observed": observed_governing,
        "mismatches": mismatches,
        "_reasons": reasons,
    }, reasons


# ---------------------------------------------------------------------------
# Markdown 渲染（与 JSON 同源、确定性、无时间戳/绝对路径）
# ---------------------------------------------------------------------------
def _fmt_number(value: Any) -> str:
    if value is None:
        return "—"
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        if not math.isfinite(value):
            return str(value)
        return repr(value)
    if isinstance(value, str):
        return value
    return json.dumps(value, ensure_ascii=False, sort_keys=True)


def _md_cell(value: Any) -> str:
    text = _fmt_number(value)
    return text.replace("\\", "\\\\").replace("|", "\\|").replace("\n", " ")


def _md_table(headers: Sequence[str], rows: Sequence[Sequence[Any]]) -> list:
    lines = ["| " + " | ".join(headers) + " |",
             "|" + "|".join("---" for _ in headers) + "|"]
    for row in rows:
        lines.append("| " + " | ".join(_md_cell(cell) for cell in row) + " |")
    return lines


def _render_markdown(case: Mapping, book: Mapping, verify: Mapping) -> str:
    out = []
    case_id = case["case_id"]
    out.append("# 计算书 %s" % case_id)
    out.append("")
    out.append("- 标题: %s" % (case.get("title") or case_id))
    out.append("- 算例: `%s`" % case_id)
    module = book.get("module") or {}
    out.append("- 专业模块: `%s` %s" % (module.get("slug"), module.get("version")))
    out.append("- 册状态: `%s`" % book.get("status"))
    versions = []
    for entry in book.get("standard_versions") or []:
        if isinstance(entry, Mapping):
            versions.append("%s %s（%d/%d 条核对）" % (
                entry.get("code"), entry.get("version"),
                entry.get("verified_clause_count", 0),
                entry.get("clause_count", 0)))
    out.append("- 规范版本: %s" % ("；".join(versions) or "—"))
    provenance = case.get("provenance") if isinstance(case.get("provenance"), Mapping) else {}
    if provenance.get("notice"):
        out.append("- 算例声明: %s" % provenance["notice"])
    if provenance.get("derived_from"):
        out.append("- 来源: `%s`" % provenance["derived_from"])
    out.append("- 说明: 本 Markdown 与 `%s.book.json` 同源；由 `book verify` 发布；"
               "不含运行时间戳或绝对路径。" % case_id)
    out.append("")

    out.append("## 1. 章节与逐行计算")
    out.append("")
    lines_by_key = {}
    for line in book.get("lines") or []:
        if isinstance(line, Mapping) and isinstance(line.get("line_key"), str):
            lines_by_key[line["line_key"]] = line
    line_index = 0
    for section in book.get("sections") or []:
        if not isinstance(section, Mapping):
            continue
        out.append("### %s %s（`%s`）" % (
            section.get("section_id"), section.get("title"), section.get("kind")))
        out.append("")
        keys = [key for key in section.get("line_keys") or [] if isinstance(key, str)]
        if not keys:
            out.append("（本章节没有计算行）")
            out.append("")
            continue
        for key in keys:
            line = lines_by_key.get(key)
            if line is None:
                out.append("- 缺失行：`%s`" % key)
                out.append("")
                continue
            line_index += 1
            out.append("#### 行 %d · %s" % (line_index, line.get("title") or key))
            out.append("")
            out.append("- 行号: `%s`" % key)
            out.append("- 类型/结论: `%s` / `%s`" % (
                line.get("kind"), line.get("verdict")))
            basis = line.get("basis") if isinstance(line.get("basis"), Mapping) else {}
            out.append("- 依据: `%s %s`（%s）" % (
                basis.get("code"), basis.get("clause"), basis.get("version")))
            out.append("- 依据摘要: %s" % (basis.get("text") or "—"))
            out.append("- 复核状态: `%s`；复核来源: %s；复核日期: %s" % (
                basis.get("review_status"), basis.get("review_ref") or "—",
                basis.get("reviewed_on") or "—"))
            formula = line.get("formula") if isinstance(line.get("formula"), Mapping) else {}
            out.append("- 公式: %s" % (formula.get("readable") or "—"))
            inputs = [entry for entry in line.get("inputs") or []
                      if isinstance(entry, Mapping)]
            if inputs:
                out.append("")
                out.extend(_md_table(
                    ("参数", "符号", "值", "单位", "量纲", "来源"),
                    [(entry.get("param_id"), entry.get("symbol"),
                      entry.get("value"), entry.get("unit"),
                      entry.get("dimension"), entry.get("source"))
                     for entry in inputs]))
                substitution = "；".join(
                    "%s = %s %s" % (entry.get("symbol"),
                                    _fmt_number(entry.get("value")),
                                    entry.get("unit"))
                    for entry in inputs)
                out.append("")
                out.append("- 代入: %s" % substitution)
            intermediates = [entry for entry in line.get("intermediates") or []
                             if isinstance(entry, Mapping)]
            if intermediates:
                out.append("")
                out.extend(_md_table(
                    ("中间量 id", "符号", "值", "单位", "量纲"),
                    [(entry.get("id"), entry.get("symbol"),
                      entry.get("value"), entry.get("unit"),
                      entry.get("dimension"))
                     for entry in intermediates]))
            result = line.get("result") if isinstance(line.get("result"), Mapping) else None
            if result is not None:
                out.append("")
                out.append("- 结果: %s %s（%s；显示小数位 %s）" % (
                    _fmt_number(result.get("value")), result.get("unit"),
                    result.get("dimension"), result.get("decimals")))
            limit = line.get("limit") if isinstance(line.get("limit"), Mapping) else None
            if limit is not None:
                source = limit.get("source") if isinstance(limit.get("source"), Mapping) else {}
                out.append("- 限值: `%s` %s %s（%s；来源 %s:%s）" % (
                    limit.get("comparator"), _fmt_number(limit.get("value")),
                    limit.get("unit"), limit.get("dimension"),
                    source.get("kind"), source.get("ref")))
            if "ratio" in line:
                out.append("- 越限比: %s（≤1 通过）" % _fmt_number(line.get("ratio")))
            if line.get("depends_on"):
                out.append("- 依赖: %s" % "、".join(
                    "`%s`" % item for item in line["depends_on"]))
            warnings = [str(item) for item in line.get("warnings") or []]
            if warnings:
                out.append("- 警告:")
                for warning in warnings:
                    out.append("  - %s" % warning)
            out.append("")

    out.append("## 2. 控制工况")
    out.append("")
    out.extend(_md_table(
        ("工况", "标签", "active", "governing", "控制行", "最大越限比", "结论"),
        [(row.get("scenario_id"), row.get("label"), row.get("active"),
          row.get("governing"), row.get("controlling_line_key"),
          row.get("max_ratio"), row.get("verdict"))
         for row in book.get("scenarios") or [] if isinstance(row, Mapping)]))
    out.append("")

    out.append("## 3. 汇总")
    out.append("")
    summary = book.get("summary") if isinstance(book.get("summary"), Mapping) else {}
    out.extend(_md_table(
        ("行总数", "数值行", "检查行", "说明行", "ok", "rejected", "blocked"),
        [(summary.get("lines_total"), summary.get("numeric"),
          summary.get("check"), summary.get("narrative"),
          summary.get("ok"), summary.get("rejected"), summary.get("blocked"))]))
    out.append("")

    out.append("## 4. 验证结论")
    out.append("")
    verifier = verify.get("verifier") if isinstance(verify.get("verifier"), Mapping) else {}
    integrity = verify.get("integrity") if isinstance(verify.get("integrity"), Mapping) else {}
    recompute = verify.get("recompute") if isinstance(verify.get("recompute"), Mapping) else {}
    out.append("- 结论: `%s`（exit_code=%s）" % (
        verify.get("verdict"), verify.get("exit_code")))
    out.append("- 方法: `%s`；版本 %s；容差 abs=%s rel=%s；trusted_book_numbers=%s" % (
        verifier.get("method"), verifier.get("version"),
        _fmt_number((verifier.get("tolerance") or {}).get("abs")),
        _fmt_number((verifier.get("tolerance") or {}).get("rel")),
        _fmt_number(verifier.get("trusted_book_numbers"))))
    out.append("- integrity: `%s`；book_hash=%s；核对 %s 行" % (
        integrity.get("status"), integrity.get("book_hash_actual"),
        integrity.get("lines_checked")))
    out.append("- recompute: `%s`；核对 %s 行" % (
        recompute.get("status"), recompute.get("lines_checked")))
    gates = []
    for name in ("clauses", "units", "coverage", "scenarios"):
        gate = verify.get(name) if isinstance(verify.get(name), Mapping) else {}
        gates.append("%s=%s" % (name, gate.get("status")))
    out.append("- 四门: %s" % " / ".join(gates))
    reasons = verify.get("reasons") or []
    if reasons:
        out.append("- 原因:")
        for reason in reasons:
            out.append("  - `%s` %s：%s" % (
                reason.get("code"), reason.get("where"), reason.get("message")))
    else:
        out.append("- 原因: （无）")
    out.append("")

    out.append("## 5. 未检查项")
    out.append("")
    for item in verify.get("not_checks") or []:
        out.append("- `%s`" % item)
    out.append("")
    out.append("> 完整性哈希只证明字节未被改动（`tamper_detection_only`），不证明算得对；"
               "数值正确性由 `recompute` 的独立求值路径证明。"
               "结构安全、规范原文真伪与工程判断不在本册证明范围。")
    out.append("")
    return "\n".join(out)


# ---------------------------------------------------------------------------
# 原子发布
# ---------------------------------------------------------------------------
@dataclass
class VerifyResult:
    exit_code: int
    verify: Optional[dict]
    book: Optional[dict]
    markdown: Optional[str]
    published: dict
    message: str


def _atomic_write_text(path: Path, text: str) -> None:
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


def _json_text(payload: Mapping) -> str:
    return json.dumps(payload, ensure_ascii=False, indent=2) + "\n"


def _publish(out_dir: Path, case_id: str, book: Mapping, verify: Mapping,
             markdown: str) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    book_path = out_dir / ("%s.book.json" % case_id)
    verify_path = out_dir / ("%s.verify.json" % case_id)
    markdown_path = out_dir / ("%s.book.md" % case_id)
    targets = [
        (book_path, _json_text(book)),
        (verify_path, _json_text(verify)),
        (markdown_path, markdown),
    ]
    temporary = []
    try:
        for path, text in targets:
            tmp = path.with_name(".tmp-" + path.name)
            tmp.write_bytes(text.encode("utf-8"))
            temporary.append((tmp, path))
        for tmp, path in temporary:
            os.replace(str(tmp), str(path))
    except Exception:
        for tmp, _ in temporary:
            if tmp.exists():
                try:
                    tmp.unlink()
                except OSError:
                    pass
        for path, _ in targets:
            if path.exists():
                try:
                    path.unlink()
                except OSError:
                    pass
        raise
    return {
        "book": book_path.name,
        "verify": verify_path.name,
        "markdown": markdown_path.name,
    }


def _remove_finals(out_dir: Path, case_id: str) -> None:
    for name in ("%s.book.json" % case_id, "%s.book.md" % case_id):
        path = out_dir / name
        if path.exists():
            try:
                path.unlink()
            except OSError:
                pass


def _not_run_units(lines_checked: int, violations: Sequence[Mapping]) -> dict:
    return {
        "status": "not_run",
        "lines_checked": lines_checked,
        "violations": list(violations),
    }


def _not_run_recompute() -> dict:
    return {
        "status": "not_run",
        "lines_checked": 0,
        "tolerance": {"abs": TOLERANCE_ABS, "rel": TOLERANCE_REL},
        "rows": [],
        "mismatched_line_keys": [],
    }


def _not_run_clauses() -> dict:
    return {
        "status": "not_run",
        "lines_checked": 0,
        "missing": [],
        "version_mismatch": [],
        "unverified_numeric_ok": [],
    }


def _resolve_book_path(out_dir: str, case_id: str,
                       book_path: Optional[str]) -> Path:
    if book_path:
        path = Path(book_path)
        if not path.exists():
            raise ValueError("书文件不存在：%s" % path)
        return path
    out = Path(out_dir)
    staging = out / ".staging" / ("%s.book.json" % case_id)
    if staging.exists():
        return staging
    final = out / ("%s.book.json" % case_id)
    if final.exists():
        return final
    raise ValueError("未找到待验书（staging 或最终）：%s" % staging)


def _verify_id(case_id: str, digest: str) -> str:
    hexpart = digest[7:19] if re.match(r"^sha256:[0-9a-f]{64}$", digest) else "0" * 12
    return "verify:%s@sha256:%s" % (case_id, hexpart)


def _build_verify_document(*, case: Mapping, book: Mapping,
                           derived: Mapping,
                           contract_errors: Sequence[Mapping],
                           stale: bool, integrity: Mapping,
                           units: Mapping, recompute: Mapping,
                           clauses: Mapping, coverage: Mapping,
                           scenarios: Mapping,
                           status_reasons: Sequence[Mapping],
                           exit_code: int) -> dict:
    current_hash = case_content_hash(case)
    case_ref = book.get("case_ref") if isinstance(book.get("case_ref"), Mapping) else {}
    book_case_hash = case_ref.get("case_content_hash")
    if not re.match(r"^sha256:[0-9a-f]{64}$", str(book_case_hash or "")):
        book_case_hash = current_hash
    book_id = book.get("book_id")
    if not isinstance(book_id, str) or not _BOOK_ID_RE.match(book_id):
        book_id = "book:%s" % case["case_id"]
    status = book.get("status")
    status_at_verify = status if status in _STATUSES else "refused"
    digest = integrity.get("book_hash_actual") or _ZERO_HASH

    reasons = []
    for error in contract_errors:
        reasons.append(_reason("contract_violation", error.get("where"),
                               error.get("message")))
    if stale:
        reasons.append(_reason(
            "stale_case", "case_ref.case_content_hash",
            "书绑定 case_content_hash=%s，当前 case=%s；stale，不得复用旧输出"
            % (case_ref.get("case_content_hash"), current_hash)))
    if integrity.get("status") != "match":
        expected = integrity.get("book_hash_expected")
        actual = integrity.get("book_hash_actual")
        if expected != actual:
            reasons.append(_reason(
                "integrity_mismatch", "integrity.book_hash",
                "book_hash 期望 %s，实算 %s" % (expected, actual)))
        for key in integrity.get("_mismatched_raw") or []:
            reasons.append(_reason(
                "integrity_mismatch", _safe_line_key(key),
                "line_hash 与字节重算不一致：%s" % key))
    reasons.extend(units.get("_reasons") or [])
    reasons.extend(recompute.get("_reasons") or [])
    reasons.extend(clauses.get("_reasons") or [])
    reasons.extend(coverage.get("_reasons") or [])
    reasons.extend(scenarios.get("_reasons") or [])
    reasons.extend(status_reasons)

    verdict = "passed" if exit_code == 0 else (
        "failed" if exit_code == 1 else "refused")
    verify = {
        "schema_version": VERIFY_SCHEMA_VERSION,
        "verify_id": _verify_id(case["case_id"], digest),
        "book_ref": {
            "book_id": book_id,
            "book_hash": _safe_hash(digest),
            "status_at_verify": status_at_verify,
        },
        "case_ref": {
            "case_id": case["case_id"],
            "case_content_hash": _safe_hash(book_case_hash),
            "current_case_hash": _safe_hash(current_hash),
        },
        "verifier": {
            "version": VERIFIER_VERSION,
            "method": "independent_evaluator",
            "tolerance": {"abs": TOLERANCE_ABS, "rel": TOLERANCE_REL},
            "trusted_book_numbers": False,
        },
        "integrity": {
            "status": integrity.get("status") if integrity.get("status") in (
                "match", "mismatch") else "mismatch",
            "book_hash_expected": _safe_hash(integrity.get("book_hash_expected")),
            "book_hash_actual": _safe_hash(integrity.get("book_hash_actual")),
            "lines_checked": int(integrity.get("lines_checked") or 0),
            "mismatched_line_keys": [
                _safe_line_key(key)
                for key in integrity.get("mismatched_line_keys") or []],
            "scope": "tamper_detection_only",
        },
        "recompute": {
            "status": recompute.get("status") if recompute.get("status") in (
                "match", "mismatch", "not_run") else "not_run",
            "lines_checked": int(recompute.get("lines_checked") or 0),
            "tolerance": {"abs": TOLERANCE_ABS, "rel": TOLERANCE_REL},
            "rows": [
                {
                    "line_key": _safe_line_key(row.get("line_key")),
                    "book_value": _finite_or_none(row.get("book_value")),
                    "recomputed_value": _finite_or_none(
                        row.get("recomputed_value")),
                    "abs_diff": _finite_or_none(row.get("abs_diff")),
                    "rel_diff": _finite_or_none(row.get("rel_diff")),
                    "within_tolerance": bool(row.get("within_tolerance")),
                    "intermediates_checked": [
                        item for item in row.get("intermediates_checked") or []
                        if isinstance(item, str)
                        and _INTERMEDIATE_ID_RE.match(item)],
                }
                for row in recompute.get("rows") or []
                if isinstance(row, Mapping)
            ],
            "mismatched_line_keys": [
                _safe_line_key(key)
                for key in recompute.get("mismatched_line_keys") or []],
        },
        "clauses": {
            "status": clauses.get("status") if clauses.get("status") in (
                "pass", "fail", "not_run") else "not_run",
            "lines_checked": int(clauses.get("lines_checked") or 0),
            "missing": [
                {
                    "line_key": _safe_line_key(item.get("line_key")),
                    "code": str(item.get("code")) or "?",
                    "clause": str(item.get("clause")) or "?",
                }
                for item in clauses.get("missing") or []
                if isinstance(item, Mapping)
            ],
            "version_mismatch": [
                {
                    "line_key": _safe_line_key(item.get("line_key")),
                    "code": str(item.get("code")) or "?",
                    "clause": str(item.get("clause")) or "?",
                    "declared_version": str(item.get("declared_version")) or "?",
                    "found_version": str(item.get("found_version")) or "?",
                }
                for item in clauses.get("version_mismatch") or []
                if isinstance(item, Mapping)
            ],
            "unverified_numeric_ok": [
                _safe_line_key(item)
                for item in clauses.get("unverified_numeric_ok") or []],
        },
        "units": {
            "status": units.get("status") if units.get("status") in (
                "pass", "fail", "not_run") else "not_run",
            "lines_checked": int(units.get("lines_checked") or 0),
            "violations": [
                {
                    "line_key": _safe_line_key(item.get("line_key")),
                    "node_path": str(item.get("node_path")) or "unknown",
                    "expected_dimension": str(
                        item.get("expected_dimension")) or "?",
                    "found_dimension": str(item.get("found_dimension")) or "?",
                }
                for item in units.get("violations") or []
                if isinstance(item, Mapping)
            ],
        },
        "coverage": {
            "status": coverage.get("status") if coverage.get("status") in (
                "pass", "fail", "not_run") else "not_run",
            "requested_sections": [
                _safe_section(item)
                for item in coverage.get("requested_sections") or []],
            "produced_sections": [
                _safe_section(item)
                for item in coverage.get("produced_sections") or []],
            "missing_sections": [
                _safe_section(item)
                for item in coverage.get("missing_sections") or []],
        },
        "scenarios": {
            "status": scenarios.get("status") if scenarios.get("status") in (
                "pass", "fail", "not_run") else "not_run",
            "governing_expected": [
                _safe_section(item)
                for item in scenarios.get("governing_expected") or []],
            "governing_observed": [
                _safe_section(item)
                for item in scenarios.get("governing_observed") or []],
            "mismatches": [
                {
                    "scenario_id": _safe_section(item.get("scenario_id")),
                    "expected": str(item.get("expected")) or "?",
                    "observed": str(item.get("observed")) or "?",
                }
                for item in scenarios.get("mismatches") or []
                if isinstance(item, Mapping)
            ],
        },
        "summary": {name: int(derived.get(name) or 0) for name in (
            "lines_total", "numeric", "check", "narrative",
            "ok", "rejected", "blocked")},
        "verdict": verdict,
        "exit_code": int(exit_code),
        "reasons": reasons,
        "not_checks": list(NOT_CHECKS),
    }
    return verify


def _finite_or_none(value: Any) -> Optional[float]:
    return float(value) if _is_number(value) else None


# ---------------------------------------------------------------------------
# 入口：verify_book
# ---------------------------------------------------------------------------
def verify_book(case_path: str, out_dir: str,
                book_path: Optional[str] = None) -> VerifyResult:
    """独立重算并发布（或拒绝发布）一本计算册。

    输入不合法（case/book 缺失或非法 JSON）抛 ``ValueError``（CLI → rc 2）；
    契约问题不抛异常，而是写一份 schema 合法的失败 verify（rc 3）。
    """
    case = load_case(case_path)
    case_id = case["case_id"]
    source_path = _resolve_book_path(out_dir, case_id, book_path)
    try:
        with open(source_path, "r", encoding="utf-8") as handle:
            raw_book = json.load(handle)
    except json.JSONDecodeError as exc:
        raise ValueError("书 JSON 解析失败：%s" % exc) from exc
    if not isinstance(raw_book, Mapping):
        raise ValueError("书必须是 JSON 对象")
    book = dict(raw_book)
    out = Path(out_dir)
    if out.exists() and not out.is_dir():
        raise ValueError("输出路径不是目录：%s" % out)

    contract_errors = []
    data = None
    try:
        data = _load_module_data(case["module"]["slug"],
                                 case["module"]["version"])
    except _ContractError as exc:
        contract_errors.append({"where": exc.where, "message": exc.message})

    raw_lines = book.get("lines") if isinstance(book.get("lines"), list) else []
    lines = [line for line in raw_lines if isinstance(line, Mapping)]
    contract_errors.extend(_check_book_shape(book, case, lines))

    case_ref = book.get("case_ref") if isinstance(book.get("case_ref"), Mapping) else {}
    if case_ref.get("case_id") != case_id:
        contract_errors.append({
            "where": "book.case_ref.case_id",
            "message": "书绑定算例 %r，不是当前算例 %r"
                       % (case_ref.get("case_id"), case_id)})
    current_hash = case_content_hash(case)
    book_case_hash = case_ref.get("case_content_hash")
    if not re.match(r"^sha256:[0-9a-f]{64}$", str(book_case_hash or "")):
        contract_errors.append({
            "where": "book.case_ref.case_content_hash",
            "message": "case_content_hash 缺失或不是 sha256"})
    stale = book_case_hash != current_hash

    integrity = _integrity_check(book, lines)
    derived = _count_lines(lines)

    clauses, _ = _clause_gate(case, data, lines)
    coverage, _ = _coverage_gate(case, book, lines)

    evaluations = {}
    units = _not_run_units(0, [])
    recompute = _not_run_recompute()
    if data is not None and not contract_errors and not stale:
        evaluations, evaluation_errors = _evaluate_lines(case, data, lines)
        if evaluation_errors:
            contract_errors.extend(evaluation_errors)
        units, _ = _units_gate(evaluations)
        if units["status"] == "pass" and not contract_errors:
            recompute, _ = _recompute_gate(evaluations, lines)
        else:
            recompute = _not_run_recompute()
    elif data is None:
        clauses = _not_run_clauses()

    recompute_ran = recompute["status"] in ("match", "mismatch")
    scenarios, _ = _scenario_gate(case, book, lines, evaluations,
                                  recompute_ran)

    status = book.get("status")
    status_reasons = []
    rejected_lines = [line for line in lines
                      if line.get("verdict") == "rejected"]
    blocked_lines = [line for line in lines
                     if line.get("verdict") == "blocked"]
    if status == "failed":
        if rejected_lines:
            status_reasons.append(_reason(
                "line_rejected", rejected_lines[0].get("line_key"),
                "book.status=failed；存在 rejected 计算行"))
        if blocked_lines:
            status_reasons.append(_reason(
                "line_blocked", blocked_lines[0].get("line_key"),
                "book.status=failed；存在 blocked 计算行"))
    elif status == "refused":
        status_reasons.append(_reason(
            "line_blocked", "book.status", "book.status=refused"))

    gate_failed = (
        stale
        or integrity["status"] != "match"
        or units["status"] == "fail"
        or recompute["status"] == "mismatch"
        or clauses["status"] == "fail"
        or coverage["status"] == "fail"
        or scenarios["status"] == "fail"
        or bool(status_reasons)
    )
    if contract_errors:
        exit_code = EXIT_CONTRACT
    elif gate_failed:
        exit_code = EXIT_BLOCKED
    else:
        exit_code = EXIT_OK

    verify = _build_verify_document(
        case=case, book=book, derived=derived,
        contract_errors=contract_errors, stale=stale, integrity=integrity,
        units=units, recompute=recompute, clauses=clauses,
        coverage=coverage, scenarios=scenarios,
        status_reasons=status_reasons, exit_code=exit_code)

    all_gates_pass = all(
        gate["status"] == "pass"
        for gate in (clauses, units, coverage, scenarios))
    can_publish = (
        exit_code == EXIT_OK
        and status in ("computed", "verified")
        and derived["rejected"] == 0
        and derived["blocked"] == 0
        and integrity["status"] == "match"
        and recompute["status"] == "match"
        and all_gates_pass
        and not contract_errors
        and not stale
    )
    if can_publish:
        final_book = copy.deepcopy(book)
        final_book["status"] = "verified"
        final_hash = book_hash(final_book)
        final_book["integrity"]["book_hash"] = final_hash
        verify["book_ref"]["book_hash"] = final_hash
        verify["book_ref"]["status_at_verify"] = status
        verify["verify_id"] = _verify_id(case_id, final_hash)
        markdown = _render_markdown(case, final_book, verify)
        published = _publish(out, case_id, final_book, verify, markdown)
        message = (
            "verify passed：已发布 %s（status=verified）+ %s + %s；"
            "staging 书保留供复核" % (published["book"], published["verify"],
                                     published["markdown"]))
        return VerifyResult(EXIT_OK, verify, final_book, markdown,
                            published, message)

    # 失败：正式位置不留 book/md；只写失败 verify。
    out.mkdir(parents=True, exist_ok=True)
    _remove_finals(out, case_id)
    verify_path = out / ("%s.verify.json" % case_id)
    _atomic_write_text(verify_path, _json_text(verify))
    published = {"book": None, "verify": verify_path.name, "markdown": None}
    first = verify.get("reasons") or []
    detail = ""
    if first:
        detail = "；首个原因 %s @ %s" % (
            first[0].get("code"), first[0].get("where"))
    message = (
        "verify %s（exit_code=%d）：未发布最终 book/md；已写失败 verify %s%s"
        % (verify.get("verdict"), exit_code, verify_path.name, detail))
    return VerifyResult(exit_code, verify, None, None, published, message)


__all__ = [
    "VERIFY_SCHEMA_VERSION",
    "VERIFIER_VERSION",
    "VerifyResult",
    "verify_book",
    "_run_line_eval",
    "_EvalContext",
    "_eval_table",
    "_table_lookup",
]