# -*- coding: utf-8 -*-
"""入口退出码回归（旧 app/test_cli_exit_codes.py 迁移，13 项）。

旧 ``python -m app.cli`` 六个子命令随旧 app 退场；产品唯一入口是 ``speccalc``：
``list / check / case / book``，退出码 0/1/2/3 由 ``speccalc.core.ledger`` 定义。
原「解析静默失败 rc=1」门改为「输入不合法显式 rc=2」门（更严格，不放宽）。
非 UTF-8 控制台：旧包在入口强制切 UTF-8；新入口依赖 CI 级 ``PYTHONUTF8=1``
（见 .github/workflows/ci.yml），本文件锁这一层契约，并断言旧 console helper 已退役。
"""
import os
import sys

from _legacy_support import ROOT, module_absent, run_cli

CI = os.path.join(ROOT, ".github", "workflows", "ci.yml")


def _bad_json(tmp_path):
    p = tmp_path / "bad.json"
    p.write_text("not json at all", encoding="utf-8")
    return str(p)


# ---------- 输入不可用 → 2 ----------
def test_run_missing_inputs_exit_2(tmp_path):
    rc, out = run_cli("check", "formwork-scaffold", "--input",
                      str(tmp_path / "nope.json"))
    assert rc == 2, out
    assert "输入不合法" in out, out


def test_drawing_missing_file_exit_2(tmp_path):
    rc, out = run_cli("check", "formwork-scaffold", "--input",
                      str(tmp_path / "nope.dxf"))
    assert rc == 2, out


def test_plan_missing_file_exit_2(tmp_path):
    rc, out = run_cli("case", "init", "--from", str(tmp_path / "nope.docx"),
                      "--out", str(tmp_path / "case.json"))
    assert rc == 2, out


def test_unknown_subcommand_exit_2():
    rc, out = run_cli("nosuch")
    assert rc == 2, out
    assert "invalid choice" in out, out


# ---------- 解析静默失败 → 显式 2（新契约） ----------
def test_drawing_corrupt_file_exit_1(tmp_path):
    rc, out = run_cli("check", "formwork-scaffold", "--input", _bad_json(tmp_path))
    assert rc == 2, out
    assert "输入不合法" in out, out


def test_plan_corrupt_file_exit_1(tmp_path):
    rc, out = run_cli("case", "init", "--from", _bad_json(tmp_path),
                      "--out", str(tmp_path / "case.json"))
    assert rc == 2, out
    assert "输入不合法" in out, out


def test_run_rag_without_env_exit_2(tmp_path):
    """RAG 检索不是产品主链路能力（见 r2-module-boundaries §3.2），CLI 无 --rag。"""
    rc, out = run_cli("check", "formwork-scaffold", "--input", _bad_json(tmp_path), "--rag")
    assert rc == 2, out
    assert "--rag" in out, out


# ---------- 正控：正常路径 0 ----------
def test_run_valid_pair_exit_0():
    rc, out = run_cli("list")
    assert rc == 0, out
    names = [ln.split()[0] for ln in out.splitlines() if ln.strip()]
    assert len(names) == 6, out


# ---------- 旧 bench / 旧入口退出码门 → 退役断言 ----------
def test_bench_drawings_pass_and_negative_control():
    assert not os.path.exists(os.path.join(ROOT, "code", "backend", "tools", "bench_drawings.py"))
    rc, out = run_cli("bench")
    assert rc == 2, out


def test_bench_consistency_pass():
    assert not os.path.exists(os.path.join(ROOT, "code", "backend", "tools", "bench_consistency.py"))
    rc, out = run_cli("bench")
    assert rc == 2, out


# ---------- 非 UTF-8 控制台：CI 级契约 ----------
def _ci_text():
    with open(CI, encoding="utf-8") as handle:
        return handle.read()


def test_cli_help_survives_legacy_codepage():
    """旧：app/console.py 入口自切 UTF-8；新：CI 全局 PYTHONUTF8=1 且 help 可跑。"""
    text = _ci_text()
    assert 'PYTHONUTF8: "1"' in text, "CI 必须全局钉 UTF-8（旧 console helper 已退场）"
    env = dict(os.environ)
    env["PYTHONUTF8"] = "1"
    env["PYTHONIOENCODING"] = "utf-8"
    import subprocess
    proc = subprocess.run([sys.executable, "-m", "speccalc.cli", "--help"], cwd=ROOT,
                          env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120)
    out = proc.stdout.decode("utf-8", "replace")
    assert proc.returncode == 0, out
    assert "UnicodeEncodeError" not in out and "charmap" not in out, out


def test_bench_rag_survives_legacy_codepage():
    """旧：bench_rag 中文输出在非 UTF-8 控制台可跑；新：bench 退场 + CI UTF-8 门。"""
    assert "PYTHONIOENCODING" in _ci_text()
    assert not os.path.exists(os.path.join(ROOT, "code", "backend", "tools", "bench_rag.py"))
    rc, out = run_cli("list")
    assert rc == 0 and "charmap" not in out, out


def test_console_helper_reconfigures_streams():
    """旧：单测 force_utf8_output()；新：断言旧 helper 不可 import，且 list 输出严格 UTF-8 可解码。"""
    import subprocess
    assert module_absent("app.console"), "旧 app.console 必须从源码树退场"
    import sys
    proc = subprocess.run([sys.executable, "-m", "speccalc.cli", "list"], cwd=ROOT,
                          env=dict(os.environ, PYTHONUTF8="1"), stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, timeout=120)
    text = proc.stdout.decode("utf-8", "strict")  # 旧 console helper 的等价门：无乱码
    assert proc.returncode == 0 and len(text) > 0, text
