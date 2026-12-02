"""包内规则数据：六个 ``*.json`` 是字节不变的规则包，本模块只提供只读装载。

只有这一层允许用 ``importlib.resources`` 定位包内资产：器官在 import 时拿一份
深拷贝，判定过程里没有任何 I/O。名字白名单只接受 ``<slug>.json``，不接受路径、
``..``、盘符或环境变量，避免规则包被目录穿越替换。

确定性：同名文件进程内只读一次；每次 ``load`` 返回独立副本，器官之间不能互相改写。
"""

from __future__ import annotations

import copy
import json
from importlib import resources
from typing import Any, Dict

#: 包内数据目录名（与 pyproject.toml 的 package-data 声明对应）
DATA_ROOT = "data"

_CACHE: Dict[str, Any] = {}


class DataMissing(Exception):
    """包内数据文件不存在（打包漏了 data/ 就是这一类）。"""


def _guard(name: str) -> str:
    if not name or name != name.strip():
        raise ValueError("包内数据名非法：%r" % (name,))
    if name.startswith(("/", "\\")) or ":" in name or ".." in name:
        raise ValueError("包内数据名非法（不接受路径）：%r" % (name,))
    if "/" in name or "\\" in name:
        raise ValueError("包内数据名非法（不接受子目录）：%r" % (name,))
    if not name.endswith(".json"):
        raise ValueError("包内数据名必须是 .json：%r" % (name,))
    return name


def load(name: str) -> Dict[str, Any]:
    """读 ``speccalc/data/<name>``，返回每次独立的深拷贝。"""
    key = _guard(name)
    if key not in _CACHE:
        try:
            target = resources.files("speccalc").joinpath(DATA_ROOT, key)
            text = target.read_text(encoding="utf-8")
        except (FileNotFoundError, ModuleNotFoundError) as exc:  # pragma: no cover
            raise DataMissing("包内数据缺失：%s（检查 package-data）" % key) from exc
        _CACHE[key] = json.loads(text)
    return copy.deepcopy(_CACHE[key])
