//! CLI dispatch (\`python -m speccalc.cli\` in the legacy package).
//!
//! Argument parsing reproduces argparse's output for the cases the legacy
//! tests and differential corpus exercise (help text, missing required
//! arguments, unknown options, invalid choices).

use crate::workflow;
use crate::{registry, PRODUCT, PRODUCT_VERSION};
use organ_core::basis::Basis;
use organ_core::exit::{OrganError, EXIT_INPUT, EXIT_OK};
use organ_core::io;
use organ_core::json;
use organ_core::ledger::{Record, Report};
use std::io::Write;

const HELP_MAIN: &str = "usage: speccalc [-h] [--version] {list,check,case,book} ...\n\n规范计算书引擎：按规范条款算一遍，输出可复算的「过 / 不过」\n\npositional arguments:\n  {list,check,case,book}\n    list                列出已注册的器官\n    check               用某个器官做一次校核\n    case                计算算例（calculation-case）\n    book                计算册（calculation-book）\n\noptions:\n  -h, --help            show this help message and exit\n  --version             show program's version number and exit\n";

const USAGE_MAIN: &str = "usage: speccalc [-h] [--version] {list,check,case,book} ...\n";
const USAGE_LIST: &str = "usage: speccalc list [-h] [--json]\n";
const USAGE_CHECK: &str =
    "usage: speccalc check [-h] --input INPUT [--basis BASIS] [--json] slug\n";
const USAGE_CASE: &str = "usage: speccalc case [-h] {init} ...\n";
const USAGE_CASE_INIT: &str = "usage: speccalc case init [-h] [--from SOURCE] [--case-id CASE_ID]\n                          [--module MODULE] [--module-version MODULE_VERSION]\n                          --out OUT\n";
const USAGE_BOOK: &str = "usage: speccalc book [-h] {build,verify,impact} ...\n";
const USAGE_BOOK_BUILD: &str =
    "usage: speccalc book build [-h] --case CASE [--basis BASIS] --out OUT [--json]\n";
const USAGE_BOOK_VERIFY: &str =
    "usage: speccalc book verify [-h] --case CASE [--book BOOK] --out OUT [--json]\n";
const USAGE_BOOK_IMPACT: &str = "usage: speccalc book impact [-h] --case CASE --book BOOK --param PARAM\n                            [--json]\n";

