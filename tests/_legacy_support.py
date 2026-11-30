# -*- coding: utf-8 -*-
"""旧 app 退场批次的公共测试支架（不参与 ``def test_`` 计数）。

只提供：仓库根 / src 路径 / 以 UTF-8 跑 ``python -m speccalc.cli`` 的子进程封装。
"""
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "src")
if SRC not in sys.path:
    sys.path.insert(0, SRC)


def run_cli(*args, cwd=None, env_extra=None, timeout=180):
    env = dict(os.environ)
    env.setdefault("PYTHONUTF8", "1")
    env.pop("PYTHONPATH", None)
    if env_extra:
        env.update(env_extra)
    proc = subprocess.run(
        [sys.executable, "-m", "speccalc.cli"] + list(args),
        cwd=cwd or ROOT, env=env, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, timeout=timeout,
    )
    return proc.returncode, proc.stdout.decode("utf-8", "replace")


def module_absent(name):
    """旧包整个消失时 find_spec 会抛 ModuleNotFoundError（父包不存在），也算退场。"""
    import importlib.util
    try:
        return importlib.util.find_spec(name) is None
    except (ImportError, ModuleNotFoundError):
        return True
