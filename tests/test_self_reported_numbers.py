# -*- coding: utf-8 -*-
"""自述数字与台账一致性门禁（旧 app/test_self_reported_numbers.py 迁移，11 项）。

本组是数据/文档门，不依赖旧包，逻辑基本原样保留；仅做两处适配：
1. 测试根从 ``code/backend/tests`` + ``tests`` 收敛为单一 ``tests``
   （旧 67 项已逐项迁入，分母保持 1898，不得净减）；
2. 两条 bench 退出码门改为「旧 bench 已退场 + README 标注历史基准」门。
"""
import json
import os
import re

import pytest

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
README = os.path.join(REPO, "README.md")
DATA_README = os.path.join(REPO, "data", "README.md")
DATA = os.path.join(REPO, "data")
TOOLS = os.path.join(REPO, "code", "backend", "tools")

LEGACY_DUPLICATES = frozenset({
    "test_pit_monitoring_checker.py",
    "test_pit_monitoring_matrix.py",
    "test_road_mqi_checker.py",
    "test_road_mqi_contract.py",
    "test_road_mqi_deduct.py",
    "test_road_mqi_grade.py",
    "test_steel_design_checker.py",
    "test_steel_design_checks.py",
    "test_steel_design_params.py",
})


def read(path):
    with open(path, "r", encoding="utf-8") as f:
        return f.read()


def count_tests():
    """统计产品测试根 ``tests/`` 下的测试函数数（旧套件已 67 项全量迁入）。

    口径不变：``def test_*`` 函数数，不用 parametrize（用了会让函数数≠收集数）。
    """
    total = 0
    tdir = os.path.join(REPO, "tests")
    for name in sorted(os.listdir(tdir)):
        if not (name.startswith("test_") and name.endswith(".py")):
            continue
        if name in LEGACY_DUPLICATES:
            continue
        src = read(os.path.join(tdir, name))
        total += len(re.findall(r"^def (test_\w+)", src, re.M))
        assert not re.search(r"^\s*@\S*parametrize", src, re.M), \
            "%s 使用了 parametrize 装饰器，会让测试计数口径失真；请拆成独立函数" % name
    return total


# ---------- D3：README 的基准数字 ----------
def test_readme_has_no_stale_field_count():
    text = read(README)
    assert "876" not in text, "README 仍含不可复现的 876 字段（实测 seed 1 = 873）"


def test_readme_field_count_matches_bench_and_names_seed():
    text = read(README)
    assert "873" in text, "README 应写明实测字段数 873"
    lines = [ln for ln in text.splitlines() if "873" in ln]
    assert lines
    assert any(("seed 1" in ln) or ("seed1" in ln.lower()) for ln in lines), \
        "873 必须与种子写在同一行: %r" % lines


def test_bench_drawings_has_exit_gate():
    """旧：bench_drawings.py 的 sys.exit 门；新：脚本退场，README 标为历史基准。"""
    assert not os.path.exists(os.path.join(TOOLS, "bench_drawings.py"))
    assert "历史基准" in read(README)


def test_bench_consistency_has_exit_gate():
    """旧：bench_consistency.py 的 sys.exit 门；新：脚本退场，README 标为历史基准。"""
    assert not os.path.exists(os.path.join(TOOLS, "bench_consistency.py"))
    assert "历史基准" in read(README)


def test_readme_rag_band_matches_fixture():
    probes_path = os.path.join(REPO, "code", "knowledge", "rag_probes.json")
    if not os.path.exists(probes_path):
        pytest.skip("探针夹具缺失")
    with open(probes_path, "r", encoding="utf-8") as f:
        probes = json.load(f)
    scores = [p["expected_top1"] for p in probes.get("probes", [])]
    assert scores
    lo, hi = min(scores), max(scores)
    text = read(README)
    assert ("%.4f" % lo) in text or ("%.2f" % lo) in text
    assert ("%.4f" % hi) in text or ("%.2f" % hi) in text
    assert "0.55–0.80" not in text and "0.55-0.80" not in text


# ---------- 测试数自述 ----------
def test_readme_test_count_matches_collection():
    text = read(README)
    m = re.search(r"运行测试（(\d+)\s*项", text)
    assert m, "README 快速开始里应写明「运行测试（N 项...」"
    claimed = int(m.group(1))
    actual = count_tests()
    assert claimed == actual, "README 写 %d 项，实际 %d 项（同步 README）" % (claimed, actual)


def test_readme_dir_tree_test_count_matches_collection():
    text = read(README)
    m = re.search(r"(\d+)\s*项单元/集成测试", text)
    assert m, "README 目录结构里应写明「N 项单元/集成测试」"
    claimed = int(m.group(1))
    actual = count_tests()
    assert claimed == actual, "目录结构写 %d 项，实际 %d 项" % (claimed, actual)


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
