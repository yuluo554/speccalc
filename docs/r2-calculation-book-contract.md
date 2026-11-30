# speccalc R2 · 计算书契约（R2.0 目标契约 + R2.1 实现状态）

> 状态：**R2.0 设计交付 + R2.1 实现 + R2.2a/R2.2b 第二模块切片**。本页 §0–§9 定义
> `calculation-case` / `calculation-book` / `book-verify`
> 三类核心对象、稳定 ID、单位与精度、公式 IR、依赖、规范版本集合、控制工况、逐行重算
> 与失败传播。R2.1a 已实现 `speccalc case init` / `book build`（仅 M-1），
> R2.1b 已实现 `speccalc book verify`（独立重算 + 四门 + 最终发布），
> R2.2a 追加 `member-strengthening` 的 CFRP `CF-001-P` 单场景 4 行切片，
> R2.2b 追加双工况 `CF-001-P-2S`（工况 overrides）与只读 `book impact`，见上方
> 「实现状态」；`book export`/DOCX 仍未实现。
>
> 现有 `speccalc list` / `speccalc check` 的语义**不因本页改变**（见 §5.3 实测）。

## 实现状态（R2.1 + R2.2a + R2.2b + R2.2c 复核手册/工具，2026-11-30）

本页 §0–§9 是**目标契约**；R2.1a/R2.1b/R2.2a/R2.2b 的实现只覆盖下列最小垂直切片，
R2.2c 只追加**复核侧**的手册与只读工具（不改产品行为），均不新增承诺：

| 能力 | 状态 | 边界 |
|---|---|---|
| `case init` | **已实现（M-1 + CFRP）** | M-1：从参数卡生成 SI-mm-kN case（m→mm、section `M-1`、scenario `C1`）；R2.2a 追加 `member-strengthening` / `cfrp_beam_flexure` / `CF-001-P`（`CF-1` + `CF-2`、`C1`，样本本身已是 SI-mm-kN）；R2.2b 支持 `calc.scenarios`（按工况生成 `C<n>-CF1`/`C<n>-CF2` 章节与 `overrides`；缺省仍是单工况 `C1`）；其余模块/模式 rc 2 |
| `book build` | **已实现（M-1 + CFRP 单/双工况）** | `formwork-scaffold` M-1 与 `member-strengthening` CFRP；读 case + basis（缺省=器官 data 条款表，MS 已提供 `default_basis()`）；逐工况套 `overrides`、逐工况章节与同工况 `line` 引用；只写 `<out>/.staging/<case_id>.book.json` |
| `book verify` | **已实现（R2.1b，多行/多工况泛化）** | 独立白名单 IR 求值器 + integrity + recompute + 四门；支持多行/多章节/多工况，按行 `governing.scenario_id` 套该工况 `overrides` 后重算；跨工况 `line` 引用为 `contract_violation`；通过后发布最终 book（status=verified）/verify/book.md；失败只写失败 verify |
| `book impact` | **已实现（R2.2b，只读）** | `book impact --case --book --param`：按 IR result/limit 子树 + 上游 result 传递闭包报受影响行；override 工况跳过；不写文件、不做局部更新 |
| `book export` | **未实现**（Markdown 由 verify 直接发布） | 本切片不出 DOCX；`<case_id>.book.md` 是 R2.1b 人读渲染，不参与哈希 |
| 非作者复核 | **手册 + 只读工具（R2.2c）** | `docs/r2-book-review-manual.md` + `tools/review_book.py`（36 项对账，rc 0/1/2，不写文件、不调用 build/verify/器官求值）+ `docs/r2-cfrp-expected-values.json`（期望值来自源仓手工计算书与公式链）。**工具与手册本身不构成复核结论**，须由非作者实际执行并签署 |

R2.2a 的 CFRP 切片**只覆盖** `cfrp_beam_flexure` 的 `CF-001-P` 单场景（4 行 =
3 条 `check` + 1 条 `narrative`），`summary.numeric=0` 是**诚实结果**：本切片没有
`numeric` 行，不把 `check` 改写成 `numeric` 充数，也不虚构额外数值行。
`steel_plate` / `section_enlarge` / `post_rebar` 仍未接入计算册。

实现要点（与契约的对应关系，不新增承诺）：

1. 公式 readable + IR 在**器官内**构造（`formwork-scaffold` M-1 与
   `member-strengthening` CFRP 的 `CalculationRecord.evidence.book_line`）；
   产品层只搬移，不做器官公式/数值计算。别名分工：**case 参数别名在
   `core/book.py` 产品层**（`b`→`b_width` 等稳定的 case 参数 ID），**item_id
   别名在器官**（`cfrp.flexure`→`cfrp_flexure`），见
   `docs/r2-member-strengthening-book.md`。
2. `case init` 的 case 内容哈希、`book build` 的 `book_hash` / `line_hashes`
   使用 §2.7 / §3.3 的 canonical JSON；同输入双跑字节一致。
3. M-1 的 `basis.review_status` 只能来自器官 `data/formwork-scaffold.json`
   条款元数据（固化自源仓 `jgj130_clauses.json` 的 `status=已核对`）；
   `reviewed_on=2026-10-19`（源复核日期）与 `fetched=2026-10-06`（源采集日期）
   两个字段并存、语义分开；代码里不写「已核对」常量。
4. 未核对依据 → `book build` rc 1 且**不产半本**；缺 basis 条款 → rc 3；
   非法 case / 不支持模块模式 → rc 2；`rejected` / `blocked` → rc 1，但仍写
   **暂存**整册且 `book.status=failed`；只有全部行 `ok` 才是 `computed`。
5. `code_text_authenticity` 仍是 not_checks：`basis.text` 是公式摘要，不是规范
   逐字原文；本切片不宣称「原文已核对」或「送审级」。
