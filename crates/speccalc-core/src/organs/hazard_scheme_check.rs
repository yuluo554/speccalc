//! Organ: hazard-scheme-check（危大工程专项施工方案合规校核）— 1:1 port of
//! src/speccalc/engines/hazard_scheme_check.py on top of organ-core.
//!
//! Same validation order, same messages, same evidence key order; the frozen
//! data pack data/hazard-scheme-check.json is byte-identical to the legacy one.

use crate::util;
use organ_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, JsonValue};
use organ_core::ledger::Record;
use std::sync::OnceLock;

pub const SLUG: &str = "hazard-scheme-check";
pub const VERSION: &str = "0.1.0";
pub const SUMMARY: &str =
    "危大工程专项施工方案合规校核：参数卡 × 29 条规则（深基坑 19 + 高支模 10）";
pub const INPUT_FIELDS: &[&str] = &["case_id", "category", "cards"];

const DATA_JSON: &str = include_str!("../../data/hazard-scheme-check.json");

const DOC_TYPES: &[&str] = &["conditional_program", "checklist_section"];

const PLAN_PASS: &str = "pass";
const PLAN_FAIL: &str = "fail";
const PLAN_CONFIRM: &str = "needs_confirm";

const VERDICT_RULE: &str = "pass->ok；fail->rejected；manual/sanity-fail->ok+needs_confirm";

// ---------------------------------------------------------------------------
// Frozen data pack
// ---------------------------------------------------------------------------
#[derive(Clone)]
struct ClauseEntry {
    code: String,
    clause: String,
    is_sanity: bool,
    basis_kind: JsonValue,
    status: JsonValue,
}

struct Data {
    rules: Vec<JsonValue>,
    clauses: Vec<(String, ClauseEntry)>,
    categories: Vec<String>,
    sorted_categories: Vec<String>,
    required_missing_advice: String,
}

fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    DATA.get_or_init(|| {
        let root = organ_core::json::parse(DATA_JSON).expect("hazard-scheme-check.json must parse");
        let rules: Vec<JsonValue> = root
            .get("rules")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default();
        let mut clauses: Vec<(String, ClauseEntry)> = Vec::new();
        if let Some(JsonValue::Object(pairs)) = root.get("clauses") {
            for (key, entry) in pairs {
                let code = entry
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let clause = entry
                    .get("clause")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let is_sanity =
                    matches!(entry.get("basis_kind"), Some(JsonValue::Str(s)) if s == "sanity");
                let basis_kind = entry
                    .get("basis_kind")
                    .cloned()
                    .unwrap_or_else(|| JsonValue::str("standard"));
                let status = entry
                    .get("status")
                    .cloned()
                    .unwrap_or_else(|| JsonValue::str(""));
                clauses.push((
                    key.clone(),
                    ClauseEntry {
                        code,
                        clause,
                        is_sanity,
                        basis_kind,
                        status,
                    },
                ));
            }
        }
        let mut categories: Vec<String> = Vec::new();
        if let Some(JsonValue::Object(pairs)) = root.get("categories") {
            categories = pairs.iter().map(|(k, _)| k.clone()).collect();
        }
        let mut sorted_categories = categories.clone();
        sorted_categories.sort();
        let required_missing_advice = root
            .get("constants")
            .and_then(|c| c.get("required_missing_advice"))
            .map(util::pystr)
            .unwrap_or_default();
        Data {
            rules,
            clauses,
            categories,
            sorted_categories,
            required_missing_advice,
        }
    })
}

// ---------------------------------------------------------------------------
// Input validation (mirrors the Python helpers)
// ---------------------------------------------------------------------------
fn ve(message: impl Into<String>) -> OrganError {
    OrganError::value_error(message)
}

fn require<'a>(
    mapping: &'a JsonValue,
    key: &str,
    where_: &str,
) -> Result<&'a JsonValue, OrganError> {
    util::require(mapping, key, where_)
}

fn text(value: &JsonValue, where_: &str) -> Result<String, OrganError> {
    util::text(value, where_)
}

fn s(text: &str) -> JsonValue {
    JsonValue::str(text)
}

