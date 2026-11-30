# R2.3e · 旧 app 退场清单（只做清单与 legacy 标注）

> **本批不删任何文件、不改任何入口、不改 `pyproject.toml`。**
> 本页只回答三件事：旧包现在有什么、谁能安全隔离、真要退场还缺什么前置条件。
> 盘点基线：`a2a9268`（R2.2c 收口），实测口径见各表「核对方式」列。

## 0. 结论先行

| 项 | 结论 |
|---|---|
| 旧包文件 | 28 个 `.py`（2593 行）+ 构建产物 `_data/`（不入库）；**一个不删** |
| 是否被 `src/speccalc` 引用 | **零引用**（实测 `grep` 无命中）—— 依赖方向是单向的 |
| 是否有测试覆盖 | 有，旧套件 64 passed + 1 skipped（`code/backend/tests/`，67 collected） |
| 旧入口 | `python -m app.cli …` 仍可用（模块方式）；`construction-check` 可执行入口已于 2026-11-25 退役 |
| 能否隔离 | **能**：`speccalc` 主链路不 import 旧包，旧包也不 import `speccalc`；但二者共用同一 `pyproject.toml` 与 `setup.py` 资产钩子 |
| 本批动作 | 仅标注 legacy + 出清单；**退场留待单独批次** |

**一句话**：旧包是「可隔离、有测试、零反向依赖」的历史产品，退场的阻塞点不在代码，
而在**打包同源**（双根 `pyproject.toml` + `setup.py` 资产钩子）与**CI 仍在跑旧链路**。

## 1. 文件盘点（`code/backend/app/**`）

`git ls-files` 实测 **28** 个 Python 文件；`_data/` 是 `setup.py` 构建钩子产物，
`.gitignore:16` 已排除，不计入仓库文件数。

### 1.1 顶层模块

| 文件 | 行数 | 职责 | 依赖（第三方） | 被谁引用 | 覆盖 | 处置 |
|---|---:|---|---|---|---|---|
| `__init__.py` | 0 | 包标记 | — | — | — | 保留（包根） |
| `cli.py` | 322 | 旧 CLI：`drawing` / `plan` / `compliance` / `check` / `run` / `selftest` | 无（标准库） | 无 | `test_cli_exit_codes.py`、`test_packaging.py` | **隔离**（入口在，但非产品主体） |
| `console.py` | 23 | UTF-8 输出兜底（Windows 代码页） | 无 | `tools/*`、`cli.py` | `test_cli_exit_codes.py` | **保留**（CI 依赖） |
| `resources.py` | 90 | 运行期资产定位（`_data/` 优先，回退源码树） | 无 | `cli.py`、`knowledge`、`rules` | `test_packaging.py` | **保留**（打包契约） |
| `server.py` | 145 | FastAPI Web 服务（上传 → 解析 → 校核 → 报告） | **fastapi**、uvicorn | 无 | `test_server.py`（2 项） | **可退**（新入口无 Web 服务） |

### 1.2 子包

| 子包 / 文件 | 行数 | 职责 | 第三方依赖 | 被谁引用 | 覆盖 | 处置 |
|---|---:|---|---|---|---|---|
| `agent/orchestrator.py` | 99 | 端到端流水线（解析→校核→报告） | 无 | `cli.py::_cmd_run` | `test_agent.py`（2 项） | **隔离** |
| `agent/workflow.py` | 70 | 极简 DAG（`Graph`） | 无 | `orchestrator.py` | 同上 | **隔离** |
| `knowledge/rag.py` | 122 | 危大条文 RAG（向量检索） | **requests**（惰性） | `cli.py --rag` | `test_packaging.py`、`test_rag_relevance.py` | **隔离**（资产 `code/knowledge/`） |
| `llm/client.py` | 107 | OpenAI 兼容 chat 客户端 | **requests**（惰性） | `pingfa_llm`、`docx_parser`、`rag` | 无直接测试 | **可退**（可选能力） |
| `llm/extract_plan.py` | 133 | LLM 方案参数抽取 | 无（走 `client`） | `docx_parser` | 无直接测试 | **可退** |
| `parsers/docx_parser.py` | 287 | DOCX → 参数卡 | **python-docx**（惰性） | `server`、`agent` | `test_integration.py` | **隔离** |
| `parsers/dxf_parser.py` | 126 | DXF → 参数卡 | **ezdxf**（惰性） | `server`、`agent`、`tools/` | `test_integration.py` | **隔离** |
| `parsers/pdf_parser.py` | 122 | PDF → 参数卡 | **PyMuPDF/fitz**（惰性） | `server`、`agent` | `test_integration.py` | **隔离** |
| `parsers/pingfa.py` | 237 | 拼法（脚手架布置）解析 | 无 | `parsers/__init__`、`pingfa_llm` | `test_pingfa.py`（6 项） | **隔离** |
| `parsers/pingfa_llm.py` | 72 | 拼法 LLM 兜底 | 无（走 `client`） | `pingfa` | `test_pingfa.py` | **可退** |
| `parsers/textutil.py` | 42 | 文本归一化工具 | 无 | `parsers/*` | 间接 | **保留**（被多处依赖） |
| `report/export.py` | 82 | 校核结果 → DOCX 报告 | **python-docx**（惰性） | `server`、`agent` | 无直接测试 | **隔离** |
| `rules/consistency.py` | 197 | 图纸 × 方案一致性比对 | 无 | `rules/engine` | `test_consistency.py`（8 项） | **隔离** |
| `rules/engine.py` | 108 | 规则引擎（含 RAG 触发阈值） | 无 | `server`、`agent`、`cli` | `test_consistency.py`、`test_rag_relevance.py` | **隔离** |
| `rules/weida.py` | 124 | 危大合规判定（29 条旧版） | 无 | `cli`、`agent` | `test_integration.py`、`test_packaging.py` | **隔离** |
| `schemas/parameter_card.py` | 85 | 参数卡数据类（`ParameterCard` 等） | 无 | 全包 | 多处 | **隔离**（新内核用自己的 case/book 模型） |

