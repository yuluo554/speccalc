# R2.2a/R2.2b · member-strengthening 计算册映射与限制

> 本页描述 R2.2a 的**单场景垂直切片**与 R2.2b 追加的**双工况切片**，不扩张契约。
> 算例：`CF-001-P`（R2.2a，`cfrp_beam_flexure`，`provenance.synthetic=true`）
> 与 `CF-001-P-2S`（R2.2b，同参数 + C2 override `m_design=240`）；
> 自编算例/手工计算书，非真实工程，仅作 R2.2 契约示例。

## 1. 链路与产物

```console
$ speccalc case init --from samples/member-strengthening/cfrp-case-cf-001-p.json \
        --module member-strengthening \
        --out samples/r2-member-strengthening/CF-001-P.case.json
$ speccalc book build --case samples/r2-member-strengthening/CF-001-P.case.json \
        --out samples/r2-member-strengthening          # 只写 .staging/
$ speccalc book verify --case samples/r2-member-strengthening/CF-001-P.case.json \
        --out samples/r2-member-strengthening          # 通过才发布
```

产物：`CF-001-P.book.json`（status=verified）、`CF-001-P.verify.json`、
`CF-001-P.book.md`；`.staging/CF-001-P.book.json` 在运行目录保留，供复核。

## 2. 标识映射（不放宽 schema）

### 2.1 case 参数 ID

case schema 要求参数 ID 为 `^[a-z][a-z0-9_]{1,63}$`，器官参数仍用原符号
（`b`/`As`/`M` 等）。`case init` 使用确定性别名：

| 器官参数 | case 参数 | 说明 |
|---|---|---|
| `b` | `b_width` | 截面宽，mm |
| `h` | `h_depth` | 截面高，mm |
| `fc` | `fc_design` | fc0，N/mm² |
| `As` | `as_rebar` | As0，mm² |
| `fy` | `fy_rebar` | fy0，N/mm² |
| `Afe` | `afe_cfrp` | 有效粘贴面积，mm² |
| `Ecf` | `ecf_cfrp` | 弹性模量，N/mm² |
| `M0` | `m0_preload` | 加固前弯矩标准值，kN·m |
| `M` | `m_design` | 加固后弯矩设计值，kN·m |
| `ff` | `ff_cfrp` | 抗拉强度设计值，N/mm² |
| `ef` | `ef_cfrp` | 拉应变设计值，- |
| `as` | `as_cover` | 受拉钢筋合力点至边缘，mm |
| `xi_b` | `xi_b` | 相对界限受压区高度，- |
| `Es` | `es_rebar` | 钢筋弹性模量，N/mm² |

样本 `samples/member-strengthening/cfrp-case-cf-001-p.json` 已是 SI-mm-kN
（长度 mm、弯矩 kN·m），故 `params[].source.ref` 如实记录“m→mm 无需换算”，
并保留样本相对路径与字段路径。器官 `check --json` 的 `id` 仍是原点号形式，
不因 case/book 别名改变。

### 2.2 book item_id

book schema 的 `item_id` 仍为 `^[a-z][a-z0-9_]{1,63}$`。器官在
`book_line` 内做确定性别名（`.`/`-` → `_`）：

| 器官 item_id | book item_id | section | kind |
|---|---|---|---|
| `cfrp.flexure` | `cfrp_flexure` | `CF-1` | `check` |
| `cfrp.xi-limit` | `cfrp_xi_limit` | `CF-1` | `check` |
| `cfrp.capacity-increase` | `cfrp_capacity_increase` | `CF-1` | `check` |
| `cfrp.secondary-strain` | `cfrp_secondary_strain` | `CF-2` | `narrative` |

`line_key` 示例：
`CF-1.cfrp_flexure@GB 50367-2013:10.2.3`。

## 3. 行、数值与控制工况

