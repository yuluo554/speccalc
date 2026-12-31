# Rust 重写（v0.2.0-rust）：架构、等价口径与迁移

## 1. 范围

| 层 | Python（legacy 分支） | Rust（main） |
|---|---|---|
| CLI | `speccalc.cli`（argparse） | `crates/speccalc-cli` 二进制 `speccalc`（手写 argparse 兼容解析与帮助/错误文案） |
| 内核 | `speccalc.core.{basis,ledger,pack,book,book_verify,impact}` | `organ-core`（vendored：basis/ledger/json/registry/exit/io/cli/num）+ `speccalc-core::{book,book_verify,impact}` |
| 器官 | `speccalc.engines.{steel_member,pavement_mqi,excavation_monitor,hazard_scheme_check,formwork_scaffold,member_strengthening}` | `speccalc-core::organs::*`（每个模块 1:1 移植，含错误文案与证据键序） |
| IO / 工作流 | `speccalc.io.{files,case,book,verify,impact}` | `speccalc-core::workflow`（case init / book build|verify|impact，原子写、staging 白名单） |
| 数据 | `crates/speccalc-core/data/*.json`（6 个，与 legacy 分支 `src/speccalc/data` 逐字节一致） | `crates/speccalc-core/data/*.json`（`include_str!`，逐字节冻结 + sha256 守门）；`src/speccalc/data/*.json` 原样保留以便对撞 |

### 移植对照（函数级）

| Python | Rust |
|---|---|
| `core/book.py: canonical_json / case_content_hash / line_hash / book_hash` | `book::{canonical_json, case_content_hash, line_hash, book_hash}`（sha2 + unicode-normalization NFC） |
| `core/book.py: validate_case / case_from_card / _case_from_card_member` | `book::{validate_case, case_from_card}` |
| `core/book.py: formwork_subject / member_scenarios / assemble_formwork / assemble_member` | 同名函数 `book::*` |
| `core/book_verify.py: verify_case`（独立求值器 + 四门 + verify 文档 + Markdown） | `book_verify::verify_case` |
| `core/impact.py: impact_report` | `impact::impact_report` |
| `io/case.py, io/book.py, io/verify.py, io/impact.py` | `workflow::{case_init, book_build, book_verify, book_impact}` |
| `engines/*.py`（6 个） | `organs/*.rs`（6 个） |

## 2. 等价口径

- **stdout/stderr/退出码**：与 `python -m speccalc.cli` 逐字节一致（Windows CRLF 通过 `crlf_translate` 复刻 Python 文本模式；stderr 的 `输入不合法：` 与 `<ExcName>: ` 由 `OrganError` 复刻）。
- **JSON 输出**：复刻 `json.dumps(ensure_ascii=False, indent=2)` 与 Python `repr(float)` 的最短往返格式（organ-core `format_float_python`）；int/float 区分保留。
- **书哈希**：`sha256(NFC(json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":"))))`，键排序按码点，NFC 规范化来自 `unicode-normalization`。
- **浮点**：移植时保持 Python 表达式求值次序；`round(x, n)` / `"%.Nf"` 经 `organ_core::num`（十进制格式化再解析，与 CPython 舍入一致）。
- **数据包**：6 个器官 JSON 与 `packs.json` 在 `tools/check_data_sha256.py` 中钉死 sha256，并与 legacy 分支 `src/speccalc/data` 逐字节对撞（哈希按 LF 规范化字节计算，Windows/Linux 一致）。main 分支不再保留 Python 源码/测试，旧实现全部在 legacy 分支与 v0.1.x tag。
- **文件写出**：`io::write_text_atomic`（`.tmp-<name>` + rename，`\n` 行尾，不随平台翻译）；`book verify` 失败时删除同算例最终 `book.json`/`book.md`，只写失败 `verify.json`。

## 3. 差分与测试

- `harness/diff_harness.py`：legacy（`legacy` 分支 oracle）vs Rust，同一 argv/工作目录种子，比较 stdout/stderr/exit code。
  - `harness/cases/speccalc.json`：CLI 面（help/usage/错误/各器官样例/工作流/impact）静态用例。
  - `harness/cases/speccalc-corpus.json`：生成语料——仓内 samples 可分类输入 + `collect_test_corpus.py` 从旧 pytest 套件记录的 `evaluate()` 输入（去重）。
- `harness/compare_workdirs.py`：比较两侧由 `case init` / `book build` / `book verify` 写出的文件字节（`.book.json`/`.verify.json`/`.book.md`）。
- `cargo test`：Rust 侧契约测试（书哈希、case 校验、case-from-card、impact、注册表、数据包冻结、器官行为与错误文案、book_verify 负控）。

结果文件在 `results/`（`diff-speccalc.md`、`diff-speccalc-corpus.md`、`artifacts-compare.md`、`cargo-test.txt`、`bench-speccalc.md`）。

## 4. 基准方法与如实结论

- 三口径与 Phase 1 盘点一致：cold（新进程，psapi PeakWorkingSet）/ inproc（进程内循环）/ pure（仅 `evaluate`）。
- **不承诺 100×**：speccalc 的纯计算在 Python 侧已是 25–111 µs，Rust 侧 2–10 µs 量级；cold 受 Windows 进程创建地板（10–19 ms）限制，上限约 8–15×。真实倍率见 README 与 `results/bench-speccalc.md`。
- 实测（本机，详见 README 与 `results/bench-speccalc.md`）：cold 5.8–13.0×，inproc 1.36–9.32×（`list` 124× 源于 argparse 开销），pure 2.24–4.68×，峰值内存 35 MB → 5–6 MB；二进制约 2.0 MB。
- 相对 legacy Python 的附加收益：单二进制（~2.0 MB，免 Python 环境）、`cargo test` 全套 < 1 s（legacy pytest 1,905 条约 31 s）。

## 5. 迁移

- 命令行参数、输出契约、退出码、样例与数据包不变；原 Python API（`import speccalc`）不再随 main 提供，完整保留在 `legacy` 分支与 v0.1.x tag。
- `speccalc` 命令名不变：用 `cargo install --path crates/speccalc-cli` 或直接取 Release 二进制（也可用 `cargo build --release` 后自行改名/放置）。
- 旧模块入口 `python -m app.cli` / `construction-check` 在 legacy 分支后续亦已退役，不迁移。
