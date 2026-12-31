//! Read-only dependency impact analysis:ended 1:1 port of \`core/impact.py\`.
//!
//! Scope: case + book + param id -> affected book line keys. Never reads files,
//! never modifies the book.

use crate::book::case_content_hash;
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, py_str, JsonValue};
use std::collections::BTreeSet;

pub const IMPACT_SCHEMA_VERSION: &str = "speccalc.r2.impact/1";

pub const IMPACT_NOTE: &str = "依赖按行 formula.ir 与 intermediates[].expr 的实际求值子树统计（check：lhs=result、rhs=limit；numeric：根节点；line 节点只传导上游 result 子树）；命中工况 overrides 的行整体跳过。depends_on/inputs 只是上下文台账，不构成本报告口径。impact 只读，不改书、不构成局部更新许可；改参数仍须整册重建 + 重验。";

fn impact_error(message: String) -> OrganError {
    OrganError::value_error(message)
}

fn result_subtree(line: &JsonValue) -> Option<&JsonValue> {
    let formula = line.get("formula")?;
    formula.as_object()?;
    let root = formula.get("ir")?;
    root.as_object()?;
    if root.get("kind").and_then(|v| v.as_str()) == Some("compare") {
        let lhs = root.get("lhs")?;
        if lhs.as_object().is_some() {
            return Some(lhs);
        }
        return None;
    }
    Some(root)
}

fn limit_subtree(line: &JsonValue) -> Option<&JsonValue> {
    let formula = line.get("formula")?;
    formula.as_object()?;
    let root = formula.get("ir")?;
    if root.as_object().is_none() || root.get("kind").and_then(|v| v.as_str()) != Some("compare") {
        return None;
    }
    let rhs = root.get("rhs")?;
    if rhs.as_object().is_some() {
        Some(rhs)
    } else {
        None
    }
}

fn intermediate_map(line: &JsonValue) -> Vec<(String, JsonValue)> {
    let mut out: Vec<(String, JsonValue)> = Vec::new();
    if let Some(items) = line.get("intermediates").and_then(|v| v.as_array()) {
        for item in items {
            if item.as_object().is_some() {
                if let Some(JsonValue::Str(id)) = item.get("id") {
                    if let Some(slot) = out.iter_mut().find(|(k, _)| k == id) {
                        slot.1 = item.clone();
                    } else {
                        out.push((id.clone(), item.clone()));
                    }
                }
            }
        }
    }
    out
}

struct ExpandState<'a> {
    intermediates: Vec<(String, JsonValue)>,
    all_lines: &'a [(String, JsonValue)],
    through_upstream: bool,
    direct: BTreeSet<String>,
    via: BTreeSet<String>,
    upstream: BTreeSet<String>,
    inter_stack: Vec<String>,
    line_stack: Vec<String>,
}

fn expand(node: &JsonValue, st: &mut ExpandState) {
    match node {
        JsonValue::Object(pairs) => {
            let kind = node.get("kind").and_then(|v| v.as_str());
            if kind == Some("param") {
                if let Some(JsonValue::Str(param_id)) = node.get("param_id") {
                    if st.through_upstream {
                        st.via.insert(param_id.clone());
                    } else {
                        st.direct.insert(param_id.clone());
                    }
                }
                return;
            }
            if kind == Some("intermediate") {
                let intermediate_id = match node.get("id") {
                    Some(JsonValue::Str(s)) => s.clone(),
                    _ => return,
                };
                let declaration = st
                    .intermediates
                    .iter()
                    .find(|(k, _)| *k == intermediate_id)
                    .map(|(_, v)| v.clone());
                if declaration.is_none() || st.inter_stack.contains(&intermediate_id) {
                    return;
                }
                let expr = declaration
                    .unwrap()
                    .get("expr")
                    .cloned()
                    .unwrap_or(JsonValue::Null);
                let mut inter_stack = st.inter_stack.clone();
                inter_stack.push(intermediate_id);
                let prev_inter = std::mem::replace(&mut st.inter_stack, inter_stack);
                expand(&expr, st);
                st.inter_stack = prev_inter;
                return;
            }
            if kind == Some("line") {
                let line_key = match node.get("line_key") {
                    Some(JsonValue::Str(s)) => s.clone(),
                    _ => return,
                };
                st.upstream.insert(line_key.clone());
                if st.line_stack.contains(&line_key) {
                    return;
                }
                let target = match st.all_lines.iter().find(|(k, _)| *k == line_key) {
                    Some((_, v)) => v.clone(),
                    None => return,
                };
                let subtree = match result_subtree(&target) {
                    Some(s) => s.clone(),
                    None => return,
                };
                let target_inter = intermediate_map(&target);
                let prev_inter = std::mem::replace(&mut st.intermediates, target_inter);
                let prev_upstream = st.through_upstream;
                st.through_upstream = true;
                let mut line_stack = st.line_stack.clone();
                line_stack.push(line_key);
                let prev_line = std::mem::replace(&mut st.line_stack, line_stack);
                expand(&subtree, st);
                st.line_stack = prev_line;
                st.through_upstream = prev_upstream;
                st.intermediates = prev_inter;
                return;
            }
            for (_, value) in pairs {
                expand(value, st);
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                expand(item, st);
            }
        }
        _ => {}
    }
}

