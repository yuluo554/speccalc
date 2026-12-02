"""计算册构建编排：读 case → 取器官 → 组装 staging 书 → 原子落盘。

内核（``speccalc.core.book``）只产出 book 对象；本层负责唯一的跨层编排和
``.staging/`` 路径白名单。`build` 永不写最终书，最终发布只由 `verify` 完成。
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
from typing import Optional

from speccalc.core import book as book_core
from speccalc.core.ledger import EXIT_BLOCKED, EXIT_OK, ContractError
from speccalc.engines.registry import get
from speccalc.io.case import load_case
from speccalc.io.files import load_basis, write_json_atomic


@dataclass(frozen=True)
class BuildResult:
    exit_code: int
    book: Optional[dict]
    staged_path: Optional[Path]
    message: str


def _staging_path(out_dir: str, case_id: str) -> Path:
    out = Path(out_dir)
    if out.exists() and not out.is_dir():
        raise ValueError("输出路径不是目录：%s" % out)
    staging = out / ".staging"
    if staging.exists() and not staging.is_dir():
        raise ValueError("暂存路径不是目录：%s" % staging)
    staging.mkdir(parents=True, exist_ok=True)
    return staging / ("%s.book.json" % case_id)


def build_book(case_path: str, out_dir: str,
               basis_path: Optional[str] = None) -> BuildResult:
    case = load_case(case_path)
    slug = case["module"]["slug"]
    pack = get(slug)
    if pack.version != case["module"]["version"]:
        raise ContractError(
            "case 钉死器官版本 %s，已安装 %s；不得静默换算法"
            % (case["module"]["version"], pack.version))

    basis = (load_basis(basis_path) if basis_path
             else _default_basis(pack))
    try:
        if slug == book_core.SUPPORTED_SLUG:
            records = tuple(pack.evaluate(book_core.formwork_subject(case), basis))
            book = book_core.assemble_formwork(case, records)
            message = ("M-1 计算行 %s；book status=%s；仅暂存，未发布"
                       % (book["lines"][0]["verdict"], book["status"]))
        elif slug == "member-strengthening":
            rows = tuple(
                (scenario, tuple(pack.evaluate(scenario.subject, basis)))
                for scenario in book_core.member_scenarios(case))
            book = book_core.assemble_member(case, rows)
            message = (
                "CFRP 计算行 %d 条（ok=%d/rejected=%d）；book status=%s；仅暂存，未发布"
                % (len(book["lines"]), book["summary"]["ok"],
                   book["summary"]["rejected"], book["status"]))
        else:
            raise ContractError("本切片只支持 %s，得到 %r"
                                % ("/".join(book_core.SUPPORTED_SLUGS), slug))
    except book_core.BookDeliveryFailed as exc:
        return BuildResult(EXIT_BLOCKED, None, None, str(exc))

    staged = _staging_path(out_dir, case["case_id"])
    write_json_atomic(staged, book)
    code = EXIT_BLOCKED if (book["summary"]["rejected"]
                            or book["summary"]["blocked"]) else EXIT_OK
    return BuildResult(code, book, staged, message)


def _default_basis(pack) -> "object":
    if pack.default_basis is None:
        raise ContractError("器官 %s 未提供 default_basis" % pack.slug)
    return pack.default_basis()


__all__ = ["BuildResult", "build_book"]