/// Python float(x) for the small set of inputs the engine feeds it.
fn float_of(value: &JsonValue) -> f64 {
    match value {
        JsonValue::Int(i) => *i as f64,
        JsonValue::BigInt(v) => v.parse::<f64>().unwrap_or(0.0),
        JsonValue::Float(f) => *f,
        JsonValue::Bool(b) if *b => 1.0,
        JsonValue::Str(v) => v.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// _optional_number(value, where)
fn optional_number(value: Option<&JsonValue>, where_: &str) -> Result<Option<f64>, OrganError> {
    match value {
        None | Some(JsonValue::Null) => Ok(None),
        Some(v) => Ok(Some(util::number(v, where_)?)),
    }
}

/// _optional_text(value, where)
fn optional_text(value: Option<&JsonValue>, where_: &str) -> Result<Option<String>, OrganError> {
    match value {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Str(v)) => {
            let stripped = util::py_strip(v);
            if stripped.is_empty() {
                Ok(None)
            } else {
                Ok(Some(stripped.to_string()))
            }
        }
        Some(other) => Err(ve(format!(
            "{} 必须是字符串：{}",
            where_,
            util::repr(other)
        ))),
    }
}

/// _fmt(value): ("%.6f" % v).rstrip("0").rstrip(".")
fn fmt6(value: f64) -> String {
    util::fmt_strip(value, 6)
}

// ---------------------------------------------------------------------------
// Parameter cards / document skeleton
// ---------------------------------------------------------------------------
#[derive(Clone)]
struct Card {
    param_id: String,
    value: Option<f64>,
    unit: String,
    text_value: Option<String>,
    raw_text: String,
    evidence: Vec<(String, JsonValue)>,
}

/// _card(raw, index)
fn read_card(raw: &JsonValue, index: usize) -> Result<Card, OrganError> {
    let where_ = format!("cards[{}]", index);
    if raw.as_object().is_none() {
        return Err(ve(format!("{} 必须是对象", where_)));
    }
    let param_id = text(
        raw.get("param_id").unwrap_or(&JsonValue::Null),
        &format!("{}.param_id", where_),
    )?;
    let value = optional_number(raw.get("value"), &format!("{}.value", where_))?;
    let text_value = optional_text(raw.get("text_value"), &format!("{}.text_value", where_))?;
    let evidence_raw = raw.get("evidence");
    if let Some(v) = evidence_raw {
        if !v.is_null() && v.as_object().is_none() {
            return Err(ve(format!("{}.evidence 必须是对象", where_)));
        }
    }
    let evidence: Vec<(String, JsonValue)> = match evidence_raw {
        Some(JsonValue::Object(pairs)) => pairs.clone(),
        _ => Vec::new(),
    };
    Ok(Card {
        param_id,
        value,
        unit: util::str_or_empty(raw.get("unit")),
        text_value,
        raw_text: util::str_or_empty(raw.get("raw_text")),
        evidence,
    })
}

struct Document {
    sections: Vec<String>,
    lines: Vec<String>,
}

fn title_of(item: &JsonValue, where_: &str) -> Result<String, OrganError> {
    match item {
        JsonValue::Str(v) => Ok(v.clone()),
        JsonValue::Object(_) => {
            let chosen = match item.get("title") {
                Some(v) if v.truthy() => Some(v.clone()),
                _ => match item.get("text") {
                    Some(v) if v.truthy() => Some(v.clone()),
                    _ => None,
                },
            };
            Ok(chosen.map(|v| util::pystr(&v)).unwrap_or_default())
        }
        _ => Err(ve(format!("{} 必须是字符串或对象", where_))),
    }
}

fn text_of(item: &JsonValue, where_: &str) -> Result<String, OrganError> {
    match item {
        JsonValue::Str(v) => Ok(v.clone()),
        JsonValue::Object(_) => {
            let chosen = match item.get("text") {
                Some(v) if v.truthy() => Some(v.clone()),
                _ => None,
            };
            Ok(chosen.map(|v| util::pystr(&v)).unwrap_or_default())
        }
        _ => Err(ve(format!("{} 必须是字符串或对象", where_))),
    }
}

/// _document(raw)
fn read_document(raw: Option<&JsonValue>) -> Result<Option<Document>, OrganError> {
    let raw = match raw {
        None | Some(JsonValue::Null) => return Ok(None),
        Some(v) => v,
    };
    if raw.as_object().is_none() {
        return Err(ve("document 必须是对象"));
    }
    let raw_sections: Vec<JsonValue> = match raw.get("sections") {
        Some(v) if v.truthy() => match v.as_array() {
            Some(a) => a.to_vec(),
            None => return Err(ve("document.sections 必须是数组")),
        },
        _ => Vec::new(),
    };
    let raw_lines: Vec<JsonValue> = match raw.get("lines") {
        Some(v) if v.truthy() => match v.as_array() {
            Some(a) => a.to_vec(),
            None => return Err(ve("document.lines 必须是数组")),
        },
        _ => Vec::new(),
    };
    let mut sections: Vec<String> = Vec::new();
    for (index, item) in raw_sections.iter().enumerate() {
        sections.push(title_of(item, &format!("document.sections[{}]", index))?);
    }
    let mut lines: Vec<String> = Vec::new();
    for (index, item) in raw_lines.iter().enumerate() {
        lines.push(text_of(item, &format!("document.lines[{}]", index))?);
    }
    Ok(Some(Document { sections, lines }))
}

/// _gate_hit(keywords, lines)
fn gate_hit(keywords: &[JsonValue], lines: &[String]) -> bool {
    keywords.iter().any(|keyword| {
        if !keyword.truthy() {
            return false;
        }
        let k = util::pystr(keyword);
        lines.iter().any(|line| line.contains(&k))
    })
}

fn cards_by_param(cards: &[Card]) -> Vec<(String, Vec<Card>)> {
    let mut out: Vec<(String, Vec<Card>)> = Vec::new();
    for card in cards {
        match out.iter_mut().find(|(k, _)| *k == card.param_id) {
            Some((_, items)) => items.push(card.clone()),
            None => out.push((card.param_id.clone(), vec![card.clone()])),
        }
    }
    out
}

/// _distinct_numbers(cards): Python set() then sorted().
fn distinct_numbers(cards: &[Card]) -> Vec<f64> {
    let mut values: Vec<f64> = Vec::new();
    for card in cards {
        if let Some(v) = card.value {
            if !values.contains(&v) {
                values.push(v);
            }
        }
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values
}

/// _first_evidence_line(cards)
fn first_evidence_line(cards: &[Card]) -> String {
    for card in cards {
        if let Some(v) = card
            .evidence
            .iter()
            .find(|(k, _)| k == "line_text")
            .map(|(_, v)| v)
        {
            if v.truthy() {
                return util::pystr(v);
            }
        }
    }
    String::new()
}

/// _substitute(template, values)
fn substitute(template: Option<&JsonValue>, values: &[(&str, Option<String>)]) -> String {
    let mut text = match template {
        Some(v) if v.truthy() => util::pystr(v),
        _ => String::new(),
    };
    for (key, value) in values {
        if let Some(val) = value {
            text = text.replace(&format!("{{{}}}", key), val);
        }
    }
    text
}

/// _compare(value, op, limit)
fn compare(value: f64, op: Option<&JsonValue>, limit: f64) -> Result<bool, OrganError> {
    match op {
        Some(JsonValue::Str(t)) if t == ">=" => Ok(value >= limit),
        Some(JsonValue::Str(t)) if t == "<=" => Ok(value <= limit),
        Some(JsonValue::Str(t)) if t == ">" => Ok(value > limit),
        Some(JsonValue::Str(t)) if t == "<" => Ok(value < limit),
        other => {
            let shown = match other {
                Some(v) => util::repr(v),
                None => "None".to_string(),
            };
            Err(util::contract(format!("阈值规则 op 非法：{}", shown)))
        }
    }
}

fn rid(rule: &JsonValue) -> String {
    rule.get("id").map(util::pystr).unwrap_or_default()
}

/// _in_range(value, rule)
fn in_range(value: f64, rule: &JsonValue) -> Result<bool, OrganError> {
    let low = rule.get("min_value").filter(|v| !v.is_null());
    let high = rule.get("max_value").filter(|v| !v.is_null());
    if low.is_none() && high.is_none() {
        return Err(util::contract(format!(
            "区间规则 {} 既无 min_value 也无 max_value",
            rid(rule)
        )));
    }
    let low_ok = match low {
        None => true,
        Some(v) => value >= float_of(v),
    };
    let high_ok = match high {
        None => true,
        Some(v) => value <= float_of(v),
    };
    Ok(low_ok && high_ok)
}

/// _range_text(rule)
fn range_text(rule: &JsonValue) -> String {
    let low = rule.get("min_value").filter(|v| !v.is_null());
    let high = rule.get("max_value").filter(|v| !v.is_null());
    let unit = match rule.get("unit") {
        Some(v) => util::pystr(v),
        None => String::new(),
    };
    let mut parts: Vec<String> = Vec::new();
    if let Some(v) = low {
        parts.push(util::pystr(v));
    }
    if let Some(v) = high {
        parts.push(util::pystr(v));
    }
    format!("[{}]{}", parts.join(","), unit)
}

// ---------------------------------------------------------------------------
// Clause lookup / ledger row
// ---------------------------------------------------------------------------
fn clause_entry(key: &str) -> Result<&'static ClauseEntry, OrganError> {
    data()
        .clauses
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, e)| e)
        .ok_or_else(|| util::contract(format!("规则包缺条款键：{}", key)))
}

