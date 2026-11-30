# R2.2b · `book impact`（只读受影响行报告）

> 只读报告：**不写 staging、不改最终书、不产生新文件**；也不构成“增量更新”
> 或“局部改书”的许可。改任何参数仍须**整册** `book build` + `book verify`。
> 本页只覆盖 R2.2b 已实现的 `member-strengthening` / `CF-001-P-2S` 切片。

## 1. 入口

```console
speccalc book impact --case <case.json> --book <book.json> --param <param_id> [--json]
```

- `--book` 必须是绑定当前 `case_content_hash` 的书（staging 或最终书均可）；
  书与 case 不匹配（stale）→ rc 2，不做分析。
- `--param` 必须是 case 已声明参数，否则 rc 2。
- 成功 rc 0；输出不含时间戳、绝对路径或随机量，同输入两次字节一致。

## 2. 依赖口径（按 IR 实际求值，不按 `inputs` 全表）

1. 从行 `formula.ir` 与 `intermediates[].expr` 收集 `param` 节点与 `line` 节点；
   `intermediate` 节点按其 `expr` 递归展开。
2. 参数影响该行 ⇔ 出现在该行的 **result 子树**（`check` 的 `lhs`、`numeric` 的根）
   或 **limit 子树**（`check` 的 `rhs`）。limit/ratio/verdict 可能因此翻转。
3. `line` 节点只传导**上游行的 result 子树**依赖；上游的 `limit`/`ratio` 不传导。
   支持传递闭包（上游 result 又引用更上游时继续传导）。
4. 某工况 `overrides` 了该参数时，该工况的行整体跳过，记入
   `skipped_overrides[{scenario_id,param_id}]`（被 override 的行不因基础 case
   参数变化而受影响）。
5. `narrative` 行没有 result/limit，不进入 `affected_line_keys`；若其
   `depends_on`/`inputs` 提到该参数，只列入单独的 `narrative_only`。

`depends_on` / `inputs` 是上下文台账，**不是**本报告口径。例：`ecf_cfrp`
出现在 `cfrp_flexure` 的 `depends_on` 里，但 IR 未实际求值它，报告返回 0 行。

## 3. 输出字段

| 字段 | 含义 |
|---|---|
| `param_id` | 被查询参数 |
| `affected_line_keys[]` | 受影响行（`direct ∪ via_upstream`，排序） |
| `direct_line_keys[]` | 参数直接出现在本行 result/limit 子树 |
| `via_upstream[]` | 仅通过上游 result 子树传导而受影响（与 direct 不重叠） |
| `skipped_overrides[]` | `{scenario_id,param_id}`：该工况已 override，整体跳过 |
| `narrative_only[]` | 仅说明行提到该参数，不混入 affected |
| `scenarios_considered[]` | case 声明的工况（含 `active=false` 的工况） |
| `read_only` | 恒为 `true` |
| `note` | 口径与“必须整册重建”的边界说明 |

## 4. 实测期望集（`CF-001-P-2S`，C1 基础 M=180 / C2 override M=240）

| 参数 | affected | 说明 |
|---|---|---|
| `m_design` | 1：`C1-CF1.cfrp_flexure@GB 50367-2013:10.2.3` | 仅 flexure 的 limit（rhs）；C2 已 override → `skipped_overrides` |
| `afe_cfrp` | 6：两工况 `flexure/xi/capacity` | capacity 经上游 flexure result 传导 |
| `xi_b` | 2：两工况 `xi_limit` | 仅 limit 子树（`ξb,f·h0`） |
| `h_depth` | 6：两工况 `flexure/xi/capacity` | flexure/xi 直接 + capacity 本地 `h0` 与上游 |
| `ecf_cfrp` | 0 | 仅在 `depends_on` 台账，IR 未求值 |
| `es_rebar` | 0 | 仅 narrative 语境；列入 `narrative_only`，不混入 affected |

## 5. 边界

- 只支持 `member-strengthening` 的 CFRP `CF-001-P-2S`（`M0=0` 分支）；
  其他器官/算例未接入。
- 报告只回答“哪些行会受该参数影响”，不证明改参数后的新值仍合格；
  新结论只能由整册重建 + 独立重验产生。
- 不证明结构安全、规范原文真伪与工程判断（仍属 `not_checks`）。