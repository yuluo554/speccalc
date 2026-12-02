"""器官声明（Pack）：一个器官 = 一份声明 + 一个 evaluate 函数。

这是纯领域对象：不含注册表、不读文件、不发现插件。
唯一显式注册表在 ``speccalc.engines.registry``；注册表之外不得动态决定器官清单。
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from typing import Callable, Iterable, Mapping, Optional, Sequence, Tuple

from speccalc.core.basis import Basis
from speccalc.core.ledger import CalculationRecord

SLUG_PATTERN = re.compile(r"^[a-z][a-z0-9-]*$")


class PackMissing(Exception):
    """注册表里没有这个器官。"""


@dataclass(frozen=True)
class Pack:
    """一个校核器官的显式声明。"""

    slug: str
    version: str
    summary: str
    input_fields: Tuple[str, ...]
    evaluate: Callable[[Mapping, Basis], Iterable[CalculationRecord]]
    default_basis: Optional[Callable[[], Basis]] = None

    def __post_init__(self) -> None:
        if not SLUG_PATTERN.match(self.slug or ""):
            raise ValueError("器官 slug 非法（要求 ^[a-z][a-z0-9-]*$）：%r" % (self.slug,))
        for name, value in (("version", self.version), ("summary", self.summary)):
            if not value or not str(value).strip():
                raise ValueError("器官字段为空：%s" % name)
        if not self.input_fields:
            raise ValueError("器官 %s 未声明输入字段" % self.slug)
        if not callable(self.evaluate):
            raise ValueError("器官 %s 的 evaluate 不可调用" % self.slug)

    def as_dict(self) -> dict:
        return {
            "slug": self.slug,
            "version": self.version,
            "summary": self.summary,
            "input_fields": list(self.input_fields),
        }