- 4 行 = 3 `check` + 1 `narrative`；`summary.numeric=0` 是**诚实结果**。
- `cfrp_flexure`：`result=Mu=244.02356775216916 kN·m`，`limit=M=180 kN·m`，
  `comparator=">="`，`ratio=M/Mu=0.7376336706248323`；中间量含
  `h0 / a_fc_b / t_net / k_coupling / b_coef / c_coef / disc / x_uncapped /
  psi_raw / x / psi_f / mu`，IR 用 `pow(x,0.5)` 表达 sqrt，并采用
  `disc=(b_coef/a_fc_b)²+4·c_coef/a_fc_b` 的归一化判别式以落入量纲白名单。
- `cfrp_xi_limit`：自含 x 求解链（不引用上游行中间量），
  `result=x=179.42409144534952 mm`，`limit=ξb,f·h0=204.73950000000002 mm`，
  `ratio=0.8763530801108214`。
- `cfrp_capacity_increase`：用 `line` 节点引用上游 `cfrp_flexure` 行结果 Mu，
  本地由 `x0` 链重算 Mu0；`increase=0.14796815274905795`，`limit=0.4`，
  `ratio=0.36992038187264487`。
- `cfrp_secondary_strain`：`narrative`，禁止 `result/limit/ratio`；说明
  `εf0=αf·M0k/(Es·As·h0)`，本算例 `M0k=0 → αf=0、εf0=0（activated=false）`。
- `C1` 控制行 = `CF-1.cfrp_xi_limit@GB 50367-2013:10.2.2`（最大越限比
  0.8763530801108214）；仅该行 `governing.is_governing=true`。
- `book verify`：`verdict=passed`、`exit_code=0`、`integrity=recompute=match`、
  四门全 pass；最终 book `status=verified`。

## 4. 条款核对来源

入册条款：`cfrp.10.2.1 / 10.2.2 / 10.2.3 / 10.2.4 / 10.2.8 / 10.2.10`。
器官 data 的 `review_status=verified`、`reviewed_on=2026-10-05`、
`review_ref` 与 `review_source` 均来自源仓
`data/knowledge/clauses/gb50367-2013.json`（`status=已核对`、
`checked_date=2026-10-05`、`channel=建标库(jianbiaoku.com)…`）。
代码不写「已核对/verified」常量；`JGJ145-2013-6.3` 仍待核对，保持不可进入计算路径。

## 5. 限制与 not_checks

- 只支持 `cfrp_beam_flexure` 的 `CF-001-P`（单工况）与 `CF-001-P-2S`（双工况）；
  `steel_plate` / `section_enlarge` / `post_rebar` 未接入计算册。
- 只支持 `M0=0` 一次受力分支；`M0>0` 的 αf 查表/二次受力路径未进本切片 IR。
- 不覆盖多层折减 `nf/tf`、剪切加固、施工阶段验算。
- `not_checks` 不变：`structural_safety`、`code_text_authenticity`、
  `engineering_judgement`。`basis.text` 是摘要，不是规范逐字原文；
  本切片不宣称“原文已核对”或“送审级”。
- 一本册只含一个 discipline；CF 行不得塞进 M-1 书，M-1 行也不得塞进 CF 书。

## 6. R2.2b · 双工况 `CF-001-P-2S`

新增输入卡 `samples/member-strengthening/cfrp-case-cf-001-p-2s.json`
（14 参数与 `CF-001-P` 完全相同）：

```json
"scenarios": [
  {"scenario_id": "C1", "label": "一次受力基准（M=180）", "active": true},
  {"scenario_id": "C2", "label": "提高需求（M=240，override）",
   "active": true, "overrides": {"m_design": 240.0}}
]
```

### 6.1 case 章节与工况

- `case init` 见到 `calc.scenarios` 时，按给定时序为**每个工况**生成两个章节：
  `C1-CF1`（check）、`C1-CF2`（narrative）、`C2-CF1`（check）、`C2-CF2`（narrative）；
  均满足 `^[A-Z][A-Z0-9-]{0,15}$`。
- 无 `scenarios` 的旧卡仍是单工况 `C1` + 章节 `CF-1`/`CF-2`，
  **R2.2a 的 `CF-001-P` 产物逐字节不变**（测试逐字节回归）。
- 单工况旧书只允许 `C1`/`active`/无 overrides（保持 R2.2a 语义）。

