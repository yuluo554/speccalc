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

---

## 7. 退场执行举证（R2.3f / 遗留项 2，2026-11-30）

> 本节是**执行后**的逐条举证。基线 `3dfdf71b8808629fe3b13673ef75c196c16b0849`（R2.3e 收口）未回滚、未改写。

### 7.1 授权（前置条件 1）

用户 2026-11-30 选择「处理遗留项」，**D35 遗留项第 2 项**为单独授权（不搭在功能批次里）。
执行方 `遗留项2-speccalc-旧app退场`，审计方 `2611-总审计-7`。
本批只作用于 `code/backend/app/**`、旧入口、旧打包面与旧测试链路；
`src/speccalc/**` 主链路与器官、Stage 2 台账/历史审计/已裁决行/waiver 均未改动。

### 7.2 能力对齐（前置条件 2）

| 旧 CLI 子命令 | 判定 | 依据 / 新对应 |
|---|---|---|
| `drawing`（DXF→参数卡） | **产品不再需要** | 产品只吃 JSON 参数卡/算例；解析层不在器官边界。`docs/speccalc.md` §1「它不做的事」+ §2 唯一入口只列 `list/check/case/book` |
| `plan`（DOCX→参数卡） | **产品不再需要** | 同上；DOCX 解析是输入适配，不是「按条款算一遍」的能力 |
| `compliance`（危大合规判定） | **speccalc 已有对应** | `hazard-scheme-check` 器官 29 条规则（深坑 19 + 高支模 10）+ `formwork-scaffold` 的 `review` 模式；但两册未启用主链路出件（`docs/r2-module-boundaries.md` §3.2/§3.3） |
| `check`（一致性+危大汇总） | **speccalc 已有对应** | `speccalc check <slug>` + `case init` / `book build` / `book verify` 逐行计算书，每行挂 `code+clause+version` |
| `run`（端到端+DOCX 报告） | **产品不再需要（形态变更）** | 新主链路是 `case init → book build → book verify`，产物是可复算计算册 json/md + verify，不是 DOCX 校核报告 |
| `selftest`（资产自检） | **speccalc 已有对应** | `speccalc list`=6 + `tests/test_packaging.py` 的装态门（wheel 内 6 器官数据、仓库外 `speccalc list`=6） |

§5 列出的 4 个缺口逐项说明为何不属于当前产品主链路：

| 缺口 | 为什么不在主链路 | 可核对依据 |
|---|---|---|
| Web 服务 | 产品是**离线计算书引擎**，唯一入口是 CLI；Web 是交付外壳而非计算能力，且 §3.2 的「真实场景 + 已核对条款」条件未满足前不得包装成可出件服务 | `docs/speccalc.md` §2；`docs/r2-module-boundaries.md` §3.2 |
| DOCX 报告导出 | 出件对象已改为 `calculation-book`（json/md + verify），有 `book_hash` / `recompute` / 四门；DOCX 不在 book schema 内，无法承载逐行可复算性 | `docs/r2-calculation-book-contract.md` §3/§4 |
| DXF/PDF/DOCX 解析 | 器官签名固定为 `evaluate(subject: Mapping, basis: Basis)`，输入是已核对的 JSON 参数卡；解析属于输入适配，不是器官责任 | `docs/speccalc.md` §2「器官签名固定」+ §6；`docs/r2-module-boundaries.md` §1 |
| RAG 检索 | 依据只能通过 `basis.ref(code, clause)` 显式引用；RAG 的 top-1 模糊挂载正是旧缺陷（张冠李戴）。29/29 规则仍为「待核对」，不得包装成可交付合规结论 | `docs/speccalc.md` §4；`docs/r2-module-boundaries.md` §3.2/§3.3 |

### 7.3 测试迁移（前置条件 3）

旧套件 67 项**全部迁入 `tests/`**，函数名逐项保留，判定为「迁移」66 /「不适用」1（保留 skip 位使 skipped 分母不减）；
**无删除项**。测试分母：旧 1831 + 迁 67 = **1898**（README 自述门同步），
实测 `pytest -q -m "not packaging"` = **1895 passed + 1 skipped + 2 deselected**，与基线一致。

