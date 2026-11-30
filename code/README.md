# code/ —— 历史代码目录（旧 app 已于 R2.3f 退场）

> 本目录曾承载旧产品（Web 服务、PDF/DXF/DOCX 解析、RAG 检索、DOCX 报告导出、
> `python -m app.cli` 六子命令）。R2.3f（遗留项 2，2026-11-30）按
> [`docs/r2-legacy-app-retirement.md`](../docs/r2-legacy-app-retirement.md) §5 的七条前置条件
> 完成退场：**旧包 `app/`、Web 静态目录、旧测试根、3 个旧 bench 均已从源码树移除**。

当前状态：

- 唯一入口：`speccalc list / check / case / book`（见仓库根 `README.md`、`docs/speccalc.md`）；
- 保留目录：`code/knowledge/`、`code/rules/`、`data/`、`samples/` 为**产品数据资产归属**，
  由 `tests/test_self_reported_numbers.py` / `tests/test_packaging.py` 的台账门复核，不再服务旧包；
- `code/backend/tools/gen_sample_*.py` 仅作样例生成器保留（不依赖旧包、不进 wheel）；
- 旧基座脚本（`bench_*.py` / `build_kb.py` 等）与 Web 运行产物 `webdata/` 不再使用。

旧基座的历史结果（876 字段 / 0.55–0.80 检索区间等）仅为追溯记录；
当前产品的数字口径见仓库根 `README.md`。