### 6.2 override 语义

- `overrides` 的键必须是 case 已声明参数（本切片 14 个 `^[a-z][a-z0-9_]{1,63}$` ID），
  禁止引入新参数；数量参数必须给有限 number，字符串只允许 selector
  （本切片无 selector）。未知键 / 字符串 / NaN / Infinity → `case init` rc 2；
  值越界（器官参数范围）→ `book build` rc 2，不产书。
- override 只改变该工况的有效参数值，`case.params` 保留基础值；
  `book build` 逐工况套 override 求值与生成行，`book verify` 按行
  `governing.scenario_id` 套同一 override 后独立重算，**不把 override 值当输入错**。

### 6.3 数值与控制工况（实测）

- C1（M=180）与 R2.2a 完全一致；C2（M=240 override）：
  `cfrp_flexure result=244.02356775216916 kN·m / limit=240.0 / ">=" /
  ratio=0.9835115608331098`；`cfrp_xi_limit result=179.42409144534952 mm /
  limit=204.73950000000002 mm / "<=" / ratio=0.8763530801108214`；
  `cfrp_capacity_increase result=0.14796815274905795 / limit=0.4 / "<=" /
  ratio=0.36992038187264487`；`cfrp_secondary_strain` 仍为 narrative。
- 册级 `summary={lines_total:8,numeric:0,check:6,narrative:2,ok:8,
  rejected:0,blocked:0}`；`numeric=0` 仍是诚实结果。
- `book.scenarios`：C1 `governing=false, controlling_line_key=
  C1-CF1.cfrp_xi_limit@GB 50367-2013:10.2.2, max_ratio=0.8763530801108214`；
  C2 `governing=true, controlling_line_key=
  C2-CF1.cfrp_flexure@GB 50367-2013:10.2.3, max_ratio=0.9835115608331098`。
  控制行/控制工况由**产品层**按各工况最大越限比选出（并列时按 `line_key`/
  `scenario_id` 排序），**不由器官自报**；`verify.scenarios` 用重算值复核。
- `governing.is_governing` 仅在 C1 的 xi 行与 C2 的 flexure 行为 `true`；
  每行 `governing.scenario_id` 各归其工况。
- 同工况引用：`C2-CF1.cfrp_capacity_increase` 的 `line` 节点只引用
  `C2-CF1.cfrp_flexure`（C1 同理引用 `C1-…`）；跨工况引用在
  `book build` 契约拒绝，在 `book verify` 记 `contract_violation`（rc 3）。
- `book verify`：`verdict=passed`、`exit_code=0`、`integrity/recompute=match`、
  四门 pass；`recompute.rows` 6 条（narrative 不重算）；
  `verify.scenarios.governing_expected/observed=["C2"]`。

### 6.4 产物与确定性

`samples/r2-member-strengthening-2s/CF-001-P-2S.{case,book,verify}.json` +
`.book.md`；根 `.gitattributes` 增 `samples/r2-member-strengthening-2s/** text eol=lf`。
同输入两次 build/verify 的 book/verify/md 字节一致，无时间戳/绝对路径。

## 7. `book impact`（只读依赖报告）

见 `docs/r2-book-impact.md`。要点：按 IR 实际求值子树（check 的 `lhs` 为 result、
`rhs` 为 limit；`line` 节点只传导上游 result）统计，不按 `inputs`/`depends_on`
全表；override 命中的工况整体跳过；narrative 只列 `narrative_only`。
只读，不写文件；改参数仍须整册重建 + 重验。

## 8. 非作者复核（R2.2c）

复核 `CF-001-P` / `CF-001-P-2S` 一律按 `docs/r2-book-review-manual.md` 执行：
复现命令与四个文件期望哈希、独立数值工作表（源仓手工计算书 + 公式链）、
条款/口径核对、篡改抽查与签字表都在该页。只读对账工具：
`python tools/review_book.py --case … --book … --verify …`（期望值表
`docs/r2-cfrp-expected-values.json`）。

**手册完成不等于复核通过**：必须由未参与实现的复核人实际执行、记录并签署；
作者不代签。