fn pack_ref(basis: &Basis, key: &str) -> Result<organ_core::basis::ClauseRef, OrganError> {
    let entry = clause_entry(key)?;
    basis.clause_ref(&entry.code, &entry.clause)
}

fn set_field(fields: &mut Vec<(String, JsonValue)>, key: &str, value: JsonValue) {
    if let Some(slot) = fields.iter_mut().find(|(k, _)| k == key) {
        slot.1 = value;
    } else {
        fields.push((key.to_string(), value));
    }
}

fn plan_label(plan_verdict: &str) -> String {
    match plan_verdict {
        PLAN_PASS => "通过".to_string(),
        PLAN_FAIL => "不符合".to_string(),
        PLAN_CONFIRM => "待人工确认".to_string(),
        other => other.to_string(),
    }
}

/// _make_record(rule, message, basis, pack, plan_verdict, evidence, item_id=None)
fn make_record(
    rule: &JsonValue,
    message: String,
    basis: &Basis,
    plan_verdict: &str,
    evidence: Vec<(String, JsonValue)>,
    item_id: Option<String>,
) -> Result<Record, OrganError> {
    let basis_key = rule.get("basis_key").and_then(|v| v.as_str()).unwrap_or("");
    let entry = clause_entry(basis_key)?;
    let failed = plan_verdict == PLAN_FAIL;
    let verdict = if failed && !entry.is_sanity {
        "rejected"
    } else {
        "ok"
    };
    let plan = if failed && entry.is_sanity {
        PLAN_CONFIRM.to_string()
    } else {
        plan_verdict.to_string()
    };
    let field = |key: &str, default: &str| -> JsonValue {
        rule.get(key).cloned().unwrap_or_else(|| s(default))
    };
    let mut payload: Vec<(String, JsonValue)> = vec![
        (
            "rule_id".to_string(),
            rule.get("id").cloned().unwrap_or(JsonValue::Null),
        ),
        ("rule_name".to_string(), field("name", "")),
        (
            "check_type".to_string(),
            rule.get("check_type").cloned().unwrap_or(JsonValue::Null),
        ),
        ("param".to_string(), field("param", "")),
        ("level".to_string(), field("level", "")),
        ("severity".to_string(), field("severity", "")),
        ("basis_kind".to_string(), entry.basis_kind.clone()),
        ("source_status".to_string(), entry.status.clone()),
        (
            "threshold_status".to_string(),
            field("threshold_status", ""),
        ),
        ("plan_verdict".to_string(), JsonValue::Str(plan.clone())),
        ("plan_label".to_string(), JsonValue::Str(plan_label(&plan))),
        ("verdict_rule".to_string(), s(VERDICT_RULE)),
        ("advice".to_string(), field("advice", "")),
    ];
    for (key, value) in evidence {
        set_field(&mut payload, &key, value);
    }
    let final_id = match item_id {
        Some(id) if !id.is_empty() => id,
        _ => rid(rule),
    };
    let basis_ref = pack_ref(basis, basis_key)?;
    Ok(Record::new("item_id", final_id, verdict, message)
        .id_suffix(basis_ref.id_suffix())
        .clause_basis(&basis_ref)
        .evidence_entries(payload))
}

