"""算例文件的读入与写出：JSON 文件 ↔ calculation-case 领域对象。

case 的字段校验与参数卡变换在 ``speccalc.core.book``；这里只碰路径和字节。
"""

from __future__ import annotations

from pathlib import Path
from typing import Optional

from speccalc.core import book as book_core
from speccalc.engines.registry import get
from speccalc.io.files import read_json_object, write_json_atomic


def load_case(path: str) -> dict:
    case = read_json_object(path)
    book_core.validate_case(case)
    return case


def write_case(case, out_path: str) -> Path:
    path = Path(out_path)
    if path.exists() and path.is_dir():
        raise ValueError("case 输出路径是目录：%s" % path)
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json_atomic(path, case)
    return path


def case_from_card_file(
    source: str,
    *,
    case_id: Optional[str] = None,
    module: str = book_core.SUPPORTED_SLUG,
    module_version: Optional[str] = None,
    source_label: Optional[str] = None,
) -> dict:
    """参数卡文件 → calculation-case（版本缺省从唯一注册表解析）。"""
    payload = read_json_object(source)
    if source_label is None:
        source_label = book_core.clean_source_label(source)
    if module_version is None:
        module_version = get(module).version
    return book_core.case_from_card(
        payload,
        case_id=case_id,
        module=module,
        module_version=module_version,
        source_label=source_label,
    )


__all__ = ["load_case", "write_case", "case_from_card_file"]
