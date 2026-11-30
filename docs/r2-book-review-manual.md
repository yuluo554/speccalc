# R2 计算书 · 非作者复核手册（R2.2c）

> **适用对象**：**未参与** speccalc R2.2a/R2.2b/R2.2c 实现的人。
> **本手册的完成不等于复核通过**：必须由非作者实际执行、逐项记录、签署姓名与日期，
> 并把结论交给审计方。作者本批只交付本手册、只读工具与期望表，**不代签**。
>
> 复核对象：`CF-001-P-2S`（`member-strengthening` / CFRP `cfrp_beam_flexure`，
> 双工况 C1/C2，`provenance.synthetic=true`，自编算例，非真实工程）。

---

## 1. 角色与前置

| 项 | 要求 |
|---|---|
| 复核人 | **不得**是本批（R2.2c）或 R2.2a/R2.2b 的实现作者；须能独立签字 |
| 独立性 | 不得沿用作者给的“结论”，只接受本手册命令的实测输出与你自己算出的数 |
| 复核期间 | **不改代码**、不改 `samples/**`、不改任何历史产物（book/verify/md/case） |
| 篡改抽查 | 只在**仓外**目录（`%TEMP%` 或等价临时目录）做；失败样本**不得写回产品仓** |
| 记录 | 复核人姓名、复核日期、复核时 `HEAD`、CI run id/URL（见 §2.4） |
| 结论 | 逐项 PASS/FAIL + 未解问题；**手册完成 ≠ 复核通过** |

开工前先填这一行（复核结束再抄进 §8）：

```text
复核人：__________  复核开始：____-__-__  复核 HEAD：__________  CI run：__________
```

---

## 2. 环境与基线

### 2.1 仓库与环境

| 项 | 值 |
|---|---|
| 仓库 | `D:\ProgramData\zcode\speccalc`（审计侧用**全新 clone**，路径可不同） |
| 分支 | `main` |
| Python | ≥ 3.10（本批实测 3.12.10） |
| 安装 | `python -m pip install -e ".[dev]"`（`jsonschema` 在 dev 依赖内，复核工具需要它） |

> 若 `speccalc` 不在 PATH，可用等价入口 `python -m speccalc.cli <子命令…>`
> （从仓库根执行；`src/` 已按 editable 安装时可直接用 `speccalc`）。

### 2.2 基线（R2.2b 发布基线）

复核针对的是**已发布的 R2.2b 产物**，其内容哈希固定；`HEAD` 可以更靠后，但
§2.3 的四个文件哈希与三个标识**必须逐字不变**。

```console
$ git rev-parse HEAD && git rev-parse origin/main
72bb6d907c6b8ab1701f0b15db2588e845d0f761     # R2.2b 基线
72bb6d907c6b8ab1701f0b15db2588e845d0f761     # 两者必须相等

$ git branch --show-current
main

$ git status --porcelain | wc -l
0                                              # dirty=0

$ ls samples/member-strengthening | wc -l
6                                              # list=6（M-1/CFRP 参数卡与样例）
```

### 2.3 期望哈希与标识（不得改写）

| 文件 | sha256 |
|---|---|
| `CF-001-P-2S.case.json` | `e25cf48149da24dd1b9c1c2338dab632bbcd35f79b8630bc4020ce8459963308` |
| `CF-001-P-2S.book.json` | `98cc75e716e3bbbf830d544c56e4cfba8b27995cda92c655a649777711af658e` |
| `CF-001-P-2S.verify.json` | `29dd16beba3406c19fc00c1b10d56c2b611cc77df9de259d3ccd26f33a5989af` |
| `CF-001-P-2S.book.md` | `6eb2f2fe3eb5899f3b81c4edbd9a588fc224110aadec1ba14851961e6677879a` |

| 标识 | 值 |
|---|---|
| `book_hash` | `sha256:96e728c25691eefec97888d1be84af6f6628240d8b2c5b356198ce048513a248` |
| `case_content_hash` | `sha256:9cf86a44c8ae6011c0c063212c788a89a78873dc72d4acf13a4fdafd219f7f8e` |
| `verify_id` | `verify:CF-001-P-2S@sha256:96e728c25691` |