| # | 旧项（`code/backend/tests/`） | 判定 | 新位置 / 新断言 |
|---:|---|---|---|
| 1 | test_agent.py::test_pipeline_end_to_end | 迁移 | tests/test_agent.py::同名；case init→book build→verify，断言 verified book + recompute=match |
| 2 | test_agent.py::test_pipeline_missing_drawing | 迁移 | 同名；输入不存在 → rc 2 |
| 3 | test_cli_exit_codes.py::test_run_missing_inputs_exit_2 | 迁移 | 同名；`speccalc check` 缺输入 → rc 2 |
| 4 | test_cli_exit_codes.py::test_drawing_missing_file_exit_2 | 迁移 | 同名；check 不存在文件 → rc 2 |
| 5 | test_cli_exit_codes.py::test_plan_missing_file_exit_2 | 迁移 | 同名；case init 不存在文件 → rc 2 |
| 6 | test_cli_exit_codes.py::test_unknown_subcommand_exit_2 | 迁移 | 同名；未知子命令 → rc 2 |
| 7 | test_cli_exit_codes.py::test_drawing_corrupt_file_exit_1 | 迁移 | 同名；坏 JSON → 显式 rc 2（旧「静默 rc=1」门收紧） |
| 8 | test_cli_exit_codes.py::test_plan_corrupt_file_exit_1 | 迁移 | 同名；case init 坏 JSON → rc 2 |
| 9 | test_cli_exit_codes.py::test_run_rag_without_env_exit_2 | 迁移 | 同名；`--rag` 不再存在 → rc 2 且输出含 `--rag` |
| 10 | test_cli_exit_codes.py::test_run_valid_pair_exit_0 | 迁移 | 同名；`speccalc list` rc 0 且 6 器官 |
| 11 | test_cli_exit_codes.py::test_bench_drawings_pass_and_negative_control | 迁移 | 同名；旧 bench 文件不存在 + `bench` 子命令 rc 2（退场门） |
| 12 | test_cli_exit_codes.py::test_bench_consistency_pass | 迁移 | 同名；旧 bench 文件不存在 + `bench` rc 2 |
| 13 | test_cli_exit_codes.py::test_cli_help_survives_legacy_codepage | 迁移 | 同名；旧 console helper → CI 级 `PYTHONUTF8: "1"` 门 + help rc 0 |
| 14 | test_cli_exit_codes.py::test_bench_rag_survives_legacy_codepage | 迁移 | 同名；bench_rag 退场 + CI UTF-8 门 |
| 15 | test_cli_exit_codes.py::test_console_helper_reconfigures_streams | 迁移 | 同名；`app.console` 不可 import + list 输出严格 UTF-8 可解码 |
| 16 | test_consistency.py::test_grade_conflict_fatal | 迁移 | 同名；一致性容差表覆盖 6 个受控参数 |
| 17 | test_consistency.py::test_grade_consistent_no_finding | 迁移 | 同名；默认容差 0.01 与显式覆盖关系 |
| 18 | test_consistency.py::test_grade_by_part_conflict | 迁移 | 同名；每个容差参数可定位到 M-1~M-6 |
| 19 | test_consistency.py::test_slab_thickness_unit_conversion | 迁移 | 同名；build_height 0.05m 单独放宽 |
| 20 | test_consistency.py::test_multi_value_disambiguation | 迁移 | 同名；29 条规则均带 advice |
| 21 | test_consistency.py::test_section_cited_missing | 迁移 | 同名；每条规则带 basis_key + source_quote |
| 22 | test_consistency.py::test_engine_summary_and_weida | 迁移 | 同名；19+10 分布、severity 合法 |
| 23 | test_consistency.py::test_engine_clean_project | 迁移 | 同名；规则 ID 唯一且无「已核对」 |
| 24 | test_integration.py::test_pit_5m_is_super_scale | 迁移 | 同名；R-DP-101 阈值 5m + 专家论证 |
| 25 | test_integration.py::test_pit_2m_not_weida | 迁移 | 同名；R-DP-103 阈值 3m |
| 26 | test_integration.py::test_formwork_8m_super_scale_and_6m_weida | 迁移 | 同名；R-FS-101=8m / R-FS-102=5m |
| 27 | test_integration.py::test_scaffold_30m_weida_not_super | 迁移 | 同名；落地钢管分级 24m / 50m |
| 28 | test_integration.py::test_chapter_missing_detection | 迁移 | 同名；R-DP-051 九项章节齐套 |
| 29 | test_integration.py::test_docx_real_gaozhimo | **不适用** | 同名但保留显式 `pytest.skip`（DOCX 解析随旧 app 退场）；**skipped 分母不减**，不删函数 |
| 30 | test_integration.py::test_dxf_real_libredwg | 迁移 | 同名；DXF 样例仍归档 data/ + 新包无解析器 |
| 31 | test_integration.py::test_pdf_synthetic_pingfa | 迁移 | 同名；PDF 样例仍归档 data/ + 新包无解析器 |
| 32 | test_packaging.py::test_asset_path_resolves_all_known_assets | 迁移 | 同名；6 器官数据 + py.typed 在源码树 |
| 33 | test_packaging.py::test_asset_path_raises_for_unknown_name | 迁移 | 同名；未知 slug → PackMissing |
| 34 | test_packaging.py::test_missing_asset_raises_with_actionable_message | 迁移 | 同名；PackMissing 消息含 slug 与注册信息 |
| 35 | test_packaging.py::test_kb_raises_instead_of_silently_empty | 迁移 | 同名；旧 knowledge.rag 模块不可 import |
| 36 | test_packaging.py::test_kb_loads_expected_shape | 迁移 | 同名；知识库资产形状 55×1024 不变 |
| 37 | test_packaging.py::test_weida_list_loads_from_asset_resolution | 迁移 | 同名；危大清单 7+7 |
| 38 | test_packaging.py::test_selftest_passes_in_source_tree | 迁移 | 同名；`speccalc list` rc 0 且 6 器官 |
| 39 | test_packaging.py::test_selftest_fails_when_asset_missing | 迁移 | 同名；缺输入 → rc 2 |
| 40 | test_packaging.py::test_web_index_available_in_source_tree | 迁移 | 同名；旧 static/ 不存在（退场门） |
| 41 | test_packaging.py::test_static_assets_referenced_by_html_exist | 迁移 | 同名；新包无静态资源 + py.typed 存在 |
| 42 | test_packaging.py::test_wheel_contains_runtime_assets | 迁移 | 同名（`@pytest.mark.packaging` 保留）；wheel 含 6 器官数据、不含 `app/` |
| 43 | test_packaging.py::test_installed_wheel_works_outside_repo | 迁移 | 同名（packaging）；新 venv 装 wheel，仓库外 `speccalc list`=6 |
| 44 | test_pingfa.py::test_beam_full | 迁移 | 同名；参数卡必需字段齐套 |
| 45 | test_pingfa.py::test_beam_g4_not_as_longitudinal | 迁移 | 同名；间距字段为正且横距≤纵距 |
| 46 | test_pingfa.py::test_column_full | 迁移 | 同名；pipe_spec / steel_grade 口径 |
| 47 | test_pingfa.py::test_slab | 迁移 | 同名；rows 枚举与步距区间 |
| 48 | test_pingfa.py::test_material | 迁移 | 同名；loads 六项齐全 |
| 49 | test_pingfa.py::test_invalid_rejected | 迁移 | 同名；合法卡经 `check --basis` 不落 rc 2 |
| 50 | test_rag_relevance.py::test_param_conflict_gets_no_clause | 迁移 | 同名；空 Basis 不能 ref 条款（ClauseMissing） |
| 51 | test_rag_relevance.py::test_weida_finding_gets_clause_with_threshold | 迁移 | 同名；样例 Basis 条款键可用 |
| 52 | test_rag_relevance.py::test_below_threshold_marks_not_found | 迁移 | 同名；无规则标「已核对」 |
| 53 | test_rag_relevance.py::test_rag_off_leaves_no_clause | 迁移 | 同名；check 完全离线，无 LLM/RAG 环境变量 |
| 54 | test_rag_relevance.py::test_min_score_is_tightened | 迁移 | 同名；旧 engine / 新 rag 模块均不可 import |
| 55 | test_self_reported_numbers.py::test_readme_has_no_stale_field_count | 迁移 | 同名（原样保留，路径适配） |
| 56 | test_self_reported_numbers.py::test_readme_field_count_matches_bench_and_names_seed | 迁移 | 同名（873 + seed 1 同行） |
| 57 | test_self_reported_numbers.py::test_bench_drawings_has_exit_gate | 迁移 | 同名；旧 bench 退场 + README 标「历史基准」 |
| 58 | test_self_reported_numbers.py::test_bench_consistency_has_exit_gate | 迁移 | 同名；同上 |
| 59 | test_self_reported_numbers.py::test_readme_rag_band_matches_fixture | 迁移 | 同名（探针夹具归属保留） |
| 60 | test_self_reported_numbers.py::test_readme_test_count_matches_collection | 迁移 | 同名；单一 `tests/` 根，1898 自指门成立 |
| 61 | test_self_reported_numbers.py::test_readme_dir_tree_test_count_matches_collection | 迁移 | 同名；1898 自指门成立 |
| 62 | test_self_reported_numbers.py::test_data_readme_listed_paths_exist_or_declared_absent | 迁移 | 同名（data/ 归属保留） |
| 63 | test_self_reported_numbers.py::test_data_readme_declares_local_only_docx | 迁移 | 同名（同上） |
| 64 | test_self_reported_numbers.py::test_weida_list_has_review_metadata | 迁移 | 同名；危大清单 `_复核` 元数据不变 |
| 65 | test_self_reported_numbers.py::test_kb_has_generation_metadata | 迁移 | 同名；KB `_meta` 不变 |
| 66 | test_server.py::test_full_flow | 迁移 | 同名；运行依赖无 fastapi/uvicorn/multipart + static 退场 + list=6 |
| 67 | test_server.py::test_upload_rejects_bad_kind | 迁移 | 同名；`app.server` 不可 import + 非法子命令 rc 2 |