// ---------------------------------------------------------------------------
// Rule evaluators
// ---------------------------------------------------------------------------
fn eval_required(
    rule: &JsonValue,
    cards: &[Card],
    basis: &Basis,
) -> Result<Vec<Record>, OrganError> {
    let d = data();
    let param = rule.get("param").map(util::pystr).unwrap_or_default();
    if cards.is_empty() {
        let advice = match rule.get("advice") {
            Some(v) if v.truthy() => util::pystr(v),
            _ => d.required_missing_advice.clone(),
        };
        let message = format!("未提取到参数 {}；{}", param, advice);
        let evidence = vec![
            ("actual".to_string(), JsonValue::Null),
            ("limit".to_string(), JsonValue::Null),
            ("unit".to_string(), s("")),
            ("card_count".to_string(), JsonValue::Int(0)),
            ("evidence_line".to_string(), s("")),
            ("relation".to_string(), s("required")),
        ];
        return Ok(vec![make_record(
            rule, message, basis, PLAN_FAIL, evidence, None,
        )?]);
    }
    let card = &cards[0];
    let shown: String = match &card.text_value {
        Some(t) if !t.is_empty() => t.clone(),
        _ => match card.value {
            Some(v) => format!("{}{}", fmt6(v), card.unit),
            None => {
                if !card.raw_text.is_empty() {
                    card.raw_text.clone()
                } else {
                    "（空值）".to_string()
                }
            }
        },
    };
    let message = format!("已提取到 {}：{}", param, shown);
    let evidence = vec![
        ("actual".to_string(), JsonValue::Str(shown)),
        ("limit".to_string(), JsonValue::Null),
        ("unit".to_string(), JsonValue::Str(card.unit.clone())),
        ("card_count".to_string(), JsonValue::Int(cards.len() as i64)),
        (
            "evidence_line".to_string(),
            JsonValue::Str(first_evidence_line(cards)),
        ),
        ("relation".to_string(), s("required")),
    ];
    Ok(vec![make_record(
        rule, message, basis, PLAN_PASS, evidence, None,
    )?])
}