独立核对（任何目录执行；只读）：

```console
$ sha256sum samples/r2-member-strengthening-2s/CF-001-P-2S.*
```

### 2.4 CI 与测试基线

```console
$ python -m pytest -q -m "not packaging"
1895 passed, 1 skipped, 2 deselected        # R2.2c 期望数（R2.2b 基线为 1856 passed）
```

判定：`failed` 必须为 0；`skipped=1`、`deselected=2` 必须与上表一致（这两个数变了
说明有测试被跳过/被标记，属 FAIL）。`passed` 只允许因**新增测试**而增加，不得减少。

CI run 检查方法（任一）：

```console
$ gh run list --branch main --limit 5          # 取最新 success 的 run id
$ gh run view <run_id> --json jobs --jq '.jobs[] | {name, conclusion}'
```

期望：最近一次推送的 run **5/5 job success**（`test (ubuntu-24.04 / py3.10)`、
`test (ubuntu-24.04 / py3.12)`、`test (windows-latest / py3.10)`、
`test (windows-latest / py3.12)` 与 packaging job）。

---

## 3. 复现命令（逐条执行，核对期望输出与 rc）

以下命令**必须从仓库根**执行，且 `--from` **必须用仓库相对路径**
（case 会把该字符串写进 `provenance`；用绝对路径会改变 `case_content_hash`）。
`<review-dir>` 取**仓外**目录（例：`$(mktemp -d)`；Windows 用 Git Bash 或把
`/tmp/...` 换成 `%TEMP%\...`）。

### 3.0 准备目录

```console
$ REVIEW=$(mktemp -d)
$ echo "$REVIEW"
/tmp/…                       # 记下这个路径，下文用 $REVIEW
```

### 3.1 生成 case

```console
$ speccalc case init --from samples/member-strengthening/cfrp-case-cf-001-p-2s.json \
    --module member-strengthening --out "$REVIEW/CF-001-P-2S.case.json"
case init: <review-dir>/CF-001-P-2S.case.json（case_id=CF-001-P-2S）
rc=0
```

期望：`$REVIEW/CF-001-P-2S.case.json` 的 sha256 =
`e25cf48149da24dd1b9c1c2338dab632bbcd35f79b8630bc4020ce8459963308`。

### 3.2 组装计算册（只写暂存）

```console
$ speccalc book build --case "$REVIEW/CF-001-P-2S.case.json" --out "$REVIEW"
book build :: book:CF-001-P-2S
暂存: .staging/CF-001-P-2S.book.json
CFRP 计算行 8 条（ok=8/rejected=0）；book status=computed；仅暂存，未发布
rc=0
```

期望：只新增 `.staging/CF-001-P-2S.book.json`；暂存书 `status=computed`，
`summary={lines_total:8,numeric:0,check:6,narrative:2,ok:8,rejected:0,blocked:0}`。
暂存书与最终书的 `book_hash` 相同（`status`/`integrity` 不在哈希覆盖内），
但**文件字节不同**（`status` 字段不同），不要用文件 sha256 比较两者。

### 3.3 独立重算并发布（通过才发布）

```console
$ speccalc book verify --case "$REVIEW/CF-001-P-2S.case.json" --out "$REVIEW"
book verify :: book:CF-001-P-2S
verify_id: verify:CF-001-P-2S@sha256:96e728c25691
结论: passed（exit_code=0）
已发布: CF-001-P-2S.book.json / CF-001-P-2S.verify.json / CF-001-P-2S.book.md
verify passed：已发布 CF-001-P-2S.book.json（status=verified）+ CF-001-P-2S.verify.json + CF-001-P-2S.book.md；staging 书保留供复核
rc=0
```

期望（逐项核对，任一项不符即 FAIL）：