> 全部子包 `__init__.py`（8 个）为 0 行包标记，随子包处置。

### 1.3 构建产物与配套

| 项 | 说明 | 是否入库 | 处置 |
|---|---|---|---|
| `code/backend/app/_data/`（2.7 MB） | `setup.py` `build_py` 钩子铺入的资产副本 | **否**（`.gitignore:16`） | 保留（构建期再生） |
| `code/backend/static/`（1.6 MB） | Web 前端（`index.html` / `app.js` / `style.css` / vendor） | 是 | **可退**（随 `server.py`） |
| `code/knowledge/`（1.3 MB） | RAG 知识库 `kb_weida.json` + 探针 | 是 | 保留（`test_packaging.py` / `test_self_reported_numbers.py` 依赖） |
| `code/rules/`（8 KB） | 规则元数据 JSON | 是 | 保留（同上） |
| `data/`（4.4 MB） | 危大阈值清单、样例图纸/方案 | 是 | 保留（旧套件测试夹具 + 新器官样例共用） |
| `code/backend/tools/` | bench / 调试脚本（`bench_rag.py` 等） | 是 | **隔离**（CI bench 步骤在用） |
| `code/backend/webdata/` | 运行产物 | 否（`.gitignore:22`） | — |

## 2. 依赖边界

### 2.1 依赖方向（实测）

```text
src/speccalc/**  ──(无引用)──▶  code/backend/app/**      # 新内核不依赖旧包
code/backend/app/**  ──(无引用)──▶  src/speccalc/**      # 旧包不依赖新内核
```

核对方式：`grep -rn "from app\|import app\b\|app\.cli\|app\.server" src/` → 0 命中；
`grep -rn "speccalc" code/backend/app/` → 0 命中。

**结论：两条依赖链完全不相交**，这是隔离可行的根本前提。

### 2.2 共享面（隔离的真正难点）

| 共享项 | 位置 | 影响 |
|---|---|---|
| 双根打包 | `pyproject.toml`：`package-dir = {"" = "code/backend", "speccalc" = "src/speccalc"}`，`packages.find include = ["app", "app.*", "speccalc", "speccalc.*"]` | wheel 同时装两个包；去掉旧包需改这一处 |
| 资产钩子 | `setup.py` `build_py` 把 `code/knowledge/`、`code/rules/`、`code/backend/static/`、`data/法规标准/` 复制进 `app/_data/` | 旧包退场后该钩子无对象，需同步拆除 |
| sdist 清单 | `MANIFEST.in`：`recursive-include code/backend/app *.py` 等 | 需同步收缩 |
| 第三方依赖 | `pyproject.toml` `dependencies`：`ezdxf` / `PyMuPDF` / `python-docx` / `requests` / `fastapi` / `uvicorn` / `python-multipart` | **全部只为旧包服务**；`src/speccalc` 只用标准库 |
| 测试根 | `pyproject.toml` `testpaths = ["code/backend/tests", "tests"]` | 旧套件 67 项仍在收集 |

**关键判断**：旧包能被隔离，但**不能靠删目录实现**——它和 `speccalc` 共用一个发行包、
一份 `setup.py`、一份 `MANIFEST.in`、一套第三方依赖清单。真正的隔离面是这 5 处。

### 2.3 可隔离性验证

旧包可以**在不影响 `speccalc` 主链路的前提下**单独停用：

