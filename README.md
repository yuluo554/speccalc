# 施工图 × 施工方案 协同智能校核系统

> 面向土建施工场景的**规范计算书引擎**：输入构件参数卡，按规范条款逐条验算，
> 输出每条都挂 `code + clause + version` 的可复算计算册（`ok` / `rejected` 都有依据）。
> 旧产品的 PDF/DXF/DOCX 解析、RAG 检索、DOCX 报告与 Web 服务为**历史基准**，见文末；R2.3f 已随旧 app 退场。

[![CI](https://github.com/yuluo554/speccalc/actions/workflows/ci.yml/badge.svg)](https://github.com/yuluo554/speccalc/actions/workflows/ci.yml) [![python](https://img.shields.io/badge/python-3.10%2B-blue)]() [![license](https://img.shields.io/badge/license-MIT-green)]() [![Built with ZCode](https://img.shields.io/badge/Built%20with-ZCode-7c3aed)](https://github.com/yuluo554/speccalc#开发方式)

---

## speccalc（Stage 1 内核；旧入口 construction-check 已于 2026-11-25 退役）

本仓正在收敛成 **speccalc**：规范计算书引擎 —— 输入构件参数，按规范条款算一遍，
输出**每条都挂着 `code + clause + version`** 的计算书；`ok` 与 `rejected` 都必须有依据，
凭空算出的「合格」和不合格一样不可复核。

内核骨架已就位（`src/speccalc/`）。**旧包 `app`（`code/backend/app`）与旧入口 `python -m app.cli` 已于 R2.3f（遗留项 2，2026-11-30）退场**：
旧 CLI 6 子命令、Web 服务、DOCX 报告导出、DXF/PDF/DOCX 解析、RAG 检索都不是产品主链路能力；
新内核零引用旧包。退场逐项举证见 [`docs/r2-legacy-app-retirement.md`](docs/r2-legacy-app-retirement.md) §7。

```console
$ speccalc list
excavation-monitor           0.1.0      基坑监测数据判读：双控报警（累计/速率/预警比例）+ 频率时效检核
formwork-scaffold            0.1.0      脚手架与模板支架：JGJ 130/162 验算 + 危大分级 + 构造限值核查 + 两张皮一致性
pavement-mqi                 0.1.0      公路技术状况评定：PCI / 路况等级 / 养护对策 / 路线 MQI（JTG 5210-2018 口径）
steel-member                 0.1.0      钢结构验算：对接/角焊缝、普通/高强螺栓、轴压稳定与长细比（GB 50017-2017）
```

契约（唯一入口 / 计算书 / 退出码）见 [`docs/speccalc.md`](docs/speccalc.md)。
与其余三个产品共用 `SKELETON-SPEC`：账本 = **计算书**（`ok` / `rejected`），
`basis_ref` = 规范条款（`code` + `clause` + `version`），退出码 `0/1/2/3`。

```console
# 真算例：旧仓 SYN-ZHDQ 的 R09/R11/R12 观测 + 夹具档位控制值（退出码 1 = 有未闭环报警）
$ speccalc check excavation-monitor --input samples/excavation-monitor/zhdq.json \
        --basis samples/basis.json
speccalc :: excavation-monitor 0.1.0 :: zhdq.json
[rejected] SYN-TH-03.top_h_disp@R11 — 报警（未闭环）：… :: GB 50497-2019 alarm-values（2019）
[rejected] SYN-TH-18.top_h_disp@R11 — 报警（未闭环）：… :: GB 50497-2019 alarm-values（2019）
合计 587 条，阻断 5 条（ok=582 rejected=5）
```

| 器官（module） | 溯源 | 状态 |
|---|---|---|
| `excavation-monitor` | 迁自 target-map ③ 行 | 已迁入 · 双控报警 + 频率时效 · [`docs`](docs/excavation-monitor.md) |
| `formwork-scaffold` | 迁自 target-map ③ 行 | 已迁入 · JGJ 130/162 验算 + 危大分级 + 构造限值核查 · [`docs`](docs/formwork-scaffold.md) |
| `hazard-scheme-check` | 迁自 target-map ③ 行 | 已迁入 · 危大专项方案 29 条规则（深基坑 19 + 高支模 10）· [`docs`](docs/hazard-scheme-check.md) |
| `member-strengthening` | 迁自 target-map ③ 行 | 已迁入 · CFRP/粘钢/增大截面/植筋验算 + 方案规则 + GB55021 检查单 · [`docs`](docs/member-strengthening.md) |
| `pavement-mqi` | 迁自 target-map ③ 行 | 已迁入 · PCI / 等级 / 对策 / MQI · [`docs`](docs/pavement-mqi.md) |
| `steel-member` | 迁自 target-map ③ 行 | 已迁入 · 焊缝 / 螺栓 / 轴压稳定（真条号）· [`docs`](docs/steel-member.md) |

## R2 主体：可逐行重算的计算书（R2.1：`case init` / `book build` / `book verify` 已实现）

R2 的主体不是「更多器官」，而是**把参数卡和规范编译成可逐行重算的工程计算书**：
公式、单位、代入值、中间量、条款 `code+clause+version`、控制工况、逐行重算差异，
都由同一份册子模型派生。

R2.1 已实现 `case init`、`book build` 与 `book verify`，但**只支持**
`formwork-scaffold` 的 M-1（不组合风立杆稳定）+ `calc` 模式；其余模块/模式明确
返回输入不合法（rc 2），不猜、不半算。

- `book build` 只写 `<out>/.staging/<case_id>.book.json`；全部行 `ok` →
  `book.status=computed`、rc 0；任一 `rejected/blocked` → `book.status=failed`、rc 1。
- `book verify` 用独立求值器（白名单 IR、不 import 器官、`trusted_book_numbers=false`）
  逐行重算，并把 **integrity（字节哈希）与 recompute（数值）分开报告**；条款/单位/
  覆盖/工况四门任一失败不得 `verified`。
- 通过后发布 `<case_id>.book.json`（`status=verified`）+ `<case_id>.verify.json`
  + 人读 `<case_id>.book.md`；失败只留 staging 书 + 失败 verify，正式位置不留
  book/md。发布目录白名单只允许这三种名字（外加 `.staging/` 内的 book 副本）。
- `case_content_hash` 不等即 `stale`（rc 1）；`accepted/final` 不在状态枚举内。

```console
$ speccalc case init --out samples/r2-book/EX-lizhigan-nw-001.case.json
$ speccalc book build \
    --case samples/r2-book/EX-lizhigan-nw-001.case.json \
    --basis samples/formwork-scaffold/basis.json \
    --out .local-book
# 结果：.local-book/.staging/EX-lizhigan-nw-001.book.json（仅暂存）
$ speccalc book verify \
    --case samples/r2-book/EX-lizhigan-nw-001.case.json \
    --out .local-book
# 结果：.local-book/EX-lizhigan-nw-001.book.json（status=verified）
#       .local-book/EX-lizhigan-nw-001.verify.json
#       .local-book/EX-lizhigan-nw-001.book.md
```

`case init` 从 `samples/formwork-scaffold/calc-example.json`（`EX-lizhigan-nw-001`）
生成 SI-mm-kN 算例（m→mm、section `M-1`、scenario `C1`），支持显式
`--case-id` / `--module-version` / `--out`。`book build` 的条文核对状态来自器官
`data/formwork-scaffold.json` 的条款元数据（源仓 `jgj130_clauses.json`，
`status=已核对`；`reviewed_on=2026-10-19` 是源复核日期，`fetched=2026-10-06`
是源采集日期，两字段分开）；`book verify` 的独立求值器只读 case、公式 IR 与模块
data（表/常量/阈值/条款），不调用器官 `evaluate`；`code_text_authenticity` 仍是
not_checks，不宣称规范原文已核对或送审级。

| 目标对象 | 回答什么 | 契约 | Schema |
|---|---|---|---|
| `calculation-case` | 算什么：参数、单位、规范版本集合、章节、工况 | [`docs/r2-calculation-book-contract.md`](docs/r2-calculation-book-contract.md) §2 | [`calculation-case`](docs/schemas/calculation-case.schema.json) |
| `calculation-book` | 算出了什么：逐行公式 IR、代入、中间值、依据、结论 | 同上 §3 | [`calculation-book`](docs/schemas/calculation-book.schema.json) |
| `book-verify` | 能不能被第三个人重算：逐行重算 + 完整性 + 四门 | 同上 §4 | [`book-verify`](docs/schemas/book-verify.schema.json) |

三条设计红线（写进 schema，不只是口号）：

1. **完整性哈希 ≠ 数值正确性**：`integrity.scope` 只能是 `tamper_detection_only`；
   数值只能由 `recompute`（独立求值器，`trusted_book_numbers: false`）证明。
2. **说明行 ≠ 计算行**：行必须声明 `kind`，`narrative` 不得带 `result`，不进数值分母。
3. **没有 accepted/final 状态**：册子状态只有 `computed/verified/failed/refused`，
   失败不落半成品；`case_content_hash` 不等即 `stale`，不许复用上次旧输出。

聚合退出码沿用 `0/1/2/3`（0 完成且无阻断、1 交付不通过、2 输入不合法、3 契约违约，
优先级 3 > 2 > 1 > 0），**不改变既有单器官 `check` 的语义**（实测见契约文档 §5.3）。

配套文档：

- [`docs/r2-case-gate.md`](docs/r2-case-gate.md)：R2.0 算例门——选定
  `samples/formwork-scaffold/calc-example.json`（`EX-lizhigan-nw-001`），实跑 `rc=0`、
  `ratio=0.2813756557812933` 与仓内真值 `0.2814` 逐值对账一致；`steel-member` 样例因
  强度设计值来自合成夹具 `FIXTURE:kb-1` 而排除。
- [`docs/r2-module-boundaries.md`](docs/r2-module-boundaries.md)：核心 4（formwork /
  member-strengthening / pavement-mqi / steel-member）+ 扩展 2（excavation-monitor /
  hazard-scheme-check），一本册只服务一个专业。
- [`samples/r2-contract/calculation-case.example.json`](samples/r2-contract/calculation-case.example.json)：
  **合成契约示例**（`provenance.synthetic=true`），不是真实工程文件。
- [`samples/r2-book/EX-lizhigan-nw-001.case.json`](samples/r2-book/EX-lizhigan-nw-001.case.json)：
  由 R2.1a `case init` 从 `calc-example.json` 生成的样例算例（`synthetic=true`，
  非真实工程文件）；同目录的 `.book.json`（`status=verified`）/ `.verify.json` /
  `.book.md` 是 R2.1b `book verify` 的实际发布产物，由测试对其字节与 schema 自校验。

## 为什么做这个

施工图在 CAD/PDF 世界，施工方案在 Word 世界，"两张皮"导致：

- **关键参数易错**：混凝土强度、支撑高度等在两套文档间不一致；
- **校核靠人工**：技术员逐页翻图对照方案，效率低、易漏项；
- **危大管控薄弱**：方案是否达到"危大工程/超规模（须专家论证）"阈值，全凭经验。

本系统把两侧文档统一解析为结构化参数卡，用 **规则引擎 + RAG 规范库双通道** 自动校核——结论每条可溯源（图纸 bbox 坐标 / 方案章节原文），LLM 只做兜底与摘要，数值结论全部来自确定性规则，杜绝幻觉进报告。

## 核心特性

- 📐 **图纸解析**：矢量 PDF / DXF，平法标注（22G101 梁/柱/板）专用解析器，输出带 bbox 坐标的构件参数卡
- 📄 **方案解析**：章节树 + 表格键值 + LLM 结构化抽取（每值必须回溯原文，防幻觉校验）
- ⚖️ **一致性校验**：别名归一（砼→混凝土）、单位换算（m↔mm）、多值消歧、冲突分级（致命/一般/提示）
- 🚨 **危大合规**：住建部令 37 号 / 建办质〔2018〕31 号附件阈值表驱动，自动判定"危大 → 专项方案"、"超规模 → 专家论证"
- 📚 **规范 RAG**：48 号指南 + 危大清单向量化检索，致命项自动附条文依据
- 📝 **报告导出**：分级问题清单（双侧证据 + 条文依据）+ 签署栏的 DOCX 报告
- 🖥 **Web 界面**：上传即校核，PDF 证据红框高亮定位，报告一键下载

## 架构

```mermaid
flowchart LR
    A[图纸 PDF/DXF] --> B[解析层<br/>PDF/DXF/平法标注]
    C[方案 DOCX] --> D[解析层<br/>章节树/表格/LLM抽取]
    B --> E[工程参数卡<br/>实体-属性-值-证据]
    D --> E2[工程参数卡]
    E --> F[校核引擎<br/>一致性×危大×存在性]
    E2 --> F
    G[(规范知识库<br/>RAG 向量索引)] --> F
    F --> H[分级问题清单<br/>结论+依据+建议]
    H --> I[校核报告 DOCX / Web 面板<br/>PDF bbox 高亮定位]
```

## 快速开始

环境要求：Python **3.10+**（CI 覆盖 3.10 / 3.12 × Ubuntu / Windows），可选大模型 API（阿里云百炼等 OpenAI 兼容接口）。

> **身份（2026-11-30 起，R2.3f）**
> - 仓库名 / 产品名 / 发行包名 / **唯一 CLI**：`speccalc`
> - 旧可执行入口 `construction-check` 于 2026-11-25 退役；旧模块入口 `python -m app.cli` 于 R2.3f 退场。
>   `[project.scripts]` 只剩 `speccalc = "speccalc.cli:main"`，运行依赖为空（产品只用标准库）。
> - 旧包 `code/backend/app`、Web 静态目录与 3 个旧 bench 已从源码树移除；
>   旧 67 项测试逐项迁入 `tests/`，测试分母 1898 不变。
> - 新入口 `speccalc` 提供 `list` / `check` / `case` / `book`，不迁旧子命令

```bash
git clone https://github.com/yuluo554/speccalc.git
cd speccalc
pip install -e ".[dev]"

# 唯一入口：列 6 个器官；再跑一遍 M-1 主链路（case init → book build → book verify）
speccalc list
speccalc case init --out /tmp/case.json
speccalc book build --case /tmp/case.json --out /tmp/book
speccalc book verify --case /tmp/case.json --out /tmp/book

# 运行测试（1898 项 = 产品根 tests/：旧套件 67 项已逐项迁入 + 内核契约 28 + 器官 1610（excavation 322 / formwork 272 / hazard-scheme-check 188 / pavement 412 / steel 279 / member-strengthening 137）+ 入口门 6 + R2.1a 46 + R2.1b 50 + R2.2a 24 + R2.2b 28 + R2.2c 39，零 API 依赖）
pytest -q -m "not packaging"     # 含打包实测的完整跑法见下方「安装形态」
```

**安装形态（v0.1.1 起）**：`wheel` 与 `sdist` 自带 6 个器官的 `data/*.json`，
`pip install <wheel>` 之后在仓库外跑 `speccalc list` 仍为 6，不依赖仓库 `data/`。

```bash
# 打包实测（真构建 + 装进临时 venv + 在仓库外验证）
pytest tests/test_packaging.py -q -m packaging
```

**退出码约定**：`0` = 无阻断、`1` = 有阻断/复核门未过、`2` = 输入不合法、`3` = 契约违约（见 `docs/speccalc.md` §5）。
产品离线运行，不联网、不读时钟、不需要 LLM/RAG 配置。

## 基准与评测（历史基准，随旧 app 退场）

> **历史基准（R2.3f）**：以下脚本与结果属于旧产品的图纸/DOCX 解析、RAG 检索链路，
> 已随 `code/backend/app` 退场，脚本不再可用；数字与 `data/`、`code/knowledge/` 的
> 探针夹具一并归档，仅供追溯，不再作为当前产品的可运行评测命令。

```text
（历史）bench_drawings.py 30 1        # 图纸解析：30 张随机图纸 vs 真值（seed 1）
（历史）bench_consistency.py 15 1     # 配对校核：15 组植入已知差异的图纸+方案
（历史）bench_rag.py                  # 规范检索：离线复算 5 个查询的 top1（零 API）
```

**三个基准曾是真门**：指标未达标时脚本 `exit 1`（不是只打印）。
历史基准数字由 `tests/test_self_reported_numbers.py` 的台账门复核，当前产品不再复跑。

| 评测项 | 历史结果 | 历史复现方式（脚本已退场） |
|--------|------|----------|
| 图纸解析（30 张随机图 / seed 1 / **873 字段**） | **P = R = F1 = 1.00**（0 误报 0 漏报） | `bench_drawings.py 30 1` |
| 方案 LLM 抽取（8 万字真实方案 / 1341 候选行） | 202 条抽取，**5 条幻觉拦截**，0 失败 | 需 API Key，**本轮未复核** |
| 配对一致性校核（15 组植入差异） | **植入差异检出 7/7，危大判定 15/15，误报 0** | `bench_consistency.py 15 1` |
| 危大阈值判定（基坑/模板/脚手架边界用例） | 分级全对 | `pytest -q` |
| 规范检索（5 类问题 × 55 条文块） | top1 全命中，相似度 **0.6514–0.8021** | `bench_rag.py`（离线） |

> 图纸解析的样本量随种子变化（`bench_drawings.py` 是逐张递增种子）：seed 1 为 873 字段、seed 2 为 867——引用该数字时必须写明种子。

## 目录结构

```
├── plan/            设计文档（需求分析/架构/模块设计/数据计划/里程碑）
├── data/            样例数据与知识库（台账见 data/README.md；旧测试夹具归档，归产品数据）
│   ├── 施工图纸/    FloorPlanCAD 抽样 + 程序化自制平法图纸（带真值）
│   ├── CAD样例/     LibreDWG / ezdxf 官方样例
│   ├── 法规标准/    建办质〔2021〕48号编制指南（官方 docx）+ 危大阈值清单 JSON
│   └── 施工方案/    高支模真实方案样例 + 程序化自制方案（可植入已知差异）
├── code/
│   ├── backend/     tools/gen_sample_*.py 样例生成器（无 app 包；其余旧工具已退场）
│   ├── rules/       校核规则库元数据（RAG 资产归档，归产品数据）
│   └── knowledge/   规范条文向量索引 + 检索探针夹具（RAG 资产归档，归产品数据）
├── src/speccalc/    产品主链路：core / modules / data（6 器官）
├── tests/           1898 项单元/集成测试（旧套件 67 已迁入 + 内核契约 28 + 器官 1610 + 入口门 6 + R2.1a 46 + R2.1b 50 + R2.2a 24 + R2.2b 28 + R2.2c 39）
├── .github/workflows/ci.yml  CI：3.10/3.12 × Ubuntu/Windows + package job
├── pyproject.toml   版本与安装元数据（version 0.1.1，单根 src 布局）
└── MANIFEST.in      源码包（sdist）自足性清单
```

## 数据说明

- 自制数据由 `code/backend/tools/gen_sample_*.py` 程序化生成，参数随机可复现，**带真值 JSON**，可低成本扩充到任意规模；
- 开源数据：FloorPlanCAD（Apache-2.0）、LibreDWG / ezdxf 官方样例；
- 法规文件来自中国政府网公开发布（建办质〔2021〕48号），阈值清单为机器可读整理版，使用前请与官方文本核对；
- 高支模方案样例来自公开仓库 CallStorm/SmartReview，含真实项目信息，二次使用请注意脱敏。

## 已知限制

- 扫描版（图片型）图纸需 OCR 通路（预留接口，未在本原型实现）；
- DWG 需先用 ODA File Converter 转 DXF（转换未集成自动化）；
- 规范库当前仅覆盖危大管理文件族，JGJ 130 等技术规范条文待扩充；
- 危大判定按参数阈值，不替代专家论证等法定程序。

## 开发方式

本项目由 **[yuluo554](https://github.com/yuluo554)** 与 **ZCode（AI 编程智能体）** 协作完成：需求解读、架构设计、评测把关与发布由人主导；解析器编码、基准构建、文档生成等由 ZCode 按本文档的方法论执行（提交记录含 `Co-authored-by: ZCode` 署名）。

## License

[MIT](LICENSE)
