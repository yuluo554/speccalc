//! Workflow layer: \`case init\`, \`book build|verify|impact\` (port of
//! \`io/case.py\`, \`io/book.py\`, \`io/verify.py\`, \`io/impact.py\`).

use crate::book;
use crate::book_verify;
use crate::impact;
use crate::registry;
use organ_core::basis::Basis;
use organ_core::exit::{OrganError, EXIT_BLOCKED, EXIT_OK};
use organ_core::io;
use organ_core::json::{self, JsonValue};
use std::path::{Path, PathBuf};

pub const SUPPORTED_SLUG: &str = book::SUPPORTED_SLUG;
const DEFAULT_CASE_SOURCE: &str = "samples/formwork-scaffold/calc-example.json";

// ---------------------------------------------------------------------------
// Python pathlib-compatible path strings (Windows: '/' becomes '\')
// ---------------------------------------------------------------------------

/// \`str(Path(input))\` on this platform.
pub fn py_path_str(input: &str) -> String {
    if !cfg!(windows) {
        return input.to_string();
    }
    normalize_windows_path(input)
}

fn normalize_windows_path(input: &str) -> String {
    let text = input.replace('/', "\\");
    let (prefix, rest) = if let Some(stripped) = text.strip_prefix("\\\\") {
        ("\\\\", stripped)
    } else if let Some(stripped) = text.strip_prefix('\\') {
        ("\\", stripped)
    } else if text.len() >= 2 && text.as_bytes()[1] == b':' {
        (&text[..2], &text[2..])
    } else {
        ("", text.as_str())
    };
    let rest = rest.strip_prefix('\\').unwrap_or(rest);
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." && parts.last().map(|p| *p != "..").unwrap_or(false) {
            parts.pop();
            continue;
        }
        parts.push(part);
    }
    let joined = parts.join("\\");
    if prefix.is_empty() {
        if joined.is_empty() {
            ".".to_string()
        } else {
            joined
        }
    } else if prefix == "\\" || prefix == "\\\\" {
        format!("{}{}", prefix, joined)
    } else if joined.is_empty() {
        format!("{}\\", prefix)
    } else {
        format!("{}...{}", prefix, joined).replace("......", "\\")
    }
}

fn path_from(input: &str) -> PathBuf {
    PathBuf::from(input.replace('/', std::path::MAIN_SEPARATOR_STR))
}

// ---------------------------------------------------------------------------
// case init
// ---------------------------------------------------------------------------

pub struct CaseInitResult {
    pub path: String,
    pub case_id: String,
}

pub fn case_init(
    source: Option<&str>,
    case_id: Option<&str>,
    module: &str,
    module_version: Option<&str>,
    out: &str,
) -> Result<CaseInitResult, OrganError> {
    let (source_str, source_label) = match source {
        Some(s) => {
            let label = if book::is_absolute_path(s) {
                book::path_name(s)
            } else {
                s.to_string()
            };
            (s.to_string(), label)
        }
        None => (
            DEFAULT_CASE_SOURCE.to_string(),
            DEFAULT_CASE_SOURCE.to_string(),
        ),
    };
    let payload = io::read_json_object(&source_str)?;
    let version = match module_version {
        Some(v) => v.to_string(),
        None => registry().get(module)?.version.clone(),
    };
    let case = book::case_from_card(&payload, case_id, module, Some(&version), &source_label)?;
    let path = write_case(&case, out)?;
    let case_id_text = json::py_str(case.get("case_id").unwrap_or(&JsonValue::Null));
    Ok(CaseInitResult {
        path,
        case_id: case_id_text,
    })
}

fn write_case(case: &JsonValue, out_path: &str) -> Result<String, OrganError> {
    let path = path_from(out_path);
    if path.exists() && path.is_dir() {
        return Err(OrganError::value_error(format!(
            "case 输出路径是目录：{}",
            py_path_str(out_path)
        )));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                os_err(
                    &py_path_str(parent.as_os_str().to_string_lossy().as_ref()),
                    &e,
                )
            })?;
        }
    }
    io::write_json_atomic(&path, case)?;
    Ok(py_path_str(out_path))
}

