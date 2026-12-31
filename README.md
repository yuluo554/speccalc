# speccalc（Rust 重写版）

规范计算书引擎：输入参数卡，按条款逐条验算，输出每条都挂 `code + clause + version` 的可复算计算册。

> **v0.2.0-rust**：全量 Rust 重写（6 个器官 + `case init` / `book build|verify|impact` 工作流 + 唯一二进制 `speccalc`）。
> 行为与旧 Python 实现逐字节一致（`list` / `check` / `case` / `book` 的 stdout、stderr、退出码、写出文件），
> 差分语料见 `harness/`、结果见 `results/`。旧 Python 实现永久保留在 [`legacy` 分支](https://github.com/yuluo554/speccalc/tree/legacy) 与旧 tag（v0.1.0 / v0.1.1）。

## 30 秒上手

```bash
cargo build --release
./target/release/speccalc list
./target/release/speccalc check member-strengthening \
  --input samples/member-strengthening/cfrp-case-cf-001-p.json \
  --basis samples/member-strengthening/basis.json
```

退出码：`0` 无阻断 / `1` 有阻断或交付不通过 / `2` 输入不合法 / `3` 契约违约。
单二进制、零运行时依赖、不联网、不读时钟；器官规则包（6 个 JSON）编译期内嵌，字节与 `src/speccalc/data/*.json` 及 legacy 分支逐字节一致（sha256 守门，见 `tools/check_data_sha256.py`）。

## 能力表

| 器官 | 用途 | 依据口径 |
|---|---|---|
| `excavation-monitor` | 基坑监测：双控报警 + 频率时效 | GB 50497-2019 登记键（扩展登记） |
| `formwork-scaffold` | 脚手架/模板支架：稳定验算 + 危大分级 + 一致性 | JGJ 130-2011 / JGJ 162-2008 |
| `hazard-scheme-check` | 危大专项方案 29 条规则 | 住建部令 37 号等（扩展登记） |
| `member-strengthening` | 加固：CFRP/粘钢/增大截面/植筋 + 方案规则 | GB 50367-2013 / GB 55021-2021 |
| `pavement-mqi` | 公路 PCI、路况等级、对策、MQI | JTG 5210-2018 登记键 |
| `steel-member` | 焊缝、螺栓、轴压稳定与长细比 | GB 50017-2017 |

6 个器官均可用 `check`；仅 `formwork-scaffold` 与 `member-strengthening` 进入计算书链路（`case init → book build → book verify → book impact`）。

## 命令参考（与旧版同名同参）

| 命令 | 说明 |
|---|---|
| `speccalc list [--json]` | 列出 6 个已登记器官 |
| `speccalc check <slug> --input <file\|-> [--basis <file>] [--json]` | 单器官校核（`--input -` 读 stdin） |
| `speccalc case init [--from <file>] [--case-id <id>] [--module <slug>] [--module-version <v>] --out <file>` | 参数卡 → calculation-case |
| `speccalc book build --case <f> [--basis <f>] --out <dir> [--json]` | 只写 `<out>/.staging/<case_id>.book.json` |
| `speccalc book verify --case <f> [--book <f>] --out <dir> [--json]` | 独立重算通过后发布 `book.json`（status=verified）+ `verify.json` + `book.md` |
| `speccalc book impact --case <f> --book <f> --param <id> [--json]` | 只读依赖影响报告 |

`steel-member` / `pavement-mqi` / `excavation-monitor`（以及未给内置默认条文库的 `check`）不带 `--basis` 时按契约返回 rc=3（空条文库 → 取不到条款），这是契约行为不是缺陷。
内部 API 与字段映射见 [docs/migration.md](docs/migration.md)，契约见 [docs/contracts.md](docs/contracts.md)，Rust 架构与迁移见 [docs/rust-rewrite.md](docs/rust-rewrite.md)。

主链路示例：

```bash
./target/release/speccalc case init --out /tmp/case.json
./target/release/speccalc book build --case /tmp/case.json --out /tmp/book
./target/release/speccalc book verify --case /tmp/case.json --out /tmp/book
```

## 架构

```text
crates/
  organ-core/       共享器官框架（vendored，MIT；确定性 JSON、退出码 0/1/2/3、Basis、Record/Report、Registry）
  speccalc-core/    库：6 个器官（organs/）+ book（case 校验/组装/哈希）+ book_verify（独立重算）+ impact + workflow + CLI 调度
  speccalc-cli/     唯一二进制 speccalc（main.rs）+ examples/inproc_bench（基准驱动）
samples/            旧仓样例（原样保留）+ 冒烟样例；语料生成与差分见 harness/
src/speccalc/data/  冻结数据包旧位置（与 crates/speccalc-core/data 逐字节一致，sha256 守门）
```

- 依赖：`sha2`（书哈希）、`unicode-normalization`（NFC 规范化）；其余零第三方依赖，无 regex / serde。
- 器官、注册表、退出码、JSON 输出（`ensure_ascii=False, indent=2` 的 Python `json.dumps` 复刻）、原子写（`.tmp-*` + rename）与 legacy 一一对应。
- 旧 tag `v0.1.0` / `v0.1.1` 与 `legacy` 分支保留 Python 实现作为差分 oracle 与回退路径。

## 行为等价与差分验证

```bash
cargo test                                        # Rust 侧行为测试
cargo clippy --all-targets -- -D warnings
python harness/prepare_diff.py                    # 取 legacy 分支为 oracle，种 .work/py 与 .work/rs
python harness/collect_test_corpus.py             # 跑旧 pytest 套件记录 evaluate() 输入语料
python harness/prepare_diff.py                    # 重建含记录语料的 corpus/ 与 cases 配置
python harness/diff_harness.py --config harness/cases/speccalc.json --md results/diff-speccalc.md
python harness/diff_harness.py --config harness/cases/speccalc-corpus.json --md results/diff-speccalc-corpus.md
python harness/compare_workdirs.py                # 比对两侧写出的 book/case/md 文件字节
python tools/check_data_sha256.py --legacy-src .work/oracle/speccalc
```

差分口径：同一 argv、同一工作目录种子，逐字节比较 stdout / stderr / 退出码；`case init` / `book build` / `book verify` 写出的 JSON 与 Markdown 逐文件字节比较。
实际结果（通过/总数）见 `results/`。

## 基准（cold / inproc / pure）

```bash
python harness/bench_harness.py --config harness/cases/speccalc-bench.json \
  --json results/bench-speccalc.json --md results/bench-speccalc.md
```

口径与 Phase 1 盘点一致：**cold** 每次新进程（Windows 进程创建地板 10–19 ms，CLI 冷启动物理上限约 8–15×）；
**inproc** 进程内循环调用 `main(argv)` / `run()`；**pure** 仅 `evaluate(subject, basis)`（输入预先读入）。
倍数 = Python 中位 / Rust 中位，同一机器同一输入。**本仓如实不承诺 100×**（纯计算已是 25–111 µs 量级）。

实测（Windows 11 / Python 3.14.5 / Rust 1.95.0；n=10 cold、40 inproc、500–1000 pure；完整 JSON 见 `results/bench-speccalc.json`，Markdown 见 `results/bench-speccalc.md`）：

**cold / inproc（CLI 全链路）**

| 用例 | Python cold 中位 ms | Rust cold 中位 ms | cold × | Python inproc 中位 ms | Rust inproc 中位 ms | inproc × | Python 峰值 MB | Rust 峰值 MB |
|---|---|---|---|---|---|---|---|---|
| `list --json` | 233.812 | 18.896 | 12.37 | 0.8572 | 0.0069 | 124.23 | 34.80 | 4.74 |
| `check steel-member --json`（a2 角焊缝） | 224.770 | 17.244 | 13.03 | 1.1318 | 0.1215 | 9.32 | 35.66 | 5.05 |
| `check formwork-scaffold --json`（calc-example） | 203.091 | 19.051 | 10.66 | 1.1680 | 0.1486 | 7.86 | 35.68 | 5.50 |
| `check member-strengthening --json`（cfrp-case） | 212.601 | 18.685 | 11.38 | 1.2459 | 0.2021 | 6.16 | 35.74 | 5.31 |
| `check excavation-monitor --json`（zhdq） | 231.391 | 33.804 | 6.85 | 20.2366 | 11.3026 | 1.79 | 35.65 | 13.86 |
| `check hazard-scheme-check --json`（formwork-high） | 235.082 | 33.441 | 7.03 | 1.3849 | 0.2788 | 4.97 | 35.75 | 5.41 |
| `check pavement-mqi --json`（s99-2022） | 221.016 | 29.640 | 7.46 | 1.4615 | 0.2603 | 5.61 | 35.21 | 5.21 |
| `book build` formwork（r2-book） | 210.870 | 31.426 | 6.71 | 4.2670 | 2.9097 | 1.47 | 35.43 | 6.09 |
| `book verify` formwork（r2-book） | 256.368 | 44.026 | 5.82 | 11.0422 | 8.0969 | 1.36 | 35.47 | 6.07 |
| `book build` member（CF-001-P） | 238.370 | 36.103 | 6.60 | 5.6337 | 3.6241 | 1.55 | 35.38 | 6.27 |
| `book verify` member（CF-001-P） | 250.620 | 31.818 | 7.88 | 11.8709 | 7.7271 | 1.54 | 35.46 | 6.07 |

**pure（仅 `evaluate(subject, basis)`，输入预读）**

| 用例 | n | Python 中位 ms | Rust 中位 ms | × |
|---|---|---|---|---|
| steel-member（a2-fillet-weld） | 1000 | 0.0248 | 0.0053 | 4.68 |
| steel-member（column-buckling-ok） | 1000 | 0.0294 | 0.0071 | 4.14 |
| formwork-scaffold（calc-example） | 500 | 0.0343 | 0.0074 | 4.64 |
| member-strengthening（cfrp-case-cf-001-p） | 500 | 0.0251 | 0.0095 | 2.64 |
| excavation-monitor（zhdq，大输入） | 500 | 8.9887 | 3.4758 | 2.59 |
| hazard-scheme-check（formwork-high） | 500 | 0.1209 | 0.0540 | 2.24 |
| pavement-mqi（s99-2022） | 500 | 0.1775 | 0.0426 | 4.17 |

**怎么读这些数字（如实口径）**

- **cold**：5.8–13.0×。Rust 单二进制冷启动受 Windows 进程创建地板限制（本机 Rust 探针 min 9.6 / 中位 18.1 ms；`speccalc` 约 2.0 MB，`list` 冷启 18.9 ms）；Python 侧 203–256 ms 来自解释器 + 模块导入。**冷启动不存在 100×**。
- **inproc**：`list` 124× 主要来自 Python argparse 的参数解析/帮助构建开销；其它器官 `check` 4.97–9.32×；`book build/verify` 1.36–1.55×（大量嵌套 JSON 构造/克隆是主要成本）；`excavation-monitor` 1.79×（输入大、两边都是 O(n) 遍历）。
- **pure**：2.24–4.68×。Python 侧纯计算本身已是 25–178 µs（excavation 大输入 9.0 ms），Rust 侧 5.3–54 µs（excavation 3.5 ms）。与方案预期「10–15×」相比实测更低：现代 CPython 已足够快，而 Rust 侧在有序 JSON 模型上做大量 clone/格式化抵消了部分优势——**不虚报**。
- **内存**：峰值工作集 34.8–35.8 MB → 4.7–6.3 MB（约 5–7× 更省；excavation 大输入 13.9 MB）；二进制约 2.0 MB，无 Python 运行时依赖。
- **未达 100× 的结论**：本仓没有可证明 ≥100× 的用户口径（唯一 >100 的 `list` inproc 是 argparse 开销，不是算法收益）。

## 边界与不宣称

- 不替代注册结构工程师的专家论证、审图或现场验收。
- 不宣称规范原文已逐字核对；`clause` 可能是登记键而非官方条号。
- 完整性哈希只证明字节未改动，数值正确性由独立重算证明。
- 扩展 2 册仅登记并提供 `check`，不进入计算书发布链路。
- 安全审计未完成（旧版遗留说明），不宣称通过安全审计。

## License

[MIT](LICENSE)
