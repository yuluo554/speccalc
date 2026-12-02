# 契约（R3.1 未改 JSON 结构）

架构重写只改代码组织与导入路径；以下模型、字段、判定与退出码与重写前逐项一致。
机器 schema 见 [schemas/](schemas/)。

## 退出码

`0` 无阻断 / `1` 有阻断或交付门未过 / `2` 输入不合法 / `3` 契约违约。
优先级：3 > 2 > 1 > 0。契约违约包括：无条款依据入账、条款字段为空、器官/规则包缺失或版本不符。

## `check` 报告

```
speccalc check <slug> --input <file|-> [--basis <file>] [--json]
```

`--json` 输出字段：`product / organ / organ_version / subject / summary / records`。
每条 `records[]`：`id / item_id / verdict / message / basis_ref / evidence`。
`basis_ref` 必须同时有 `code / clause / version`（`ok` 也一样）；`id = item_id@code:clause`。
文本输出末行：`合计 N 条，阻断 M 条（ok=A rejected=B）`。

| 器官 | 必填输入字段 |
|---|---|
| `excavation-monitor` | `project`, `points` |
| `formwork-scaffold` | `mode`, `case_id` |
| `hazard-scheme-check` | `case_id`, `category`, `cards` |
| `member-strengthening` | `mode`, `case_id` |
| `pavement-mqi` | `project`, `minimum_grade`, `segments`, `coefficients` |
| `steel-member` | `module`, `case_id`, `params`, `forces`, `design_values` |

条文库缺省为空 → 器官取不到条款 → rc 3；本产品没有「无依据降级」路径。

## 计算册三件套

| 对象 | schema_version | 作用 |
|---|---|---|
| calculation-case | `speccalc.r2.case/1` | 算什么：参数、单位、规范版本、章节、工况 |
| calculation-book | `speccalc.r2.book/1` | 算出了什么：行、公式 IR、代入、中间量、依据、结论 |
| book-verify | `speccalc.r2.verify/1` | 能否被第三人重算：完整性 + 数值 + 四门 |

- `case init` 由参数卡生成 SI-mm-kN 算例；支持脚手架 M-1 与 CFRP 受弯加固。
- `book build` 只写 `<out>/.staging/<case_id>.book.json`；`status` 为 `computed` 或 `failed`。
- `book verify` 通过才发布 `<case_id>.book.json`（status=verified）+ `.verify.json` + `.book.md`；失败只写失败 verify，不留最终 book/md。
- `verify_id = verify:<case_id>@sha256:<final_book_hash 前 12 位>`。
- `integrity.scope` 恒为 `tamper_detection_only`；数值正确性由 `recompute` 独立求值器证明。
- 状态枚举只有 `computed / verified / failed / refused`；没有 `accepted/final`。
- `case_content_hash` 不等即 stale（rc 1），不得复用旧输出。
- 发布目录白名单：`*.book.json` / `*.verify.json` / `*.book.md` 与 `.staging/` 内同名书。

四门：`clauses`（依据齐备且版本匹配）、`units`（单位/量纲）、
`coverage`（章节齐套）、`scenarios`（控制工况与最大越限比）。任一不过不得 verified。

## `book impact`

只读分析参数变更影响的计算行：`affected_line_keys / direct_line_keys / via_upstream /
skipped_overrides / narrative_only`。按行 `formula.ir` 与 `intermediates[].expr`
实际求值子树统计；`depends_on/inputs` 只是上下文台账，不构成本报告口径。
改参数仍须整册重建 + 重验。