6. R2.0 §8 所列缺口（公式条款无 `status`）已在器官 data 的 6 个 M-1 条款
   （`m1.stability` / `m1.axial` / `m1.slenderness` / `m1.phi` / `m1.steel` /
   `m1.section`）补 `review_status` / `review_ref` / `reviewed_on` / `review_source`；
   R2.2a 又为 `member-strengthening` 的 6 个实际入册条款（`cfrp.10.2.1` /
   `10.2.2` / `10.2.3` / `10.2.4` / `10.2.8` / `10.2.10`）补同组字段，来源为
   源仓 `gb50367-2013.json` 的 `checked_date=2026-10-05` / `status=已核对` 记录。
   其余模块的公式条款仍未补（含 `JGJ145-2013-6.3` 待核对，保持不可进入计算路径），
   仍是后续阶段的硬前置。
   同时，`book_verify` 新增两个由 data 解析的 MS 常量（`eps_cu`、
   `capacity_increase_max`），并对既有白名单 `pow` 增加 `x^0.5`（sqrt）分支；
   未新增 IR 节点、未放宽四门/容差。
7. **R2.1b 独立求值器**（`src/speccalc/core/book_verify.py`）只读 case 参数、
   行内 `formula.ir` / `intermediates[].expr` / `inputs` 元数据，以及模块 data 的
   `tables` / `constants` / `thresholds` / `clauses`。它 **不 import 任何器官、
   不调用 `evaluate`、不把 book 的 `result` / `intermediates[].value` / `ratio`
   当输入或计算基准**；book 数值只在重算后逐项比较。`const` 节点由 data 解析
   （k/A/i/γG/γQ/f 与 `source_ref` 绑定），IR 中的 const 值与 data 不符即
   recompute mismatch；`table` 节点按 `table_id` 后缀绑定 data 表，支持
   `exact/ceil/floor/linear`，`convert` 校验同维度与单位表系数。
8. **两个独立对象**：`integrity` 只重算 `line_hash` / `book_hash`（`scope=
   tamper_detection_only`）；`recompute` 逐行重算 result/ratio/verdict/limit/
   inputs/intermediates，容差 `abs=rel=1e-9`。`recompute.rows[]` 的
   `within_tolerance` 覆盖整行（结果 + 中间量 + 输入 + 限值 + 比值 + 结论）；
   `reasons[].message` 用 `first_divergence=<字段>: book=…, recomputed=…`
   指出首个差异。任一 `status=match` 都不代表另一个通过。
9. **四门**：`clauses`（data 条款存在、版本在 `case.standard_versions`、
   data 与 book 两侧 `review_status=verified` 且 `review_ref` 非空、
   `clause_refs` 可解析）、`units`（量纲代数、convert 同维度/系数、输入单位与
   case 一致、result/limit/intermediate 单位与重算一致）、`coverage`（声明章节
   产出、无孤儿行/重复归章、不产出未声明章节）、`scenarios`（active 工况被计算、
   控制行与最大越限比由重算值选出、governing 标记一致）。任一失败不得
   `status=verified`。
10. **发布**：`book verify` 通过后才写最终 `<case_id>.book.json`
    （`status=verified`）+ `<case_id>.verify.json` + `<case_id>.book.md`。
    `book_ref.book_hash` 指向最终发布书的 `book_hash`（hash 覆盖 lines/sections/
    summary/scenarios，不含 status，故与 staging 书一致）；`status_at_verify`
    记录发布前状态（通常为 `computed`）。实现采用「读 staging → 原子写最终」而
    非移动 staging，使同输入重跑仍以 computed staging 为输入、JSON/MD 字节一致。
    失败时删除同算例既有最终 book/md（避免旧输出被误当新结论），只写 failed
    verify；所有写入均临时文件 + `os.replace`。
11. **目录白名单**：发布目录只允许 `<case_id>.book.json` /
    `<case_id>.verify.json` / `<case_id>.book.md`，外加 `.staging/` 内的
    `<case_id>.book.json` 副本；case 是输入工件，不属于发布目录。
12. **Markdown**：由最终 book + verify 同源确定性渲染，至少含算例/模块/版本、
    章节、每行输入/公式/代入/中间量/结果/限值/比较符/依据+复核状态/结论、
    控制工况、汇总、warnings、verify 结论与 not_checks；无运行时间戳、无绝对路径。
13. **多工况（R2.2b）**：case 有 `scenarios` 时按给定顺序逐工况生成章节
    `<scenario_id>-CF1`（check）与 `<scenario_id>-CF2`（narrative）；
    `overrides` 只覆盖已声明参数、数量参数必须为有限 number（selector 才允许
    字符串），未知键/非数值/非有限值 → rc 2，器官参数范围越界 → build rc 2。
    `case.params` 保留基础值；build/verify 均按行所属工况套同一 override 求值。
    每工况的 capacity 行 `line` 节点只引用同工况 flexure 行；跨工况引用为
    `contract_violation`（rc 3）。控制行与控制工况由**产品层**按各工况最大
    越限比选出（并列按 `line_key`/`scenario_id` 排序），`book.scenarios` 只列
    `active=true` 的工况；`verify.scenarios` 用重算值复核控制行/max_ratio/verdict
    与唯一 `governing` 标记。无 `scenarios` 的旧卡仍是单工况 `C1` + `CF-1`/`CF-2`，
    R2.2a 的 `CF-001-P` 产物逐字节不变。
14. **只读 `book impact`（R2.2b）**：`--case --book --param`，按行 `formula.ir` 与
    `intermediates[].expr` 的实际求值子树统计（check 的 `lhs`=result、`rhs`=limit；
    `line` 节点只传导上游 result 子树，支持传递闭包）；override 命中的工况整体
    跳过并记 `skipped_overrides`；narrative 只列 `narrative_only`。不按
    `depends_on`/`inputs` 全表，不写文件、不构成局部更新许可。
15. **既有切片不回归**：M-1 的 case/book/verify/md 与 R2.2a 的 `CF-001-P` 四文件
    哈希、`book_hash`、`case_content_hash`、`verify_id` 均不变；R2.2a 的 24 项测试
    原样保留。
16. **R2.2c 复核侧（不新增产品承诺）**：`docs/r2-book-review-manual.md` 给出非作者
    可执行的复现命令、独立数值工作表（手工计算书真值 + 公式链）、条款/口径/篡改
    抽查步骤与签字表；`tools/review_book.py` 独立重实现 canonical JSON 与
    `case_content_hash`/`book_hash`/`line_hash`，与
    `docs/r2-cfrp-expected-values.json` 逐项对账（36 项，容差 abs=rel=1e-9），
    只读自证且**不 import 产品包、不调用 `book build`/`book verify`/器官求值**；
    `docs/r2-cfrp-expected-values.json` 的数值来自源仓手工计算书
    （`flexure_workings.md` §一 CF-001 与 `flexure_cases.json` 的
    244.02/179.42/0.4057/tol=0.005）与式(10.2.3-1~4)/(10.2.2)/(10.2.10) 公式链，
    不是从已发布书反抄。复核是否通过仍由**非作者**实际执行并签署，工具退出码
    不代表复核结论。