| 项 | 期望值 |
|---|---|
| 四文件 sha256 | 与 §2.3 完全一致（case/book/verify/md） |
| `book.status` | `verified` |
| `book_hash` | `sha256:96e728c25691eefec97888d1be84af6f6628240d8b2c5b356198ce048513a248` |
| `case_content_hash` | `sha256:9cf86a44c8ae6011c0c063212c788a89a78873dc72d4acf13a4fdafd219f7f8e` |
| `verify_id` | `verify:CF-001-P-2S@sha256:96e728c25691` |
| `verify.verdict` / `exit_code` | `passed` / `0` |
| `integrity.status` / `recompute.status` | `match` / `match`（**两个独立对象都要 match**） |
| `clauses`/`units`/`coverage`/`scenarios` | 四门全 `pass` |
| `summary` | `{lines_total:8, numeric:0, check:6, narrative:2, ok:8, rejected:0, blocked:0}` |
| 控制行 C1 | `C1-CF1.cfrp_xi_limit@GB 50367-2013:10.2.2`（max_ratio `0.8763530801108214`） |
| 控制行 C2 | `C2-CF1.cfrp_flexure@GB 50367-2013:10.2.3`（max_ratio `0.9835115608331098`） |
| 总控制工况 | `C2`（`governing=true`；C1 为 `false`） |
| 行级 `governing.is_governing` | **只有** `C1-CF1.cfrp_xi_limit@…10.2.2` 与 `C2-CF1.cfrp_flexure@…10.2.3` 为 `true` |
| `not_checks` | `structural_safety` / `code_text_authenticity` / `engineering_judgement` |

一次取全部机器可读项（只读）：

```console
$ python tools/review_book.py \
    --case "$REVIEW/CF-001-P-2S.case.json" \
    --book "$REVIEW/CF-001-P-2S.book.json" \
    --verify "$REVIEW/CF-001-P-2S.verify.json" --json
```

期望：`"status": "pass"`、`"exit_code": 0`、`"read_only": true`、
36 个 `checks` 全部 `"status": "pass"`、`reviewer` 为空字符串。

> 工具**只对账**：它不调用 `book build`/`book verify`/器官求值，也不把书里的数值
> 当“正确性”依据——数值期望全部来自 `docs/r2-cfrp-expected-values.json`。
> 它**不构成签字**：`reviewer` 字段只是回显你传入的 `--reviewer`，不是背书。

---

## 4. 独立数值复核工作表

### 4.1 输入（`cfrp-case-cf-001-p-2s.json`，两工况相同的基础值）

`b=250`、`h=500`、`fc0=14.3`、`As0=1520`、`fy0=360`、`Afe=101`、`Ecf=240000`、
`M0k=0`、`ff=2300`、`εf=0.01`、`as=35`、`ξb=0.518`、`Es=200000`；C1 `M=180`，
C2 `M=240`（`overrides.m_design=240`）。

### 4.2 公式链（GB 50367-2013）

```text
h0        = h − as                                    = 465 mm
a_fc_b    = α1·fc0·b                                  = 3575 N/mm        (α1=1.0)
t_net     = fy0·As0                                   = 547200 N
k_coupling= ff·Afe/εf                                 = 2.323e7 N
b_coef    = t_net − k_coupling·(εcu+εf0)              = 470541 N         (εcu=0.0033, εf0=0)
c_coef    = 0.8·k_coupling·εcu·h                      = 3.06636e7 N·mm
quadratic : a_fc_b·x² − b_coef·x − c_coef = 0
disc      = (b_coef/a_fc_b)² + 4·(c_coef/a_fc_b)      = 51632.71066015943 mm²
x         = ((b_coef/a_fc_b) + √disc)/2               = 179.42409144534952 mm
ψf        = (0.8·εcu·h/x − εcu − εf0)/εf              = 0.4056871584895591   (≤1.0，未封顶)
Mu        = a_fc_b·x·(h − x/2) − fy0·As0·(h − h0)     = 244023567.75216916 N·mm
                                                      = 244.02356775216916 kN·m
ξb,f      = 0.85·ξb                                   = 0.4403              (式10.2.2)
ξb,f·h0   = 0.4403×465                                = 204.73950000000002 mm
x0        = t_net/a_fc_b                              = 153.06293706293707 mm
Mu0       = a_fc_b·x0·(h0 − x0/2)                     = 212569980.41958043 N·mm
                                                      = 212.56998041958042 kN·m
increase  = Mu/Mu0 − 1                                = 0.14796815274905795 (≤0.4)
```

越限比：比较符 `>=` 取「限值/结果」（需求/能力），`<=` 取「结果/限值」。