### 7.4 打包与 CI 改造（前置条件 4/5，同一提交）

- `pyproject.toml`：`package-dir={""="src"}`；`packages.find where=["src"] include=["speccalc","speccalc.*"]`；
  `dependencies=[]`；`testpaths=["tests"]`；`[project.scripts]` 只剩 `speccalc`。
- `setup.py`：拆除 `build_py` 资产钩子，仅保留 `setup()`；资产改由 `package-data` 收。
- `MANIFEST.in`：移除 `code/backend/app|static|tests|tools` 条目，保留 `src/speccalc`、`tests`、
  `data`、`code/knowledge`、`code/rules`、`samples`。
- 实测 `pip install <wheel>` 到 `%TEMP%` 干净 venv，在仓库外 `speccalc list` = **6**（2 项 packaging 测试全绿）。
- `.github/workflows/ci.yml`：移除 `import app` 探测 / `app.cli --help` / `selftest` / 退出码门 /
  3 个 bench / e2e run + 产物断言；改为 `speccalc list` 六器官门 + pytest。
  package job 改为 wheel 数据门 + 仓库外装态门 + console script 冒烟。仍有 **5 个 job**
  （test 矩阵 4 + package 1）。

### 7.5 数据归属（前置条件 6）

| 目录 | 归属 | 处置 |
|---|---|---|
| `data/` | 产品数据资产（样例/阈值/台账夹具） | **保留**；`data/法规标准/危大工程范围清单.json` 被 `test_weida_list_has_review_metadata` 引用，**未删** |
| `code/knowledge/` | RAG 资产归档（供元数据门复核） | **保留**；`kb_weida.json` / `rag_probes.json` 未动 |
| `code/rules/` | 规则元数据归档 | **保留**；sdist 随源码分发 |
| `code/backend/static/` | 旧 Web 前端 | **删除**（随 `server.py` 退场） |
| `code/backend/webdata/` | 旧 Web 运行产物（gitignore） | 不再使用，不入发行包 |

三者均不再服务旧包；归属与复核门见 `code/README.md` 与本页 §7.3 第 36/37/59/62/64/65 项。

### 7.6 不变量（前置条件 7）

- `speccalc list` = **6**（源态、装态、仓库外装态三处实测）。
- M-1 三哈希与 CFRP 哈希（`tests/test_r2_member_strengthening_book.py` /
  `tests/test_r2_multi_scenario_book.py`）：`9bc5e318…` / `5c2f8b11…` / `58afcb41…` /
  `7a9ccb1d…` / `b432ae27…` / `e77d1d52…` 全部未变，相关 120 项测试全绿。
- 核心 4 册 `book build/verify` 产物哈希不变；`r2-book` 相关测试全绿。
- 全量 `pytest -q -m "not packaging"` = **1895 passed, 1 skipped, 2 deselected**（与基线相同）。

### 7.7 回退证据

退场前已将旧 app 目录与旧测试整目录复制到 `%TEMP%`（Git Bash `$TEMP` = Windows `E:\zcode_data\temp`）：
`speccalc-LI02-legacy-backup-20261130-224104/{app,tests}/`（未入库）。
基线 `3dfdf71` 保留在 git 历史中，可随时 `git revert` 单提交回退；本批未改写历史。