> 本状态段说明「做到哪」，不替代独立审计。R2.1b 只覆盖 M-1 单册；`book build`
> 的产出仍只能是「可复核计算书原型」，只有 `book verify` 通过并发布
> `status=verified` 后才称「已独立重算」。结构安全、规范原文真伪与工程判断
> 始终在 `not_checks` 内。

## 0. 一页结论

三个对象各回答一个问题，且**只回答一个**：

| 对象 | 回答的问题 | 谁写 | 谁读 |
|---|---|---|---|
| `calculation-case` | 「算什么」：工程参数、单位、规范版本集合、章节与工况 | 编制人（或 `case init`） | `book build`、复核人 |
| `calculation-book` | 「算出了什么」：逐行公式、代入、中间值、依据、结论 | `book build` | 复核人、`book verify`、导出层 |
| `book-verify` | 「这本册子能不能被第三个人重算出来」 | `book verify`（独立求值器） | 校审人、交付门 |

两条不可合并的界线，写进 schema 而不只是写在本页：

1. **完整性哈希 ≠ 数值正确性。** `book.integrity.scope` 只能是
   `"tamper_detection_only"`；哈希一致只证明「字节没被改过」，**不证明算得对**。
   数值正确性只能由 `book-verify.recompute` 用独立求值路径重算出来。
2. **说明行 ≠ 计算行。** 每行必须声明 `kind`（`numeric` / `check` / `narrative`），
   `narrative` 行**不得**带 `result`，也不进「数值行覆盖率」分母；否则页数和行数
   就成了校审质量，正是 R2 要否掉的口径。

## 1. 对象关系与责任边界

```text
calculation-case.json ──► book build ──► calculation-book.json ──► book export（JSON/Markdown）
        │                                   │
        │ case_content_hash                 │ book_hash（整册）+ line_hash（逐行）
        ▼                                   ▼
                 book verify（独立公式求值器，不读 book 的数值作为输入）
                                   │
                                   ▼
                        book.verify.json（逐行差 + 完整性 + 条款/单位/覆盖/工况门）
```

- **一个 case = 一个专业 = 一个模块。** 跨专业拼册在 schema 层即拒（§2.3）。
- 器官（module）只提供「专业公式 / 查表 / 适用边界 / 条款映射」；
  单位换算、精度、IR、依赖图、章节、工况汇总、重算调度**全部在产品层**。
  R2.0 只落契约，不改 `src/`。
- 器官输出（`CalculationRecord`）是**行素材**，不是 `calculation-book` 本身：
  R2.1 由 `book build` 把记录升格为行（补 `section` / `depends_on` / `scenario` / IR）。

## 2. `calculation-case`（输入算例）

Schema：`docs/schemas/calculation-case.schema.json`（`speccalc.r2.case/1`）。

### 2.1 字段

| 字段 | 必填 | 类型 | 约束与语义 |
|---|---|---|---|
| `schema_version` | 是 | string | 常量 `speccalc.r2.case/1` |
| `case_id` | 是 | string | `^[A-Za-z0-9][A-Za-z0-9._-]{2,63}$` + 拒绝 Windows 保留设备名（`CON/PRN/AUX/NUL/COM1-9/LPT1-9`，含大小写与 `CON.txt` 形态）；**稳定 ID**，发布后不得改写（改名 = 新算例）；同时是落盘文件名基名（§6.1） |
| `title` | 否 | string | 1–200 字符，人读标题 |
| `provenance` | 否 | object | `synthetic`(bool, 必填) / `notice`(string, 必填) / `derived_from` / `source_refs[]` |
| `discipline` | 是 | enum | 六个模块之一（§2.3） |
| `module` | 是 | object | `slug`(enum，必须等于 `discipline`) + `version`(semver，**钉死器官版本**) |
| `standard_versions` | 是 | array≥1 | `{code, version, edition_date?, source_ref?}`；**本算例允许引用的全部规范版本集合** |
| `units` | 是 | object | `system="SI-mm-kN"`、`dimension_units`（§2.2）、`compare_epsilon`(0<ε≤1e-3) |
| `precision` | 是 | object | `rounding="half_up"`、`dimension_decimals`、`display_only=true`（§2.4） |
| `params` | 是 | array≥1 | 参数项（§2.5），`id` 全册唯一 |
| `sections` | 是 | array≥1 | `{section_id, title, kind}`；`section_id` `^[A-Z][A-Z0-9-]{0,15}$` |
| `scenarios` | 是 | array≥1 | `{scenario_id, label, active, overrides?}`；**控制工况候选集**（§2.6） |

`synthetic=true` 的算例**只能**用于契约示例；不得作为真实工程交付，也不得据此签「送审」。

### 2.2 单位口径

固定 `SI-mm-kN`：长度 `mm`、面积 `mm2`、力 `kN`、应力 `N/mm2`、弯矩 `kN.m`、
线荷载 `kN/m`、面荷载 `kN/m2`、比例 `-`、计数 `count`。
**case 内一切量按该表存储**（原始卡里的 `m` 必须先换算成 `mm` 再入 case，
换算系数与来源写进 `params[].source.ref`）。理由：口径不统一时，「中间量」到底是
mm 还是 m 只能靠猜，逐行重算就退化成重新解释口径。

### 2.3 单专业约束

`discipline` 与 `module.slug` 取值相同，且二者都只能是下列六个：

`formwork-scaffold` / `member-strengthening` / `pavement-mqi` / `steel-member`（核心 4），
`excavation-monitor` / `hazard-scheme-check`（扩展 2）。

一本册子只服务一个专业：道路、加固、钢结构、脚手架**不拼同一本册**（边界见
`docs/r2-module-boundaries.md`）。拼接会直接摧毁「一行 = 一个专业计算项 = 一条条款」。

### 2.4 精度策略