### 4.3 C1 / C2 期望值（对账用）

| 行 | 类型 | result | limit | 比较符 | ratio | 结论 |
|---|---|---|---|---|---|---|
| C1 `cfrp_flexure` | check | 244.02356775216916 kN·m | 180.0 kN·m | `>=` | `0.7376336706248323` | ok |
| C1 `cfrp_xi_limit` | check | 179.42409144534952 mm | 204.73950000000002 mm | `<=` | `0.8763530801108214` | ok |
| C1 `cfrp_capacity_increase` | check | 0.14796815274905795 | 0.4 | `<=` | `0.36992038187264487` | ok |
| C2 `cfrp_flexure` | check | 244.02356775216916 kN·m | 240.0 kN·m | `>=` | `0.9835115608331098` | ok |
| C2 `cfrp_xi_limit` | check | 179.42409144534952 mm | 204.73950000000002 mm | `<=` | `0.8763530801108214` | ok |
| C2 `cfrp_capacity_increase` | check | 0.14796815274905795 | 0.4 | `<=` | `0.36992038187264487` | ok |

要点：C2 只把 `M` 由 180 提到 240，`Mu`/`x`/`ψf`/`Mu0`/`increase` 不变；
C2 的 flexure 越限比 0.9835 > C1 的 xi 越限比 0.8764，故**总控制工况为 C2**。

### 4.4 复核人必须自己算的部分（不得从书里抄）

用独立计算器或手算，至少复算并记录下列 5 项，与 §4.3 比对：

| # | 复算项 | 你的结果 | 与期望差（绝对值/相对值） | PASS/FAIL |
|---|---|---|---|---|
| 1 | `x` = ((b/a)+√disc)/2 | __________ | __________ | ______ |
| 2 | `ψf` = (0.8·εcu·h/x−εcu)/εf | __________ | __________ | ______ |
| 3 | `Mu` = a·x·(h−x/2) − fy·As·(h−h0) | __________ | __________ | ______ |
| 4 | C1 ratio = 180/Mu | __________ | __________ | ______ |
| 5 | C2 ratio = 240/Mu | __________ | __________ | ______ |

判定：全精度比对用 `abs/rel ≤ 1e-9`；与**源仓手工计算书**的 5 位有效数字真值
比对用相对容差 `±0.5%`（`tolerance=0.005`）。

### 4.5 期望值的可追溯来源（不是从书里抄的）

| 来源 | 位置 | 取值 |
|---|---|---|
| 源仓手工计算书 | `data/cases/workings/flexure_workings.md`「一、CFRP 布加固三例 · CF-001 一次受力正向例（M0=0）」 | 步骤 3–6：x=179.42、ψf=0.4057、Mu=244.02、ξb,f·h0=204.74、Mu0=212.57、提高 14.8% |
| 源仓真值表 | `data/cases/flexure_cases.json` → `case_id=CF-001-P` → `expected` | `Mu_kNm=244.02` / `x_mm=179.42` / `psi_f=0.4057` / `tolerance=0.005` |
| 器官常量 | `src/speccalc/data/member-strengthening.json` | `eps_cu=0.0033`、提高幅度上限 `0.4` |
| 公式 | GB 50367-2013 式(10.2.3-1~4)、式(10.2.2)、式(10.2.10) | 见 §4.2 |

> 源仓指 `10-06-structural-strengthening-checker`（审计侧路径可不同）。
> 复核时若源仓不在本机，`data/cases/flexure_cases.json` 的 4 个数值
> （244.02 / 179.42 / 0.4057 / 0.005）仍按本手册 §4.5 表格核对，并在 §8
> 「未解问题」注明“源仓未在本机，仅按手册抄录值比对”。

---

## 5. 条款核对（6 条入册条款）

### 5.1 器官 data 中的复核元数据

`samples/r2-member-strengthening-2s/CF-001-P-2S.book.json` 每行 `basis` 必须满足：

```text
review_status = "verified"
reviewed_on   = "2026-10-05"
review_ref    = "gb50367-2013.json#GB50367-2013-<clause_no>（status=已核对，checked_date=2026-10-05，channel=建标库(jianbiaoku.com)）"
```

