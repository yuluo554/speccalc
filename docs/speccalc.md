# speccalc · 内核契约（Stage 1）

> 本页是 `src/speccalc/` 的唯一说明处。契约字段、退出码、目录形状与
> `clauseproof` / `byteproof` / `traceproof` 共用一份 `SKELETON-SPEC`；本页只写
> **speccalc 自己的那一列**（计算书 + 规范条款）。

## 1. 这个产品回答什么

给定构件参数和一本（或多本）规范条文，**算一遍**并输出计算书：
每条结论 = 一个计算项 + 一条规范条款 + 算式与中间量。

它不做的事：不带自己的 CLI、不读时钟、不联网、不修改输入工件。
器官（module）只声明怎么算、拿哪条条款，不决定怎么打印。

## 2. 唯一入口

```text
speccalc list                          # 列出器官（slug / 版本 / 摘要）
speccalc check <slug> --input <file>   # 跑一个器官
speccalc check <slug> --input -        # stdin
speccalc case init --out <file>        # R2.1a：M-1 参数卡 → calculation-case
speccalc book build --case <file> --out <dir>   # R2.1a：case → 暂存 calculation-book
speccalc book verify --case <file> --out <dir>  # R2.1b：独立重算 → 发布最终书/verify/md
speccalc --version
```

R2.1 子命令只覆盖 `formwork-scaffold` 的 M-1（不组合风立杆稳定）+ `calc` 模式：

- `case init` 缺省读 `samples/formwork-scaffold/calc-example.json`，可用 `--from`
  指定参数卡；输出 SI-mm-kN 算例（长度 m→mm），含 `section M-1`、`scenario C1`，
  支持 `--case-id` / `--module-version`；其余模块/模式返回 rc 2。
- `book build` 调器官 M-1 产生记录，把 `evidence.book_line`（公式 readable+IR、
  inputs、intermediates、limit/comparator、ratio、review 元数据）升格为 book 行；
  产品层只做 case/单位精度、行组装、章节、控制工况汇总、哈希与 staging。
- `book build` **只写** `<out>/.staging/<case_id>.book.json`；不写最终
  `<case_id>.book.json`，不产生 `verified/accepted/final`。
- `book verify` 只读 case + 公式 IR + 模块 data（表/常量/阈值/条款），用独立白名单
  IR 求值器逐行重算；**不 import 器官、不调用 `evaluate`、`trusted_book_numbers=false`**。
  integrity（字节哈希）与 recompute（数值）分开报告；条款/单位/覆盖/工况四门
  任一失败不发布。通过后发布 `<case_id>.book.json`（status=verified）+
  `<case_id>.verify.json` + `<case_id>.book.md`；失败只留 staging 书 + 失败 verify。
- 聚合退出码沿用 0/1/2/3：`rejected` / 篡改 / stale / 四门失败 → 1；缺 basis 条款 /
  未核对依据 / IR 或册子结构违约 → 1 或 3（见契约 §5）；非法 case / 不支持模块模式 → 2。
  依据未核对 → 1 且不产半本；契约违约 → 3。
- 同输入两次 `book verify` 的 book/verify/md 字节一致；Markdown 无运行时间戳、
  无绝对路径；`code_text_authenticity` 仍为 not_checks。

器官签名固定：

```python
evaluate(subject: Mapping, basis: Basis) -> Iterable[CalculationRecord]
```

- `subject`：输入 JSON 对象（器官在自己的 `input_fields` 里声明必填键）；
- `basis`：条文库（`Basis`），器官只能通过 `basis.ref(code, clause)` 取依据。

## 3. 计算书（本产品的 record 类型）

| 字段 | 含义 |
|---|---|
| `id` | 稳定键：`<item_id>@<code>:<clause>`（版本不进 id，改版本不改定位） |
| `verdict` | `ok` / `rejected` |
| `message` | 人读结论（含实算值与限值） |
| `basis_ref` | `{code, clause, version, text}` |
| `evidence` | 算式与中间量：`formula` / `input` / `actual` / `limit`…… |

`rejected` 是唯一阻断级；`ok` 只记录，但**同样必须有依据**。

## 4. 三条内核约束（违反即退出码 3）

1. **无依据不得入账**：`ok` 与 `rejected` 一样，`basis` 缺失即 `ContractError`
   ——计算书里「算合格了」本身就是结论，凭空的合格与不合格一样不可复核。
2. **条款三定位字段必填**：`code` / `clause` / `version` 缺一即 `ContractError`
   （缺版本的条款不是依据）。因此本产品**没有「降级」态**：缺版本的依据根本无法入账，
   比 §4.2 的降级更严。
3. **输出确定性**：`--json` 无时间戳、无绝对路径、字段顺序固定；同一输入两次运行字节一致。

## 5. 退出码

| 码 | 含义 | 本产品的触发点 |
|---|---|---|
| 0 | 无阻断性结论 | 全部 `ok` |
| 1 | 存在阻断性结论 | 至少一条 `rejected` |
| 2 | 输入不合法 | 输入文件缺失/非法 JSON/缺 `input_fields` 声明键 |
| 3 | 契约违约 | 无依据入账、条文库版本缺失、条款缺失（`ClauseMissing`）、器官不存在 |