- 计算一律 float64，**精度策略只作用于显示与文本**（`display_only=true`）；
  唯一例外是规范明文的离散查表档位（如 φ 的 `ceil(λ)`），那是规则不是舍入。
- `dimension_decimals` 给出各维度展示小数位；越界由 schema 拦（0–8 整数）。
- `compare_epsilon` 用于「等号」与「查表档位匹配」，默认 1e-9，不得超过 1e-3
  —— 过大的 ε 会把「越限 0.1%」抹成合格。

### 2.5 参数项

| 字段 | 必填 | 类型 | 说明 |
|---|---|---|---|
| `id` | 是 | string | `^[a-z][a-z0-9_]{1,63}$`，全册唯一 |
| `type` | 是 | enum | `quantity`（带量纲）/ `selector`（枚举取值） |
| `symbol` | 是 | string | 1–24 字符，用于代入式显示（如 `N`、`l0`） |
| `value` | 是 | number \| string | `quantity` 必须 number 且有限；`selector` 必须 string |
| `unit` | `quantity` 必填 | string | 该维度的标准单位 |
| `dimension` | `quantity` 必填 | enum | §2.2 的九个维度 |
| `allowed_values` | `selector` 必填 | array≥1 | 取值白名单 |
| `source` | 是 | object | `kind` ∈ `input` / `derived` / `table` / `code_default`；`ref`、`note` 可选 |

`source.kind` 不是装饰：`table` 必须给 `ref`（如 `JGJ130-B.0.1`），
R2.2 的「表值被篡改」负控就是从这里比对。

### 2.6 工况（控制工况的来源）

`scenarios` 是**候选工况**，每个 `{scenario_id, label, active, overrides}`：

- `active=true` 的工况必须全部被 `book build` 计算——不能只算最好看的那个；
- 控制工况由产品层按「越限比最大」自动选出并写入 `book.scenarios[].governing`，
  **不由器官自报**；
- `overrides` 只允许覆盖 case 内已声明参数（键必须是已存在的 `params[].id`），
  禁止在工况里引入新参数——否则「改一个参数影响哪些行」无法闭合。

### 2.7 用例内容哈希

`case_content_hash = "sha256:" + sha256(UTF-8(NFC(json.dumps(case, sort_keys=True,
separators=(",", ":"), ensure_ascii=False))))`。

哈希覆盖 case **全文**（含注释性字段），因此任何一次参数编辑都会使旧书 `stale`（§6.3）。

## 3. `calculation-book`（计算册）

Schema：`docs/schemas/calculation-book.schema.json`（`speccalc.r2.book/1`）。

### 3.1 册级字段

| 字段 | 必填 | 类型 | 说明 |
|---|---|---|---|
| `schema_version` | 是 | string | 常量 `speccalc.r2.book/1` |
| `book_id` | 是 | string | `^book:<case_id>$`——**逻辑 ID，不进文件名**（落盘见 §6.1）；一书一算例；器官版本不进 ID（改版本不改定位） |
| `case_ref` | 是 | object | `{case_id, case_content_hash}`，后者 `^sha256:[0-9a-f]{64}$` |
| `module` | 是 | object | `{slug, version}`，必须与 case 的钉死版本一致（不一致 = 契约违约 3） |
| `standard_versions` | 是 | array≥1 | `{code, version, clause_count, verified_clause_count}`，**实际用到**的版本台账 |
| `precision` | 是 | object | 从 case 带入（含 `compare_epsilon`） |
| `sections` | 是 | array≥1 | `{section_id, title, kind, line_keys[]}`，`line_keys` 有序 |
| `lines` | 是 | array | 计算行（§3.2） |
| `scenarios` | 是 | array≥1 | `{scenario_id, label, active, governing, controlling_line_key, max_ratio, verdict}` |
| `summary` | 是 | object | `{lines_total, numeric, check, narrative, ok, rejected, blocked}`（narrative 单列，不进数值分母） |
| `integrity` | 是 | object | `{algorithm:"sha256", canonicalization, book_hash, line_hashes[], scope:"tamper_detection_only"}` |
| `status` | 是 | enum | `computed` / `verified` / `failed` / `refused`（**没有 accepted / final**） |
| `refusals` | 是 | array | 拒算项（§3.5），无拒算时为空数组（字段仍必填） |

### 3.2 行对象

| 字段 | 必填 | 类型 | 说明 |
|---|---|---|---|
| `line_key` | 是 | string | **稳定 ID**：`<section_id>.<item_id>@<code>:<clause>`；`^\S(?:[^@]*\S)?@\S(?:[^@]*\S)?:\S(?:[^@]*\S)?$`（三段非空、无首尾空白、段内允许空格——规范代号本身带空格，如 `JGJ 130-2011`） |
| `section_id` | 是 | string | 必须出现在 `sections[].section_id` |
| `item_id` | 是 | string | `^[a-z][a-z0-9_]{1,63}$`，与器官计算项同名 |
| `title` | 是 | string | 人读一行标题 |
| `kind` | 是 | enum | `numeric` / `check` / `narrative` |
| `basis` | 是 | object | `{code, clause, version, text, review_status, review_ref?, reviewed_on?}` |
| `inputs` | 是 | array | `{param_id, symbol, value, unit, dimension, source, derived_from_line_key?}` |
| `formula` | 是 | object | `{readable, ir}`；`numeric`/`check` 的 `ir` 必填 |
| `intermediates` | 否 | array | `{id, symbol, expr, value, unit, dimension}`；被 `ir` 引用才有效。`id` 允许大写（沿用器官 `evidence.detail` 的键名，如 `N_design`） |
| `result` | 见规则 | object | `{value, unit, dimension, decimals}`；`narrative` 行**禁止**出现 |
| `limit` | `check` 必填 | object | `{value, unit, dimension, comparator, source:{kind,ref}}` |
| `ratio` | `check` 必填 | number | 越限比 = 不利侧 / 允许侧；`≤1` 通过；`>=` 类比较同样归一到此口径 |
| `verdict` | 是 | enum | `ok` / `rejected` / `blocked` |
| `blocked_reason` | `blocked` 必填 | enum | `missing_param` / `unverified_basis` / `dependency_failed` / `out_of_scope` / `unit_conflict` |
| `depends_on` | 是 | array | 参数 id 或上游 `line_key`（可为空数组）；用于「改一个参数影响哪些行」 |
| `governing` | 是 | object | `{scenario_id, is_governing}` |
| `clause_refs` | 否 | array | 交叉条款锚点（如 `JGJ130-5.2.8`），**必须**能在 `basis` 版本集合内解析 |
| `warnings` | 否 | array | 字符串 |

