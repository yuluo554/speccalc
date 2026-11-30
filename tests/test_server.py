# -*- coding: utf-8 -*-
"""Web 服务退场门（旧 app/test_server.py 迁移，2 项）。

旧 ``app.server``（FastAPI + uvicorn + 上传/校核/报告下载 API）随旧 app 退场。
产品唯一入口是离线 CLI：不监听端口、不联网、不依赖 fastapi/uvicorn/python-multipart。
本组把原「服务全流程 / 非法上传」两条用例改为「Web 面确已退出且离线入口仍可用」门。
"""
import os

from _legacy_support import ROOT, module_absent, run_cli

PYPROJECT = os.path.join(ROOT, "pyproject.toml")


def _pyproject():
    with open(PYPROJECT, encoding="utf-8") as handle:
        return handle.read()


def test_full_flow():
    """旧：上传图纸/方案 → check → 下载 docx；新：全链路离线，CLI 三段式可用。"""
    text = _pyproject()
    for dep in ("fastapi", "uvicorn", "python-multipart"):
        assert '"%s' % dep not in text, "运行依赖不得残留 %s" % dep
    assert not os.path.isdir(os.path.join(ROOT, "code", "backend", "static"))
    rc, out = run_cli("list")
    assert rc == 0 and len([ln for ln in out.splitlines() if ln.strip()]) == 6, out


def test_upload_rejects_bad_kind():
    """旧：非法 kind → 400；新：旧 API 入口不可 import，CLI 对非法子命令 rc 2。"""
    assert module_absent("app.server")
    rc, out = run_cli("nosuch")
    assert rc == 2 and "invalid choice" in out, out
