# 计算书 EX-lizhigan-nw-001

- 标题: M-1 立杆稳定性（不组合风）· EX-lizhigan-nw-001
- 算例: `EX-lizhigan-nw-001`
- 专业模块: `formwork-scaffold` 0.1.0
- 册状态: `verified`
- 规范版本: JGJ 130-2011 2011（6/6 条核对）
- 算例声明: 由仓内规范条文算例派生的合成算例，不是真实工程文件；不得作为真实工程交付或送审依据。
- 来源: `samples/formwork-scaffold/calc-example.json`
- 说明: 本 Markdown 与 `EX-lizhigan-nw-001.book.json` 同源；由 `book verify` 发布；不含运行时间戳或绝对路径。

## 1. 章节与逐行计算

### M-1 立杆稳定性（不组合风）（`check`）

#### 行 1 · 立杆稳定性（不组合风）

- 行号: `M-1.lizhigan_stability@JGJ 130-2011:5.2.6`
- 类型/结论: `check` / `ok`
- 依据: `JGJ 130-2011 5.2.6`（2011）
- 依据摘要: 立杆稳定性（不组合风）：N/(φA) ≤ f
- 复核状态: `verified`；复核来源: jgj130_clauses.json#JGJ130-5.2.6（status=已核对，reviewed_on=2026-10-19，fetched=2026-10-06）；复核日期: 2026-10-19
- 公式: N/(φA) ≤ f；N=1.2(NG1k+NG2k)+1.4ΣNQk；l0=k·μ·h；λ=l0/i；φ=表A.0.6[ceil(λ)]

| 参数 | 符号 | 值 | 单位 | 量纲 | 来源 |
|---|---|---|---|---|---|
| build_height | H | 12000 | mm | length | case |
| step | h | 1800 | mm | length | case |
| long_spacing | la | 1500 | mm | length | case |
| cross_spacing | lb | 1050 | mm | length | case |
| gk_struct | gk | 0.1295 | kN/m | line_load | case |
| board_load | g2k1 | 0.3 | kN/m2 | surface_load | case |
| board_layers | n_b | 2 | - | count | case |
| rail_load | g2k2 | 0.16 | kN/m | line_load | case |
| safety_net_load | g2k3 | 0.01 | kN/m2 | surface_load | case |
| live_load | qk | 2.0 | kN/m2 | surface_load | case |

- 代入: H = 12000 mm；h = 1800 mm；la = 1500 mm；lb = 1050 mm；gk = 0.1295 kN/m；g2k1 = 0.3 kN/m2；n_b = 2 -；g2k2 = 0.16 kN/m；g2k3 = 0.01 kN/m2；qk = 2.0 kN/m2

| 中间量 id | 符号 | 值 | 单位 | 量纲 |
|---|---|---|---|---|
| la_m | la | 1.5 | m | length |
| lb_m | lb | 1.05 | m | length |
| H_m | H | 12.0 | m | length |
| area_m2 | A_b | 0.7875000000000001 | m2 | area |
| NG1k | NG1k | 1.554 | kN | force |
| NG2k | NG2k | 1.1325 | kN | force |
| NQk | NQk | 1.5750000000000002 | kN | force |
| N_design | N | 5.428800000000001 | kN | force |
| mu | μ | 1.5 | - | ratio |
| l0 | l0 | 3118.5 | mm | length |
| lambda | λ | 196.1320754716981 | - | ratio |
| phi | φ | 0.186 | - | ratio |
| sigma | σ | 57.68200943516513 | N/mm2 | stress |

- 结果: 57.68200943516513 N/mm2（stress；显示小数位 3）
- 限值: `<=` 205.0 N/mm2（stress；来源 table:T-JGJ130-steel-design（JGJ130-5.1.6））
- 越限比: 0.2813756557812933（≤1 通过）
- 依赖: `build_height`、`step`、`long_spacing`、`cross_spacing`、`rows`、`wall_tie`、`pipe_spec`、`gk_struct`、`board_load`、`board_layers`、`rail_load`、`safety_net_load`、`live_load`
- 警告:
  - code_text_authenticity 未检查：basis.text 为公式摘要，不是规范逐字原文；structural_safety / engineering_judgement 不在本册证明范围。

## 2. 控制工况

| 工况 | 标签 | active | governing | 控制行 | 最大越限比 | 结论 |
|---|---|---|---|---|---|---|
| C1 | 不组合风：永久荷载 + 施工活荷载 | true | true | M-1.lizhigan_stability@JGJ 130-2011:5.2.6 | 0.2813756557812933 | ok |

## 3. 汇总

| 行总数 | 数值行 | 检查行 | 说明行 | ok | rejected | blocked |
|---|---|---|---|---|---|---|
| 1 | 0 | 1 | 0 | 1 | 0 | 0 |

## 4. 验证结论

- 结论: `passed`（exit_code=0）
- 方法: `independent_evaluator`；版本 0.2.0；容差 abs=1e-09 rel=1e-09；trusted_book_numbers=false
- integrity: `match`；book_hash=sha256:0466cc24f8656d9edb657aac7d8f143348683b506fbc222d43d0e175ee6e12f3；核对 1 行
- recompute: `match`；核对 1 行
- 四门: clauses=pass / units=pass / coverage=pass / scenarios=pass
- 原因: （无）

## 5. 未检查项

- `structural_safety`
- `code_text_authenticity`
- `engineering_judgement`

> 完整性哈希只证明字节未被改动（`tamper_detection_only`），不证明算得对；数值正确性由 `recompute` 的独立求值路径证明。结构安全、规范原文真伪与工程判断不在本册证明范围。