const HELP_LIST: &str = "usage: speccalc list [-h] [--json]\n\noptions:\n  -h, --help  show this help message and exit\n  --json      机器可读输出\n";
const HELP_CHECK: &str = "usage: speccalc check [-h] --input INPUT [--basis BASIS] [--json] slug\n\npositional arguments:\n  slug           器官 slug\n\noptions:\n  -h, --help     show this help message and exit\n  --input INPUT  输入 JSON 路径；- 表示 stdin\n  --basis BASIS  条文库 JSON 路径（缺省=空条文库）\n  --json         机器可读输出\n";
const HELP_CASE: &str = "usage: speccalc case [-h] {init} ...\n\npositional arguments:\n  {init}\n    init      从 M-1 / CFRP 参数卡生成 calculation-case\n\noptions:\n  -h, --help  show this help message and exit\n";
const HELP_CASE_INIT: &str = "usage: speccalc case init [-h] [--from SOURCE] [--case-id CASE_ID]\n                          [--module MODULE] [--module-version MODULE_VERSION]\n                          --out OUT\n\noptions:\n  -h, --help            show this help message and exit\n  --from SOURCE         输入参数卡 JSON；缺省=samples/formwork-scaffold/calc-\n                        example.json\n  --case-id CASE_ID     显式算例 ID（缺省取输入卡 case_id）\n  --module MODULE       器官 slug（formwork-scaffold / member-strengthening）\n  --module-version MODULE_VERSION\n                        钉死器官版本（缺省取已注册版本）\n  --out OUT             calculation-case 输出文件\n";
const HELP_BOOK: &str = "usage: speccalc book [-h] {build,verify,impact} ...\n\npositional arguments:\n  {build,verify,impact}\n    build               由 case + 器官记录组装计算册（只写暂存区）\n    verify              独立重算并发布最终计算册\n    impact              只读：某参数变更影响的 book 行（按 IR 实际求值依赖）\n\noptions:\n  -h, --help            show this help message and exit\n";
const HELP_BOOK_BUILD: &str = "usage: speccalc book build [-h] --case CASE [--basis BASIS] --out OUT [--json]\n\noptions:\n  -h, --help     show this help message and exit\n  --case CASE    calculation-case JSON\n  --basis BASIS  条文库 JSON；缺省=器官 data 的条款表\n  --out OUT      输出目录（只写 .staging/）\n  --json         机器可读输出\n";
const HELP_BOOK_VERIFY: &str = "usage: speccalc book verify [-h] --case CASE [--book BOOK] --out OUT [--json]\n\noptions:\n  -h, --help   show this help message and exit\n  --case CASE  calculation-case JSON\n  --book BOOK  待验书；缺省=<out>/.staging/<case_id>.book.json，其次最终书\n  --out OUT    发布目录\n  --json       机器可读输出\n";
const HELP_BOOK_IMPACT: &str = "usage: speccalc book impact [-h] --case CASE --book BOOK --param PARAM\n                            [--json]\n\noptions:\n  -h, --help     show this help message and exit\n  --case CASE    calculation-case JSON\n  --book BOOK    待分析书（staging 或最终）\n  --param PARAM  case 参数 ID\n  --json         机器可读输出\n";

/// argparse-style error: full stderr block (usage + "speccalc ...: error: ...").
fn arg_error(usage: &str, prog: &str, message: &str) -> OrganError {
    OrganError::input(
        "ArgparseError",
        format!("{}{}: error: {}\n", usage, prog, message),
    )
}

fn write_err(e: std::io::Error) -> OrganError {
    OrganError::os_error(e.to_string())
}

#[derive(Debug, Default, Clone)]
struct Args {
    positional: Vec<String>,
    values: Vec<(String, String)>,
    flags: Vec<String>,
    unknown: Vec<String>,
    help: bool,
}

impl Args {
    fn value(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }
}

/// argparse-like parse for the real (non-subcommand) parsers.
fn parse_args(argv: &[String], value_opts: &[&str], flag_opts: &[&str]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut i = 0;
    while i < argv.len() {
        let tok = &argv[i];
        if tok == "-h" || tok == "--help" {
            out.help = true;
            return Ok(out);
        }
        if let Some(rest) = tok.strip_prefix("--") {
            let (name, inline) = match rest.split_once('=') {
                Some((n, v)) => (format!("--{}", n), Some(v.to_string())),
                None => (format!("--{}", rest), None),
            };
            if value_opts.contains(&name.as_str()) {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        i += 1;
                        match argv.get(i) {
                            Some(v) => v.clone(),
                            None => {
                                return Err(format!("argument {}: expected one argument", name));
                            }
                        }
                    }
                };
                out.values.push((name, value));
            } else if flag_opts.contains(&name.as_str()) {
                if inline.is_some() {
                    return Err(format!("argument {}: ignored explicit argument", name));
                }
                out.flags.push(name);
            } else {
                out.unknown.push(tok.clone());
            }
        } else if tok.starts_with('-') && tok.len() > 1 {
            out.unknown.push(tok.clone());
        } else {
            out.positional.push(tok.clone());
        }
        i += 1;
    }
    Ok(out)
}

pub use organ_core::cli::{crlf_translate, crlf_translate_str};

