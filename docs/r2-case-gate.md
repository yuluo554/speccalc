# speccalc R2 · 算例门（R2.0）

> 本页记录 R2.0「计算书契约与算例门」的算例选择、实跑证据、逐值对账与条款核对状态。
> 结论先行：**门通过，但只对一个模块**——`formwork-scaffold` 的 M-1 立杆稳定性。
> 本阶段不生成计算书、不实现 `book` 命令；本页是 R2.1 的锚定依据。

## 1. 结论

| 项 | 结果 |
|---|---|
| 选定算例 | `samples/formwork-scaffold/calc-example.json`（`case_id=EX-lizhigan-nw-001`） |
| 期望值来源 | `samples/formwork-scaffold/examples/EX-lizhigan-nw-001.json`（仓内真值文件，`expect.checks[].ratio=0.2814`，`tolerance=0.01`，9 个中间量） |
| 实跑 | `rc=0`，1 条 `ok`，`ratio=0.2813756557812933` |
| 逐值对账 | **13 个关键量 + 1 个派生面积（共 14 行）**全部一致（§4） |
| 条款 | `JGJ 130-2011 5.2.6`（2011）；表值 `A.0.6` / `B.0.1` / `5.1.6` 在器官数据里 `status=已核对`（§5） |
| 确定性 | 两次 `--json` 输出字节相同（§6） |
| 负例 | `calc-fail-example.json` → `rc=1`，`ratio=1.0133` 复现（§7） |
| 另一候选 | `steel-member` **排除**：`a2-fillet-weld.json` 的强度设计值标为 `verified` 但证据是合成夹具 `FIXTURE:kb-1`，非规范表值（§2.2） |

## 2. 候选与排除

### 2.1 选中：formwork-scaffold · M-1

四条判据同时成立：

1. **条款锚点真实**：`JGJ 130-2011 5.2.6`（立杆稳定性）+ 5.2.7 / 5.2.8 / 附录 A 表 A.0.6 /
   5.1.6 / 附录 B 表 B.0.1，`code + clause + version` 齐全，且 clause 与规范条号对应。
2. **期望值有仓内来源**：`examples/EX-lizhigan-nw-001.json` 的 `expect.intermediate`
   逐个列了 9 个中间量，`source.type=规范条文算例`、`fetched=2026-10-06`、
   `basis=...（status=已核对）`。**不是我先跑完再抄下来的数**。
3. **实跑逐值一致**（§4），且独立重算（不 import 器官）得到同一组数（§4 第 3 列）。
4. **可复现**：同输入两次运行字节一致；负例按预期从 `ok` 翻成 `rejected`（§7）。

### 2.2 排除：steel-member · 角焊缝

`samples/steel-member/a2-fillet-weld.json` 能跑通（`rc=1`，`fillet.side` 比值 1.1161），
条款也是真的（`GB 50017-2017 11.2.2`，`samples/basis.json` 里带逐字原文「角焊缝的强度应按有效截面计算。」），
**但**它自己的 `notice` 写得很清楚：

> 设计值取自旧仓 tests/fixtures/kb/ 的合成 verified 夹具口径（FIXTURE 前缀），
> 只证明验算通路，不构成规范依据。

12 个 `design_values` 全部是 `"status": "verified"` + `"evidence": "FIXTURE:kb-1（合成 verified 夹具，非规范表值）"`。
按 R2.0 停止条件，「条款已核对且期望可复现」不成立——**把合成夹具当规范值就是伪造 verified**。
故排除，不改它、不补数据、不拿它当门算例。

## 3. 实跑命令与退出码

```console
$ cd speccalc          # 仓库根（clone 目录）
$ .venv/Scripts/speccalc.exe check formwork-scaffold \
      --input samples/formwork-scaffold/calc-example.json \
      --basis samples/formwork-scaffold/basis.json
speccalc :: formwork-scaffold 0.1.0 :: calc-example.json
[ok] M-1.lizhigan_stability — M-1：N=5.4288 kN, φ=0.186, A=506 mm² → σ=57.682 N/mm² ≤ f=205 N/mm² :: JGJ 130-2011 5.2.6（2011）
合计 1 条，阻断 0 条（ok=1 rejected=0）
# rc = 0
```

四个退出码的实测探针（供 R2.1 聚合门对齐，见契约 §5.3）：

| 场景 | 命令差异 | rc | stderr/stdout 原文 |
|---|---|---:|---|
| 合格 | 上式 | **0** | `合计 1 条，阻断 0 条（ok=1 rejected=0）` |
| 不合格 | `--input calc-fail-example.json` | **1** | `[rejected] M-1.lizhigan_stability — … 合计 1 条，阻断 1 条` |
| 输入非法 | `--input bad.json`（`{"nope":1}`） | **2** | `输入不合法：输入缺少必填字段：mode, case_id` |
| 输入非法 | `--input broken.json`（非 JSON） | **2** | `输入不合法：Expecting value: line 1 column 1 (char 0)` |
| 输入非法 | `--basis` 指向不存在文件 | **2** | `输入不合法：[Errno 2] No such file or directory: '…/nope.json'` |
| 契约违约 | `--basis empty.json`（`clauses: []`） | **3** | `ClauseMissing: 条文库 v0 无此条款：JGJ 130-2011 5.2.6` |

