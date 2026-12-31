# Benchmark report: speccalc

三口径：cold（新进程）/ inproc（进程内单次调用）/ pure（仅器官计算）。倍数列 = python 中位 / rust 中位。

## cold & inproc

| case | python cold med ms | rust cold med ms | cold × | python inproc med ms | rust inproc med ms | inproc × | py peak MB | rs peak MB |
|---|---|---|---|---|---|---|---|---|
| list --json | 233.812 | 18.896 | 12.37 | 0.8572 | 0.0069 | 124.23 | 34.8 | 4.74 |
| check steel-member --json (a2 fillet weld) | 224.77 | 17.244 | 13.03 | 1.1318 | 0.1215 | 9.32 | 35.66 | 5.05 |
| check formwork-scaffold --json (calc-example) | 203.091 | 19.051 | 10.66 | 1.168 | 0.1486 | 7.86 | 35.68 | 5.5 |
| check member-strengthening --json (cfrp-case-cf-001-p) | 212.601 | 18.685 | 11.38 | 1.2459 | 0.2021 | 6.16 | 35.74 | 5.31 |
| check excavation-monitor --json (zhdq) | 231.391 | 33.804 | 6.85 | 20.2366 | 11.3026 | 1.79 | 35.65 | 13.86 |
| check hazard-scheme-check --json (formwork-high) | 235.082 | 33.441 | 7.03 | 1.3849 | 0.2788 | 4.97 | 35.75 | 5.41 |
| check pavement-mqi --json (s99-2022) | 221.016 | 29.64 | 7.46 | 1.4615 | 0.2603 | 5.61 | 35.21 | 5.21 |
| book build formwork (r2-book) | 210.87 | 31.426 | 6.71 | 4.267 | 2.9097 | 1.47 | 35.43 | 6.09 |
| book verify formwork (r2-book) | 256.368 | 44.026 | 5.82 | 11.0422 | 8.0969 | 1.36 | 35.47 | 6.07 |
| book build member (CF-001-P) | 238.37 | 36.103 | 6.6 | 5.6337 | 3.6241 | 1.55 | 35.38 | 6.27 |
| book verify member (CF-001-P) | 250.62 | 31.818 | 7.88 | 11.8709 | 7.7271 | 1.54 | 35.46 | 6.07 |

## pure compute (pack.evaluate only)

| pure case | n | python med ms | rust med ms | × |
|---|---|---|---|---|
| steel-member evaluate (a2-fillet-weld) | 1000 | 0.0248 | 0.0053 | 4.68 |
| steel-member evaluate (column-buckling-ok) | 1000 | 0.0294 | 0.0071 | 4.14 |
| formwork-scaffold evaluate (calc-example) | 500 | 0.0343 | 0.0074 | 4.64 |
| member-strengthening evaluate (cfrp-case-cf-001-p) | 500 | 0.0251 | 0.0095 | 2.64 |
| excavation-monitor evaluate (zhdq) | 500 | 8.9887 | 3.4758 | 2.59 |
| hazard-scheme-check evaluate (formwork-high) | 500 | 0.1209 | 0.054 | 2.24 |
| pavement-mqi evaluate (s99-2022) | 500 | 0.1775 | 0.0426 | 4.17 |

## spawn floor (Windows process creation)

| process | n | min ms | median ms | peak WS MB |
|---|---|---|---|---|
| python_noop | 20 | 27.47 | 33.45 | 12.05 |
| python_import_json | 20 | 46.58 | 62.26 | 16.55 |
| node_noop | 20 | 71.6 | 81.68 | 33.9 |
| rust_list | 30 | 9.6 | 18.09 | 4.86 |
| cmd_noop | 20 | 16.34 | 19.03 | 5.41 |

## notes

- 冷启动口径：每次新进程（subprocess.Popen），1 次预热 + n 次，取 min/median/max，PeakWorkingSet 由 psapi.GetProcessMemoryInfo 取得（沿用 baselines/measure.py）。
- 进程内口径：Python 导入 CLI 模块后循环调用 main(argv)、stdout 重定向到 devnull；Rust 循环调用进程内入口写入内存 sink（不含进程创建）；n 次取中位（沿用 baselines/inproc_rules.py）。
- 纯计算口径：只调用 pack.evaluate(subject, basis)，输入 JSON 预先读入；Python/Rust 各自 n 次取中位（沿用 baselines/inproc_pure.py）。
- 倍数列 = python 中位耗时 / rust 中位耗时（>1 表示 Rust 更快）。
- Windows 进程创建地板（harness/reference/spawn_floors.json，Phase-1 实测）：Rust 极小二进制冷启动 min 9.60 / 中位 18.09 ms（峰值 WS 4.86 MB）；python -c pass min 27.47 / 中位 33.45 ms；python -c 'import json,argparse,hashlib,re,unicodedata' min 46.58 / 中位 62.26 ms；cmd /c echo min 16.34 / 中位 19.03 ms。因此 CLI 冷启动端到端最多约 8–15×（Python→Rust），不能把解释器启动包装成算法 100×。