/// Runs the CLI into \`out\` (stdout buffer); newline translation is applied by
/// the caller (the binary) exactly like Python text-mode stdout.
pub fn run(argv: &[String], out: &mut dyn Write) -> Result<i32, OrganError> {
    if argv.is_empty() {
        write!(out, "{}", HELP_MAIN).map_err(write_err)?;
        return Ok(EXIT_OK);
    }
    match argv[0].as_str() {
        "--version" => {
            writeln!(out, "{} {}", PRODUCT, PRODUCT_VERSION).map_err(write_err)?;
            Ok(EXIT_OK)
        }
        "-h" | "--help" => {
            write!(out, "{}", HELP_MAIN).map_err(write_err)?;
            Ok(EXIT_OK)
        }
        "list" => cmd_list(&argv[1..], out),
        "check" => cmd_check(&argv[1..], out),
        "case" => cmd_case(&argv[1..], out),
        "book" => cmd_book(&argv[1..], out),
        other => Err(arg_error(
            USAGE_MAIN,
            "speccalc",
            &format!(
                "argument command: invalid choice: {} (choose from 'list', 'check', 'case', 'book')",
                json::py_repr_str(other)
            ),
        )),
    }
}

fn finish_unknown(parsed: &Args) -> Result<(), OrganError> {
    if !parsed.unknown.is_empty() {
        return Err(arg_error(
            USAGE_MAIN,
            "speccalc",
            &format!("unrecognized arguments: {}", parsed.unknown.join(" ")),
        ));
    }
    Ok(())
}

fn cmd_list(argv: &[String], out: &mut dyn Write) -> Result<i32, OrganError> {
    let parsed = parse_args(argv, &[], &["--json"])
        .map_err(|m| arg_error(USAGE_LIST, "speccalc list", &m))?;
    if parsed.help {
        write!(out, "{}", HELP_LIST).map_err(write_err)?;
        return Ok(EXIT_OK);
    }
    finish_unknown(&parsed)?;
    if !parsed.positional.is_empty() {
        return Err(arg_error(
            USAGE_MAIN,
            "speccalc",
            &format!("unrecognized arguments: {}", parsed.positional.join(" ")),
        ));
    }
    let reg = registry();
    if parsed.flag("--json") {
        out.write_all(reg.list_json().to_python_line().as_bytes())
            .map_err(write_err)?;
    } else {
        for line in reg.list_lines() {
            writeln!(out, "{}", line).map_err(write_err)?;
        }
    }
    Ok(EXIT_OK)
}

fn cmd_check(argv: &[String], out: &mut dyn Write) -> Result<i32, OrganError> {
    let parsed = parse_args(argv, &["--input", "--basis"], &["--json"])
        .map_err(|m| arg_error(USAGE_CHECK, "speccalc check", &m))?;
    if parsed.help {
        write!(out, "{}", HELP_CHECK).map_err(write_err)?;
        return Ok(EXIT_OK);
    }
    // argparse: required options first, then positional slug
    let mut missing: Vec<&str> = Vec::new();
    if parsed.value("--input").is_none() {
        missing.push("--input");
    }
    if parsed.positional.is_empty() {
        missing.push("slug");
    }
    if !missing.is_empty() {
        return Err(arg_error(
            USAGE_CHECK,
            "speccalc check",
            &format!(
                "the following arguments are required: {}",
                missing.join(", ")
            ),
        ));
    }
    finish_unknown(&parsed)?;
    if parsed.positional.len() > 1 {
        return Err(arg_error(
            USAGE_MAIN,
            "speccalc",
            &format!(
                "unrecognized arguments: {}",
                parsed.positional[1..].join(" ")
            ),
        ));
    }
    let slug = &parsed.positional[0];
    let input = parsed.value("--input").unwrap();
    let pack = registry().get(slug)?;
    let subject = io::read_json_object(input)?;
    let missing_fields: Vec<&str> = pack
        .input_fields
        .iter()
        .filter(|name| !subject.contains_key(name))
        .map(|name| name.as_str())
        .collect();
    if !missing_fields.is_empty() {
        return Err(OrganError::value_error(format!(
            "输入缺少必填字段：{}",
            missing_fields.join(", ")
        )));
    }
    let basis = match parsed.value("--basis") {
        Some(path) if !path.is_empty() => io::load_basis(path)?,
        _ => Basis::empty(),
    };
    let records = (pack.evaluate)(&subject, &basis)?;
    let report = Report::speccalc(
        PRODUCT,
        &pack.slug,
        &pack.version,
        &io::subject_label(input),
        records,
    )?;
    if parsed.flag("--json") {
        out.write_all(report.json_text().as_bytes())
            .map_err(write_err)?;
    } else {
        let where_of = |r: &Record| -> String {
            if r.basis_ref.is_some() {
                format!(
                    "{} {}（{}）",
                    r.basis_field_text(0),
                    r.basis_field_text(1),
                    r.basis_field_text(2)
                )
            } else {
                "无依据".to_string()
            }
        };
        let summary = format!(
            "合计 {} 条，阻断 {} 条（ok={} rejected={}）",
            report.total(),
            report.blocking().len(),
            report.count("ok"),
            report.count("rejected")
        );
        for line in report.lines(&where_of, &summary) {
            writeln!(out, "{}", line).map_err(write_err)?;
        }
    }
    Ok(report.exit_code())
}

