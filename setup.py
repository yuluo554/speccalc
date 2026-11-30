# -*- coding: utf-8 -*-
"""构建入口（R2.3f 旧 app 退场后）。

旧的 ``build_py`` 资产钩子随 ``app/_data`` 一起退场：产品运行期资产是
``src/speccalc/data/*.json``，由 ``pyproject.toml`` 的 ``[tool.setuptools.package-data]``
直接收进 wheel 与 sdist，不再需要复制到旧包数据目录。
"""
from setuptools import setup

setup()