入册 6 条（`clause_refs` 的并集必须**正好**是这 6 条，不多不少）：

```text
GB50367-2013-10.2.1   10.2.2   10.2.3   10.2.4   10.2.8   10.2.10
```

只读核对命令：

```console
$ python -c "import json;b=json.load(open('samples/r2-member-strengthening-2s/CF-001-P-2S.book.json',encoding='utf-8'));print(sorted({r for l in b['lines'] for r in l['clause_refs']}))"
['GB50367-2013-10.2.1', 'GB50367-2013-10.2.10', 'GB50367-2013-10.2.2', 'GB50367-2013-10.2.3', 'GB50367-2013-10.2.4', 'GB50367-2013-10.2.8']

$ python -c "import json;d=json.load(open('src/speccalc/data/member-strengthening.json',encoding='utf-8'));[print(k,v['review_status'],v['reviewed_on']) for k,v in d['clauses'].items() if k.startswith('cfrp.10.2') and 'review_status' in v]"
cfrp.10.2.1 verified 2026-10-05
cfrp.10.2.2 verified 2026-10-05
cfrp.10.2.3 verified 2026-10-05
cfrp.10.2.4 verified 2026-10-05
cfrp.10.2.8 verified 2026-10-05
cfrp.10.2.10 verified 2026-10-05
```

### 5.2 回溯源仓条款库

源仓 `data/knowledge/clauses/gb50367-2013.json` 中 6 条必须为：

```text
status       = "已核对"
source.checked_date = "2026-10-05"
source.channel      = "建标库(jianbiaoku.com)…"
```

核对命令（源仓根执行）：

```console
$ python -c "import json;d=json.load(open('data/knowledge/clauses/gb50367-2013.json',encoding='utf-8'));[print(c['clause_id'],c['status'],c['source']['checked_date'],c['source']['channel']) for c in d if c['clause_id'] in {'GB50367-2013-10.2.1','GB50367-2013-10.2.2','GB50367-2013-10.2.3','GB50367-2013-10.2.4','GB50367-2013-10.2.8','GB50367-2013-10.2.10'}]"
```

期望：6 行全部 `已核对 2026-10-05 建标库(jianbiaoku.com)在线全文[附条文说明]`。

### 5.3 待核对条款不得进入计算路径

`JGJ145-2013-6.3` 仍是**待核对**，只作为熔断留痕记录，**不得**出现在本书/verify 的
任何 `basis`/`clause_refs` 中：

```console
$ python -c "import json;b=json.load(open('samples/r2-member-strengthening-2s/CF-001-P-2S.book.json',encoding='utf-8'));v=json.load(open('samples/r2-member-strengthening-2s/CF-001-P-2S.verify.json',encoding='utf-8'));t=json.dumps({'b':b,'v':v},ensure_ascii=False);print('JGJ145-2013-6.3' in t)"
False

$ python -c "import json;d=json.load(open('src/speccalc/data/member-strengthening.json',encoding='utf-8'));print(d['clause_inventory']['pending'], d['clause_inventory']['selected_pending'])"
['JGJ145-2013-6.3'] []
```

---

## 6. 结构 / 口径检查

### 6.1 口径（「少说」是诚实，不是缺项）

| 检查 | 期望 |
|---|---|
| 行数 | 8 行 = 6 `check` + 2 `narrative`（C1/C2 各 3 check + 1 narrative） |
| 章节 | 4 个：`C1-CF1`(check)、`C1-CF2`(narrative)、`C2-CF1`(check)、`C2-CF2`(narrative) |
| `summary.numeric` | `0` —— 本切片没有 `numeric` 行，**不得**把 check 改写成 numeric 充数 |
| `narrative` 行 | 只允许 `formula.readable` + 说明；**不得**有 `result`/`limit`/`ratio` |
| `not_checks` | 三项：`structural_safety` / `code_text_authenticity` / `engineering_judgement` |
| Markdown | 无运行时间戳、无盘符/POSIX 绝对路径（`2026-10-05` 这类**复核日期**不算时间戳） |

### 6.2 `book impact`（只读依赖报告）期望集

```console
$ speccalc book impact --case samples/r2-member-strengthening-2s/CF-001-P-2S.case.json ^
    --book samples/r2-member-strengthening-2s/CF-001-P-2S.book.json --param <param>
```

