# speccalc R2 · 六模块边界（核心 4 / 扩展 2）

> R2.0 设计交付 + R2.1/R2.2a 实现状态。本页锁定「哪六个模块进主体、各自算什么、
> 为什么不能拼成一本册」。
> R2.1a 已实现 `case init` + `book build`（**仅** `formwork-scaffold` M-1 + calc）；
> R2.1b 已实现 `book verify`（独立重算 + 四门 + 最终发布，仍**仅** M-1）；
> R2.2a 只追加 `member-strengthening` 的 CFRP `CF-001-P` 单场景 4 行切片；
> R2.3e 落定扩展 2 册边界（§3.1–§3.3）：两册**均不启用**，逐册写明缺什么；
> 其余模块/模式尚未接入主链路；本页与
> `docs/r2-calculation-book-contract.md` §2.3 的单专业约束互为引用。
> 旧 app 退场清单见 `docs/r2-legacy-app-retirement.md`。

## 0. 结论

| 分类 | 数量 | 模块 | 册型 |
|---|---:|---|---|
| **主体核心** | 4 | `formwork-scaffold`、`member-strengthening`、`pavement-mqi`、`steel-member` | 公式计算册（`numeric` + `check`） |
| **可选扩展** | 2 | `excavation-monitor`、`hazard-scheme-check` | 判读册 / 合规册（仅 `check` + `narrative`） |
| 归档删除 | 0 | — | 六个都有明确边界，不为凑删除数而删 |

**一本册子 = 一个算例 = 一个专业 = 一个模块。** 道路状况评定、混凝土构件加固、
钢结构验算、脚手架验算不拼同一本册：拼接会让「一行 = 一个计算项 = 一条条款」
失去唯一专业口径，控制工况也无法汇总（不同专业的「工况」根本不可比）。

## 1. 边界矩阵

| 模块 | 计算对象 | 数值行来源 | 条款域 | 与相邻模块的分界 |
|---|---|---|---|---|
| `formwork-scaffold` | 脚手架 / 模板支架架体 | M-1~M-6 六个验算（立杆稳定、水平杆、连墙件、地基、立柱稳定） | JGJ 130-2011、JGJ 162-2008、部令 37 号、建办质〔2018〕31 号 | 只算**架体体系**；不碰混凝土构件承载力（→ member-strengthening）、不碰钢构件截面验算（→ steel-member） |
| `member-strengthening` | 既有混凝土构件加固 | CFRP 受弯、粘钢受弯、增大截面、植筋锚固（`cfrp.flexure` / `plate.flexure` / `enlarge.flexure` / `anchor.depth` …） | GB 50367（加固）、GB 55021 检查单、方案规则 | 只算**加固后构件**；原构件承载力不是它的输出；架体稳定（→ formwork）、钢结构构件（→ steel-member） |
| `pavement-mqi` | 公路路段 / 路线技术状况 | PCI、路况等级、养护对策、路线 MQI（`pci.<seg>` / `grade.<x>` / `action.<x>` / `mqi.<route>`） | JTG 5210-2018 | 评定对象是**路网资产**，不是构件；不产「构件验算」行，也不接受构件参数卡 |
| `steel-member` | 钢构件连接与稳定 | 对接/角焊缝、普通/高强螺栓、轴压稳定、长细比（如 `fillet.side`） | GB 50017-2017 | 只算**钢构件**；不接管脚手架整体稳定（→ formwork），不接管加固构造（→ member） |
| `excavation-monitor` | 基坑监测序列 | **无数值公式行**：双控报警、预警比例、频率时效 | GB 50497-2019 报警值条文 | 判读**监测数据**，不做支护结构设计验算；不得冒充 `numeric` |
| `hazard-scheme-check` | 专项施工方案参数卡 | **无公式行**：29 条规则（深基坑 19 + 高支模 10）合规判定 | 部令 37 号、建办质〔2018〕31 号、（深基坑/高支模）方案条款 | 只判**方案文本是否合规**；架体验算另有 `formwork-scaffold` 的 `review` 模式，二者不互相替代 |

## 2. 核心四册

### 2.1 `formwork-scaffold`

- **算**：立杆稳定 `N/(φA) ≤ f`、水平杆抗弯/挠度/抗滑、连墙件强度/稳定/抗滑、
  立杆地基承载力、模板支架立柱稳定与地基。
- **不做什么**：不做混凝土构件正截面/斜截面验算；不做钢结构焊缝螺栓；
  不做支护结构内力；不生成专项方案正文。
- **为什么不能并进别的册**：它的输入是**架体几何 + 施工荷载**（步距、纵距、横距、连墙件布置），
  与构件截面验算的输入模型（内力 + 截面 + 材料）不同；合并会强制引入不属于本专业的必填参数。
- **R2.0 锚定算例**：M-1（`docs/r2-case-gate.md`）。