fn os_err(path: &str, err: &std::io::Error) -> OrganError {
    io::py_os_error(path, err)
}

fn load_case(path: &str) -> Result<JsonValue, OrganError> {
    let case = io::read_json_object(path)?;
    book::validate_case(&case)?;
    Ok(case)
}

// ---------------------------------------------------------------------------
// book build
// ---------------------------------------------------------------------------

pub struct BuildOutcome {
    pub exit_code: i32,
    pub book_id: Option<String>,
    pub status: Option<String>,
    pub staged: Option<String>,
    pub summary: Option<JsonValue>,
    pub message: String,
}

fn staging_path(out_dir: &str, case_id: &str) -> Result<(PathBuf, String), OrganError> {
    let out = path_from(out_dir);
    if out.exists() && !out.is_dir() {
        return Err(OrganError::value_error(format!(
            "输出路径不是目录：{}",
            py_path_str(out_dir)
        )));
    }
    let staging = out.join(".staging");
    if staging.exists() && !staging.is_dir() {
        return Err(OrganError::value_error(format!(
            "暂存路径不是目录：{}",
            py_path_str(&format!("{}/.staging", out_dir))
        )));
    }
    std::fs::create_dir_all(&staging)
        .map_err(|e| os_err(&py_path_str(&format!("{}/.staging", out_dir)), &e))?;
    let file = staging.join(format!("{}.book.json", case_id));
    let rel = format!(".staging/{}.book.json", case_id);
    Ok((file, rel))
}

fn default_basis_generic(slug: &str) -> Result<Basis, OrganError> {
    // Legacy default_basis(): clauses from the organ data pack (deduped by
    // code+clause), version "<slug>-<VERSION>", text = topic.
    let (text, version) = match slug {
        "formwork-scaffold" => (
            include_str!("../data/formwork-scaffold.json"),
            "formwork-scaffold-0.1.0",
        ),
        "member-strengthening" => (
            include_str!("../data/member-strengthening.json"),
            "member-strengthening-0.1.0",
        ),
        _ => {
            return Err(OrganError::contract_error(format!(
                "器官 {} 未提供 default_basis",
                slug
            )))
        }
    };
    let data = json::parse(text).map_err(|e| OrganError::contract_error(e.to_string()))?;
    let clauses = data
        .get("clauses")
        .and_then(|c| c.as_object())
        .map(|pairs| pairs.to_vec())
        .unwrap_or_default();
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut out: Vec<JsonValue> = Vec::new();
    for (_, entry) in clauses {
        let code = entry.get("code").cloned().unwrap_or(JsonValue::Null);
        let clause = entry.get("clause").cloned().unwrap_or(JsonValue::Null);
        let key = (json::py_str(&code), json::py_str(&clause));
        let cl_ver = entry.get("version").cloned().unwrap_or(JsonValue::Null);
        if slug == "member-strengthening" && !cl_ver.truthy() {
            return Err(OrganError::contract_error(format!(
                "条款 {} {} 缺 version",
                key.0, key.1
            )));
        }
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let topic = entry.get("topic").cloned().unwrap_or(JsonValue::Null);
        let text_value = match topic {
            JsonValue::Null => JsonValue::str(""),
            other => other,
        };
        out.push(JsonValue::obj(vec![
            ("code", code),
            ("clause", clause),
            (
                "version",
                if cl_ver.truthy() {
                    cl_ver
                } else {
                    JsonValue::str("")
                },
            ),
            ("text", text_value),
        ]));
    }
    let payload = JsonValue::obj(vec![
        ("version", JsonValue::str(version)),
        ("clauses", JsonValue::Array(out)),
    ]);
    Basis::from_clauses_json(&payload)
}

