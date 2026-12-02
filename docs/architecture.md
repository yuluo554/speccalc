# 架构（R3.1）

## 布局

```
src/speccalc/
  __init__.py        版本与包导出
  cli.py             参数解析 + 调度（≤400 行，无业务逻辑）
  core/              领域模型、退出码、校验、IR 求值、四门、哈希与 Markdown（无 IO、无器官 import）
  engines/           6 个器官模块 + registry.py 唯一显式注册表
  io/                文件/标准流读入、UTF-8 原子写出、发布目录白名单、跨层编排
  data/              6 份规则包 JSON（字节不变）+ 只读装载器
tests/               按能力镜像；每器官至少 1 条端到端
docs/                architecture / contracts / boundaries / migration + schemas
samples/             最小可跑样例
```

## 依赖方向

```
cli ──→ engines ──→ core ──→ data
  └────────→ io ─────┘
```

- `cli` 只做参数校验与调用，不写算式、不解析 JSON 业务字段、不排版。
- `engines` 一个器官一个模块，内部按 `input → evaluate → verdict` 分层；器官之间不互相 import。
- `core` 只吃 dict、只出 dict；不打开路径、不读文件、不导入器官。
- `io` 是唯一的读写与编排层：它调用 `engines` 的 `evaluate`，把结果交给 `core` 组装/重验，再原子落盘。
- `data` 只接受白名单文件名 `<slug>.json`；规则包字节不允许改动。

## 注册表

`engines/registry.py` 集中声明 6 个 slug、版本、摘要、输入字段、evaluate 与可选
`default_basis`。没有 `pkgutil` 扫描、没有 `importlib` 动态发现、没有 entry point 注入。
测试可调用 `register()` 注入临时探针器官；默认重复注册报错。

## 确定性

- 输出无时间戳、无绝对路径；行序、字段序、哈希规范化（NFC + sort_keys + 无空白）固定。
- 规则包按名只读一次、深拷贝分发；同输入两次运行字节一致。
- `book build` 只写 `.staging/`；`book verify` 独立重算通过后才发布最终三件套。
