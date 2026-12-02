# -*- coding: utf-8 -*-
"""自述数字与台账一致性门禁（旧 app/test_self_reported_numbers.py 迁移，11 项）。

R3.1 README 换成紧凑模板后，旧的自指数字门（873 / 876 / 1898 项 / 0.55–0.80 /
历史基准）不再适用：前 7 项改为新模板门（篇幅、七段标题、无旧评测数字、
无逐测试计数、无长 mermaid、演示命令可跑）；后 4 项数据台账门原样保留。
"""
import contextlib
import io
import json
import os
import re
import shlex
import sys

import pytest

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
README = os.path.join(REPO, "README.md")
DATA_README = os.path.join(REPO, "data", "README.md")
DATA = os.path.join(REPO, "data")
TOOLS = os.path.join(REPO, "code", "backend", "tools")

SRC = os.path.join(REPO, "src")
if SRC not in sys.path:
    sys.path.insert(0, SRC)

from speccalc import cli  # noqa: E402

#: R3.1 模板固定标题：主标题 + 六个二级段落；第一段只有一句定位，无单独二级标题。
README_HEADINGS = (
    "# speccalc",
    "## 30 秒上手",
    "## 能力表",
    "## 命令参考",
    "## 产物示例",
    "## 边界与不宣称",
    "## License",
)


def read(path):
    with open(path, "r", encoding="utf-8") as f:
        return f.read()


def readme_commands(text):
    """抽出 README bash 代码块里的 ``speccalc ...`` 演示命令（含续行）。"""
    commands = []
    for block in re.findall(r"```(?:bash|sh)\s*\n(.*?)```", text, re.S | re.I):
        pending = []
        for raw in block.splitlines():
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            if line.endswith("\\"):
                pending.append(line[:-1].strip())
                continue
            pending.append(line)
            joined = " ".join(pending)
            pending = []
            if joined.startswith("speccalc "):
                commands.append(joined)
    return commands


def run_readme_command(command, tmp_path, monkeypatch):
    """真跑 README 演示命令；<tmp>/ 与 /tmp/ 都改写到 pytest 受控目录。"""
    monkeypatch.chdir(REPO)
    argv = shlex.split(command)
    argv = [arg.replace("<tmp>/", str(tmp_path) + "/").replace(
        "/tmp/", str(tmp_path) + "/") for arg in argv]
    buffer = io.StringIO()
    with contextlib.redirect_stdout(buffer), contextlib.redirect_stderr(buffer):
        code = cli.main(argv[1:])
    assert code == 0, "%s -> rc %d: %s" % (command, code, buffer.getvalue())


# ---------- D3：README 的旧评测数字 ----------
def test_readme_has_no_stale_field_count():
    text = read(README)
    assert "873" not in text, "R3.1 模板不得复述旧字段数 873"
    assert "876" not in text, "R3.1 模板不得复述旧字段数 876"


def test_readme_field_count_matches_bench_and_names_seed():
    text = read(README)
    assert "1898" not in text, "R3.1 模板不得写逐测试计数 1898"
    assert not re.search(r"运行测试（\s*\d+\s*项", text), "README 不得写「运行测试（N 项）」"
    assert not re.search(r"\d+\s*项(?:单元/集成)?测试", text), "README 不得写「N 项单元/集成测试」"


def test_bench_drawings_has_exit_gate():
    """旧：bench 脚本退场门；新：README 紧凑模板篇幅门。"""
    text = read(README)
    assert len(text.splitlines()) <= 120, \
        "README 不得超过 120 行（当前 %d 行）" % len(text.splitlines())


def test_bench_consistency_has_exit_gate():
    """旧：README 标「历史基准」；新：七段标题齐全且不出现历史基准。"""
    lines = [line.strip() for line in read(README).splitlines()]
    for heading in README_HEADINGS:
        assert heading in lines, "README 缺少模板段落标题：%s" % heading
    assert "历史基准" not in lines


def test_readme_rag_band_matches_fixture():
    """旧：RAG 分数带门；新：无旧分数带、无长 mermaid 图。"""
    text = read(README)
    assert "0.55–0.80" not in text and "0.55-0.80" not in text
    assert "```mermaid" not in text.lower(), "README 模板不得含长 mermaid 图"


def test_readme_test_count_matches_collection(tmp_path, monkeypatch):
    """旧：README 自述测试数；新：README 里每条 speccalc 演示命令都能真跑。"""
    commands = readme_commands(read(README))
    assert any(command.startswith("speccalc list") for command in commands), \
        "README 30 秒上手应含 speccalc list 演示命令"
    for command in commands:
        run_readme_command(command, tmp_path, monkeypatch)


def test_readme_dir_tree_test_count_matches_collection():
    """旧：目录树自述测试数；新：check / case init 演示命令齐全。"""
    text = read(README)
    commands = readme_commands(text)
    assert any(command.startswith("speccalc check member-strengthening")
               for command in commands), "README 应含 check 演示命令"
    assert any(command.startswith("speccalc case init")
               for command in commands), "README 应含 case init 演示命令"


# ---------- D7：data/README.md 的文件清单 ----------
LISTED_RE = re.compile(r"^\|\s*`([^`]+)`\s*\|", re.M)


def _listed_paths():
    out = []
    for raw in LISTED_RE.findall(read(DATA_README)):
        if "/" not in raw:
            continue
        out.append(raw.strip())
    return out


def test_data_readme_listed_paths_exist_or_declared_absent():
    lines = read(DATA_README).splitlines()
    missing = []
    for line in lines:
        m = LISTED_RE.match(line)
        if not m:
            continue
        raw = m.group(1).strip()
        if "/" not in raw:
            continue
        if "未随仓库分发" in line or "未入仓" in line:
            continue
        parts = [p for p in raw.split("/") if p]
        if raw.endswith("/"):
            if not os.path.isdir(os.path.join(DATA, *parts)):
                missing.append(raw)
            continue
        parent = os.path.join(DATA, *parts[:-1])
        leaf = parts[-1]
        if not os.path.isdir(parent):
            missing.append(raw)
            continue
        names = os.listdir(parent)
        if "*" in leaf or "..." in leaf:
            prefix = leaf.split("*")[0].split("...")[0]
            suffix = leaf.rsplit("*")[-1].split("...")[-1]
            ok = any(n.startswith(prefix) and n.endswith(suffix) for n in names)
        else:
            ok = leaf in names
        if not ok:
            missing.append(raw)
    assert not missing, "台账列出但磁盘不存在、且未声明未入仓：%r" % missing


def test_data_readme_declares_local_only_docx():
    text = read(DATA_README)
    assert "未随仓库分发" in text
    assert "高支模专项施工方案样例" in text


# ---------- D6：数据文件的复核元数据 ----------
def test_weida_list_has_review_metadata():
    path = os.path.join(DATA, "法规标准", "危大工程范围清单.json")
    with open(path, "r", encoding="utf-8") as f:
        d = json.load(f)
    review = d.get("_复核") or {}
    assert review.get("reviewed_on")
    assert review.get("next_review_due")
    assert len(d["危大工程范围_附件1"]) == 7
    assert len(d["超过一定规模_附件2_须专家论证"]) == 7


def test_kb_has_generation_metadata():
    path = os.path.join(REPO, "code", "knowledge", "kb_weida.json")
    with open(path, "r", encoding="utf-8") as f:
        d = json.load(f)
    meta = d.get("_meta") or {}
    assert meta.get("generated_at")
    assert meta.get("model_version")
    assert len(d["chunks"]) == len(d["vectors"]) == meta.get("chunks")
    assert len(d["vectors"][0]) == 1024
