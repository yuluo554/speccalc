# speccalc

规范计算书引擎：输入参数卡，按条款逐条验算，输出每条都挂 `code + clause + version` 的可复算计算册。

## 30 秒上手

```bash
pip install -e ".[dev]"
speccalc list
speccalc check member-strengthening --input samples/member-strengthening/cfrp-case-cf-001-p.json --basis samples/member-strengthening/basis.json
```

退出码：`0` 无阻断 / `1` 有阻断或交付不通过 / `2` 输入不合法 / `3` 契约违约。
运行只需要 Python 3.10+ 标准库，不联网、不读时钟。

## 能力表

| 器官 | 用途 | 依据口径 |
|---|---|---|
| `excavation-monitor` | 基坑监测：双控报警 + 频率时效 | GB 50497-2019 登记键（扩展登记） |
| `formwork-scaffold` | 脚手架/模板支架：稳定验算 + 危大分级 + 一致性 | JGJ 130-2011 / JGJ 162-2008 |
| `hazard-scheme-check` | 危大专项方案 29 条规则 | 住建部令 37 号等（扩展登记） |
| `member-strengthening` | 加固：CFRP/粘钢/增大截面/植筋 + 方案规则 | GB 50367-2013 / GB 55021-2021 |
| `pavement-mqi` | 公路 PCI、路况等级、对策、MQI | JTG 5210-2018 登记键 |
| `steel-member` | 焊缝、螺栓、轴压稳定与长细比 | GB 50017-2017 |

6 个器官均可用 `check`；仅 `formwork-scaffold` 与 `member-strengthening` 进入计算书链路。

## 命令参考

| 旧接口 | 新接口 | 说明 |
|---|---|---|
| `speccalc list [--json]` | 同名 | 列出 6 个已登记器官 |
| `speccalc check <slug> --input <file\|-> [--basis <file>] [--json]` | 同名 | 单器官校核 |
| `speccalc case init --out <file>` | 同名 | 参数卡 → calculation-case |
| `speccalc book build --case <f> --out <dir> [--basis <f>]` | 同名 | 只写 `.staging/` 暂存书 |
| `speccalc book verify --case <f> --out <dir> [--book <f>]` | 同名 | 独立重算通过后发布 |
| `speccalc book impact --case <f> --book <f> --param <id>` | 同名 | 只读依赖影响报告 |
| `python -m app.cli` / `construction-check` | 已退役 | 唯一入口 `speccalc` |
| `speccalc.modules.<slug>` | `speccalc.engines.<slug>` | 器官模块改用下划线路径 |
| `speccalc.core.registry` / `core.data` | `speccalc.engines.registry` / `speccalc.data` | 唯一注册表与规则包装载 |

内部 API 与字段的逐项映射见 [docs/migration.md](docs/migration.md)，契约见 [docs/contracts.md](docs/contracts.md)。

主链路示例：

```bash
speccalc case init --out /tmp/case.json
speccalc book build --case /tmp/case.json --out /tmp/book
speccalc book verify --case /tmp/case.json --out /tmp/book
```

## 产物示例

`book verify` 通过后发布 `EX-lizhigan-nw-001.book.json`（status=verified）、
同名 `.verify.json` 与 `.book.md`；计算行片段：

```json
{
  "line_key": "M-1.lizhigan_stability@JGJ 130-2011:5.2.6",
  "kind": "check",
  "verdict": "ok",
  "ratio": 0.2813756557812933,
  "basis": {"code": "JGJ 130-2011", "clause": "5.2.6", "version": "2011"},
  "governing": {"scenario_id": "C1", "is_governing": true}
}
```

## 边界与不宣称

- 不替代注册结构工程师的专家论证、审图或现场验收。
- 不宣称规范原文已逐字核对；`clause` 可能是登记键而非官方条号。
- 完整性哈希只证明字节未改动，数值正确性由独立重算证明。
- 扩展 2 册仅登记并提供 `check`，不进入计算书发布链路。
- 安全审计未完成（Mimosa `scanner_enobufs`），不宣称通过安全审计。

## License

[MIT](LICENSE)