### 2.2 `member-strengthening`

- **算**：CFRP / 粘钢 / 增大截面的受弯承载力提高，植筋锚固深度与胶粘剂指标；
  `scheme.*` 是方案规则核查，`checklist.*`（GB 55021）是检查单。
- **不做什么**：不重新设计原构件；不做施工阶段验算；不做造价/工序。
- **分界要点**：`scheme.*` 行是规则判定；`cfrp.flexure` 等是数值判定行。
  R2.2a 把 CFRP 三条数值判定以 `check`（带 result/limit/comparator/ratio）入册，
  `numeric=0` 是**诚实结果**，不得为了凑 `numeric` 改写行或虚构行。
- **R2.2a 接入范围**：本阶段只接 `cfrp_beam_flexure` 的 `CF-001-P` 单场景
  （4 行 = 3 `check` + 1 `narrative`）；**不接** `steel_plate` /
  `section_enlarge` / `post_rebar`，也不接 `scheme` / `checklist` 入册。
  一本册只含 `member-strengthening` 一个 discipline；CF 行不得塞进 M-1 书。

### 2.3 `pavement-mqi`

- **算**：PCI 计算、路况等级映射、养护对策选择、路线 MQI 加权。
- **不做什么**：不做路面结构设计（厚度/弯沉验算），不做交通量预测。
- **分界要点**：评定单元是「路段/路线」，输入是检测数据表而非构件参数卡；
  与三个构件类模块**没有共享算例的可能**——把路段塞进构件册是口径错误，不是数据缺失。

### 2.4 `steel-member`

- **算**：角焊缝/对接焊缝强度、普通与高强螺栓承载力、轴压稳定与长细比。
- **不做什么**：不做节点板建模、不做整体结构分析、不做疲劳验算（未纳入条款域）。
- **分界要点**：与 `formwork-scaffold` 共享「稳定系数」概念，但条款域不同
  （GB 50017 vs JGJ 130），**版本集合不可互换**；`member-strengthening` 的粘钢也是「钢板」，
  但那是加固构造验算，不产生焊缝/螺栓行。

## 3. 扩展两册（可关、不阻塞主链路）

两册都是「判读/合规」，**不产 `numeric` 行**：

| 模块 | 允许的行 `kind` | 禁止 | 册型命名 |
|---|---|---|---|
| `excavation-monitor` | `check`（累计值/速率/预警比例是否越限）、`narrative`（频率时效说明） | `numeric`、`intermediates`、公式 IR | 监测判读册 |
| `hazard-scheme-check` | `check`（29 条规则命中）、`narrative`（缺失项说明） | `numeric`、把规则命中率写成「得分」 | 方案合规册 |

三条硬约束：

1. **不得与核心册合并**：`formwork-scaffold` 的 `review` 模式已经能做构造限值核查，
   但那是「验算书 vs 方案」的两张皮一致性；`hazard-scheme-check` 是「方案参数 × 危大规则」。
   两者条款域与判定对象不同，合并会让一条 `rejected` 说不清是谁判的。
2. **不得作为核心册的门**：扩展册 `refused` 不改变核心册 `status`；
   R2.1 主链路（`book build/verify`）必须能在只有核心 4 个模块装好的环境里跑通。
3. **不得包装成公式计算**：监测报警不是「验算合格」，方案合规不是「结构安全」。
   两册的 `not_checks` 同样含 `structural_safety`。

### 3.1 册型硬边界（`kind` 级，不是措辞级）

两册进册后**只允许**这两类行，且 `not_checks` 固定含 `structural_safety`：

| 允许 | `check`：带 `result` / `limit` / `comparator` / `ratio` 的判定行 |
| 允许 | `narrative`：说明性文字行（频率时效、缺失项），不参与聚合判定 |
| **禁止** | `numeric`：没有「算一个值再比限值」的语义，不得凑数 |
| **禁止** | `intermediates`：不产中间量树，verify 无中间量可逐项重算 |
| **禁止** | 公式 IR（`book_line.formula_ir`）：不产 IR，`book verify` 的独立 IR 求值器对这两册**无输入** |
| **禁止** | 与核心 4 册合并成一本（`discipline` 单值约束，见 §4.1） |
| **禁止** | 作为核心册的门：扩展册 `refused` / `rejected` 不得改变核心册 `status` |

配套事实（实测，非推断）：

- `book.py::build_book` 对 `excavation-monitor` / `hazard-scheme-check` 直接
  `raise ContractError("本切片只支持 formwork-scaffold/member-strengthening")`；
- `case init --module excavation-monitor` 实测返回 rc 2
  「本切片只支持 module=formwork-scaffold/member-strengthening」；
- 两器官的 `evidence` 只有 `formula`（人类可读字符串）与判定字段，
  **没有** `book_line` / `formula_ir` / `intermediates` —— 因此即使强行进册，
  `book verify` 也没有可独立重算的对象。