fn cmd_case(argv: &[String], out: &mut dyn Write) -> Result<i32, OrganError> {
    if argv.is_empty() {
        return Err(OrganError::input(
            "UsageError",
            "用法：speccalc case init --out <file> [--from <file>]\n",
        ));
    }
    match argv[0].as_str() {
        "-h" | "--help" => {
            write!(out, "{}", HELP_CASE).map_err(write_err)?;
            Ok(EXIT_OK)
        }
        "init" => cmd_case_init(&argv[1..], out),
        other => Err(arg_error(
            USAGE_CASE,
            "speccalc case",
            &format!(
                "argument case_command: invalid choice: {} (choose from 'init')",
                json::py_repr_str(other)
            ),
        )),
    }
}

fn cmd_case_init(argv: &[String], out: &mut dyn Write) -> Result<i32, OrganError> {
    let parsed = parse_args(
        argv,
        &[
            "--from",
            "--case-id",
            "--module",
            "--module-version",
            "--out",
        ],
        &[],
    )
    .map_err(|m| arg_error(USAGE_CASE_INIT, "speccalc case init", &m))?;
    if parsed.help {
        write!(out, "{}", HELP_CASE_INIT).map_err(write_err)?;
        return Ok(EXIT_OK);
    }
    if parsed.value("--out").is_none() {
        return Err(arg_error(
            USAGE_CASE_INIT,
            "speccalc case init",
            "the following arguments are required: --out",
        ));
    }
    finish_unknown(&parsed)?;
    if !parsed.positional.is_empty() {
        return Err(arg_error(
            USAGE_MAIN,
            "speccalc",
            &format!("unrecognized arguments: {}", parsed.positional.join(" ")),
        ));
    }
    let out_path = parsed.value("--out").unwrap();
    let res = workflow::case_init(
        parsed.value("--from"),
        parsed.value("--case-id"),
        parsed.value("--module").unwrap_or(workflow::SUPPORTED_SLUG),
        parsed.value("--module-version"),
        out_path,
    )?;
    writeln!(out, "case init: {}（case_id={}）", res.path, res.case_id).map_err(write_err)?;
    let _ = &res;
    Ok(EXIT_OK)
}

