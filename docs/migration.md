> **v0.2.0-rust 起**：main 分支为全量 Rust 实现，本文描述的 Python 内部模块路径（`speccalc.core.*` / `speccalc.engines.*`）
> 仅适用于 `legacy` 分支。Rust 版架构、命令映射与迁移见 [rust-rewrite.md](rust-rewrite.md)；CLI 命令、JSON 结构与退出码不变。


CLI 子命令与 JSON 结构**没有改名**：旧命令可直接照用。变化集中在内部模块路径、
测试与插件的导入方式，以及文档归属。旧产物快照仍可按 `docs/contracts.md` 解释。

## 命令

| 旧命令 | 新命令 | 备注 |
|---|---|---|
| `speccalc list [--json]` | 同名 | 6 个器官，格式不变 |
| `speccalc check <slug> --input ... [--basis ...] [--json]` | 同名 | 退出码语义不变 |
| `speccalc case init ... --out ...` | 同名 | 支持 M-1 / CFRP |
| `speccalc book build --case ... --out ... [--basis ...]` | 同名 | 只写 staging |
| `speccalc book verify --case ... --out ... [--book ...]` | 同名 | 通过才发布 |
| `speccalc book impact --case ... --book ... --param ...` | 同名 | 只读 |
| `python -m speccalc.cli ...` | 同名 | 保留为开发/子进程入口 |
| `python -m app.cli` / `construction-check` | `speccalc` | 旧入口已退场（R2.3f） |

## 导入路径

| 旧 | 新 |
|---|---|
| `speccalc.modules.load_builtin()` / `BUILTIN_MODULES` | `speccalc.engines.registry`（导入即注册；`BUILTIN_SLUGS`） |
| `speccalc.modules.excavation-monitor` | `speccalc.engines.excavation_monitor` |
| `speccalc.modules.formwork-scaffold` | `speccalc.engines.formwork_scaffold` |
| `speccalc.modules.hazard-scheme-check` | `speccalc.engines.hazard_scheme_check` |
| `speccalc.modules.member-strengthening` | `speccalc.engines.member_strengthening` |
| `speccalc.modules.pavement-mqi` | `speccalc.engines.pavement_mqi` |
| `speccalc.modules.steel-member` | `speccalc.engines.steel_member` |
| `speccalc.core.registry.{Pack,PackMissing,register,get,all_packs}` | `speccalc.engines.registry.*`（`Pack` 定义在 `speccalc.core.pack`） |
| `speccalc.core.registry.load_entry_points` | 已删除（无调用方，禁止动态发现） |
| `speccalc.core.data.load` | `speccalc.data.load` |
| `speccalc.core.basis.Basis.from_json(path)` | `speccalc.io.files.load_basis(path)` |
| `speccalc.core.book.load_case(path)` | `speccalc.io.case.load_case(path)` |
| `speccalc.core.book.write_case(...)` | `speccalc.io.case.write_case(...)` |
| `speccalc.core.book.case_from_card_file(...)` | `speccalc.io.case.case_from_card_file(...)` |
| `speccalc.core.book.build_book(...)` | `speccalc.io.book.build_book(...)` |
| `speccalc.core.book_verify.verify_book(...)` | `speccalc.io.verify.verify_book(...)` |
| `speccalc.core.book_verify._load_module_data(...)` | `speccalc.data.load("<slug>.json")` |
| `speccalc.core.impact.impact_report(case_path, book_path, param)` | `speccalc.io.impact.impact_report(...)` 或纯函数 `speccalc.core.impact.impact_report(case, book, param)` |
| `speccalc.core.book_verify._EvalContext` / `_run_line_eval` | 仍在 `speccalc.core.book_verify`（纯 IR 求值器） |

## JSON 字段

无变更。三个 schema 版本保持 `speccalc.r2.case/1`、`speccalc.r2.book/1`、
`speccalc.r2.verify/1`；`check` 报告的 `summary/records/basis_ref/evidence` 形状不变；
`list --json` 每项仍为 `slug/version/summary/input_fields`。

## 文档

| 旧文档 | 新位置 |
|---|---|
| `docs/speccalc.md`、各器官 `docs/<slug>.md` | `docs/contracts.md` |
| `docs/r2-calculation-book-contract.md`、schema 说明 | `docs/contracts.md` + `docs/schemas/` |
| `docs/r2-module-boundaries.md`、`docs/r2-legacy-app-retirement.md` | `docs/boundaries.md` |
| `plan/`、`docs/r2-*.md` 的批次与评测过程 | 删除（历史沿革不再进入产品文档） |
| `docs/r2-book-review-manual.md` | 保留：测试 `test_r2_review_manual.py` 仍引用它作为复核程序契约 |

归档副本位于本地 ops `_workspace/r3-archive/speccalc/`，不进入公开仓库。