## 4. 逐值对账（13 个关键量 + 1 个派生面积 = 14 行）

> 口径：`area`（脚手板负担面积 0.7875 m²）是**派生面积**，其余 13 个是分辨率更高的关键量
> （`NG1k` / `NG2k` / `NQk` / `N_design` / `mu` / `l0` / `lambda` / `ceil(lambda)` / `phi` /
> `A` / `f` / `sigma` / `ratio`）。14 行全部逐值一致，无「部分一致」。

三个来源并列：**期望**（`examples/EX-lizhigan-nw-001.json` 的 `expect.intermediate`）、
**实跑**（`check --json` 的 `evidence.detail`）、**独立重算**（不 import 器官，
只读 `calc-example.json` + `src/speccalc/data/formwork-scaffold.json`，按规范公式自算）。

| 量 | 期望（仓内真值文件） | 实跑 `evidence.detail` | 独立重算 | 判定 |
|---|---:|---:|---:|---|
| 脚手板负担面积 `area` | —（未列） | —（未列，入 NG2k） | 0.7875 m² | 一致（下游可验） |
| `NG1k` (kN) | 1.554 | 1.554 | 1.554 | ✅ |
| `NG2k` (kN) | 1.1325 | 1.1325 | 1.1325 | ✅ |
| `NQk` (kN) | 1.575 | 1.5750000000000002 | 1.5750000000000002 | ✅ |
| `N_design` (kN) | 5.4288 | 5.428800000000001 | 5.428800000000001 | ✅ |
| `mu` | —（注：1.50） | 1.5 | 1.5 | ✅ |
| `l0` (mm) | 3118.5 | 3118.5 | 3118.5 | ✅ |
| `lambda` | 196.1321 | 196.1320754716981 | 196.1320754716981 | ✅ |
| `ceil(lambda)` | — | —（隐含） | 197 | ✅（查表键） |
| `phi` | 0.186 | 0.186 | 0.186（表档 197） | ✅ |
| `A` (mm²) | —（注：506） | 506 | 506 | ✅ |
| `f` (N/mm²) | 205.0 | 205.0 | 205 | ✅ |
| `sigma` (N/mm²) | 57.682 | 57.68200943516513 | 57.68200943516513 | ✅ |
| `ratio` | 0.2814（tol 0.01） | 0.2813756557812933 | 0.2813756557812933 | ✅（\|Δ\|=2.4e-5） |

代入链（每步都可由上一行复算）：

```text
NG1k = 0.1295 kN/m × 12.0 m                    = 1.5540 kN
area = 1.5 m × 1.05 m / 2                      = 0.7875 m²
NG2k = 0.3×2×0.7875 + 0.16×2×1.5 + 0.01×1.5×12 = 1.1325 kN
NQk  = 2.0 × 0.7875                            = 1.5750 kN
N    = 1.2×(1.5540+1.1325) + 1.4×1.5750        = 5.4288 kN
l0   = 1.155 × 1.50 × 1.8 m                    = 3.1185 m = 3118.5 mm
λ    = 3118.5 / 15.9                           = 196.1320754716981
φ    = 表A.0.6[ceil(196.132…)=197]             = 0.186   （离散档，禁插值）
σ    = 5428.8 N / (0.186 × 506 mm²)            = 57.68200943516513 N/mm²
ratio= 57.68200943516513 / 205                 = 0.2813756557812933
```

> **φ 的关键点**：表是离散档，模块用 `ceil(λ)` 取 197 档；若换成线性插值会得
> ≈0.1870，仍「合格」但依据错。契约因此要求 IR 里显式写 `lookup_mode: "ceil"`，
> 并由独立求值器重算同一档（`docs/r2-calculation-book-contract.md` §3.4）。

## 5. 条款与核对状态