## 6. 加一个器官

```text
src/speccalc/modules/<slug>/__init__.py   # register(Pack(slug=..., version=..., summary=...,
                                          #              input_fields=(...), evaluate=...))
src/speccalc/modules/__init__.py          # 把模块名加进 BUILTIN_MODULES（显式清单）
tests/test_<slug>.py                      # 该器官的无损测试
docs/<slug>.md                            # 输入 / 规则 / 算式 / 输出示例
```

**显式清单而不是扫描**：扫描式加载会把「器官忘了登记」变成静默空跑。

## 7. 过渡期布局（与 SKELETON-SPEC §8 对应）

| 项 | 现状 | 过渡安排 |
|---|---|---|
| 新包 | `src/speccalc/` | 本页所写的新内核；**产品主体** |
| 旧包 | `code/backend/app`（28 个 `.py` / 2593 行） | **legacy：不代表产品主体**。原样保留，器官逐个迁出后再删；与 `src/speccalc` **零依赖关系**（双向 `grep` 实测无命中）。清单、依赖边界与退场前置条件见 `docs/r2-legacy-app-retirement.md` |
| 打包 | `pyproject.toml` 双根：`"" -> code/backend`、`"speccalc" -> src/speccalc` | setuptools 的 `get_package_dir` 按最长前缀回溯，子包解析正确（`pip wheel` 实测：`speccalc/` 下 21 个文件条目，其中 `data/` 6 个器官数据文件 `excavation-monitor.json` / `formwork-scaffold.json` / `hazard-scheme-check.json` / `member-strengthening.json` / `pavement-mqi.json` / `steel-member.json`，解包后 `speccalc list` 能列出 6 个器官 = 数据确实来自包内） |
| `setup.py` | 仍在，`build_py` 钩子把运行期资产铺进 `app/_data/` | **保留一版过渡**（只服务 legacy 旧包）；新器官的 `data/` 由 `package-data` 的 `speccalc = ["py.typed", "data/*.json"]` 收 |

> **legacy 标注（R2.3e）**：`code/backend/app` 及 `python -m app.cli` 是过渡期遗留的旧产品，
> 保留是为了让旧链路仍可运行、旧测试仍可复跑，**不代表 speccalc 的能力范围或交付形态**。
> 新入口只有 `speccalc`；本页 §1–§6 描述的契约只适用于 `src/speccalc/`。
> 退场需单独授权、单独提交/CI/审计（前置条件见 `docs/r2-legacy-app-retirement.md` §5）。

## 8. 示例（已迁入 6 个器官）

```console
$ speccalc list
excavation-monitor           0.1.0      基坑监测数据判读：双控报警（累计/速率/预警比例）+ 频率时效检核
formwork-scaffold            0.1.0      脚手架与模板支架：JGJ 130/162 验算 + 危大分级 + 构造限值核查 + 两张皮一致性
hazard-scheme-check          0.1.0      危大工程专项施工方案合规校核：参数卡 × 29 条规则（深基坑 19 + 高支模 10）
member-strengthening         0.1.0      既有混凝土构件加固：CFRP/粘钢/增大截面/植筋验算 + 方案规则核查 + GB55021 检查单
pavement-mqi                 0.1.0      公路技术状况评定：PCI / 路况等级 / 养护对策 / 路线 MQI（JTG 5210-2018 口径）
steel-member                 0.1.0      钢结构验算：对接/角焊缝、普通/高强螺栓、轴压稳定与长细比（GB 50017-2017）

$ speccalc check no-such --input samples/basis.json
PackMissing: 未注册的器官：no-such          # 退出码 3

$ speccalc check excavation-monitor --input samples/excavation-monitor/zhdq.json \
        --basis samples/basis.json
… 合计 587 条，阻断 5 条（ok=582 rejected=5）   # 退出码 1

$ speccalc check hazard-scheme-check \
        --input samples/hazard-scheme-check/gen-0001-deep-pit.json \
        --basis samples/hazard-scheme-check/basis.json
… 合计 18 条，阻断 3 条（ok=15 rejected=3）    # 退出码 1
```

器官表按 `_workspace/target-map-20261125.tsv` 的 ③speccalc 行逐个补齐，每个器官一页
`docs/<slug>.md`（输入 / 规则 / 输出示例 / 与旧仓的差异）。当前已迁入：

| slug | 溯源 | 文档 |
|---|---|---|
| `excavation-monitor` | 迁自 target-map ③ 行 | [`excavation-monitor.md`](excavation-monitor.md) |
| `formwork-scaffold` | 迁自 target-map ③ 行 | [`formwork-scaffold.md`](formwork-scaffold.md) |
| `hazard-scheme-check` | 迁自 target-map ③ 行 | [`hazard-scheme-check.md`](hazard-scheme-check.md) |
| `member-strengthening` | 迁自 target-map ③ 行 | [`member-strengthening.md`](member-strengthening.md) |
| `pavement-mqi` | 迁自 target-map ③ 行 | [`pavement-mqi.md`](pavement-mqi.md) |
| `steel-member` | 迁自 target-map ③ 行 | [`steel-member.md`](steel-member.md) |