pub fn book_build(
    case_path: &str,
    out_dir: &str,
    basis_path: Option<&str>,
) -> Result<BuildOutcome, OrganError> {
    let case = load_case(case_path)?;
    let slug = case
        .get("module")
        .and_then(|m| m.get("slug"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let case_version = case
        .get("module")
        .and_then(|m| m.get("version"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let pack = registry().get(&slug)?;
    if pack.version != case_version {
        return Err(OrganError::contract_error(format!(
            "case 钉死器官版本 {}，已安装 {}；不得静默换算法",
            case_version, pack.version
        )));
    }
    let basis = match basis_path {
        Some(path) if !path.is_empty() => io::load_basis(path)?,
        _ => default_basis_for(&slug)?,
    };
    let case_id = json::py_str(case.get("case_id").unwrap_or(&JsonValue::Null));

    let built: Result<(JsonValue, String), OrganError> = (|| {
        if slug == book::SUPPORTED_SLUG {
            let subject = book::formwork_subject(&case)?;
            let records = (pack.evaluate)(&subject, &basis)?;
            let book_value = book::assemble_formwork(&case, &records)?;
            let verdict = book_value
                .get("lines")
                .and_then(|l| l.get_idx(0))
                .and_then(|l| l.get("verdict"))
                .cloned()
                .unwrap_or(JsonValue::Null);
            let status = book_value.get("status").cloned().unwrap_or(JsonValue::Null);
            let message = format!(
                "M-1 计算行 {}；book status={}；仅暂存，未发布",
                json::py_str(&verdict),
                json::py_str(&status)
            );
            Ok((book_value, message))
        } else if slug == "member-strengthening" {
            let scenarios = book::member_scenarios(&case)?;
            let mut rows: Vec<(book::MemberScenario, Vec<organ_core::ledger::Record>)> = Vec::new();
            for scenario in scenarios {
                let records = (pack.evaluate)(&scenario.subject, &basis)?;
                rows.push((scenario, records));
            }
            let book_value = book::assemble_member(&case, &rows)?;
            let lines_len = book_value
                .get("lines")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            let summary = book_value
                .get("summary")
                .cloned()
                .unwrap_or(JsonValue::Null);
            let status = book_value.get("status").cloned().unwrap_or(JsonValue::Null);
            let message = format!(
                "CFRP 计算行 {} 条（ok={}/rejected={}）；book status={}；仅暂存，未发布",
                lines_len,
                summary
                    .get("ok")
                    .map(json::py_str)
                    .unwrap_or_else(|| "0".to_string()),
                summary
                    .get("rejected")
                    .map(json::py_str)
                    .unwrap_or_else(|| "0".to_string()),
                json::py_str(&status)
            );
            Ok((book_value, message))
        } else {
            Err(OrganError::contract_error(format!(
                "本切片只支持 {}，得到 {}",
                book::SUPPORTED_SLUGS.join("/"),
                json::py_repr_str(&slug)
            )))
        }
    })();

    let (book_value, message) = match built {
        Ok(v) => v,
        Err(err) if book::is_delivery_failed(&err) => {
            return Ok(BuildOutcome {
                exit_code: EXIT_BLOCKED,
                book_id: None,
                status: None,
                staged: None,
                summary: None,
                message: err.message,
            });
        }
        Err(err) => return Err(err),
    };

    let (staged_file, staged_rel) = staging_path(out_dir, &case_id)?;
    io::write_json_atomic(&staged_file, &book_value)?;
    let rejected = book_value
        .get("summary")
        .and_then(|s| s.get("rejected"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let blocked = book_value
        .get("summary")
        .and_then(|s| s.get("blocked"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let code = if rejected != 0 || blocked != 0 {
        EXIT_BLOCKED
    } else {
        EXIT_OK
    };
    let book_id = book_value
        .get("book_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let status = book_value
        .get("status")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let summary = book_value.get("summary").cloned();
    Ok(BuildOutcome {
        exit_code: code,
        book_id,
        status,
        staged: Some(staged_rel),
        summary,
        message,
    })
}

// ---------------------------------------------------------------------------
// book verify
// ---------------------------------------------------------------------------

pub struct VerifyOutcome {
    pub exit_code: i32,
    pub verify: JsonValue,
    pub published_book: Option<String>,
    pub published_verify: Option<String>,
    pub published_markdown: Option<String>,
    pub message: String,
}

fn resolve_book_path(
    out_dir: &str,
    case_id: &str,
    book_path: Option<&str>,
) -> Result<PathBuf, OrganError> {
    if let Some(bp) = book_path {
        if !bp.is_empty() {
            let path = path_from(bp);
            if !path.exists() {
                return Err(OrganError::value_error(format!(
                    "书文件不存在：{}",
                    py_path_str(bp)
                )));
            }
            return Ok(path);
        }
    }
    let out = path_from(out_dir);
    let staging = out.join(".staging").join(format!("{}.book.json", case_id));
    if staging.exists() {
        return Ok(staging);
    }
    let final_path = out.join(format!("{}.book.json", case_id));
    if final_path.exists() {
        return Ok(final_path);
    }
    Err(OrganError::value_error(format!(
        "未找到待验书（staging 或最终）：{}",
        py_path_str(&format!("{}/.staging/{}.book.json", out_dir, case_id))
    )))
}

fn load_rule_data(slug: &str) -> Option<JsonValue> {
    let text = match slug {
        "excavation-monitor" => include_str!("../data/excavation-monitor.json"),
        "formwork-scaffold" => include_str!("../data/formwork-scaffold.json"),
        "hazard-scheme-check" => include_str!("../data/hazard-scheme-check.json"),
        "member-strengthening" => include_str!("../data/member-strengthening.json"),
        "pavement-mqi" => include_str!("../data/pavement-mqi.json"),
        "steel-member" => include_str!("../data/steel-member.json"),
        _ => return None,
    };
    json::parse(text).ok()
}

fn load_data(slug: &str) -> (Option<JsonValue>, Vec<JsonValue>) {
    match load_rule_data(slug) {
        None => (
            None,
            vec![JsonValue::obj(vec![
                ("where", JsonValue::str("module")),
                (
                    "message",
                    JsonValue::str(format!("缺少模块 data：{}.json", slug)),
                ),
            ])],
        ),
        Some(data) => {
            if data.as_object().is_none() {
                (
                    None,
                    vec![JsonValue::obj(vec![
                        ("where", JsonValue::str("module")),
                        ("message", JsonValue::str("模块 data 必须是对象")),
                    ])],
                )
            } else {
                (Some(data), Vec::new())
            }
        }
    }
}

fn publish(
    out_dir: &str,
    case_id: &str,
    book_value: &JsonValue,
    verify: &JsonValue,
    markdown: &str,
) -> Result<(String, String, String), OrganError> {
    let out = path_from(out_dir);
    std::fs::create_dir_all(&out).map_err(|e| os_err(out_dir, &e))?;
    let book_name = format!("{}.book.json", case_id);
    let verify_name = format!("{}.verify.json", case_id);
    let md_name = format!("{}.book.md", case_id);
    let targets: Vec<(&str, String)> = vec![
        (&book_name, io::json_text(book_value)),
        (&verify_name, io::json_text(verify)),
        (&md_name, markdown.to_string()),
    ];
    let mut temporary: Vec<(PathBuf, PathBuf)> = Vec::new();
    let result: Result<(), OrganError> = (|| {
        for (name, text) in &targets {
            let path = out.join(name);
            let tmp = out.join(format!(".tmp-{}", name));
            std::fs::write(&tmp, text.as_bytes())
                .map_err(|e| os_err(&format!("{}/.tmp-{}", out_dir, name), &e))?;
            temporary.push((tmp, path));
        }
        for (tmp, path) in &temporary {
            std::fs::rename(tmp, path).map_err(|e| os_err(&path.to_string_lossy(), &e))?;
        }
        Ok(())
    })();
    if let Err(err) = result {
        for (tmp, _) in &temporary {
            let _ = std::fs::remove_file(tmp);
        }
        for (name, _) in &targets {
            let path = out.join(name);
            if path.exists() {
                let _ = std::fs::remove_file(&path);
            }
        }
        return Err(err);
    }
    Ok((book_name, verify_name, md_name))
}

fn remove_finals(out_dir: &str, case_id: &str) {
    let out = path_from(out_dir);
    for name in [
        format!("{}.book.json", case_id),
        format!("{}.book.md", case_id),
    ] {
        let path = out.join(&name);
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

pub fn book_verify(
    case_path: &str,
    out_dir: &str,
    book_path: Option<&str>,
) -> Result<VerifyOutcome, OrganError> {
    let case = load_case(case_path)?;
    let case_id = json::py_str(case.get("case_id").unwrap_or(&JsonValue::Null));
    let source_path = resolve_book_path(out_dir, &case_id, book_path)?;
    let source_str = source_path.to_string_lossy().to_string();
    let book_value = io::read_json_object(&source_str)?;
    let out = path_from(out_dir);
    if out.exists() && !out.is_dir() {
        return Err(OrganError::value_error(format!(
            "输出路径不是目录：{}",
            py_path_str(out_dir)
        )));
    }
    let slug = case
        .get("module")
        .and_then(|m| m.get("slug"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let (data, load_errors) = load_data(&slug);
    let outcome = book_verify::verify_case(&case, &book_value, data.as_ref(), &load_errors);

    if let Some(final_book) = &outcome.final_book {
        let (book_name, verify_name, md_name) = publish(
            out_dir,
            &case_id,
            final_book,
            &outcome.verify,
            &outcome.markdown,
        )?;
        let message = format!(
            "verify passed：已发布 {}（status=verified）+ {} + {}；staging 书保留供复核",
            book_name, verify_name, md_name
        );
        return Ok(VerifyOutcome {
            exit_code: outcome.exit_code,
            verify: outcome.verify,
            published_book: Some(book_name),
            published_verify: Some(verify_name),
            published_markdown: Some(md_name),
            message,
        });
    }

    std::fs::create_dir_all(&out).map_err(|e| os_err(out_dir, &e))?;
    remove_finals(out_dir, &case_id);
    let verify_name = format!("{}.verify.json", case_id);
    let verify_path = out.join(&verify_name);
    io::write_text_atomic(&verify_path, &io::json_text(&outcome.verify))?;
    let mut detail = String::new();
    if let Some(first) = outcome
        .verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
    {
        detail = format!(
            "；首个原因 {} @ {}",
            first
                .get("code")
                .map(json::py_str)
                .unwrap_or_else(|| "None".to_string()),
            first
                .get("where")
                .map(json::py_str)
                .unwrap_or_else(|| "None".to_string())
        );
    }
    let verdict = outcome
        .verify
        .get("verdict")
        .map(json::py_str)
        .unwrap_or_else(|| "None".to_string());
    let message = format!(
        "verify {}（exit_code={}）：未发布最终 book/md；已写失败 verify {}{}",
        verdict, outcome.exit_code, verify_name, detail
    );
    Ok(VerifyOutcome {
        exit_code: outcome.exit_code,
        verify: outcome.verify,
        published_book: None,
        published_verify: Some(verify_name),
        published_markdown: None,
        message,
    })
}

// ---------------------------------------------------------------------------
// book impact
// ---------------------------------------------------------------------------

pub fn book_impact(
    case_path: &str,
    book_path: &str,
    param_id: &str,
) -> Result<JsonValue, OrganError> {
    let case = load_case(case_path)?;
    let book_value = io::read_json_object(book_path)?;
    impact::impact_report(&case, &book_value, param_id)
}

#[allow(dead_code)]
fn unused(_: &Path) {}

fn default_basis_for(slug: &str) -> Result<Basis, OrganError> {
    match slug {
        "formwork-scaffold" => crate::organs::formwork_scaffold::default_basis(),
        "member-strengthening" => crate::organs::member_strengthening::default_basis(),
        _ => default_basis_generic(slug),
    }
}

#[allow(dead_code)]
fn unused_fn() {}
