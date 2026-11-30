"""R2.2b · 只读「受影响行依赖」报告（``speccalc book impact``）。

口径（按公式实际求值，不按 ``inputs``/``depends_on`` 全表）：

- 对每行的 ``formula.ir`` 与 ``intermediates[].expr`` 取实际求值子树：
  ``check`` 行 = ``lhs``（result 子树）+ ``rhs``（limit 子树）；
  ``numeric`` 行 = 根节点（result 子树）；``narrative`` 行无 result，不参与。
- 参数影响该行 ⇔ 该参数出现在 result 或 limit 子树内；``line`` 节点只传导
  **上游行的 result 子树**（上游的 limit/ratio 不传导），支持传递闭包。
- 某工况 ``overrides`` 了该参数时，该工况的行整体跳过，记入 ``skipped_overrides``。
- ``narrative`` 行只影响说明文字，单独列入 ``narrative_only``，不混入
  ``affected_line_keys``。

本模块**只读**：不写 staging/最终书/任何文件，也不构成局部更新许可。
改参数仍须整册 ``book build`` + ``book verify``。
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any, Mapping, Optional

from speccalc.core.book import case_content_hash, load_case

IMPACT_SCHEMA_VERSION = "speccalc.r2.impact/1"

IMPACT_NOTE = (
    "依赖按行 formula.ir 与 intermediates[].expr 的实际求值子树统计"
    "（check：lhs=result、rhs=limit；numeric：根节点；line 节点只传导上游 "
    "result 子树）；命中工况 overrides 的行整体跳过。depends_on/inputs 只是"
    "上下文台账，不构成本报告口径。impact 只读，不改书、不构成局部更新许可；"
    "改参数仍须整册重建 + 重验。"
)


class ImpactError(ValueError):
    """impact 输入不合法（书/case 不匹配、参数未声明等），CLI → rc 2。"""


def _read_book(book_path: str) -> dict:
    path = Path(book_path)
    if not path.exists():
        raise ImpactError("书文件不存在：%s" % path)
    try:
        with open(path, "r", encoding="utf-8") as handle:
            book = json.load(handle)
    except json.JSONDecodeError as exc:
        raise ImpactError("书 JSON 解析失败：%s" % exc) from exc
    if not isinstance(book, Mapping):
        raise ImpactError("书必须是 JSON 对象")
    return dict(book)


def _result_subtree(line: Mapping) -> Optional[Mapping]:
    formula = line.get("formula")
    if not isinstance(formula, Mapping):
        return None
    root = formula.get("ir")
    if not isinstance(root, Mapping):
        return None
    if root.get("kind") == "compare":
        lhs = root.get("lhs")
        return lhs if isinstance(lhs, Mapping) else None
    return root


def _limit_subtree(line: Mapping) -> Optional[Mapping]:
    formula = line.get("formula")
    if not isinstance(formula, Mapping):
        return None
    root = formula.get("ir")
    if not isinstance(root, Mapping) or root.get("kind") != "compare":
        return None
    rhs = root.get("rhs")
    return rhs if isinstance(rhs, Mapping) else None


def _intermediate_map(line: Mapping) -> dict:
    output = {}
    for item in line.get("intermediates") or []:
        if isinstance(item, Mapping) and isinstance(item.get("id"), str):
            output[item["id"]] = item
    return output


def _expand(node: Any, *, intermediates: Mapping, all_lines: Mapping,
            through_upstream: bool,
            direct: set, via: set, upstream_keys: set,
            inter_stack: tuple, line_stack: tuple) -> None:
    """递归收集 param 与 line 节点；跨过 line 后参数计入 via。"""
    if isinstance(node, Mapping):
        kind = node.get("kind")
        if kind == "param":
            param_id = node.get("param_id")
            if isinstance(param_id, str):
                (via if through_upstream else direct).add(param_id)
            return
        if kind == "intermediate":
            intermediate_id = node.get("id")
            declaration = intermediates.get(intermediate_id)
            if declaration is None or intermediate_id in inter_stack:
                return
            _expand(declaration.get("expr"), intermediates=intermediates,
                    all_lines=all_lines, through_upstream=through_upstream,
                    direct=direct, via=via, upstream_keys=upstream_keys,
                    inter_stack=inter_stack + (intermediate_id,),
                    line_stack=line_stack)
            return
        if kind == "line":
            line_key = node.get("line_key")
            if not isinstance(line_key, str):
                return
            upstream_keys.add(line_key)
            if line_key in line_stack:
                return
            target = all_lines.get(line_key)
            if target is None:
                return
            subtree = _result_subtree(target)
            if subtree is None:
                return
            _expand(subtree,
                    intermediates=_intermediate_map(target),
                    all_lines=all_lines, through_upstream=True,
                    direct=direct, via=via, upstream_keys=upstream_keys,
                    inter_stack=(), line_stack=line_stack + (line_key,))
            return
        for value in node.values():
            _expand(value, intermediates=intermediates, all_lines=all_lines,
                    through_upstream=through_upstream, direct=direct,
                    via=via, upstream_keys=upstream_keys,
                    inter_stack=inter_stack, line_stack=line_stack)
    elif isinstance(node, list):
        for item in node:
            _expand(item, intermediates=intermediates, all_lines=all_lines,
                    through_upstream=through_upstream, direct=direct,
                    via=via, upstream_keys=upstream_keys,
                    inter_stack=inter_stack, line_stack=line_stack)


def _line_dependencies(line: Mapping, all_lines: Mapping):
    direct, via, upstream = set(), set(), set()
    intermediates = _intermediate_map(line)
    result = _result_subtree(line)
    if result is not None:
        _expand(result, intermediates=intermediates, all_lines=all_lines,
                through_upstream=False, direct=direct, via=via,
                upstream_keys=upstream, inter_stack=(), line_stack=())
    limit = _limit_subtree(line)
    if limit is not None:
        _expand(limit, intermediates=intermediates, all_lines=all_lines,
                through_upstream=False, direct=direct, via=via,
                upstream_keys=upstream, inter_stack=(), line_stack=())
    return direct, via, upstream


def _narrative_mentions(line: Mapping, param_id: str) -> bool:
    depends = line.get("depends_on") or []
    if isinstance(depends, list) and param_id in depends:
        return True
    for entry in line.get("inputs") or []:
        if isinstance(entry, Mapping) and entry.get("param_id") == param_id:
            return True
    return False


def impact_report(case_path: str, book_path: str, param_id: str) -> dict:
    """生成只读影响报告；不写任何文件。"""
    case = load_case(case_path)
    book = _read_book(book_path)

    case_ref = book.get("case_ref")
    if not isinstance(case_ref, Mapping):
        raise ImpactError("书缺 case_ref，无法确认与当前 case 的绑定")
    if case_ref.get("case_id") != case["case_id"]:
        raise ImpactError("书绑定算例 %r，不是当前算例 %r"
                          % (case_ref.get("case_id"), case["case_id"]))
    if case_ref.get("case_content_hash") != case_content_hash(case):
        raise ImpactError("书绑定的 case_content_hash 与当前 case 不一致"
                          "（stale）；请先整册重建")

    params = {param["id"]: param for param in case.get("params") or []
              if isinstance(param, Mapping) and isinstance(param.get("id"), str)}
    if param_id not in params:
        raise ImpactError("case 未声明参数：%r" % (param_id,))

    scenario_ids = [scenario["scenario_id"]
                    for scenario in case.get("scenarios") or []
                    if isinstance(scenario, Mapping)
                    and isinstance(scenario.get("scenario_id"), str)]
    overrides = {}
    for scenario in case.get("scenarios") or []:
        if not isinstance(scenario, Mapping):
            continue
        raw = scenario.get("overrides")
        if isinstance(raw, Mapping):
            overrides[scenario["scenario_id"]] = set(raw)

    lines = [line for line in book.get("lines") or []
             if isinstance(line, Mapping)
             and isinstance(line.get("line_key"), str)]
    all_lines = {line["line_key"]: line for line in lines}

    direct_keys = set()
    via_keys = set()
    narrative_keys = set()
    skipped = []
    for line in lines:
        governing = (line.get("governing")
                     if isinstance(line.get("governing"), Mapping) else {})
        scenario_id = governing.get("scenario_id")
        if scenario_id in overrides and param_id in overrides[scenario_id]:
            if {"scenario_id": scenario_id, "param_id": param_id} not in skipped:
                skipped.append({"scenario_id": scenario_id,
                                "param_id": param_id})
            continue
        if line.get("kind") == "narrative":
            if _narrative_mentions(line, param_id):
                narrative_keys.add(line["line_key"])
            continue
        if line.get("kind") not in ("numeric", "check"):
            continue
        direct, via, _upstream = _line_dependencies(line, all_lines)
        if param_id in direct:
            direct_keys.add(line["line_key"])
        elif param_id in via:
            via_keys.add(line["line_key"])

    affected = sorted(direct_keys | via_keys)
    skipped.sort(key=lambda item: (item["scenario_id"], item["param_id"]))
    return {
        "schema_version": IMPACT_SCHEMA_VERSION,
        "case_id": case["case_id"],
        "book_id": book.get("book_id") if isinstance(book.get("book_id"), str)
        else "book:%s" % case["case_id"],
        "param_id": param_id,
        "affected_line_keys": affected,
        "direct_line_keys": sorted(direct_keys),
        "via_upstream": sorted(via_keys - direct_keys),
        "skipped_overrides": skipped,
        "narrative_only": sorted(narrative_keys),
        "scenarios_considered": sorted(scenario_ids),
        "read_only": True,
        "note": IMPACT_NOTE,
    }


__all__ = [
    "IMPACT_SCHEMA_VERSION",
    "ImpactError",
    "impact_report",
]