fn eval_numeric(
    rule: &JsonValue,
    cards: &[Card],
    basis: &Basis,
) -> Result<Vec<Record>, OrganError> {
    let rule_id = rid(rule);
    let values = distinct_numbers(cards);
    if values.is_empty() {
        return Ok(vec![]);
    }
    let unit_raw = rule.get("unit").cloned().unwrap_or_else(|| s(""));
    let unit_text = util::pystr(&unit_raw);
    if values.len() > 1 {
        let shown = values
            .iter()
            .map(|v| format!("{}{}", fmt6(*v), unit_text))
            .collect::<Vec<String>>()
            .join("、");
        let message = format!(
            "同一参数提取到 {} 个取值：{}（疑似多出处冲突），待人工确认",
            values.len(),
            shown
        );
        let evidence = vec![
            (
                "actual".to_string(),
                JsonValue::Array(values.iter().map(|v| JsonValue::Float(*v)).collect()),
            ),
            ("limit".to_string(), JsonValue::Null),
            ("unit".to_string(), unit_raw),
            ("card_count".to_string(), JsonValue::Int(cards.len() as i64)),
            (
                "evidence_line".to_string(),
                JsonValue::Str(first_evidence_line(cards)),
            ),
            ("relation".to_string(), s("multi_value")),
        ];
        return Ok(vec![make_record(
            rule,
            message,
            basis,
            PLAN_CONFIRM,
            evidence,
            None,
        )?]);
    }
    let value = values[0];
    let check_type = rule
        .get("check_type")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let passed: bool;
    let limit_json: JsonValue;
    let message: String;
    let formula: String;
    let relation: &str;
    if check_type == "within_range" {
        passed = in_range(value, rule)?;
        limit_json = JsonValue::Object(vec![
            (
                "min".to_string(),
                rule.get("min_value").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "max".to_string(),
                rule.get("max_value").cloned().unwrap_or(JsonValue::Null),
            ),
        ]);
        message = format!(
            "实测 {}{}，要求区间 {}",
            fmt6(value),
            unit_text,
            range_text(rule)
        );
        formula = format!("{} in {}", fmt6(value), range_text(rule));
        relation = "within_range";
    } else {
        let op_raw = rule.get("op").cloned().unwrap_or(JsonValue::Null);
        let op_text = util::pystr(&op_raw);
        let limit_value = match rule.get("value") {
            Some(v) => float_of(v),
            None => 0.0,
        };
        passed = compare(value, rule.get("op"), limit_value)?;
        limit_json = JsonValue::Float(limit_value);
        message = format!(
            "实测 {}{}，要求 {} {}{}",
            fmt6(value),
            unit_text,
            op_text,
            fmt6(limit_value),
            unit_text
        );
        formula = format!("{} {} {}", fmt6(value), op_text, fmt6(limit_value));
        relation = "threshold";
    }
    let limit_for_advice: Option<String> = match &limit_json {
        JsonValue::Object(_) => None,
        other => Some(fmt6(other.as_f64().unwrap_or(0.0))),
    };
    let advice = substitute(
        rule.get("advice"),
        &[
            ("value", Some(fmt6(value))),
            ("limit", limit_for_advice),
            ("unit", Some(unit_text.clone())),
        ],
    );
    let plan = if passed { PLAN_PASS } else { PLAN_FAIL };
    let final_message = if !passed && !advice.is_empty() {
        format!("{}；{}", message, advice)
    } else {
        message
    };
    let evidence = vec![
        ("actual".to_string(), JsonValue::Float(value)),
        ("limit".to_string(), limit_json),
        ("unit".to_string(), unit_raw),
        ("card_count".to_string(), JsonValue::Int(cards.len() as i64)),
        (
            "evidence_line".to_string(),
            JsonValue::Str(first_evidence_line(cards)),
        ),
        ("relation".to_string(), s(relation)),
        ("formula".to_string(), JsonValue::Str(formula)),
        ("rule_id".to_string(), JsonValue::Str(rule_id)),
    ];
    Ok(vec![make_record(
        rule,
        final_message,
        basis,
        plan,
        evidence,
        None,
    )?])
}