### 3.2 启用条件（三条同时满足才可接入主链路）

只有当以下三条**同时**成立，才允许把某一册接进 `book build/verify`：

1. **有真实演示需求**：存在一个真实项目场景（非合成夹具）确实需要该册出件，
   且该场景的输入是**已核对来源**（控制值/参数卡带 `status=verified` 与 `evidence`）；
2. **规则/条款已逐条核对**：该册引用的每条 `code + clause + version` 都已取得
   官方条文原文并核对条号，`threshold_status` / `status` 不再是「待核对」；
3. **不污染核心链路**：接入后核心 4 册的 `book build/verify` 产物哈希不变，
   全量测试数不下降，扩展册失败不影响核心册 `status`。

**未核对规范不得包装成可出件。** 缺任一条即维持「不注册进主链路」，
并在下文逐册写明缺什么——不得写成「已验证 / 可用」。

### 3.3 本批结论：两册均不启用（R2.3e）

R2.3e 只落边界与清单，**不注册任何一册进主链路**。逐册理由如下。

#### `excavation-monitor` — 不启用

| 缺什么 | 具体事实（可核对） |
|---|---|
| 缺真实场景 | 仓内唯一样例 `samples/excavation-monitor/zhdq.json` 是**合成夹具**：`project=SYN-ZHDQ`、196 个测点 × 20 轮、控制值 `evidence` 全部标 `FIXTURE-GRADE:…（测试夹具档位：非设计文件值、非规范条文值）`。`data/` 下无任何真实监测数据（`find data -iname "*监测*"` 为空）。 |
| 缺已核对条款 | `src/speccalc/data/excavation-monitor.json` 的 `clause_no_discipline` 明写：`clause` 取的是旧仓 `register.json` 的**登记键**（`alarm-values` / `monitoring-frequency` / `MOHURD-37`），**不是条号**；旧仓 5 条登记项 `clause_no` 全为 `null`。GB 50497-2019 未取得官方可直连条文原文页，条号未逐字核对。 |
| 因此 | 只能 `check`（判读已核对的输入），不能出「验算合格」；没有真实控制值来源时，任何出件都是把夹具当结论。 |

#### `hazard-scheme-check` — 不启用

| 缺什么 | 具体事实（可核对） |
|---|---|
| 缺真实场景 | 仓内样例 `gen-0001-deep-pit.json` / `formwork-high.json` 均为**合成/手写**（前者原文自述「合成样例项目 G0001（虚构，仅用于测试）」，后者文档标注「手写合成」）。无真实专项施工方案 + 真实参数卡配对。 |
| 缺已核对条款 | `src/speccalc/data/hazard-scheme-check.json` 的 `clause_inventory.pending_review = 29`（29/29 条规则 `status=待核对`）；23 条标准依据的 label 原样保留「（条号待核对）」字样，6 条为 `basis_kind=sanity`（工程合理性校核，非规范条款）。 |
| 因此 | 规则命中 ≠ 结构安全，也 ≠ 条款已核对；在 29 条全部转为已核对之前，该册出件只能标 `needs_confirm`，不能作为可交付合规结论。 |

**共性结论**：两册的器官实现（`check` 判定层）已完成且测试覆盖，
但「真实场景 + 已核对条款」两项均缺 —— 缺的是**出件前提**，不是代码。
R2.3e 因此只锁边界，不启用；启用需另开批次并按 §3.2 三条逐项举证。

## 4. 六条硬规则（写进 schema / verify，不只写在文档）

1. `case.discipline == case.module.slug`，且一本册只含一个 `discipline`（case schema 枚举 + verify 覆盖门）。
2. 册内所有 `basis.code + version` 必须落在 `case.standard_versions` 集合内；
   **不跨版本自动换算**，不用最新版覆盖历史项目。
3. `line_key` 在册内唯一；同一 `item_id` 命中不同条款是允许的（不同 `line_key`），
   同一 `line_key` 出现两次即契约违约。
4. 模块版本钉死（`case.module.version`）；器官升级必须显式改 case，不得静默换算法。
5. 器官不排版：章节、序号、控制工况、版本台账全在产品层；器官只给公式/查表/条款。
6. 扩展册的行不得被核心册 `line` 节点引用（`depends_on` 跨册解析失败 = 契约违约）。

## 5. 若边界再次重合

沿用总计划 §C.2 的处置顺序：

1. 先证明「输入对象 / 输出物 / 判定条款」三项中至少两项不同；
2. 证明不了就**停止该模块进主体**（宁可少一个模块，不做换皮的第二个）；
3. 不以 `product` 字段、不以「同一个账本」、不以「同一套退出码」充当差异；
4. 任何合并/退场都要单独范围审计，R2.0 不删器官、不改历史台账。