| `--param` | affected | 说明 |
|---|---:|---|
| `m_design` | 1 | 只 C1 flexure；C2 因命中 override 整体跳过（`skipped_overrides`） |
| `afe_cfrp` | 6 | C1/C2 的 flexure + xi 直接命中，capacity 经上游 Mu 传导 |
| `xi_b` | 2 | 只 C1/C2 的 xi_limit |
| `h_depth` | 6 | 6 条 check 行；两条 narrative 记 `narrative_only` |
| `ecf_cfrp` | 0 | 出现在 `depends_on` 但不在实际求值子树内 |
| `es_rebar` | 0 | 同上；两条 narrative 记 `narrative_only` |

边界：`book impact` **只读**——不写文件、不改书、**不构成局部更新许可**；
改参数仍须整册 `book build` + `book verify` 重跑。

### 6.3 只读复核工具：36 个复核项

用法：

```console
$ python tools/review_book.py --case <case> --book <book> --verify <verify> ^
    [--expected docs/r2-cfrp-expected-values.json] [--dir <review-dir>] ^
    [--reviewer <name>] [--json]
```

退出码：`0`=全部通过；`1`=任一项不通过（输出 item + expected/actual）；
`2`=输入不合法/文件缺失/schema 失败/期望表自相矛盾。**未检查不会写成通过**。

| # | check id | 断言 |
|---:|---|---|
| 1 | `identity.case` | case/册/器官的 `case_id`、`book_id`、`module`、版本与期望表一致 |
| 2 | `identity.published_hashes` | 独立重算的 case/book 哈希 = 期望表登记的**已发布**哈希（这本册子是不是那一本） |
| 3 | `integrity.case_content_hash` | 整份 case 独立重算 = 册内声明 = verify 重算（未 stale） |
| 4 | `integrity.book_hash` | `lines(排序)+sections+summary+scenarios` 独立重算 = 册内声明 = verify 三处记录 |
| 5 | `integrity.line_hashes` | 逐行 `canonical_json` 重算 = 册内 `line_hashes`；无缺漏/多余 |
| 6 | `integrity.verify_id` | `verify:<case_id>@sha256:<book_hash 前 12 位>` 由重算哈希构成 |
| 7 | `status.book_verified` | `book.status == verified` |
| 8 | `status.verify_passed` | `verdict=passed`、`exit_code=0`、`reasons=[]` |
| 9–12 | `gate.clauses` / `gate.units` / `gate.coverage` / `gate.scenarios` | 四门各自 `status=pass` |
| 13 | `not_checks.set` | 三项齐全、无改写/夹带 |
| 14 | `structure.summary` | 册级与 verify 汇总都等于 `{8,0,6,2,8,0,0}` |
| 15 | `structure.sections` | 4 章节的 ID/kind/line_keys 顺序一致 |
| 16 | `structure.line_keys` | 8 行的 line_key/section/item/kind/工况一致 |
| 17 | `structure.narrative` | narrative 无 `result/limit/ratio`，`warnings` 含 `activated=false` |
| 18 | `structure.scenarios` | C1/C2 控制行、`max_ratio`、`governing`、`verdict`、label；verify 的 governing 期望/实测均为 `["C2"]` |
| 19 | `structure.governing_lines` | `is_governing=true` 仅 C1-xi 与 C2-flexure 两行 |
| 20 | `clauses.review_metadata` | 6 条 `basis` 的 `review_status/review_ref/reviewed_on`；`clause_refs` 并集恰为 6 条 |
| 21 | `clauses.forbidden_absent` | 待核对条款 `JGJ145-2013-6.3` 不出现在 book/verify |
| 22 | `numeric.C1.cfrp_flexure` | C1 flexure 的 result/limit/比较符/ratio/verdict/governing |
| 23 | `intermediates.C1.cfrp_flexure` | C1 flexure 的 14 个中间量（h0…mu） |
| 24 | `numeric.C1.cfrp_xi_limit` | C1 xi 行的 result/limit/比较符/ratio/verdict/governing |
| 25 | `intermediates.C1.cfrp_xi_limit` | C1 xi 行的 8 个中间量（含 ξb,f、ξb,f·h0） |
| 26 | `numeric.C1.cfrp_capacity_increase` | C1 提高幅度行的 result/limit/比较符/ratio/verdict/governing |
| 27 | `intermediates.C1.cfrp_capacity_increase` | C1 提高幅度行的 8 个中间量（含 Mu0、increase） |
| 28 | `numeric.C2.cfrp_flexure` | C2 flexure（limit=240）同上 |
| 29 | `intermediates.C2.cfrp_flexure` | C2 flexure 的 8 个中间量 |
| 30 | `numeric.C2.cfrp_xi_limit` | C2 xi 行同上 |
| 31 | `intermediates.C2.cfrp_xi_limit` | C2 xi 行的 8 个中间量 |
| 32 | `numeric.C2.cfrp_capacity_increase` | C2 提高幅度行同上 |
| 33 | `intermediates.C2.cfrp_capacity_increase` | C2 提高幅度行的 8 个中间量 |
| 34 | `hygiene.markdown` | Markdown 存在、无时间戳、无盘符/POSIX 绝对路径 |
| 35 | `hygiene.directory` | 发布目录只有 `<case_id>.{case,book,verify}.json` + `.book.md`（+ `.staging/`） |
| 36 | `readonly.self` | 运行前后三个输入文件的 sha/size/mtime 与目录条目**完全未变**（只读自证） |