- `speccalc list` / `check` / `case init` / `book build` / `book verify` 全部不 import 旧包（§2.1）；
- 旧套件测试（64 passed）失败不会改变 `src/speccalc` 的任何产物；
- 但**反向不成立**：去掉 `app` 包会让 wheel 的 `dependencies` 变成多余声明、
  `setup.py` 资产钩子报错（它断言资产存在并写入 `app/_data/`）。

因此本批只标注、不动结构。

## 3. 处置分类汇总

| 处置 | 文件数 | 文件 |
|---|---:|---|
| **保留**（被 CI / 打包契约 / 多处内部依赖使用） | 3 | `console.py`、`resources.py`、`parsers/textutil.py` |
| **隔离**（legacy 标注；功能完整但非产品主体） | 13 | `cli.py`、`agent/{orchestrator,workflow}.py`、`parsers/{docx,dxf,pdf,pingfa}.py`、`knowledge/rag.py`、`report/export.py`、`rules/{consistency,engine,weida}.py`、`schemas/parameter_card.py` |
| **可退**（新入口无对应能力或为可选增强） | 4 | `server.py`、`llm/client.py`、`llm/extract_plan.py`、`parsers/pingfa_llm.py` |
| 包标记 | 8 | 各子包 `__init__.py`（0 行），随所在子包处置 |
| 合计 | **28** | = `git ls-files code/backend/app` 实测 |
| 配套资产（随主件处置） | — | `code/backend/static/`（随 `server.py`）、`code/knowledge/` + `code/rules/`（保留）、`data/`（保留） |

> 「保留」不等于「永久」：它表示**本轮不动**，因为 CI 与打包契约仍在用。

## 4. 旧入口现状

| 入口 | 状态 | 实测 |
|---|---|---|
| `construction-check`（可执行） | **已退役**（2026-11-25） | `pyproject.toml [project.scripts]` 只剩 `speccalc = "speccalc.cli:main"` |
| `python -m app.cli …`（模块方式） | **可用** | CI 步骤 `working-directory: code/backend` → `python -m app.cli --help` / `selftest` |
| `uvicorn app.server:app` | **可用** | `test_server.py` 子进程启动实例（8011 端口） |
| `speccalc …`（新入口） | **产品唯一入口** | `speccalc list` = 6 个器官 |

旧 CLI 子命令：`drawing` / `plan` / `compliance` / `check` / `run` / `selftest`。
新入口 `speccalc` **不迁**这些子命令（只 `list` / `check` / `case` / `book`）。

## 5. 未来退场批次的前置条件

退场**不是本批范围**。真要退，以下条件须**同时**满足，且**单独授权、单独提交、
单独 CI、单独审计**：

1. **授权**：单独批次显式批准（不得搭在功能批次里顺手删）；
2. **能力对齐**：旧 CLI 的 6 个子命令里，凡产品仍需的能力已在 `speccalc` 侧有对应
   （当前缺口：Web 服务、DOCX 报告导出、DXF/PDF/DOCX 解析、RAG 检索）；
3. **测试迁移**：旧套件 67 项（64 passed + 1 skipped + 2 deselected）逐项判定
   「迁移 / 删除 / 不适用」，**不得净减分母**——测试数只能平移或上升；
4. **打包改造**：同一提交内改完 `pyproject.toml`（`package-dir` / `packages.find` /
   `dependencies` / `testpaths`）、`setup.py`（拆资产钩子）、`MANIFEST.in`；
   改完必须实测 `pip install <wheel>` 后 `speccalc list` 仍为 6；
5. **CI 改造**：同一提交内移除旧链路步骤（`python -m app.cli --help` / `selftest` /
   退出码门 / 3 个 bench / e2e run + 产物断言），并保证 5/5 job 绿；
6. **数据归属**：`data/`、`code/knowledge/`、`code/rules/` 若仅剩旧包使用，
   需先明确归属再删；`data/法规标准/危大工程范围清单.json` 被
   `test_self_reported_numbers.py` 复核元数据门引用，**不能直接删**；
7. **不变量**：核心 4 册 `book build/verify` 产物哈希不变，M-1 三哈希与 CFRP 哈希不变。

## 6. 本批动作清单（已做 / 未做）

**已做**

- 新增本页（清单 + 依赖边界 + 退场前置条件）；
- `README.md` 与 `docs/speccalc.md` 把旧包标注为 **legacy（不代表产品主体）**。

**明确未做**

- 未删除任何文件；
- 未修改 `cli.py` / `server.py` 等任何旧包行为；
- 未改 `pyproject.toml` 入口、未改 `setup.py`、未改 `MANIFEST.in`；
- 未改 `[project.scripts]`（仍只有 `speccalc`）；
- 未动 `.mimosa/`、DB / ruleset / 可见性。
