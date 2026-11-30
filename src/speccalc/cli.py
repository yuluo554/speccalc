"""speccalc 唯一入口：``speccalc <subcommand> ...``。

子命令（R2.1b）：

    speccalc list [--json]
    speccalc check <slug> --input <file|-> [--basis <file>] [--json]
    speccalc case init [--from <file>] [--case-id <id>] [--module <slug>]
                       [--module-version <semver>] --out <file>
    speccalc book build --case <file> [--basis <file>] --out <dir> [--json]
    speccalc book verify --case <file> [--book <file>] --out <dir> [--json]

``book build`` 只写暂存区；``book verify`` 独立重算通过后发布最终
``<case_id>.book.json``（status=verified）+ ``<case_id>.verify.json`` +
``<case_id>.book.md``；失败只写失败 verify，不留最终 book/md。
``case init`` 支持 ``formwork-scaffold``（M-1）与 ``member-strengthening``
（CFRP ``CF-001-P`` 单场景）两种剖面。

退出码见 :mod:`speccalc.core.ledger`：0 无阻断 / 1 有阻断 / 2 输入不合法 / 3 契约违约。
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

from speccalc import __version__
from speccalc.core import book as book_core
from speccalc.core import book_verify as book_verify_core
from speccalc.core import impact as impact_core
from speccalc.core.basis import Basis, ClauseMissing
from speccalc.core.ledger import EXIT_CONTRACT, EXIT_INPUT, EXIT_OK, ContractError, Report
from speccalc.core.registry import PackMissing, all_packs, get
from speccalc.modules import load_builtin

PRODUCT = "speccalc"
_DEFAULT_CASE_SOURCE = Path("samples") / "formwork-scaffold" / "calc-example.json"


def _repo_root() -> Path:
    return Path(__file__).resolve().parents[2]


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="speccalc",
        description="规范计算书引擎：按规范条款算一遍，输出可复算的「过 / 不过」",
    )
    parser.add_argument("--version", action="version", version="%s %s" % (PRODUCT, __version__))
    subparsers = parser.add_subparsers(dest="command")

    list_parser = subparsers.add_parser("list", help="列出已注册的器官")
    list_parser.add_argument("--json", action="store_true", help="机器可读输出")

    check_parser = subparsers.add_parser("check", help="用某个器官做一次校核")
    check_parser.add_argument("slug", help="器官 slug")
    check_parser.add_argument("--input", required=True, help="输入 JSON 路径；- 表示 stdin")
    check_parser.add_argument("--basis", help="条文库 JSON 路径（缺省=空条文库）")
    check_parser.add_argument("--json", action="store_true", help="机器可读输出")

    case_parser = subparsers.add_parser("case", help="R2 计算算例（calculation-case）")
    case_sub = case_parser.add_subparsers(dest="case_command")
    case_init = case_sub.add_parser(
        "init", help="从 M-1 / CFRP 参数卡生成 calculation-case")
    case_init.add_argument("--from", dest="source",
                           help="输入参数卡 JSON；缺省=samples/formwork-scaffold/calc-example.json")
    case_init.add_argument("--case-id", help="显式算例 ID（缺省取输入卡 case_id）")
    case_init.add_argument("--module", default=book_core.SUPPORTED_SLUG,
                           help="器官 slug（本切片支持 formwork-scaffold / member-strengthening）")
    case_init.add_argument("--module-version", help="钉死器官版本（缺省取已注册版本）")
    case_init.add_argument("--out", required=True, help="calculation-case 输出文件")

    book_parser = subparsers.add_parser("book", help="R2 计算册（calculation-book）")
    book_sub = book_parser.add_subparsers(dest="book_command")
    book_build = book_sub.add_parser("build", help="由 case + 器官记录组装计算册（只写暂存区）")
    book_build.add_argument("--case", required=True, help="calculation-case JSON")
    book_build.add_argument("--basis", help="条文库 JSON；缺省=器官 data 的条款表")
    book_build.add_argument("--out", required=True, help="输出目录（只写 .staging/）")
    book_build.add_argument("--json", action="store_true", help="机器可读输出")
    book_verify = book_sub.add_parser(
        "verify", help="独立重算并发布最终计算册（通过才发布）")
    book_verify.add_argument("--case", required=True, help="calculation-case JSON")
    book_verify.add_argument(
        "--book", help="待验书；缺省=<out>/.staging/<case_id>.book.json，其次最终书")
    book_verify.add_argument("--out", required=True, help="发布目录")
    book_verify.add_argument("--json", action="store_true", help="机器可读输出")
    book_impact = book_sub.add_parser(
        "impact", help="只读：某参数变更影响的 book 行（按 IR 实际求值依赖）")
    book_impact.add_argument("--case", required=True, help="calculation-case JSON")
    book_impact.add_argument("--book", required=True,
                             help="待分析书（staging 或最终 book.json）")
    book_impact.add_argument("--param", required=True, help="case 参数 ID")
    book_impact.add_argument("--json", action="store_true", help="机器可读输出")
    return parser


def main(argv=None) -> int:
    load_builtin()
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.command is None:
        parser.print_help()
        return EXIT_OK
    try:
        if args.command == "list":
            return _cmd_list(args)
        if args.command == "check":
            return _cmd_check(args)
        if args.command == "case":
            return _cmd_case(args)
        if args.command == "book":
            return _cmd_book(args)
    except (ContractError, PackMissing, ClauseMissing) as exc:
        # 契约违约：无依据下结论、条文库版本缺失、条款/器官不存在
        print("%s: %s" % (type(exc).__name__, exc), file=sys.stderr)
        return EXIT_CONTRACT
    except (OSError, ValueError) as exc:
        # 输入不合法：文件缺失、JSON 解析失败、必填字段缺
        print("输入不合法：%s" % exc, file=sys.stderr)
        return EXIT_INPUT
    return EXIT_INPUT


def _cmd_list(args) -> int:
    packs = all_packs()
    if args.json:
        print(json.dumps([pack.as_dict() for pack in packs], ensure_ascii=False, indent=2))
        return EXIT_OK
    if not packs:
        print("（未注册任何器官）")
        return EXIT_OK
    for pack in packs:
        print("%-28s %-10s %s" % (pack.slug, pack.version, pack.summary))
    return EXIT_OK


def _cmd_check(args) -> int:
    pack = get(args.slug)
    subject = _load_subject(args.input)
    missing = [name for name in pack.input_fields if name not in subject]
    if missing:
        raise ValueError("输入缺少必填字段：%s" % ", ".join(missing))
    basis = Basis.from_json(args.basis) if args.basis else Basis.empty()

    report = Report(
        product=PRODUCT,
        organ=pack.slug,
        organ_version=pack.version,
        subject=_subject_label(args.input),
        records=tuple(pack.evaluate(subject, basis)),
    )
    if args.json:
        print(json.dumps(report.as_dict(), ensure_ascii=False, indent=2))
    else:
        for line in report.as_lines():
            print(line)
    return report.exit_code()


def _cmd_case(args) -> int:
    if args.case_command == "init":
        return _cmd_case_init(args)
    print("用法：speccalc case init --out <file> [--from <file>]", file=sys.stderr)
    return EXIT_INPUT


def _cmd_case_init(args) -> int:
    if args.source:
        source = Path(args.source)
        source_label = args.source if not source.is_absolute() else source.name
    else:
        source = _repo_root() / _DEFAULT_CASE_SOURCE
        source_label = _DEFAULT_CASE_SOURCE.as_posix()
    case = book_core.case_from_card_file(
        str(source),
        case_id=args.case_id,
        module=args.module,
        module_version=args.module_version,
        source_label=source_label,
    )
    path = book_core.write_case(case, args.out)
    print("case init: %s（case_id=%s）" % (path, case["case_id"]))
    return EXIT_OK


def _cmd_book(args) -> int:
    if args.book_command == "build":
        return _cmd_book_build(args)
    if args.book_command == "verify":
        return _cmd_book_verify(args)
    if args.book_command == "impact":
        return _cmd_book_impact(args)
    print("用法：speccalc book build --case <file> --out <dir> [--basis <file>]\n"
          "      speccalc book verify --case <file> --out <dir> [--book <file>]\n"
          "      speccalc book impact --case <file> --book <file> --param <id>",
          file=sys.stderr)
    return EXIT_INPUT


def _cmd_book_build(args) -> int:
    result = book_core.build_book(args.case, args.out, args.basis)
    staged = None
    if result.staged_path is not None:
        staged = result.staged_path.relative_to(Path(args.out)).as_posix()
    if args.json:
        payload = {
            "book_id": result.book["book_id"] if result.book else None,
            "status": result.book["status"] if result.book else None,
            "staged": staged,
            "summary": result.book["summary"] if result.book else None,
            "exit_code": result.exit_code,
            "message": result.message,
        }
        print(json.dumps(payload, ensure_ascii=False, indent=2))
    else:
        if result.book:
            print("book build :: %s" % result.book["book_id"])
        if staged:
            print("暂存: %s" % staged)
        print(result.message)
    return result.exit_code


def _cmd_book_impact(args) -> int:
    report = impact_core.impact_report(args.case, args.book, args.param)
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
        return EXIT_OK
    print("book impact :: %s · param=%s"
          % (report.get("book_id"), report.get("param_id")))
    print("affected（%d）: %s"
          % (len(report["affected_line_keys"]),
             "；".join(report["affected_line_keys"]) or "（无）"))
    print("direct（%d）: %s"
          % (len(report["direct_line_keys"]),
             "；".join(report["direct_line_keys"]) or "（无）"))
    print("via_upstream（%d）: %s"
          % (len(report["via_upstream"]),
             "；".join(report["via_upstream"]) or "（无）"))
    skipped = ["%s:%s" % (item["scenario_id"], item["param_id"])
               for item in report["skipped_overrides"]]
    print("skipped_overrides: %s" % ("；".join(skipped) or "（无）"))
    print("narrative_only: %s"
          % ("；".join(report["narrative_only"]) or "（无）"))
    print("只读报告：不改书；改参数仍须整册重建 + 重验。")
    return EXIT_OK


def _cmd_book_verify(args) -> int:
    result = book_verify_core.verify_book(args.case, args.out, args.book)
    verify = result.verify or {}
    if args.json:
        payload = {
            "book_id": (verify.get("book_ref") or {}).get("book_id"),
            "verify_id": verify.get("verify_id"),
            "verdict": verify.get("verdict"),
            "status_at_verify": (verify.get("book_ref") or {}).get(
                "status_at_verify"),
            "exit_code": result.exit_code,
            "published": result.published,
            "summary": verify.get("summary"),
            "message": result.message,
        }
        print(json.dumps(payload, ensure_ascii=False, indent=2))
    else:
        book_ref = verify.get("book_ref") or {}
        print("book verify :: %s" % book_ref.get("book_id"))
        print("verify_id: %s" % verify.get("verify_id"))
        print("结论: %s（exit_code=%d）"
              % (verify.get("verdict"), result.exit_code))
        if result.published.get("book"):
            print("已发布: %s / %s / %s"
                  % (result.published.get("book"),
                     result.published.get("verify"),
                     result.published.get("markdown")))
        else:
            print("未发布最终 book/md；失败 verify: %s"
                  % result.published.get("verify"))
        print(result.message)
    return result.exit_code


def _load_subject(source: str) -> dict:
    if source == "-":
        data = json.load(sys.stdin)
    else:
        with open(source, "r", encoding="utf-8") as handle:
            data = json.load(handle)
    if not isinstance(data, dict):
        raise ValueError("输入必须是 JSON 对象")
    return data


def _subject_label(source: str) -> str:
    if source == "-":
        return "<stdin>"
    return os.path.basename(source)


if __name__ == "__main__":  # pragma: no cover
    sys.exit(main())