`narrative` / `numeric` / `check` 的字段必需性由 schema 的 `if/then` 强制：

- `kind=narrative` → 禁止 `result`、禁止 `limit`、禁止 `ratio`；
- `kind=check` → 必须有 `result` + `limit` + `ratio`；
- `verdict=blocked` → 必须有 `blocked_reason` 且**缺 `result`**（算不出就不许给数）。

### 3.3 稳定 ID 规则

- `case_id` 发布即冻结；改算例内容 = 同一个 `book_id` 的新 `book_hash`（不新开算例）。
- `line_key` = `<section>.<item_id>@<code>:<clause>`：**版本不进 ID**，
  所以换规范版本只翻版本门、不换定位（沿用内核 `CalculationRecord.id` 口径）。
- 展示序号（如 `M-1.1`）由 `sections[].line_keys` 顺序派生，**不是身份**；
  插行会让后续序号位移，但 `line_key` 不变。报告与审计只认 `line_key`。
- `book_hash` 覆盖 `lines`（排序后）+ `sections` + `summary` + `scenarios`；
  `line_hashes[]` 每行 `{line_key, sha256}`，逐行篡改可定位到行（这是完整性，不是正确性）。

### 3.4 公式 IR（白名单 AST）

`formula.ir` 是 JSON 对象树，节点 `kind` 只有九种，**没有 `eval`、没有函数名字符串、
没有任意调用**：

| `kind` | 字段 | 语义 |
|---|---|---|
| `num` | `value`, `unit`, `dimension` | 字面量（带量纲） |
| `param` | `param_id` | 引用 case 参数 |
| `intermediate` | `id` | 引用 `intermediates[].id` |
| `line` | `line_key` | 引用上游行结果 |
| `table` | `table_id`, `row`, `column`, `lookup_mode` | 查表；`lookup_mode` ∈ `exact` / `ceil` / `floor` / `linear` |
| `const` | `name`, `value`, `unit`, `dimension`, `source_ref` | 规范/表常量（限值、f、A…） |
| `op` | `op`, `args[]` | `+ - * / pow max min abs ceil round`（白名单） |
| `convert` | `value`, `from_unit`, `to_unit`, `factor` | **显式单位换算**，不许出现魔法 1000 |
| `compare` | `comparator`, `lhs`, `rhs` | 判定节点；`comparator` ∈ `<= < >= > ==` |

两条硬规则：

1. **量纲由求值器代数校验**：`+/-/compare` 两侧量纲必须相同；`*//` 由维度表推导；
   `convert` 只能在同一维度内换算。量纲不符 = 单位门失败（`book-verify.units`）。
2. **查表模式必须显式**：本产品真实算例里 φ 是 `ceil(λ)` 离散档、「禁止插值」；
   若 IR 写成 `linear`，独立求值器会算出 0.1870 而不是 0.186，且**看起来更"精细"**。
   模式写错必须被重算差异抓住（这正是 §4.2 存在的理由）。

本算例（`EX-lizhigan-nw-001`）的 M-1 行 IR 片段（实际值见 `docs/r2-case-gate.md`）：

```json
{
  "kind": "op", "op": "/",
  "args": [
    {"kind": "convert", "from_unit": "kN", "to_unit": "N", "factor": 1000,
     "value": {"kind": "intermediate", "id": "N_design"}},
    {"kind": "op", "op": "*",
     "args": [
       {"kind": "intermediate", "id": "phi"},
       {"kind": "const", "name": "A", "value": 506, "unit": "mm2",
        "dimension": "area", "source_ref": "JGJ130-B.0.1"}
     ]}
  ]
}
```

配套 `intermediates` 关键两条：

```json
[
  {"id": "l0", "symbol": "l0",
   "expr": {"kind": "op", "op": "*",
            "args": [{"kind": "const", "name": "k", "value": 1.155, "unit": "-", "dimension": "ratio", "source_ref": "JGJ130-5.2.8"},
                     {"kind": "table", "table_id": "JGJ130-5.2.8-mu", "row": {"rows": "double", "lb_mm": 1050}, "column": "two_step_three_span", "lookup_mode": "exact"},
                     {"kind": "param", "param_id": "step"}]},
   "value": 3118.5, "unit": "mm", "dimension": "length"},
  {"id": "phi", "symbol": "φ",
   "expr": {"kind": "table", "table_id": "JGJ130-A.0.6-phi", "row": {"lambda": "ceil"}, "column": "Q235", "lookup_mode": "ceil"},
   "value": 0.186, "unit": "-", "dimension": "ratio"}
]
```

### 3.5 拒算与传播

`refusals[] = {code, where, message, propagates_to[]}`，`code` ∈
`missing_param` / `unverified_basis` / `dependency_failed` / `out_of_scope` / `unit_conflict`。

传播规则（R2.1 必须实现，本页只锁定语义）：

1. 某行 `basis.review_status=unverified` 且该行本会得出 `ok` → 该行 `blocked`
   （`unverified_basis`），并记 `refusal`。**未核对依据不得出数值合格结论。**
2. 某行依赖的上游行 `blocked` → 该行 `blocked`（`dependency_failed`），
   `propagates_to` 指向下游行；**不继承上游的数值**。
3. 缺参数 → 该行 `blocked`（`missing_param`）；若该参数是 `sections[]` 声明的必需项，
   整册 `status=refused`。
4. `blocked` 行不进 `ok` 计数，也不被当成 `rejected`——拒算不是不合格，
   但**同样致命**：`book-verify` 的交付门要求 `blocked=0`（否则 rc 1）。

### 3.6 状态机

```text
case 合法 ──► computed ──(verify passed)──► verified
                 │                              │
                 └──(任一行 rejected / blocked / 门失败)──► failed
                 └──(必需参数缺失、依据未核对导致整册无法计算)──► refused
```

`accepted` / `final` **不在枚举内**：R2.0 不提供「已验收」状态，
避免把未过门的东西命名为终稿。R2.1 若要加，必须另开契约裁决。

