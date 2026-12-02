# 边界与不宣称（R3.1）

## 器官边界

- 器官总数恒为 6，清单不变；没有新增，也没有重启已退场器官。
- 4 个核心器官：`formwork-scaffold` / `member-strengthening` / `pavement-mqi` / `steel-member`。
- 2 个扩展登记：`excavation-monitor` / `hazard-scheme-check`；仍只保留登记与 `check` 能力，
  不进入 `case init → book build → book verify` 计算书链路。
- 一本书只服务一个专业；`case.module.slug` 与 `discipline` 必须一致，器官版本被 case 钉死，不得静默换算法。

## 能力边界

- 只吃结构化 JSON 参数卡；不解析 PDF/DXF/DOCX，不做 OCR，不提供 Web 服务。
- 不实现 RAG 检索、LLM 兜底抽取、旧 bench 与旧报告导出；这些能力随旧 app 退场。
- `check` 输出是逐条判定账本；`book` 输出是可复算计算册；两者都不是施工文件或送审文件。

## 不宣称

- 不替代专家论证、审图、现场验收或任何法定程序。
- 不宣称规范原文已逐字核对：部分器官的 `clause` 是内部登记键，不是官方条号；
  条文库给出版本与文本，但原文真伪不在证明范围（`code_text_authenticity` 属 not_checks）。
- 完整性哈希只证明字节未被改动，不等于数值正确；数值正确性只由独立重算证明。
- 合成算例（`provenance.synthetic=true`）不是真实工程文件，不得作为工程交付依据。
- 安全审计未完成（Mimosa `scanner_enobufs`），不宣称通过安全审计。

## 数据与台账

- `src/speccalc/data/*.json` 六份规则包字节不变；R3.1 只改代码组织与装载路径。
- 本重写不动 waiver、Stage 2 台账、历史审计、已裁决行与任何分母。