fn cmd_book(argv: &[String], out: &mut dyn Write) -> Result<i32, OrganError> {
    if argv.is_empty() {
        return Err(OrganError::input(
            "UsageError",
            "用法：speccalc book build --case <file> --out <dir> [--basis <file>]\n      speccalc book verify --case <file> --out <dir> [--book <file>]\n      speccalc book impact --case <file> --book <file> --param <id>\n",
        ));
    }
    match argv[0].as_str() {
        "-h" | "--help" => {
            write!(out, "{}", HELP_BOOK).map_err(write_err)?;
            Ok(EXIT_OK)
        }
        "build" => cmd_book_build(&argv[1..], out),
        "verify" => cmd_book_verify(&argv[1..], out),
        "impact" => cmd_book_impact(&argv[1..], out),
        other => Err(arg_error(
            USAGE_BOOK,
            "speccalc book",
            &format!(
                "argument book_command: invalid choice: {} (choose from 'build', 'verify', 'impact')",
                json::py_repr_str(other)
            ),
        )),
    }
}

fn cmd_book_build(argv: &[String], out: &mut dyn Write) -> Result<i32, OrganError> {
    let parsed = parse_args(argv, &["--case", "--basis", "--out"], &["--json"])
        .map_err(|m| arg_error(USAGE_BOOK_BUILD, "speccalc book build", &m))?;
    if parsed.help {
        write!(out, "{}", HELP_BOOK_BUILD).map_err(write_err)?;
        return Ok(EXIT_OK);
    }
    let mut missing: Vec<&str> = Vec::new();
    if parsed.value("--case").is_none() {
        missing.push("--case");
    }
    if parsed.value("--out").is_none() {
        missing.push("--out");
    }
    if !missing.is_empty() {
        return Err(arg_error(
            USAGE_BOOK_BUILD,
            "speccalc book build",
            &format!(
                "the following arguments are required: {}",
                missing.join(", ")
            ),
        ));
    }
    finish_unknown(&parsed)?;
    if !parsed.positional.is_empty() {
        return Err(arg_error(
            USAGE_MAIN,
            "speccalc",
            &format!("unrecognized arguments: {}", parsed.positional.join(" ")),
        ));
    }
    let result = workflow::book_build(
        parsed.value("--case").unwrap(),
        parsed.value("--out").unwrap(),
        parsed.value("--basis"),
    )?;
    if parsed.flag("--json") {
        let payload = json::JsonValue::obj(vec![
            (
                "book_id",
                result
                    .book_id
                    .clone()
                    .map(json::JsonValue::str)
                    .unwrap_or(json::JsonValue::Null),
            ),
            (
                "status",
                result
                    .status
                    .clone()
                    .map(json::JsonValue::str)
                    .unwrap_or(json::JsonValue::Null),
            ),
            (
                "staged",
                result
                    .staged
                    .clone()
                    .map(json::JsonValue::str)
                    .unwrap_or(json::JsonValue::Null),
            ),
            (
                "summary",
                result.summary.clone().unwrap_or(json::JsonValue::Null),
            ),
            ("exit_code", json::JsonValue::Int(result.exit_code as i64)),
            ("message", json::JsonValue::str(result.message.clone())),
        ]);
        out.write_all(payload.to_python_line().as_bytes())
            .map_err(write_err)?;
    } else {
        if let Some(book_id) = &result.book_id {
            writeln!(out, "book build :: {}", book_id).map_err(write_err)?;
        }
        if let Some(staged) = &result.staged {
            writeln!(out, "暂存: {}", staged).map_err(write_err)?;
        }
        writeln!(out, "{}", result.message).map_err(write_err)?;
    }
    Ok(result.exit_code)
}