## 4. `book-verify`（逐行验证）

Schema：`docs/schemas/book-verify.schema.json`（`speccalc.r2.verify/1`）。

### 4.1 册级字段

| 字段 | 必填 | 类型 | 说明 |
|---|---|---|---|
| `schema_version` | 是 | string | 常量 `speccalc.r2.verify/1` |
| `verify_id` | 是 | string | `^verify:<case_id>@sha256:[0-9a-f]{12}$`（内容寻址，重跑同书同 ID；**逻辑 ID，不进文件名**，落盘见 §6.1） |
| `book_ref` | 是 | object | `{book_id, book_hash, status_at_verify}` |
| `case_ref` | 是 | object | `{case_id, case_content_hash, current_case_hash}`——两个哈希并列，**stale 可见** |
| `verifier` | 是 | object | `{version, method:"independent_evaluator", tolerance:{abs,rel}, trusted_book_numbers:false}` |
| `integrity` | 是 | object | §4.2 |
| `recompute` | 是 | object | §4.2 |
| `clauses` | 是 | object | `{status, lines_checked, missing[], version_mismatch[], unverified_numeric_ok[]}` |
| `units` | 是 | object | `{status, lines_checked, violations[]}` |
| `coverage` | 是 | object | `{status, requested_sections[], produced_sections[], missing_sections[]}` |
| `scenarios` | 是 | object | `{status, governing_expected[], governing_observed[], mismatches[]}` |
| `summary` | 是 | object | `{lines_total, numeric, check, narrative, ok, rejected, blocked}`（从书读取用于对账，**不作为计算输入**） |
| `verdict` | 是 | enum | `passed` / `failed` / `refused` / `not_run` |
| `exit_code` | 是 | enum | `0` / `1` / `2` / `3`（§5） |
| `reasons` | 是 | array | `{code, where, message}`，按 `exit_code` 归类 |
| `not_checks` | 是 | array | 明确「未检查项」，至少含 `structural_safety`、`code_text_authenticity`、`engineering_judgement` |

`verifier.trusted_book_numbers=false` 是**可机器校验的自我约束**：独立求值器
只能从 case + 条款库 + 表重建数值，不能把 `book.lines[].result` 当输入。
若实现里为了定位行而复用其数值，必须在 `recompute.rows[].note` 注明用途
（定位 ≠ 取值）。

### 4.2 完整性门与重算门是两个对象

```json
{
  "integrity": {
    "status": "match",
    "book_hash_expected": "sha256:…",
    "book_hash_actual": "sha256:…",
    "lines_checked": 1,
    "mismatched_line_keys": [],
    "scope": "tamper_detection_only"
  },
  "recompute": {
    "status": "match",
    "lines_checked": 1,
    "tolerance": {"abs": 1e-9, "rel": 1e-9},
    "rows": [
      {"line_key": "M-1.lizhigan_stability@JGJ 130-2011:5.2.6",
       "book_value": 57.68200943516513, "recomputed_value": 57.68200943516513,
       "abs_diff": 0.0, "rel_diff": 0.0, "within_tolerance": true,
       "intermediates_checked": ["N_design", "l0", "lambda", "phi"]}
    ],
    "mismatched_line_keys": []
  }
}
```

- 两个 `status` **各自独立判定**，`verdict` 取二者与四个门（条款/单位/覆盖/工况）的合取。
- 篡改中间量：`integrity` 会 `mismatch`（`line_hashes` 命中），
  而 `recompute` 可能仍 `match`（书里的值与独立算的值若恰好一致则不报差异）——
  这正是两件事必须分开的理由；反之改公式不哈希也只会在 `recompute` 暴露。
- `recompute.rows[]` **逐行**一行一对象，`intermediates_checked` 列出该行被重算的中间量 id。
- 重算容差：`abs=rel=1e-9`（浮点同式同序应逐位相同；容差只吸收平台差异）。
  「近似相等」不得用来吸收口径错误——口径错误应由 §4.3 的门抓住。
- R2.1b 实现口径：`recompute.rows[]` 的 `book_value` / `recomputed_value` /
  `abs_diff` / `rel_diff` 只描述**结果值**；`within_tolerance` 覆盖整行
  （result + inputs + intermediates + limit + ratio + verdict）。首个差异写在
  `reasons[].message` 的 `first_divergence=<字段>: book=…, recomputed=…`，`where`
  是行号；因此「重封 line_hash/book_hash 的篡改」仍能在 `recompute` 暴露。
- `recompute.status=not_run` 不是通过：stale、单位门失败、或册子结构契约错误时，
  `recompute` 不运行（`rows=[]`），由 `stale_case` / `unit_dimension_mismatch` /
  `contract_violation` 说明原因；`verdict` 不可能为 `passed`。
- 重封哈希后的实测负控（R2.1b）：改 result / intermediate / formula comparator /
  const / limit / verdict / input，`integrity=match` 但 `recompute=mismatch`；
  不改哈希则两者同时 mismatch。改 const 时独立求值器从模块 data 取真值，
  IR 里的 const 与 data 不符即报 `formula.ir.const.<name>`。

### 4.3 四个附加门

| 门 | 失败条件 | `reasons[].code` |
|---|---|---|
| 条款门 | `basis` 缺失；`code/clause/version` 任一为空；版本不在 `standard_versions`；`clause_refs` 解析不到；数值 `ok` 行用 `unverified_basis` | `clause_missing` / `clause_version_mismatch` / `unverified_basis` |
| 单位门 | 节点量纲不符；`convert` 跨维度；`inputs[].unit` 与 `dimension` 不匹配 | `unit_dimension_mismatch` |
| 覆盖门 | `sections[]` 声明的章节未产出，或产出的行 `line_key` 不在任一章节 | `section_missing` / `line_orphan` |
| 工况门 | `active=true` 的工况未被计算；`governing` 与「最大越限比」不一致；控制工况指向不存在行 | `scenario_not_computed` / `governing_mismatch` |

## 5. 聚合退出码

### 5.1 口径（与总计划 §E.1 一致，不改单器官语义）

