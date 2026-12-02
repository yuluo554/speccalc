# -*- coding: utf-8 -*-
"""安装态/资产可用性（旧 app/test_packaging.py 迁移，12 项，其中 2 项 packaging）。

旧包的 ``app/_data`` 资产钩子、Web 静态目录与 ``python -m app.cli selftest`` 全部退场；
新产品的运行期资产是 ``src/speccalc/data/*.json``（6 个器官自带），由 package-data 收入 wheel。
v0.1.0 的教训仍以新形式守住：装完 wheel 在仓库外跑 ``speccalc list`` 必须是 6，
不得退回源码树才能跑。
"""
import json
import os
import subprocess
import sys
import zipfile

import pytest

from _legacy_support import ROOT, module_absent, run_cli

SRC = os.path.join(ROOT, "src")
DATA = os.path.join(SRC, "speccalc", "data")
SLUGS = ["excavation-monitor", "formwork-scaffold", "hazard-scheme-check",
         "member-strengthening", "pavement-mqi", "steel-member"]


def _build_wheel(tmp_path):
    env = dict(os.environ)
    env.setdefault("PYTHONUTF8", "1")
    env.pop("PYTHONPATH", None)
    proc = subprocess.run([sys.executable, "-m", "build", "--wheel",
                           "--outdir", str(tmp_path)], cwd=ROOT, env=env,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=900)
    assert proc.returncode == 0, proc.stdout.decode("utf-8", "replace")
    wheels = [n for n in os.listdir(str(tmp_path)) if n.endswith(".whl")]
    assert wheels
    return os.path.join(str(tmp_path), wheels[0])


def _installed_python(tmp_path, wheel):
    import venv
    envdir = tmp_path / "venv"
    venv.create(str(envdir), with_pip=True)
    py = os.path.join(str(envdir), "Scripts" if os.name == "nt" else "bin",
                      "python.exe" if os.name == "nt" else "python")
    proc = subprocess.run([py, "-m", "pip", "install", "-q", "--disable-pip-version-check", wheel],
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=900)
    assert proc.returncode == 0, proc.stdout.decode("utf-8", "replace")
    return py


def test_asset_path_resolves_all_known_assets():
    for slug in SLUGS:
        assert os.path.isfile(os.path.join(DATA, slug + ".json")), slug
    assert os.path.isfile(os.path.join(SRC, "speccalc", "py.typed"))


def test_asset_path_raises_for_unknown_name():
    from speccalc.engines.registry import PackMissing, get
    with pytest.raises(PackMissing):
        get("no-such-organ")


def test_missing_asset_raises_with_actionable_message(tmp_path):
    from speccalc.engines.registry import PackMissing, get
    with pytest.raises(PackMissing) as ei:
        get("no-such-organ")
    msg = str(ei.value)
    assert "no-such-organ" in msg and "注册" in msg, msg


def test_kb_raises_instead_of_silently_empty():
    """RAG 退场：speccalc 包内不得残留 knowledge/rag 模块。"""
    assert module_absent("speccalc.knowledge") and module_absent("app.knowledge")


def test_kb_loads_expected_shape():
    """知识库随资产归属保留在 code/knowledge/，形状不变（55 块 × 1024 维）。"""
    path = os.path.join(ROOT, "code", "knowledge", "kb_weida.json")
    with open(path, encoding="utf-8") as handle:
        d = json.load(handle)
    assert len(d["chunks"]) == len(d["vectors"]) == 55
    assert len(d["vectors"][0]) == 1024


def test_weida_list_loads_from_asset_resolution():
    path = os.path.join(ROOT, "data", "法规标准", "危大工程范围清单.json")
    with open(path, encoding="utf-8") as handle:
        spec = json.load(handle)
    assert len(spec["危大工程范围_附件1"]) == 7
    assert len(spec["超过一定规模_附件2_须专家论证"]) == 7


def test_selftest_passes_in_source_tree():
    rc, out = run_cli("list")
    assert rc == 0, out
    assert len([ln for ln in out.splitlines() if ln.strip()]) == 6, out


def test_selftest_fails_when_asset_missing(tmp_path):
    rc, out = run_cli("check", "formwork-scaffold", "--input",
                      str(tmp_path / "missing.json"))
    assert rc == 2, out
    assert "输入不合法" in out, out


def test_web_index_available_in_source_tree():
    """Web 服务退场：旧 static/ 随 server.py 移出源码树。"""
    assert not os.path.isdir(os.path.join(ROOT, "code", "backend", "static"))


def test_static_assets_referenced_by_html_exist():
    """新包不含 Web 静态资源；产物只由 book verify 发布 md/json。"""
    assert not os.path.exists(os.path.join(SRC, "speccalc", "static"))
    assert os.path.isfile(os.path.join(ROOT, "src", "speccalc", "py.typed"))


@pytest.mark.packaging
def test_wheel_contains_runtime_assets(tmp_path):
    wheel = _build_wheel(tmp_path)
    with zipfile.ZipFile(wheel) as zf:
        names = zf.namelist()
    for slug in SLUGS:
        assert any(n == "speccalc/data/%s.json" % slug for n in names), slug
    assert "speccalc/py.typed" in names
    assert not any(n.startswith("app/") for n in names), "wheel 不得再含旧 app 包"


@pytest.mark.packaging
def test_installed_wheel_works_outside_repo(tmp_path):
    wheel = _build_wheel(tmp_path / "dist")
    py = _installed_python(tmp_path, wheel)
    outside = tmp_path / "outside"
    outside.mkdir()
    env = dict(os.environ)
    env.pop("PYTHONPATH", None)
    env.setdefault("PYTHONUTF8", "1")
    proc = subprocess.run([py, "-m", "speccalc.cli", "list"], cwd=str(outside), env=env,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=180)
    out = proc.stdout.decode("utf-8", "replace")
    assert proc.returncode == 0, out
    assert len([ln for ln in out.splitlines() if ln.strip()]) == 6, out
