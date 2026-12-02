"""``book impact`` 的文件入口：读 case/book → 调用纯依赖分析 → 输出报告。

本模块只读；报告不改书、不构成局部更新许可。
"""

from __future__ import annotations

from speccalc.core.impact import ImpactError, impact_report as _report
from speccalc.io.case import load_case
from speccalc.io.files import read_json_object


def impact_report(case_path: str, book_path: str, param_id: str) -> dict:
    case = load_case(case_path)
    book = read_json_object(book_path)
    return _report(case, book, param_id)


__all__ = ["ImpactError", "impact_report"]