| 码 | 含义 | 本产品触发点 |
|---|---|---|
| 0 | 完成且无必需阻断 | `book.verdict=passed`：integrity/recompute 均 `match`，条款/单位/覆盖/工况门全 `pass`，`rejected=0`、`blocked=0` |
| 1 | 交付不通过 | 任一 `rejected`；任一 `blocked`；`recompute`/`integrity` mismatch；`stale`（`case_content_hash ≠ current_case_hash`）；缺章节；未核对依据出了 `ok`；`status=failed/refused` |
| 2 | 输入不合法 | case 非 JSON/缺必填/类型错/量纲未知/`params[].id` 重复；`sections` 为空；`--basis` 文件不存在或非法 JSON；未知 `discipline` |
| 3 | 契约违约 | 无 `basis` 入账；`basis.version` 不在 `standard_versions`；`review_status=verified` 但无 `review_ref`；`line_key` 重复或格式非法；IR 节点不在白名单/参数个数非法；`narrative` 带 `result`；`module.version` 与 case 钉死版本不符；`status` 试图写 `accepted/final`；verify 缺 `integrity` 或 `recompute`；跨专业拼册 |

### 5.2 优先级

**3 > 2 > 1 > 0。** 契约违约优先于输入不合法（结构都不成立时，「输入错」已无意义），
输入不合法优先于交付不通过（算都算不了，不该报成「算出来不合格」）。

### 5.3 既有单器官 `check` 语义不变（实测，2026-11-29）

| 场景 | 命令 | rc | 输出 |
|---|---|---|---|
| 合格 | `check formwork-scaffold --input calc-example.json --basis basis.json` | **0** | `[ok] M-1… 合计 1 条，阻断 0 条` |
| 不合格 | `… --input calc-fail-example.json` | **1** | `[rejected] M-1… 合计 1 条，阻断 1 条` |
| 输入非法 | `… --input bad.json`（缺 `mode, case_id`） | **2** | `输入不合法：输入缺少必填字段：mode, case_id` |
| 依据缺失 | `… --basis empty.json` | **3** | `ClauseMissing: 条文库 v0 无此条款：JGJ 130-2011 5.2.6` |

聚合层沿用同四个码，但判定主体从「单条记录」升级为「整册 + 验证书」。
`check` 不新增/不等于 `book verify`：前者是器官跑一遍，后者是**第三方重算**。

## 6. 失败、暂存与恢复

### 6.1 逻辑 ID 与文件名分离（Windows 可实施）

`book_id` / `verify_id` 是**逻辑 ID**，只出现在 JSON 与报告里，**不进文件名**；
落盘一律以 `case_id` 为基名：

| 对象 | 逻辑 ID | 落盘文件名（正式） | 落盘文件名（暂存） |
|---|---|---|---|
| 计算册 | `book:<case_id>` | `<out>/<case_id>.book.json` | `<out>/.staging/<case_id>.book.json` |
| 验证书 | `verify:<case_id>@sha256:<12hex>` | `<out>/<case_id>.verify.json` | `<out>/.staging/<case_id>.verify.json` |
| 人读册 | —（不是独立对象） | `<out>/<case_id>.book.md` | —（不写暂存 md） |

规则：

1. **基名只能是 `case_id`**：`case_id` 同时是文件名主干，因此必须是合法 Windows 文件名，
   且**不得**为保留设备名——`CON` / `PRN` / `AUX` / `NUL` / `COM1`–`COM9` / `LPT1`–`LPT9`
   （含任意大小写变体，以及 `CON.txt` 这类「保留名 + 扩展名」形态）。
   这条由 schema 对 `case_id`、`book_id`、`verify_id` 及嵌套 `case_ref.case_id` /
   `book_ref.book_id` 统一强制（负向 lookahead），不只是文档约定。
2. **一一对应**：同一算例的书、验证书、人读册**同基名、不同后缀**（`.book.json` /
   `.verify.json` / `.book.md`），暂存区同名只换目录。禁止用时间戳、序号或哈希做
   文件名——否则重跑会产出第二份，破坏「一案一书一验证」。
3. **发布顺序（R2.1b 实现）**：`build` 只写暂存 book；`verify` 读取暂存书，通过后
   先写三个临时文件，再用 `os.replace` 依次原子发布正式 book / md / verify。
   **staging 书保留不移动**（便于诊断和同输入重跑字节一致；最终书与 staging 只差
   `status=verified`）。`book_ref.book_hash` 指向最终发布书的 `book_hash`，
   `status_at_verify` 记录发布前状态（通常 `computed`）。
4. **失败不落半成品**：`verify` 失败时删除同算例既有最终 book/md（防止旧输出被
   当成新结论），只写 `verdict=failed|refused` 的正式 verify；暂存书保留供诊断。
   因此目录里不会出现「名字像终稿、内容其实没过门」的文件，`status`
   枚举里也没有 `accepted/final` 可写。
5. **目录白名单**：`<out>` 下只允许 `*.book.json` / `*.verify.json` / `*.book.md`
   三种名字（外加 `.staging/` 内的 `*.book.json` 暂存副本）；出现第四种名字 =
   实现违约，审计直接判失败。case 是输入工件，不属于发布目录。

### 6.2 重试语义

同一 `(case_content_hash, module.version, verifier.version)` 重跑必须字节一致：
`build` 无时间戳、无绝对路径、字段顺序固定；`verify_id` 由 `book_hash` 派生，
因此重跑得到同一个 `verify_id`。两次运行不一致 = 缺陷，不是「随机波动」。

### 6.3 不复用旧输出

- `book.case_ref.case_content_hash` 与 `verify.case_ref.current_case_hash` 并列，
  两者不等即 `stale` → `exit_code=1`（`reasons[].code=stale_case`）。
- 若目录里已有同 `book_id` 的书但哈希不同，**不得**在旧书上增量改；
  必须整册重建（旧书改名归档或直接覆盖，取决于发布策略，但绝不「只更新受影响行」
  而把未重算行留在册里）。
- 「改一个参数影响哪些行」是 `depends_on` 的**报告能力**，不是增量更新的许可。

### 6.4 修正后重跑

修正参数 → 新 `case_content_hash` → 重建整册 → 重验 → 通过后发布。
旧书的 `verify` 文件保留其失败原因，供审计看出「先失败后通过」的轨迹。

## 7. 正/负例与 schema 约束对应

