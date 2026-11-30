# R2.2a · member-strengthening 计算册映射与限制

> 本页只描述 R2.2a 已实现的**单场景垂直切片**，不扩张契约。
> 目标算例：`CF-001-P`（`cfrp_beam_flexure`，`provenance.synthetic=true`，
> 自编算例/手工计算书，非真实工程，仅作 R2.2 契约示例）。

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

- 只支持 `cfrp_beam_flexure` + `CF-001-P` 单场景；`steel_plate` /
  `section_enlarge` / `post_rebar` 未接入计算册。
- 只支持 `M0=0` 一次受力分支；`M0>0` 的 αf 查表/二次受力路径未进本切片 IR。
- 不覆盖多层折减 `nf/tf`、剪切加固、施工阶段验算。
- `not_checks` 不变：`structural_safety`、`code_text_authenticity`、
  `engineering_judgement`。`basis.text` 是摘要，不是规范逐字原文；
  本切片不宣称“原文已核对”或“送审级”。
- 一本册只含一个 discipline；CF 行不得塞进 M-1 书，M-1 行也不得塞进 CF 书。