---

## 7. 篡改抽查（必须自己做一次）

目的：证明「integrity 与 recompute 是两个独立对象」——**只改数值并重封**能让
`integrity=match`，但 `recompute=mismatch` 仍会拦住它，且**不发布**最终书。

### 7.1 在仓外目录做

```console
$ T=$(mktemp -d)
$ mkdir "$T/.staging"
$ cp "$REVIEW/CF-001-P-2S.case.json" "$T/"
$ cp "$REVIEW/.staging/CF-001-P-2S.book.json" "$T/.staging/"
```

### 7.2 改一个中间量 +0.01 并重封

把下面存成 `$T/reseal.py`（**仓外**），然后执行
`python "$T/reseal.py" "$T/.staging/CF-001-P-2S.book.json"`：

```python
import hashlib, json, sys, unicodedata
from pathlib import Path

def canon(d):
    return unicodedata.normalize(
        "NFC", json.dumps(d, ensure_ascii=False, sort_keys=True, separators=(",", ":")))

def sha(t):
    return hashlib.sha256(t.encode("utf-8")).hexdigest()

path = Path(sys.argv[1])
book = json.loads(path.read_text(encoding="utf-8"))
line = next(l for l in book["lines"] if l["item_id"] == "cfrp_flexure")
for item in line["intermediates"]:
    if item["id"] == "x":
        item["value"] += 0.01                      # 只改一个中间量

# 重封：逐行哈希 + book_hash（覆盖 lines/sections/summary/scenarios）
book["integrity"]["line_hashes"] = [
    {"line_key": l["line_key"], "sha256": sha(canon(l))} for l in book["lines"]]
book["integrity"]["book_hash"] = "sha256:" + sha(canon({
    "lines": sorted(book["lines"], key=lambda i: i["line_key"]),
    "sections": book["sections"], "summary": book["summary"],
    "scenarios": book["scenarios"]}))
path.write_text(json.dumps(book, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
```

### 7.3 跑 verify，核对四件事

```console
$ speccalc book verify --case "$T/CF-001-P-2S.case.json" --out "$T"
...
结论: failed（exit_code=1）
rc=1
```

| 必须成立 | 期望 |
|---|---|
| `verify.integrity.status` | `match`（重封成功，篡改检测**不**报警） |
| `verify.recompute.status` | `mismatch`（独立求算抓住 `x` 被改） |
| rc | `1` |
| 是否发布 | **未发布**：`%T%` 下**没有** `CF-001-P-2S.book.json` / `.book.md`，只有失败 verify |
| `mismatched_line_keys` | 含 `C1-CF1.cfrp_flexure@GB 50367-2013:10.2.3` |

记录实际 `first_divergence`（在失败 verify 的 `reasons[].message` 里）：