正例：`samples/r2-contract/calculation-case.example.json`（**合成契约示例**，
`provenance.synthetic=true`；参数取自已实跑的 `EX-lizhigan-nw-001`，
但它是契约示例，不是真实工程文件）。

负例（R2.0 实测：下列变体均被对应 schema 拒绝）：

| # | 变体 | 命中的约束 |
|---|---|---|
| 1 | 删 `standard_versions` | case `required` |
| 2 | `params[].type=quantity` 但 `value` 为字符串 | case `if/then` + `value` 类型 |
| 3 | `sections: []` | case `minItems: 1` |
| 4 | `book.lines[].kind=narrative` 且带 `result` | book `if/then` + `not required` |
| 5 | `basis.review_status=verified` 无 `review_ref` | book `if/then` |
| 6 | `book.status="accepted"` | book `status` enum 不含 |
| 7 | `verify.integrity.scope="correctness"` | verify `const` |
| 8 | `verify.verifier.trusted_book_numbers=true` | verify `const: false` |
| 9 | `verify.exit_code=5` | verify `exit_code` enum |
| 10 | `case_ref.case_content_hash="md5:…"` | verify `pattern` |
| 11 | `case_id` = `CON` / `con` / `NUL` / `PRN` / `AUX` / `COM1` / `COM9` / `LPT9` | case `case_id` 负向 lookahead（Windows 保留设备名） |
| 12 | `book_id` = `book:CON` / `book:nul` / `book:COM1`；`case_ref.case_id`=`LPT9` | book `book_id` / `case_ref.case_id` 负向 lookahead |
| 13 | `verify_id` = `verify:CON@sha256:…` / `verify:nul@…` / `verify:LPT9@…`；`case_ref.case_id`=`CON` | verify `verify_id` / `case_ref.case_id` 负向 lookahead |
| 14 | `book.status=computed` 且 `summary.rejected=1` | book `allOf`：`computed/verified` 时 `summary.rejected=0` 且 `summary.blocked=0` |
| 15 | `verify.verdict=accepted`（R2.1b） | verify `verdict` enum 不含 accepted/final |
| 16 | `verify.reasons[].code=made_up`（R2.1b） | verify `reasons[].code` enum |
| 17 | `verify.not_checks` 缺 `code_text_authenticity`（R2.1b） | verify `not_checks` `contains` |
| 18 | `verify.book_ref.status_at_verify=final`（R2.1b） | verify `status_at_verify` enum |

R2.0-fix1 实测：原 10 条 + 上表第 11–13 条展开的 **17 条**保留名负例 = **27/27 REJECTED**。
R2.1a-fix1 增第 14 条（`computed + rejected=1`）= **28/28 REJECTED**。
R2.1b 增第 15–18 条（verify 的 accepted / 未知 reason / 缺 not_checks /
status_at_verify=final）= **32/32 REJECTED**；
`test_migrated_negative_variants_total_is_28` 仍锁 R2.0 的 28 条，
`test_total_negative_variants_after_r21b_is_32` 锁新增后的 32 条。
另有 3 条正向路径断言：`book:SYN-R2-CONTRACT-001` → `SYN-R2-CONTRACT-001.book.json`
（不含冒号）、`…verify.json` 同基名、暂存区同名副本一一对应。

## 8. 与现有内核的关系（R2.1 实施对照；R2.1a/R2.1b 已覆盖 M-1）

| 现有 | R2.1 实现 |
|---|---|
| `CalculationRecord`（id/verdict/message/basis/evidence） | 升格为 `book.lines[]`：补 `kind`/`inputs`/`formula.ir`/`intermediates`/`limit`/`depends_on`/`governing`（R2.1a） |
| `Basis`（code/clause/version/text） | 补 `review_status` + `review_ref`；`Clause` 增加可选核对元数据（不破坏现有构造）（R2.1a） |
| 器官 `evidence.detail`（自由 dict） | 保持不动；`book build` 负责把它**逐项**映射进 `intermediates`（R2.1a） |
| `speccalc check` rc 0/1/2/3 | 不变；`book build`（staging）+ `book verify`（独立重算/四门/发布）承载聚合门（R2.1a/R2.1b） |
| `data/<organ>.json` 的 `thresholds` / `constants` | R2.1b 独立求值器从 data 解析 const / table；不改器官公式（R2.1b） |

**已知缺口（本阶段不修，如实记录）**：器官 `clauses` 表里的**公式条款**
（如 `m1.stability` = JGJ 130-2011 5.2.6）目前只有 `code/clause/version/topic`，
**没有** `status` 字段；`samples/formwork-scaffold/basis.json` 同样只有四字段。
R2.1 必须补 `review_status`，否则 M-1 这类行只能落 `unverified_basis` → `blocked`
（也就是「不许出合格结论」）。这不是本阶段能靠改文档补上的。

> R2.1a 更新（2026-11-29）：M-1 的 6 条公式条款（`m1.stability` / `m1.axial` /
> `m1.slenderness` / `m1.phi` / `m1.steel` / `m1.section`）已在器官
> `data/formwork-scaffold.json` 补 `review_status` / `review_ref` / `reviewed_on` /
> `review_source`，来源见本页上方「实现状态」。**其余模块的公式条款仍未补**；
> 本轮不宣称 §8 的缺口全部关闭。

## 9. 未解问题

1. **条款原文未入库**：`basis.json` 的 `text` 是**公式摘要**（如「立杆稳定性（不组合风）：
   N/(φA) ≤ f」），不是规范逐字原文。`not_checks` 因此包含 `code_text_authenticity`；
   若要宣称「条款原文已核对」，需另立条款原文仓，不在 R2.0 范围。
2. **DOCX 渲染**：本契约只锁 JSON + Markdown 同源；DOCX 是后续薄渲染层，
   不参与数值与哈希。
3. **非数值专业**（`excavation-monitor` / `hazard-scheme-check`）如何映射 `numeric/check`：
   其判定行可映射为 `check`（阈值比较），但**不得**产生 `numeric` 行冒充公式计算，
   详见 `docs/r2-module-boundaries.md` §3。
4. **`compare_epsilon` 与「等号」条款**（如「7kN 及以上」）的边界方向：
   目前靠条款 `comparator` 表达，未来需在一次负控里专门演示 `>=` 的等号包含。