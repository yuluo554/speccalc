"""唯一显式注册表：六个器官集中在此声明，禁止动态扫描。

这张表是产品边界的机械定义：``list`` 输出、``check`` 分派、打包门都读它。
器官模块自己不注册，也不允许 entry point 隐式注入；新增/减少一个器官必须改这里。
"""

from __future__ import annotations

from typing import Sequence

from speccalc.core.pack import Pack, PackMissing
from speccalc.engines import (
    excavation_monitor,
    formwork_scaffold,
    hazard_scheme_check,
    member_strengthening,
    pavement_mqi,
    steel_member,
)

#: 六个器官按 slug 字典序；4 个核心 + 2 个仅登记的扩展册（扩展册仍不进入计算书链路）。
BUILTIN_SLUGS = (
    "excavation-monitor",
    "formwork-scaffold",
    "hazard-scheme-check",
    "member-strengthening",
    "pavement-mqi",
    "steel-member",
)


def _builtin_packs() -> tuple:
    return (
        Pack(
            slug=excavation_monitor.SLUG,
            version=excavation_monitor.VERSION,
            summary=excavation_monitor.SUMMARY,
            input_fields=excavation_monitor.INPUT_FIELDS,
            evaluate=excavation_monitor.evaluate,
        ),
        Pack(
            slug=formwork_scaffold.SLUG,
            version=formwork_scaffold.VERSION,
            summary=formwork_scaffold.SUMMARY,
            input_fields=formwork_scaffold.INPUT_FIELDS,
            evaluate=formwork_scaffold.evaluate,
            default_basis=formwork_scaffold.default_basis,
        ),
        Pack(
            slug=hazard_scheme_check.SLUG,
            version=hazard_scheme_check.VERSION,
            summary=hazard_scheme_check.SUMMARY,
            input_fields=hazard_scheme_check.INPUT_FIELDS,
            evaluate=hazard_scheme_check.evaluate,
        ),
        Pack(
            slug=member_strengthening.SLUG,
            version=member_strengthening.VERSION,
            summary=member_strengthening.SUMMARY,
            input_fields=member_strengthening.INPUT_FIELDS,
            evaluate=member_strengthening.evaluate,
            default_basis=member_strengthening.default_basis,
        ),
        Pack(
            slug=pavement_mqi.SLUG,
            version=pavement_mqi.VERSION,
            summary=pavement_mqi.SUMMARY,
            input_fields=pavement_mqi.INPUT_FIELDS,
            evaluate=pavement_mqi.evaluate,
        ),
        Pack(
            slug=steel_member.SLUG,
            version=steel_member.VERSION,
            summary=steel_member.SUMMARY,
            input_fields=steel_member.INPUT_FIELDS,
            evaluate=steel_member.evaluate,
        ),
    )


_REGISTRY = {pack.slug: pack for pack in _builtin_packs()}


def register(pack: Pack, replace: bool = False) -> Pack:
    """注册一个器官；重复注册默认报错（供测试探针插件使用）。"""
    if not isinstance(pack, Pack):
        raise ValueError("register 只接受 Pack 实例")
    if pack.slug in _REGISTRY and not replace:
        raise ValueError("器官重复注册：%s" % pack.slug)
    _REGISTRY[pack.slug] = pack
    return pack


def get(slug: str) -> Pack:
    try:
        return _REGISTRY[slug]
    except KeyError:
        raise PackMissing("未注册的器官：%s" % slug)


def all_packs() -> Sequence[Pack]:
    """按 slug 排序返回全部器官（顺序确定，输出可复现）。"""
    return tuple(_REGISTRY[slug] for slug in sorted(_REGISTRY))


__all__ = ["BUILTIN_SLUGS", "Pack", "PackMissing", "all_packs", "get", "register"]