```console
$ python -c "import json;v=json.load(open('$T/CF-001-P-2S.verify.json',encoding='utf-8'));print([r['message'] for r in v['reasons'] if r['code']=='recompute_mismatch'])"
['first_divergence=intermediates.x.value: book=179.4340914453495, recomputed=179.42409144534955']
```

> 上例为 2026-11-30 Windows/py3.12 实测值（末位可能因平台浮点实现略有差异，
> 以你机器上的实测为准，记进 §8；**不要求**与上例逐字相同，只要求
> `first_divergence=intermediates.x.value` 指向被改的那个中间量）。

复核人记录：`first_divergence = __________________________________`

### 7.4 收尾

失败样本只留在 `%T%`，**不得**复制回产品仓；抽查结束后可整体删除 `%T%`。

---

## 8. 结论、签字与边界

### 8.1 逐项结论（逐行填 PASS/FAIL，不得留空）

| # | 复核项 | 结论 | 证据/备注 |
|---:|---|---|---|
| 1 | §2 基线与哈希（HEAD/branch/dirty/list=6、四文件 sha、三标识） | ______ | |
| 2 | §2.4 测试基线（failed=0、skipped=1、deselected=2） | ______ | |
| 3 | §2.4 CI 5/5 success | ______ | run id：__________ |
| 4 | §3.1 `case init` rc=0 且 case 哈希一致 | ______ | |
| 5 | §3.2 `book build` rc=0，只写 staging，summary 正确 | ______ | |
| 6 | §3.3 `book verify` rc=0，四文件哈希与 §2.3 一致 | ______ | |
| 7 | §3.3 四门全 pass、integrity/recompute 双 match | ______ | |
| 8 | §3.3 控制行/总控制工况/governing 标记正确 | ______ | |
| 9 | §4 独立数值复算（x/ψf/Mu/两个 ratio，5 项） | ______ | 你的 5 项见 §4.4 |
| 10 | §5 六条条款元数据可回溯，JGJ145 不在计算路径 | ______ | |
| 11 | §6 结构/口径（8=6+2、4 章节、numeric=0、narrative 无 result） | ______ | |
| 12 | §6.2 `book impact` 期望集（1/6/2/6/0/0） | ______ | |
| 13 | §6.3 `tools/review_book.py` rc=0、36/36 PASS | ______ | |
| 14 | §7 篡改抽查：integrity=match、recompute=mismatch、rc=1、未发布 | ______ | first_divergence 见 §7.3 |

### 8.2 签字

```text
复核人（非作者）：____________________     日期：____-__-__
复核 HEAD：__________________             CI run：__________ (URL: ____________________)
结论：□ 全部 PASS   □ 存在 FAIL（见 §8.3）
```

> **手册的完成不等于复核通过**。只有本页被非作者实际填满、签署，并连同
> `tools/review_book.py` 的 `--json` 输出一起交给审计方，才算“复核记录”。
> 作者不会、也不应代签。

### 8.3 未解问题与边界（如实记录，不要抹平）

- 本切片**只覆盖** CFRP `cfrp_beam_flexure` 的 `CF-001-P`（单工况）与
  `CF-001-P-2S`（双工况）；`steel_plate` / `section_enlarge` / `post_rebar` 未接入计算册。
- 只支持 **`M0=0` 一次受力**分支；`M0>0` 的二次受力 αf 查表路径未进入本切片 IR
  （narrative 行 `activated=false` 即此含义）。
- 不覆盖多层折减 `nf/tf`、剪切加固、施工阶段验算。
- `not_checks` 三项**始终不在本产品证明范围**：`structural_safety`（结构安全）、
  `code_text_authenticity`（规范原文真伪；`basis.text` 只是摘要，不是逐字原文）、
  `engineering_judgement`（工程判断）。
- `JGJ145-2013-6.3` 仍待核对；本切片不宣称“原文已核对”或“送审级”。
- 复核工具只做**对账**（book ↔ 独立期望表），不是独立求值器；真正的独立重算由
  `book verify` 的白名单求值器完成，本工具验证的是“它确实跑过且结果自洽，
  且册子仍是期望表所描述的那一本”。

未解问题（复核人填写）：

```text
____________________________________________________________________________
____________________________________________________________________________
```