fn line_dependencies(
    line: &JsonValue,
    all_lines: &[(String, JsonValue)],
) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>) {
    let intermediates = intermediate_map(line);
    let mut st = ExpandState {
        intermediates,
        all_lines,
        through_upstream: false,
        direct: BTreeSet::new(),
        via: BTreeSet::new(),
        upstream: BTreeSet::new(),
        inter_stack: Vec::new(),
        line_stack: Vec::new(),
    };
    if let Some(result) = result_subtree(line) {
        let node = result.clone();
        expand(&node, &mut st);
    }
    if let Some(limit) = limit_subtree(line) {
        let node = limit.clone();
        expand(&node, &mut st);
    }
    (st.direct, st.via, st.upstream)
}

fn narrative_mentions(line: &JsonValue, param_id: &str) -> bool {
    if let Some(JsonValue::Array(depends)) = line.get("depends_on") {
        if depends.iter().any(|d| d.as_str() == Some(param_id)) {
            return true;
        }
    }
    if let Some(JsonValue::Array(inputs)) = line.get("inputs") {
        for entry in inputs {
            if entry.as_object().is_some()
                && entry.get("param_id").and_then(|v| v.as_str()) == Some(param_id)
            {
                return true;
            }
        }
    }
    false
}

/// Read-only impact report: never modifies the book, never reads files.
pub fn impact_report(
    case: &JsonValue,
    book: &JsonValue,
    param_id: &str,
) -> Result<JsonValue, OrganError> {
    let case_ref = match book.get("case_ref") {
        Some(v) if v.as_object().is_some() => v,
        _ => {
            return Err(impact_error(
                "书缺 case_ref，无法确认与当前 case 的绑定".to_string(),
            ))
        }
    };
    let case_id = case.get("case_id").cloned().unwrap_or(JsonValue::Null);
    if case_ref.get("case_id").cloned().unwrap_or(JsonValue::Null) != case_id {
        return Err(impact_error(format!(
            "书绑定算例 {}，不是当前算例 {}",
            case_ref
                .get("case_id")
                .cloned()
                .unwrap_or(JsonValue::Null)
                .py_repr(),
            case_id.py_repr()
        )));
    }
    let expected_hash = case_content_hash(case);
    if case_ref.get("case_content_hash").and_then(|v| v.as_str()) != Some(expected_hash.as_str()) {
        return Err(impact_error(
            "书绑定的 case_content_hash 与当前 case 不一致（stale）；请先整册重建".to_string(),
        ));
    }

    let mut param_ids: Vec<String> = Vec::new();
    if let Some(JsonValue::Array(params)) = case.get("params") {
        for param in params {
            if param.as_object().is_some() {
                if let Some(JsonValue::Str(id)) = param.get("id") {
                    if !param_ids.contains(id) {
                        param_ids.push(id.clone());
                    }
                }
            }
        }
    }
    if !param_ids.iter().any(|p| p == param_id) {
        return Err(impact_error(format!(
            "case 未声明参数：{}",
            py_repr_str(param_id)
        )));
    }

    let mut scenario_ids: Vec<String> = Vec::new();
    let mut overrides: Vec<(String, BTreeSet<String>)> = Vec::new();
    if let Some(JsonValue::Array(scenarios)) = case.get("scenarios") {
        for scenario in scenarios {
            if scenario.as_object().is_none() {
                continue;
            }
            if let Some(JsonValue::Str(sid)) = scenario.get("scenario_id") {
                if !scenario_ids.contains(sid) {
                    scenario_ids.push(sid.clone());
                }
            }
            if let Some(JsonValue::Object(pairs)) = scenario.get("overrides") {
                let sid = py_str(scenario.get("scenario_id").unwrap_or(&JsonValue::Null));
                let keys: BTreeSet<String> = pairs.iter().map(|(k, _)| k.clone()).collect();
                if let Some(slot) = overrides.iter_mut().find(|(k, _)| *k == sid) {
                    slot.1 = keys;
                } else {
                    overrides.push((sid, keys));
                }
            }
        }
    }

    let mut lines: Vec<JsonValue> = Vec::new();
    if let Some(JsonValue::Array(items)) = book.get("lines") {
        for line in items {
            if line.as_object().is_some() && matches!(line.get("line_key"), Some(JsonValue::Str(_)))
            {
                lines.push(line.clone());
            }
        }
    }
    let mut all_lines: Vec<(String, JsonValue)> = Vec::new();
    for line in &lines {
        let key = py_str(line.get("line_key").unwrap_or(&JsonValue::Null));
        if let Some(slot) = all_lines.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = line.clone();
        } else {
            all_lines.push((key, line.clone()));
        }
    }

    let mut direct_keys: BTreeSet<String> = BTreeSet::new();
    let mut via_keys: BTreeSet<String> = BTreeSet::new();
    let mut narrative_keys: BTreeSet<String> = BTreeSet::new();
    let mut skipped: Vec<(String, String)> = Vec::new();
    for line in &lines {
        let governing = match line.get("governing") {
            Some(g) if g.as_object().is_some() => g.clone(),
            _ => JsonValue::Object(Vec::new()),
        };
        let scenario_id = governing
            .get("scenario_id")
            .cloned()
            .unwrap_or(JsonValue::Null);
        let scenario_text = if scenario_id.is_null() {
            String::new()
        } else {
            py_str(&scenario_id)
        };
        let governed = overrides.iter().find(|(k, _)| *k == scenario_text);
        if let Some((_, keys)) = governed {
            if !scenario_id.is_null() && keys.contains(param_id) {
                let item = (
                    scenario_id.as_str().unwrap_or("").to_string(),
                    param_id.to_string(),
                );
                if !skipped.contains(&item) {
                    skipped.push(item);
                }
                continue;
            }
        }
        let line_key = py_str(line.get("line_key").unwrap_or(&JsonValue::Null));
        let kind = line.get("kind").and_then(|v| v.as_str());
        if kind == Some("narrative") {
            if narrative_mentions(line, param_id) {
                narrative_keys.insert(line_key);
            }
            continue;
        }
        if kind != Some("numeric") && kind != Some("check") {
            continue;
        }
        let (direct, via, _upstream) = line_dependencies(line, &all_lines);
        if direct.contains(param_id) {
            direct_keys.insert(line_key);
        } else if via.contains(param_id) {
            via_keys.insert(line_key);
        }
    }

    let mut affected: Vec<String> = direct_keys.union(&via_keys).cloned().collect();
    affected.sort();
    skipped.sort();
    let via_upstream: Vec<String> = via_keys.difference(&direct_keys).cloned().collect();
    scenario_ids.sort();
    let book_id = match book.get("book_id") {
        Some(JsonValue::Str(s)) => s.clone(),
        _ => format!("book:{}", py_str(&case_id)),
    };
    let skipped_json: Vec<JsonValue> = skipped
        .iter()
        .map(|(sid, pid)| {
            JsonValue::obj(vec![
                ("scenario_id", JsonValue::str(sid.clone())),
                ("param_id", JsonValue::str(pid.clone())),
            ])
        })
        .collect();
    Ok(JsonValue::obj(vec![
        ("schema_version", JsonValue::str(IMPACT_SCHEMA_VERSION)),
        ("case_id", case_id),
        ("book_id", JsonValue::str(book_id)),
        ("param_id", JsonValue::str(param_id.to_string())),
        (
            "affected_line_keys",
            JsonValue::Array(affected.iter().map(|s| JsonValue::str(s.clone())).collect()),
        ),
        (
            "direct_line_keys",
            JsonValue::Array(
                direct_keys
                    .iter()
                    .map(|s| JsonValue::str(s.clone()))
                    .collect(),
            ),
        ),
        (
            "via_upstream",
            JsonValue::Array(
                via_upstream
                    .iter()
                    .map(|s| JsonValue::str(s.clone()))
                    .collect(),
            ),
        ),
        ("skipped_overrides", JsonValue::Array(skipped_json)),
        (
            "narrative_only",
            JsonValue::Array(
                narrative_keys
                    .iter()
                    .map(|s| JsonValue::str(s.clone()))
                    .collect(),
            ),
        ),
        (
            "scenarios_considered",
            JsonValue::Array(
                scenario_ids
                    .iter()
                    .map(|s| JsonValue::str(s.clone()))
                    .collect(),
            ),
        ),
        ("read_only", JsonValue::Bool(true)),
        ("note", JsonValue::str(IMPACT_NOTE)),
    ]))
}
