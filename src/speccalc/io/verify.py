"""计算册发布编排：读 case/book → 纯重验 → 目录白名单内原子发布。

发布语义（与内核分开）：通过时写 ``<case_id>.book.json``（status=verified）、
``<case_id>.verify.json``、``<case_id>.book.md``；失败时移除同算例最终书/md，
只写失败 verify。staging 书保留供诊断。case 是输入工件，不属于发布目录。
"""

from __future__ import annotations

import os
from pathlib import Path
from typing import Mapping, Optional

from speccalc.core.book_verify import (
    VerifyResult,
    verify_case,
)
from speccalc.data import DataMissing, load as load_rule_data
from speccalc.io.case import load_case
from speccalc.io.files import json_text, read_json_object, write_text_atomic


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


def _publish(out_dir: Path, case_id: str, book: Mapping, verify: Mapping,
             markdown: str) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    book_path = out_dir / ("%s.book.json" % case_id)
    verify_path = out_dir / ("%s.verify.json" % case_id)
    markdown_path = out_dir / ("%s.book.md" % case_id)
    targets = [
        (book_path, json_text(book)),
        (verify_path, json_text(verify)),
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


def _load_data(slug: str) -> tuple:
    """(data, contract_errors)：规则包缺失/形状错误在这里映射为契约违约。"""
    try:
        data = load_rule_data("%s.json" % slug)
    except DataMissing:
        return None, [{"where": "module",
                       "message": "缺少模块 data：%s.json" % slug}]
    if not isinstance(data, Mapping):
        return None, [{"where": "module", "message": "模块 data 必须是对象"}]
    return data, []


def verify_book(case_path: str, out_dir: str,
                book_path: Optional[str] = None) -> VerifyResult:
    """独立重算并发布（或拒绝发布）一本计算册。

    输入不合法（case/book 缺失或非法 JSON）抛 ``ValueError``（CLI → rc 2）；
    契约问题不抛异常，而是写一份 schema 合法的失败 verify（rc 3）。
    """
    case = load_case(case_path)
    case_id = case["case_id"]
    source_path = _resolve_book_path(out_dir, case_id, book_path)
    book = read_json_object(str(source_path))
    out = Path(out_dir)
    if out.exists() and not out.is_dir():
        raise ValueError("输出路径不是目录：%s" % out)

    data, load_errors = _load_data(case["module"]["slug"])
    outcome = verify_case(case, book, data, load_errors=load_errors)

    if outcome.final_book is not None:
        published = _publish(out, case_id, outcome.final_book,
                             outcome.verify, outcome.markdown)
        message = (
            "verify passed：已发布 %s（status=verified）+ %s + %s；"
            "staging 书保留供复核" % (published["book"], published["verify"],
                                     published["markdown"]))
        return VerifyResult(outcome.exit_code, outcome.verify,
                            outcome.final_book, outcome.markdown,
                            published, message)

    # 失败：正式位置不留 book/md；只写失败 verify。
    out.mkdir(parents=True, exist_ok=True)
    _remove_finals(out, case_id)
    verify_path = out / ("%s.verify.json" % case_id)
    write_text_atomic(verify_path, json_text(outcome.verify))
    published = {"book": None, "verify": verify_path.name, "markdown": None}
    first = outcome.verify.get("reasons") or []
    detail = ""
    if first:
        detail = "；首个原因 %s @ %s" % (
            first[0].get("code"), first[0].get("where"))
    message = (
        "verify %s（exit_code=%d）：未发布最终 book/md；已写失败 verify %s%s"
        % (outcome.verify.get("verdict"), outcome.exit_code,
           verify_path.name, detail))
    return VerifyResult(outcome.exit_code, outcome.verify, None, None,
                        published, message)


__all__ = ["verify_book"]