| 条款 | 用途 | 载体 | `status` 字段 | 核对说明 |
|---|---|---|---|---|
| `JGJ 130-2011 5.2.6` | 立杆稳定性 `N/(φA) ≤ f` | `samples/formwork-scaffold/basis.json`（`code/clause/version/text`） | **无** | 公式恒等式，按上式独立复算一致 |
| `JGJ 130-2011 5.2.7` | 轴力设计值 `N=1.2(NG1k+NG2k)+1.4ΣNQk` | 同上 | **无** | 代入链第 5 步 |
| `JGJ 130-2011 5.2.8` | 计算长度 `l0=k·μ·h` | 同上 | **无** | `k=1.155`、`μ=1.5`（表 5.2.8 二步三跨 lb=1.05） |
| `JGJ 130-2011 附录A 表A.0.6` | 稳定系数 φ | `src/speccalc/data/formwork-scaffold.json` → `thresholds.T-JGJ130-phi-table` | **`已核对`** | `verify`：完整 251 档矩阵从原文表图转录，禁止线性插入；锚点 λ=200→0.18 与表一致 |
| `JGJ 130-2011 5.1.6` | `f=205 N/mm²` | `thresholds.T-JGJ130-steel-design` | **`已核对`** | Q235 抗压/抗弯强度设计值 |
| `JGJ 130-2011 附录B 表B.0.1` | φ48.3×3.6 截面特性 | `thresholds.T-JGJ130-section-props` | **`已核对`** | `verify`：A/I/W/i 按 `π/4(D²-d²)`、`π/64(D⁴-d⁴)`、`2I/D`、`√(I/A)` 独立复算吻合（505.5/127083/5261/15.85 四舍五入到 506/127100/5260/15.9） |

**必须如实说明的缺口**：`basis.json` 与器官 `clauses` 表里的**公式条款**只有
`code/clause/version/text(topic)`，**没有** `status` 字段；`text` 是公式摘要，不是规范逐字原文。
因此本门的「条款已核对」口径是：

- 表派生输入（φ、A、i、f）**有** `status=已核对` 与逐条复算说明；
- 公式条款锚点**真实存在**，其恒等式被两条独立路径（器官 + 本页独立重算）复算一致；
- **不宣称**「规范原文已逐字核对」——这需要条款原文仓，超出 R2.0。

R2.1 的硬前置：为公式条款补 `review_status` + `review_ref`；在此之前，
按新契约 `docs/r2-calculation-book-contract.md` §3.5 规则 1，这类行只能落
`blocked(unverified_basis)`——即「不许出数值合格结论」。这是契约与现状之间**真实的差**，
不是文档可修补项。

## 6. 确定性

```console
$ speccalc check formwork-scaffold --input …/calc-example.json --basis …/basis.json --json > a.json
$ speccalc check formwork-scaffold --input …/calc-example.json --basis …/basis.json --json > b.json
$ cmp a.json b.json && sha256sum a.json b.json
9bc5e318d7954d983e93c85f064a4a280b56c49e3d22fa04c88a89f5ab58567c  a.json
9bc5e318d7954d983e93c85f064a4a280b56c49e3d22fa04c88a89f5ab58567c  b.json
```

`--json` 无时间戳、无绝对路径（`subject` 是文件名 `calc-example.json`），与内核契约 §4.3 一致。
契约里的 `book_hash` / `verify_id` 依赖同一性质：**同输入重跑必须同字节**。

## 7. 负例（不合格路径必须真的翻）

```console
$ speccalc check formwork-scaffold --input samples/formwork-scaffold/calc-fail-example.json \
      --basis samples/formwork-scaffold/basis.json
[rejected] M-1.lizhigan_stability — M-1：N=13.7689 kN, φ=0.131, A=506 mm² → σ=207.7199 N/mm² ≤ f=205 N/mm² :: JGJ 130-2011 5.2.6（2011）
合计 1 条，阻断 1 条（ok=0 rejected=1）
# rc = 1
```

| 量 | 期望（`EX-lizhigan-nw-003.json`） | 实跑 | 判定 |
|---|---:|---:|---|
| `NG1k` | 3.3336 | 3.3336 | ✅ |
| `NG2k` | 3.258 | 3.258 | ✅ |
| `NQk` | 4.185 | 4.1850000000000005 | ✅ |
| `N_design` | 13.7689 | 13.76892 | ✅ |
| `lambda` | 235.3585 | 235.35849056603774 | ✅ |
| `phi` | 0.131 | 0.131 | ✅ |
| `sigma` | 207.7199 | 207.7198805177564 | ✅ |
| `ratio` | 1.0133 | 1.013267709842714 | ✅ |
| `verdict` | `fail` | `rejected` | ✅ |

**顺手发现的一个真缺陷（本阶段不修，记录供 R2.1）**：`rejected` 行的文案仍印
`σ=207.7199 N/mm² ≤ f=205 N/mm²`——比较符被硬编码成 `≤`。这正是新契约把
`limit.comparator` 与 `verdict` 分开、并要求代入式由 IR 生成的直接理由：
**结论与人读文案必须同源，否则不合格被写成「≤」也是「有依据」的样子。**

## 8. 本页不宣称的事

- 不宣称 `book` 命令存在；`case init / book build / book verify` 均未实现。
- 不宣称本算例可作送审件：它是仓内**样例**，`discipline` 单一、无工程主体信息。
- 不宣称规范原文已核对（§5 缺口）。
- 不宣称结构安全结论；`not_checks` 固定含 `structural_safety` /
  `code_text_authenticity` / `engineering_judgement`。