fn eval_enum(rule: &JsonValue, cards: &[Card], basis: &Basis) -> Result<Vec<Record>, OrganError> {
    let allowed: Vec<JsonValue> = match rule.get("allowed") {
        Some(v) if v.truthy() => v.as_array().map(|a| a.to_vec()).unwrap_or_default(),
        _ => Vec::new(),
    };
    if allowed.is_empty() {
        return Err(util::contract(format!(
            "枚举规则 {} 的 allowed 为空",
            rid(rule)
        )));
    }
    let typed: Vec<&Card> = cards
        .iter()
        .filter(|c| matches!(&c.text_value, Some(t) if !t.is_empty()))
        .collect();
    if typed.is_empty() {
        return Ok(vec![]);
    }
    let total = typed.len();
    let allowed_texts: Vec<String> = allowed.iter().map(util::pystr).collect();
    let allowed_joined = allowed_texts.join(" / ");
    let mut records: Vec<Record> = Vec::new();
    for (idx, card) in typed.iter().enumerate() {
        let index = idx + 1;
        let value = card.text_value.clone().unwrap_or_default();
        let hit = allowed_texts.iter().any(|option| {
            value == *option || option.contains(&value) || value.contains(option.as_str())
        });
        let plan = if hit { PLAN_PASS } else { PLAN_FAIL };
        let advice = substitute(rule.get("advice"), &[("value", Some(value.clone()))]);
        let mut message = if hit {
            format!("取值「{}」在允许集合内（{}）", value, allowed_joined)
        } else {
            format!("取值「{}」不在允许集合：{}", value, allowed_joined)
        };
        if !hit && !advice.is_empty() {
            message.push('；');
            message.push_str(&advice);
        }
        let item_id = if total == 1 {
            rid(rule)
        } else {
            format!("{}#{}", rid(rule), index)
        };
        let evidence = vec![
            ("actual".to_string(), JsonValue::Str(value)),
            ("limit".to_string(), JsonValue::Array(allowed.clone())),
            ("unit".to_string(), JsonValue::Str(card.unit.clone())),
            ("card_count".to_string(), JsonValue::Int(cards.len() as i64)),
            (
                "evidence_line".to_string(),
                JsonValue::Str(first_evidence_line(std::slice::from_ref(*card))),
            ),
            ("relation".to_string(), s("enum")),
            ("card_index".to_string(), JsonValue::Int(index as i64)),
        ];
        records.push(make_record(
            rule,
            message,
            basis,
            plan,
            evidence,
            Some(item_id),
        )?);
    }
    Ok(records)
}