fn cmd_book_impact(argv: &[String], out: &mut dyn Write) -> Result<i32, OrganError> {
    let parsed = parse_args(argv, &["--case", "--book", "--param"], &["--json"])
        .map_err(|m| arg_error(USAGE_BOOK_IMPACT, "speccalc book impact", &m))?;
    if parsed.help {
        write!(out, "{}", HELP_BOOK_IMPACT).map_err(write_err)?;
        return Ok(EXIT_OK);
    }
    let mut missing: Vec<&str> = Vec::new();
    if parsed.value("--case").is_none() {
        missing.push("--case");
    }
    if parsed.value("--book").is_none() {
        missing.push("--book");
    }
    if parsed.value("--param").is_none() {
        missing.push("--param");
    }
    if !missing.is_empty() {
        return Err(arg_error(
            USAGE_BOOK_IMPACT,
            "speccalc book impact",
            &format!(
                "the following arguments are required: {}",
                missing.join(", ")
            ),
        ));
    }
    finish_unknown(&parsed)?;
    if !parsed.positional.is_empty() {
        return Err(arg_error(
            USAGE_MAIN,
            "speccalc",
            &format!("unrecognized arguments: {}", parsed.positional.join(" ")),
        ));
    }
    let report = workflow::book_impact(
        parsed.value("--case").unwrap(),
        parsed.value("--book").unwrap(),
        parsed.value("--param").unwrap(),
    )?;
    if parsed.flag("--json") {
        out.write_all(report.to_python_line().as_bytes())
            .map_err(write_err)?;
        return Ok(EXIT_OK);
    }
    let s = |k: &str| -> String {
        report
            .get(k)
            .filter(|v| v.truthy())
            .map(json::py_str)
            .unwrap_or_else(|| "None".to_string())
    };
    let list_of = |k: &str| -> Vec<String> {
        report
            .get(k)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().map(json::py_str).collect())
            .unwrap_or_default()
    };
    writeln!(
        out,
        "book impact :: {} · param={}",
        s("book_id"),
        s("param_id")
    )
    .map_err(write_err)?;
    let affected = list_of("affected_line_keys");
    writeln!(
        out,
        "affected（{}）: {}",
        affected.len(),
        if affected.is_empty() {
            "（无）".to_string()
        } else {
            affected.join("；")
        }
    )
    .map_err(write_err)?;
    let direct = list_of("direct_line_keys");
    writeln!(
        out,
        "direct（{}）: {}",
        direct.len(),
        if direct.is_empty() {
            "（无）".to_string()
        } else {
            direct.join("；")
        }
    )
    .map_err(write_err)?;
    let via = list_of("via_upstream");
    writeln!(
        out,
        "via_upstream（{}）: {}",
        via.len(),
        if via.is_empty() {
            "（无）".to_string()
        } else {
            via.join("；")
        }
    )
    .map_err(write_err)?;
    let skipped: Vec<String> = report
        .get("skipped_overrides")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|item| {
                    format!(
                        "{}:{}",
                        json::py_str(item.get("scenario_id").unwrap_or(&json::JsonValue::Null)),
                        json::py_str(item.get("param_id").unwrap_or(&json::JsonValue::Null))
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    writeln!(
        out,
        "skipped_overrides: {}",
        if skipped.is_empty() {
            "（无）".to_string()
        } else {
            skipped.join("；")
        }
    )
    .map_err(write_err)?;
    let narrative = list_of("narrative_only");
    writeln!(
        out,
        "narrative_only: {}",
        if narrative.is_empty() {
            "（无）".to_string()
        } else {
            narrative.join("；")
        }
    )
    .map_err(write_err)?;
    writeln!(out, "只读报告：不改书；改参数仍须整册重建 + 重验。").map_err(write_err)?;
    Ok(EXIT_OK)
}

fn cmd_book_verify(argv: &[String], out: &mut dyn Write) -> Result<i32, OrganError> {
    let parsed = parse_args(argv, &["--case", "--book", "--out"], &["--json"])
        .map_err(|m| arg_error(USAGE_BOOK_VERIFY, "speccalc book verify", &m))?;
    if parsed.help {
        write!(out, "{}", HELP_BOOK_VERIFY).map_err(write_err)?;
        return Ok(EXIT_OK);
    }
    let mut missing: Vec<&str> = Vec::new();
    if parsed.value("--case").is_none() {
        missing.push("--case");
    }
    if parsed.value("--out").is_none() {
        missing.push("--out");
    }
    if !missing.is_empty() {
        return Err(arg_error(
            USAGE_BOOK_VERIFY,
            "speccalc book verify",
            &format!(
                "the following arguments are required: {}",
                missing.join(", ")
            ),
        ));
    }
    finish_unknown(&parsed)?;
    if !parsed.positional.is_empty() {
        return Err(arg_error(
            USAGE_MAIN,
            "speccalc",
            &format!("unrecognized arguments: {}", parsed.positional.join(" ")),
        ));
    }
    let result = workflow::book_verify(
        parsed.value("--case").unwrap(),
        parsed.value("--out").unwrap(),
        parsed.value("--book"),
    )?;
    let get = |k: &str| -> json::JsonValue {
        result
            .verify
            .get(k)
            .cloned()
            .unwrap_or(json::JsonValue::Null)
    };
    let book_ref = get("book_ref");
    let nested = |obj: &json::JsonValue, k: &str| -> json::JsonValue {
        obj.get(k).cloned().unwrap_or(json::JsonValue::Null)
    };
    if parsed.flag("--json") {
        let payload = json::JsonValue::obj(vec![
            ("book_id", nested(&book_ref, "book_id")),
            ("verify_id", get("verify_id")),
            ("verdict", get("verdict")),
            ("status_at_verify", nested(&book_ref, "status_at_verify")),
            ("exit_code", json::JsonValue::Int(result.exit_code as i64)),
            (
                "published",
                json::JsonValue::obj(vec![
                    ("book", opt_str(&result.published_book)),
                    ("verify", opt_str(&result.published_verify)),
                    ("markdown", opt_str(&result.published_markdown)),
                ]),
            ),
            ("summary", get("summary")),
            ("message", json::JsonValue::str(result.message.clone())),
        ]);
        out.write_all(payload.to_python_line().as_bytes())
            .map_err(write_err)?;
    } else {
        writeln!(
            out,
            "book verify :: {}",
            json::py_str(&nested(&book_ref, "book_id"))
        )
        .map_err(write_err)?;
        writeln!(out, "verify_id: {}", json::py_str(&get("verify_id"))).map_err(write_err)?;
        writeln!(
            out,
            "结论: {}（exit_code={}）",
            json::py_str(&get("verdict")),
            result.exit_code
        )
        .map_err(write_err)?;
        match &result.published_book {
            Some(book) => {
                writeln!(
                    out,
                    "已发布: {} / {} / {}",
                    book,
                    result
                        .published_verify
                        .clone()
                        .unwrap_or_else(|| "None".to_string()),
                    result
                        .published_markdown
                        .clone()
                        .unwrap_or_else(|| "None".to_string())
                )
                .map_err(write_err)?;
            }
            None => {
                writeln!(
                    out,
                    "未发布最终 book/md；失败 verify: {}",
                    result
                        .published_verify
                        .clone()
                        .unwrap_or_else(|| "None".to_string())
                )
                .map_err(write_err)?;
            }
        }
        writeln!(out, "{}", result.message).map_err(write_err)?;
    }
    Ok(result.exit_code)
}

fn opt_str(value: &Option<String>) -> json::JsonValue {
    match value {
        Some(s) => json::JsonValue::str(s.clone()),
        None => json::JsonValue::Null,
    }
}

/// Renders errors the way the legacy \`main()\` does: \`输入不合法：\` for exit 2,
/// \`<ExcName>: \` for exit 3, and raw argparse text for CLI usage errors.
pub fn render_error(err: &OrganError) -> String {
    match err.name.as_str() {
        "ArgparseError" | "UsageError" => err.message.clone(),
        _ => format!(
            "{}\n",
            err.render(&organ_core::exit::ErrorStyle::standard())
        ),
    }
}

#[allow(dead_code)]
fn unused_exit_input() -> i32 {
    EXIT_INPUT
}
