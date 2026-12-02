"""文件与标准流的唯一读写口：JSON 解析、UTF-8 原子落盘、条文库装载。

本层只做读入/写出/序列化，不做规范判断、不调用器官。所有失败以
``OSError`` / ``ValueError`` 抛出，由 CLI 统一映射为退出码 2。
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path
from typing import Any, Mapping

from speccalc.core.basis import Basis


def read_text(source: str) -> str:
    if source == "-":
        return sys.stdin.read()
    with open(source, "r", encoding="utf-8") as handle:
        return handle.read()


def read_json(source: str) -> Any:
    return json.loads(read_text(source))


def read_json_object(source: str) -> dict:
    data = read_json(source)
    if not isinstance(data, dict):
        raise ValueError("输入必须是 JSON 对象")
    return data


def load_basis(path: str) -> Basis:
    return Basis.from_dict(read_json_object(path))


def json_text(payload: Mapping) -> str:
    return json.dumps(payload, ensure_ascii=False, indent=2) + "\n"


def write_json_atomic(path: Path, payload: Mapping) -> None:
    write_text_atomic(path, json_text(payload))


def write_text_atomic(path: Path, text: str) -> None:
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


__all__ = [
    "read_text",
    "read_json",
    "read_json_object",
    "load_basis",
    "json_text",
    "write_json_atomic",
    "write_text_atomic",
]