fn eval_conditional(
    rule: &JsonValue,
    cards: &[Card],
    basis: &Basis,
    document: &Document,
) -> Result<Vec<Record>, OrganError> {
    let values = distinct_numbers(cards);
    if values.is_empty() {
        return Ok(vec![]);
    }
    let condition_raw = match rule.get("condition") {
        Some(v) if v.truthy() => v.clone(),
        _ => JsonValue::Object(Vec::new()),
    };
    let condition_pairs: Vec<(String, JsonValue)> = match &condition_raw {
        JsonValue::Object(pairs) => pairs.clone(),
        _ => Vec::new(),
    };
    let low = condition_pairs
        .iter()
        .find(|(k, _)| k == "min")
        .map(|(_, v)| v.clone())
        .filter(|v| !v.is_null());
    let high = condition_pairs
        .iter()
        .find(|(k, _)| k == "max")
        .map(|(_, v)| v.clone())
        .filter(|v| !v.is_null());
    if low.is_none() && high.is_none() {
        return Err(util::contract(format!(
            "程序性规则 {} 的 condition 为空",
            rid(rule)
        )));
    }
    let low_f = low.as_ref().map(float_of);
    let high_f = high.as_ref().map(float_of);
    let triggered = values.iter().any(|value| {
        low_f.map(|l| *value >= l).unwrap_or(true) && high_f.map(|h| *value <= h).unwrap_or(true)
    });
    if !triggered {
        return Ok(vec![]);
    }
    let require_text = match rule.get("require_text") {
        Some(v) if v.truthy() => util::pystr(v),
        _ => String::new(),
    };
    if require_text.is_empty() {
        return Err(util::contract(format!(
            "程序性规则 {} 缺 require_text",
            rid(rule)
        )));
    }
    let found = document
        .lines
        .iter()
        .any(|line| line.contains(&require_text));
    let unit_truthy = rule.get("unit").map(|v| v.truthy()).unwrap_or(false);
    let unit_suffix = if unit_truthy { "m" } else { "" };
    let mut condition_text = format!(
        "≥{}{}",
        low.as_ref()
            .map(util::pystr)
            .unwrap_or_else(|| "None".to_string()),
        unit_suffix
    );
    if let Some(h) = &high {
        condition_text = format!("≤{}{}", util::pystr(h), unit_suffix);
    }
    let mut message = if found {
        format!("触发条件 {}，全文存在「{}」", condition_text, require_text)
    } else {
        format!(
            "触发条件 {}，全文未检出「{}」",
            condition_text, require_text
        )
    };
    let advice = substitute(rule.get("advice"), &[("value", Some(fmt6(values[0])))]);
    if !found && !advice.is_empty() {
        message.push('；');
        message.push_str(&advice);
    }
    let unit_raw = rule.get("unit").cloned().unwrap_or_else(|| s(""));
    let evidence = vec![
        (
            "actual".to_string(),
            JsonValue::Array(values.iter().map(|v| JsonValue::Float(*v)).collect()),
        ),
        ("limit".to_string(), condition_raw),
        ("unit".to_string(), unit_raw),
        ("card_count".to_string(), JsonValue::Int(cards.len() as i64)),
        ("evidence_line".to_string(), s("")),
        ("relation".to_string(), s("conditional")),
        (
            "require_text".to_string(),
            JsonValue::Str(require_text.clone()),
        ),
        ("condition_text".to_string(), JsonValue::Str(condition_text)),
        ("text_found".to_string(), JsonValue::Bool(found)),
    ];
    let plan = if found { PLAN_PASS } else { PLAN_FAIL };
    Ok(vec![make_record(
        rule, message, basis, plan, evidence, None,
    )?])
}

