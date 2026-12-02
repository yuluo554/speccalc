# 样例（最小可跑集）

所有 JSON 都是合成/整理版输入，不是真实工程文件；规则包在 `src/speccalc/data/`。
以下样例用于快速复算与端到端测试，请勿改字节（黄金对撞依赖它们）。

| 样例 | 用途 | 命令 |
|---|---|---|
| `basis.json` | 通用条文库（多数器官） | `--basis samples/basis.json` |
| `formwork-scaffold/calc-example.json` | M-1 参数卡 | `speccalc case init --out <tmp>/case.json`（默认输入） |
| `formwork-scaffold/basis.json` | 计算书条文复核状态 | `speccalc book build --basis samples/formwork-scaffold/basis.json ...` |
| `member-strengthening/cfrp-case-cf-001-p.json` | CFRP 受弯加固参数卡 | `speccalc check member-strengthening --input ... --basis samples/member-strengthening/basis.json` |
| `excavation-monitor/zhdq.json` | 基坑监测多轮观测 | `speccalc check excavation-monitor --input ... --basis samples/basis.json` |
| `hazard-scheme-check/gen-0001-deep-pit.json` | 危大方案参数卡 | `speccalc check hazard-scheme-check --input ... --basis samples/hazard-scheme-check/basis.json` |
| `pavement-mqi/s99-2022.json` | 路况评定 | `speccalc check pavement-mqi --input ... --basis samples/basis.json` |
| `steel-member/a2-fillet-weld.json` | 角焊缝验算 | `speccalc check steel-member --input ... --basis samples/basis.json` |
| `r2-book/*.case.json` 等 | 计算书契约快照 | 见 `docs/contracts.md` |

命令输出与退出码见 [../docs/contracts.md](../docs/contracts.md)。
