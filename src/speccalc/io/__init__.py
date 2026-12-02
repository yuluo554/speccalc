"""IO 适配层：文件/标准流读入、UTF-8 原子写出、发布目录白名单与跨层编排。

本层不实现规范判断与算式；领域逻辑在 ``speccalc.core``，器官在 ``speccalc.engines``。
"""

from speccalc.io.files import load_basis, read_json, read_json_object, write_json_atomic

__all__ = [
    "load_basis",
    "read_json",
    "read_json_object",
    "write_json_atomic",
]