fn eval_checklist(
    rule: &JsonValue,
    cards: &[Card],
    basis: &Basis,
    document: &Document,
) -> Result<Vec<Record>, OrganError> {
    let sections: Vec<JsonValue> = match rule.get("sections") {
        Some(v) if v.truthy() => v.as_array().map(|a| a.to_vec()).unwrap_or_default(),
        _ => Vec::new(),
    };
    if sections.is_empty() {
        return Err(util::contract(format!(
            "章节规则 {} 的 sections 为空",
            rid(rule)
        )));
    }
    let titles = &document.sections;
    let mut missing: Vec<String> = Vec::new();
    for item in &sections {
        let title = match item.get("title") {
            Some(v) if v.truthy() => util::pystr(v),
            _ => String::new(),
        };
        let keywords: Vec<JsonValue> = match item.get("keywords") {
            Some(v) if v.truthy() => v.as_array().map(|a| a.to_vec()).unwrap_or_default(),
            _ => vec![JsonValue::Str(title.clone())],
        };
        let found = keywords.iter().any(|keyword| {
            if !keyword.truthy() {
                return false;
            }
            let k = util::pystr(keyword);
            titles.iter().any(|section| section.contains(&k))
        });
        if !found {
            missing.push(title);
        }
    }
    let (mut message, plan): (String, &str) = if !missing.is_empty() {
        (format!("缺少章节/内容：{}", missing.join("、")), PLAN_FAIL)
    } else {
        (format!("必备章节齐套（{} 项）", sections.len()), PLAN_PASS)
    };
    let advice = substitute(rule.get("advice"), &[]);
    if !missing.is_empty() && !advice.is_empty() {
        message.push('；');
        message.push_str(&advice);
    }
    let section_titles: Vec<JsonValue> = sections
        .iter()
        .map(|item| item.get("title").cloned().unwrap_or(JsonValue::Null))
        .collect();
    let evidence = vec![
        (
            "actual".to_string(),
            JsonValue::Array(section_titles.clone()),
        ),
        ("limit".to_string(), JsonValue::Null),
        ("unit".to_string(), s("")),
        ("card_count".to_string(), JsonValue::Int(cards.len() as i64)),
        ("evidence_line".to_string(), s("")),
        ("relation".to_string(), s("checklist")),
        (
            "required_sections".to_string(),
            JsonValue::Array(section_titles),
        ),
        (
            "missing_sections".to_string(),
            JsonValue::Array(missing.iter().map(|m| JsonValue::Str(m.clone())).collect()),
        ),
    ];
    Ok(vec![make_record(
        rule, message, basis, plan, evidence, None,
    )?])
}

// ---------------------------------------------------------------------------
// Organ entry
// ---------------------------------------------------------------------------
pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    let null = JsonValue::Null;
    if subject.as_object().is_none() {
        return Err(ve("subject 必须是 JSON 对象"));
    }
    let case_id = text(subject.get("case_id").unwrap_or(&null), "case_id")?;
    let category = text(subject.get("category").unwrap_or(&null), "category")?;
    let d = data();
    if !d.categories.contains(&category) {
        return Err(ve(format!(
            "category 非法：{}（可用 {}）",
            py_repr_str(&category),
            d.sorted_categories.join(", ")
        )));
    }
    let raw_cards_value = require(subject, "cards", "subject")?;
    let raw_cards: &[JsonValue] = match raw_cards_value.as_array() {
        Some(a) => a,
        None => return Err(ve("cards 必须是数组")),
    };
    let mut cards: Vec<Card> = Vec::new();
    for (index, raw) in raw_cards.iter().enumerate() {
        cards.push(read_card(raw, index)?);
    }
    let document = read_document(subject.get("document"))?;
    let grouped = cards_by_param(&cards);

    let mut records: Vec<Record> = Vec::new();
    for rule in &d.rules {
        if rule.get("category").and_then(|v| v.as_str()).unwrap_or("") != category.as_str() {
            continue;
        }
        if let Some(doc) = &document {
            if let Some(gate) = rule.get("only_if_text") {
                if gate.truthy() {
                    let keywords: &[JsonValue] = gate.as_array().unwrap_or(&[]);
                    if !gate_hit(keywords, &doc.lines) {
                        continue;
                    }
                }
            }
        }
        let check_type = rule
            .get("check_type")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if DOC_TYPES.contains(&check_type) && document.is_none() {
            continue;
        }
        let param_key = rule.get("param").map(util::pystr).unwrap_or_default();
        let cards_for_rule: &[Card] = grouped
            .iter()
            .find(|(k, _)| *k == param_key)
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[]);
        let produced = match check_type {
            "required" => eval_required(rule, cards_for_rule, basis)?,
            "threshold_min" | "threshold_max" | "within_range" => {
                eval_numeric(rule, cards_for_rule, basis)?
            }
            "enum" => eval_enum(rule, cards_for_rule, basis)?,
            "conditional_program" => eval_conditional(
                rule,
                cards_for_rule,
                basis,
                document.as_ref().expect("document present for doc types"),
            )?,
            "checklist_section" => eval_checklist(
                rule,
                cards_for_rule,
                basis,
                document.as_ref().expect("document present for doc types"),
            )?,
            other => return Err(util::contract(format!("未知识别类型：{}", other))),
        };
        records.extend(produced);
    }
    for record in records.iter_mut() {
        record
            .evidence
            .push(("case_id".to_string(), JsonValue::Str(case_id.clone())));
        record
            .evidence
            .push(("category".to_string(), JsonValue::Str(category.clone())));
    }
    Ok(records)
}
