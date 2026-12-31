//! Organ: excavation-monitor（基坑监测数据判读）— 1:1 port of
//! src/speccalc/engines/excavation_monitor.py on top of organ-core.
//!
//! Same validation order, same messages, same arithmetic order, same evidence
//! key order. The frozen data pack data/excavation-monitor.json is
//! byte-identical to the legacy one.

use crate::util;
use organ_core::basis::{Basis, ClauseRef};
use organ_core::exit::OrganError;
use organ_core::json::{py_float_repr, py_repr_str, JsonValue};
use organ_core::ledger::Record;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

pub const SLUG: &str = "excavation-monitor";
pub const VERSION: &str = "0.1.0";
pub const SUMMARY: &str = "基坑监测数据判读：双控报警（累计/速率/预警比例）+ 频率时效检核";
pub const INPUT_FIELDS: &[&str] = &["project", "points"];

const DATA_JSON: &str = include_str!("../../data/excavation-monitor.json");

const BASIS_CUM: &str = "cumulative";
const BASIS_RATE: &str = "rate";
const BASIS_BOTH: &str = "both";
const BASIS_NONE: &str = "none";

const REASON_NOT_VERIFIED: &str = "source_not_confirmed";
const REASON_VALUE_MISSING: &str = "value_missing";
const REASON_EVIDENCE_MISSING: &str = "evidence_missing";
const REASON_UNIT_MISSING: &str = "unit_missing";
const REASON_UNIT_INCONSISTENT: &str = "unit_inconsistent";
const REASON_WINDOW_UNCONFIGURED: &str = "window_unconfigured";
const REASON_NO_SOURCE: &str = "no_source";

const GAP_NO_OBSERVATION: &str = "no_effective_observation";
const GAP_MARKED_MISSING: &str = "missing_flag_marked";
const GAP_ROUND_NOT_IMPORTED: &str = "round_not_imported";

const CATEGORY_OVER_INTERVAL: &str = "over_interval";
const CATEGORY_STALE_FREQUENCY: &str = "stale_frequency";

// ---------------------------------------------------------------------------
// Frozen data pack
// ---------------------------------------------------------------------------
#[derive(Clone)]
struct Item {
    code: String,
    unit: String,
    control_kind: String,
}

#[derive(Clone)]
struct Band {
    id: String,
    depth_max: Option<f64>,
}

struct Data {
    ge_eps: f64,
    rate_unit_suffix: String,
    items: Vec<(String, Item)>,
    unclosed: Vec<String>,
    transitions: Vec<(String, Vec<String>)>,
    alarm_cum_clause: String,
    alarm_cum_applies: Vec<String>,
    alarm_rate_clause: String,
    alarm_rate_applies: Vec<String>,
    freq_missed_clause: String,
    freq_interval_clause: String,
    intensify_clause: String,
    intensify_clause_ids: Vec<String>,
    bands: Vec<Band>,
    control_kinds: Vec<String>,
    clauses: Vec<(String, String, String)>,
}

fn str_list(value: Option<&JsonValue>) -> Vec<String> {
    value
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(util::pystr).collect())
        .unwrap_or_default()
}

fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    DATA.get_or_init(|| {
        let root = organ_core::json::parse(DATA_JSON).expect("excavation-monitor.json must parse");
        let ge_eps = root
            .get("constants")
            .and_then(|c| c.get("ge_eps"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let rate_unit_suffix = root
            .get("constants")
            .and_then(|c| c.get("rate_unit_suffix"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mut items: Vec<(String, Item)> = Vec::new();
        if let Some(arr) = root.get("items").and_then(|v| v.as_array()) {
            for entry in arr {
                let code = entry
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let unit = entry
                    .get("unit")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let control_kind = entry
                    .get("control_kind")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                items.push((
                    code.clone(),
                    Item {
                        code,
                        unit,
                        control_kind,
                    },
                ));
            }
        }
        let states = root.get("states");
        let unclosed = str_list(states.and_then(|s| s.get("unclosed")));
        let mut transitions: Vec<(String, Vec<String>)> = Vec::new();
        if let Some(JsonValue::Object(pairs)) = states.and_then(|s| s.get("transitions")) {
            for (state, targets) in pairs {
                transitions.push((state.clone(), str_list(Some(targets))));
            }
        }
        let alarm = root.get("rules").and_then(|r| r.get("alarm"));
        let alarm_cum_clause = alarm
            .and_then(|a| a.get("cumulative"))
            .and_then(|c| c.get("clause"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let alarm_cum_applies = str_list(
            alarm
                .and_then(|a| a.get("cumulative"))
                .and_then(|c| c.get("applies_to")),
        );
        let alarm_rate_clause = alarm
            .and_then(|a| a.get("rate"))
            .and_then(|c| c.get("clause"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let alarm_rate_applies = str_list(
            alarm
                .and_then(|a| a.get("rate"))
                .and_then(|c| c.get("applies_to")),
        );
        let freq = root.get("rules").and_then(|r| r.get("frequency"));
        let freq_missed_clause = freq
            .and_then(|f| f.get("missed"))
            .and_then(|c| c.get("clause"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let freq_interval_clause = freq
            .and_then(|f| f.get("interval"))
            .and_then(|c| c.get("clause"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let intensify = freq.and_then(|f| f.get("intensify-after-alarm"));
        let intensify_clause = intensify
            .and_then(|c| c.get("clause"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let intensify_clause_ids = str_list(intensify.and_then(|c| c.get("clause_ids")));
        let mut bands: Vec<Band> = Vec::new();
        if let Some(arr) = freq
            .and_then(|f| f.get("interval_bands"))
            .and_then(|v| v.as_array())
        {
            for entry in arr {
                let id = entry
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let depth_max = entry
                    .get("depth_max")
                    .filter(|v| !v.is_null())
                    .and_then(|v| v.as_f64());
                bands.push(Band { id, depth_max });
            }
        }
        let control_kinds = str_list(
            root.get("input_contract")
                .and_then(|c| c.get("control_value"))
                .and_then(|c| c.get("kind")),
        );
        let mut clauses: Vec<(String, String, String)> = Vec::new();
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
                clauses.push((key.clone(), code, clause));
            }
        }
        Data {
            ge_eps,
            rate_unit_suffix,
            items,
            unclosed,
            transitions,
            alarm_cum_clause,
            alarm_cum_applies,
            alarm_rate_clause,
            alarm_rate_applies,
            freq_missed_clause,
            freq_interval_clause,
            intensify_clause,
            intensify_clause_ids,
            bands,
            control_kinds,
            clauses,
        }
    })
}

// ---------------------------------------------------------------------------
// Errors / input validation (mirrors the Python helpers)
// ---------------------------------------------------------------------------
fn ve(message: impl Into<String>) -> OrganError {
    OrganError::value_error(message)
}

fn s(text: &str) -> JsonValue {
    JsonValue::str(text)
}

/// _require(mapping, key, where): only "key not in mapping" is missing.
fn require<'a>(
    mapping: &'a JsonValue,
    key: &str,
    where_: &str,
) -> Result<&'a JsonValue, OrganError> {
    util::require_present(mapping, key, where_)
}

/// _text(value, where)
fn text(value: &JsonValue, where_: &str) -> Result<String, OrganError> {
    util::text(value, where_)
}

/// _number(value, where)
fn number(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    util::number(value, where_)
}

/// Python int(part) for the date parser: optional sign + ASCII digits.
fn parse_py_int(part: &str) -> Option<i64> {
    let t = util::py_strip(part);
    if t.is_empty() {
        return None;
    }
    let (sign, digits) = match t.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, t.strip_prefix('+').unwrap_or(t)),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let value: i64 = digits.parse().ok()?;
    Some(sign * value)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            if leap {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's days_from_civil (days since 1970-01-01).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// _day(text): datetime.date(y, m, d).toordinal() with the legacy error message.
fn day_of(value: &JsonValue) -> Result<i64, OrganError> {
    let fail = || {
        ve(format!(
            "observed_on 必须形如 YYYY-MM-DD：{}",
            util::repr(value)
        ))
    };
    let text_value = util::pystr(value);
    let parts: Vec<&str> = text_value.split('-').collect();
    if parts.len() != 3 {
        return Err(fail());
    }
    let mut nums = [0i64; 3];
    for (i, part) in parts.iter().enumerate() {
        match parse_py_int(part) {
            Some(v) => nums[i] = v,
            None => return Err(fail()),
        }
    }
    let (year, month, day) = (nums[0], nums[1], nums[2]);
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
        return Err(fail());
    }
    let dim = days_in_month(year, month);
    if day < 1 || day > dim {
        return Err(fail());
    }
    Ok(days_from_civil(year, month, day) + 719163)
}

fn py_eq(a: &JsonValue, b: &JsonValue) -> bool {
    match (a, b) {
        (JsonValue::Int(x), JsonValue::Int(y)) => x == y,
        (JsonValue::Float(x), JsonValue::Float(y)) => x == y,
        (JsonValue::Int(x), JsonValue::Float(y)) => (*x as f64) == *y,
        (JsonValue::Float(x), JsonValue::Int(y)) => *x == (*y as f64),
        (JsonValue::Str(x), JsonValue::Str(y)) => x == y,
        (JsonValue::Bool(x), JsonValue::Bool(y)) => x == y,
        (JsonValue::Null, JsonValue::Null) => true,
        (JsonValue::Array(x), JsonValue::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(v, w)| py_eq(v, w))
        }
        _ => false,
    }
}

fn is_unclosed_state(state: &str) -> bool {
    data().unclosed.iter().any(|u| u == state)
}

fn item_lookup(item_code: &str, where_: &str) -> Result<&'static Item, OrganError> {
    let d = data();
    match d.items.iter().find(|(k, _)| k == item_code) {
        Some((_, item)) => Ok(item),
        None => Err(ve(format!(
            "{} 的监测项目 {} 不在字典里（字典 {} 项）",
            where_,
            py_repr_str(item_code),
            d.items.len()
        ))),
    }
}

fn clause_ref(basis: &Basis, key: &str) -> Result<ClauseRef, OrganError> {
    let d = data();
    match d.clauses.iter().find(|(k, _, _)| k == key) {
        Some((_, code, clause)) => basis.clause_ref(code, clause),
        None => Err(OrganError::contract_error(format!(
            "excavation-monitor.json 无此条款键：{}",
            key
        ))),
    }
}

fn make_record(
    item_id: String,
    verdict: &str,
    message: String,
    basis: &ClauseRef,
    evidence: Vec<(String, JsonValue)>,
) -> Record {
    Record::new("item_id", item_id, verdict, message)
        .id_suffix(basis.id_suffix())
        .clause_basis(basis)
        .evidence_entries(evidence)
}

// ---------------------------------------------------------------------------
// Control values
// ---------------------------------------------------------------------------
#[derive(Clone)]
struct Control {
    value: f64,
    unit: String,
    kind: String,
    evidence: String,
}

/// _control(point, basis_name, item, where)
fn control(
    point: &JsonValue,
    basis_name: &str,
    item: &Item,
    where_: &str,
) -> Result<Option<Control>, OrganError> {
    let control_pairs: &[(String, JsonValue)] = match point.get("control") {
        Some(v) if v.truthy() => match v {
            JsonValue::Object(pairs) => pairs.as_slice(),
            _ => return Err(ve(format!("{} 的 control 必须是对象", where_))),
        },
        _ => &[],
    };
    let block = match control_pairs
        .iter()
        .find(|(k, _)| k == basis_name)
        .map(|(_, v)| v)
    {
        None | Some(JsonValue::Null) => return Ok(None),
        Some(v) => v,
    };
    if block.as_object().is_none() {
        return Err(ve(format!(
            "{} 的 control.{} 必须是对象",
            where_, basis_name
        )));
    }
    let kind = util::str_or_empty(block.get("kind"));
    if !data().control_kinds.contains(&kind) {
        return Err(ve(format!(
            "{} control.{} 的来源非法：{}（{}）",
            where_,
            basis_name,
            py_repr_str(&kind),
            REASON_NO_SOURCE
        )));
    }
    if util::str_or_empty(block.get("status")) != "verified" {
        let shown = match block.get("status") {
            Some(v) => util::repr(v),
            None => "None".to_string(),
        };
        return Err(ve(format!(
            "{} control.{} 未核对来源：status={}（{}）",
            where_, basis_name, shown, REASON_NOT_VERIFIED
        )));
    }
    let value_raw = block.get("value");
    if value_raw.map(|v| v.is_null()).unwrap_or(true) {
        return Err(ve(format!(
            "{} control.{} 缺数值（{}）",
            where_, basis_name, REASON_VALUE_MISSING
        )));
    }
    let evidence_raw = block.get("evidence");
    if !evidence_raw.map(|v| v.truthy()).unwrap_or(false) {
        return Err(ve(format!(
            "{} control.{} 缺出处凭证（{}）",
            where_, basis_name, REASON_EVIDENCE_MISSING
        )));
    }
    let unit_raw = block.get("unit");
    if !unit_raw.map(|v| v.truthy()).unwrap_or(false) {
        return Err(ve(format!(
            "{} control.{} 缺单位（{}）",
            where_, basis_name, REASON_UNIT_MISSING
        )));
    }
    let unit_value = unit_raw.expect("checked above");
    let expected = if basis_name == BASIS_CUM {
        item.unit.clone()
    } else {
        format!("{}{}", item.unit, data().rate_unit_suffix)
    };
    let unit_text = util::pystr(unit_value);
    if unit_text != expected {
        return Err(ve(format!(
            "{} control.{} 单位不一致：应为 {}，实为 {}（{}）",
            where_, basis_name, expected, unit_text, REASON_UNIT_INCONSISTENT
        )));
    }
    let value = number(
        value_raw.expect("checked above"),
        &format!("{} control.{}.value", where_, basis_name),
    )?;
    Ok(Some(Control {
        value,
        unit: expected,
        kind,
        evidence: util::pystr(evidence_raw.expect("checked above")),
    }))
}

// ---------------------------------------------------------------------------
// Rounds / observations / dispositions
// ---------------------------------------------------------------------------
#[derive(Clone)]
struct RoundRow {
    index: i64,
    observed_on: String,
    day: i64,
    scheduled: bool,
    intensified: bool,
    excavation_depth_m: JsonValue,
    condition_code: Option<JsonValue>,
}

/// _rounds(subject)
fn read_rounds(subject: &JsonValue) -> Result<BTreeMap<i64, RoundRow>, OrganError> {
    let raw = match subject.get("rounds") {
        None | Some(JsonValue::Null) => return Ok(BTreeMap::new()),
        Some(v) => v,
    };
    let entries: &[JsonValue] = match raw.as_array() {
        Some(a) => a,
        None => return Err(ve("rounds 必须是数组")),
    };
    let mut out: BTreeMap<i64, RoundRow> = BTreeMap::new();
    for entry in entries {
        let index_raw = number(require(entry, "index", "rounds[]")?, "rounds[].index")?;
        if index_raw != index_raw.trunc() {
            return Err(ve(format!(
                "rounds[].index 必须是整数：{}",
                py_float_repr(index_raw)
            )));
        }
        let index = index_raw.trunc() as i64;
        if out.contains_key(&index) {
            return Err(ve(format!("轮次重复：R{}", index)));
        }
        let observed_on = text(
            require(entry, "observed_on", "rounds[]")?,
            "rounds[].observed_on",
        )?;
        let day = day_of(entry.get("observed_on").unwrap_or(&JsonValue::Null))?;
        let scheduled = match entry.get("scheduled") {
            None => true,
            Some(v) => v.truthy(),
        };
        let intensified = match entry.get("intensified") {
            None => false,
            Some(v) => v.truthy(),
        };
        let excavation_depth_m = entry
            .get("excavation_depth_m")
            .cloned()
            .unwrap_or(JsonValue::Null);
        let condition_code = entry
            .get("condition_code")
            .filter(|v| !v.is_null())
            .cloned();
        out.insert(
            index,
            RoundRow {
                index,
                observed_on,
                day,
                scheduled,
                intensified,
                excavation_depth_m,
                condition_code,
            },
        );
    }
    Ok(out)
}

#[derive(Clone)]
struct Obs {
    missing: bool,
    value: Option<f64>,
}

/// _observations(point, where)
fn read_observations(point: &JsonValue, where_: &str) -> Result<BTreeMap<i64, Obs>, OrganError> {
    let raw = match point.get("observations") {
        None | Some(JsonValue::Null) => return Ok(BTreeMap::new()),
        Some(v) => v,
    };
    let entries: &[JsonValue] = match raw.as_array() {
        Some(a) => a,
        None => return Err(ve(format!("{} 的 observations 必须是数组", where_))),
    };
    let mut out: BTreeMap<i64, Obs> = BTreeMap::new();
    for entry in entries {
        let index_raw = number(
            require(entry, "round", &format!("{} observations[]", where_))?,
            &format!("{} observations[].round", where_),
        )?;
        if index_raw != index_raw.trunc() {
            return Err(ve(format!(
                "{} observations[].round 必须是整数：{}",
                where_,
                py_float_repr(index_raw)
            )));
        }
        let index = index_raw.trunc() as i64;
        if out.contains_key(&index) {
            return Err(ve(format!("{} R{} 观测重复", where_, index)));
        }
        let missing = match entry.get("missing") {
            None => false,
            Some(v) => v.truthy(),
        };
        let value = if missing {
            None
        } else {
            match entry.get("value") {
                None | Some(JsonValue::Null) => None,
                Some(v) => Some(number(v, &format!("{} R{} value", where_, index))?),
            }
        };
        out.insert(index, Obs { missing, value });
    }
    Ok(out)
}

/// _dispositions(subject)
#[allow(clippy::type_complexity)]
fn read_dispositions(
    subject: &JsonValue,
) -> Result<Vec<((String, String, i64), String)>, OrganError> {
    let raw: &[JsonValue] = match subject.get("dispositions") {
        Some(v) if v.truthy() => match v.as_array() {
            Some(a) => a,
            None => return Err(ve("dispositions 必须是数组")),
        },
        _ => &[],
    };
    let mut out: Vec<((String, String, i64), String)> = Vec::new();
    for entry in raw {
        let point = text(
            require(entry, "point", "dispositions[]")?,
            "dispositions[].point",
        )?;
        let item = text(
            require(entry, "item", "dispositions[]")?,
            "dispositions[].item",
        )?;
        let round = number(
            require(entry, "round", "dispositions[]")?,
            "dispositions[].round",
        )?
        .trunc() as i64;
        let kind = text(
            require(entry, "kind", "dispositions[]")?,
            "dispositions[].kind",
        )?;
        if kind != "handle" && kind != "confirm" {
            return Err(ve(format!(
                "dispositions[].kind 非法：{}（允许 handle / confirm）",
                py_repr_str(&kind)
            )));
        }
        let key = (point, item, round);
        if out.iter().any(|(k, _)| *k == key) {
            return Err(ve(format!("处置记录重复：{} {} R{}", key.0, key.1, key.2)));
        }
        out.push((key, kind));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Judgement kernel (dual control + state machine)
// ---------------------------------------------------------------------------
fn applicable_bases(item: &Item) -> Vec<&'static str> {
    let d = data();
    let mut bases: Vec<&'static str> = Vec::new();
    if d.alarm_cum_applies.contains(&item.control_kind) {
        bases.push(BASIS_CUM);
    }
    if d.alarm_rate_applies.contains(&item.control_kind) {
        bases.push(BASIS_RATE);
    }
    bases
}

/// _max_window_slope(values, rounds, round_index, window_days)
fn max_window_slope(
    values: &BTreeMap<i64, f64>,
    rounds: &BTreeMap<i64, RoundRow>,
    round_index: i64,
    window_days: f64,
) -> Option<f64> {
    let here = rounds.get(&round_index)?;
    let mut best: Option<f64> = None;
    for (other_index, other) in rounds.iter() {
        if *other_index >= round_index || !values.contains_key(other_index) {
            continue;
        }
        let gap_days = (here.day - other.day) as f64;
        if gap_days <= 0.0 || gap_days > window_days {
            continue;
        }
        let slope = (values[&round_index] - values[other_index]).abs() / gap_days;
        if best.is_none() || slope > best.unwrap() {
            best = Some(slope);
        }
    }
    best
}

/// _settle(hits, previous_state, prewarning_hit)
fn settle(hits: &[&str], previous_state: Option<&str>, prewarning_hit: bool) -> (String, String) {
    let previous_open = previous_state.map(is_unclosed_state).unwrap_or(false);
    if !hits.is_empty() {
        let trigger = if hits.len() > 1 {
            BASIS_BOTH.to_string()
        } else {
            hits[0].to_string()
        };
        if previous_open {
            return (trigger, previous_state.unwrap_or_default().to_string());
        }
        return (trigger, "alarm".to_string());
    }
    if previous_open {
        return (
            BASIS_NONE.to_string(),
            previous_state.unwrap_or_default().to_string(),
        );
    }
    if prewarning_hit {
        return (BASIS_NONE.to_string(), "prewarning".to_string());
    }
    (BASIS_NONE.to_string(), "normal".to_string())
}

/// _can_transition(frm, to)
fn can_transition(frm: &str, to: &str) -> bool {
    data()
        .transitions
        .iter()
        .find(|(state, _)| state == frm)
        .map(|(_, targets)| targets.iter().any(|t| t == to))
        .unwrap_or(false)
}

/// _fmt(value): ("%.4f" % v).rstrip("0").rstrip(".")
fn fmt4(value: f64) -> String {
    util::fmt_strip(value, 4)
}

/// _message(state, value, cum, rate_value, rate, prewarning_hit)
fn message(
    state: &str,
    value: f64,
    cum: Option<&Control>,
    rate_value: Option<f64>,
    rate: Option<&Control>,
    prewarning_hit: bool,
) -> String {
    let d = data();
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!(
        "累计变化量 {}{}",
        fmt4(value),
        cum.map(|c| c.unit.clone()).unwrap_or_default()
    ));
    if let Some(c) = cum {
        let reached = if value.abs() >= c.value - d.ge_eps {
            "达"
        } else {
            "未达"
        };
        parts.push(format!("控制值 {}（{}）", fmt4(c.value), reached));
    }
    if let (Some(r), Some(rv)) = (rate, rate_value) {
        let reached = if rv >= r.value - d.ge_eps {
            "达"
        } else {
            "未达"
        };
        let unit = r.unit.replace(&d.rate_unit_suffix, "");
        parts.push(format!(
            "速率 {}{}/d（控制值 {}，{}）",
            fmt4(rv),
            unit,
            fmt4(r.value),
            reached
        ));
    }
    let label = match state {
        "normal" => "正常",
        "prewarning" => "预警",
        "alarm" => "报警（未闭环）",
        "alarm_confirmed" => "报警已确认（未闭环）",
        "alarm_handled" => "报警已闭环",
        other => other,
    };
    let suffix = if prewarning_hit {
        "；达预警比例"
    } else {
        ""
    };
    format!("{}：{}{}", label, parts.join("，"), suffix)
}

fn disposition_kind(
    dispositions: &[((String, String, i64), String)],
    code: &str,
    item_code: &str,
    index: i64,
) -> Option<String> {
    dispositions
        .iter()
        .find(|((p, it, r), _)| p == code && it == item_code && *r == index)
        .map(|(_, k)| k.clone())
}

/// _judge_point(point, item, rounds, dispositions, window_days, prewarning_ratio, basis)
#[allow(clippy::too_many_arguments)]
fn judge_point(
    point: &JsonValue,
    item: &Item,
    rounds: &BTreeMap<i64, RoundRow>,
    dispositions: &[((String, String, i64), String)],
    window_days: Option<f64>,
    prewarning_ratio: Option<f64>,
    basis: &Basis,
) -> Result<(Vec<Record>, BTreeMap<i64, String>), OrganError> {
    let d = data();
    let code = text(require(point, "code", "points[]")?, "points[].code")?;
    let where_ = format!("测点 {}（{}）", code, item.code);
    let mut controls: Vec<(&'static str, Control)> = Vec::new();
    for basis_name in applicable_bases(item) {
        if let Some(resolved) = control(point, basis_name, item, &where_)? {
            controls.push((basis_name, resolved));
        }
    }
    if controls.is_empty() {
        return Err(ve(format!(
            "{} 的 control 里没有任何已核对的控制值：先登记累计控制值或速率控制值",
            where_
        )));
    }
    let observations = read_observations(point, &where_)?;
    if !observations.is_empty() && rounds.is_empty() {
        return Err(ve(format!(
            "{} 有观测但 subject 没给 rounds：轮次与观测日期是判定的锚点",
            where_
        )));
    }
    let cum: Option<Control> = controls
        .iter()
        .find(|(k, _)| *k == BASIS_CUM)
        .map(|(_, c)| c.clone());
    let rate: Option<Control> = controls
        .iter()
        .find(|(k, _)| *k == BASIS_RATE)
        .map(|(_, c)| c.clone());
    if rate.is_some() && window_days.is_none() {
        return Err(ve(format!(
            "{} 需要速率窗口：subject.rate_window_days 缺失或非正（{}）",
            where_, REASON_WINDOW_UNCONFIGURED
        )));
    }
    let mut values: BTreeMap<i64, f64> = BTreeMap::new();
    for (index, obs) in observations.iter() {
        if !obs.missing && rounds.contains_key(index) {
            if let Some(v) = obs.value {
                values.insert(*index, v);
            }
        }
    }

    let clause = clause_ref(basis, &d.alarm_cum_clause)?;
    let mut records: Vec<Record> = Vec::new();
    let mut states: BTreeMap<i64, String> = BTreeMap::new();
    let mut previous_state: Option<String> = None;
    let mut origin_round: Option<i64> = None;
    let mut origin_trigger: String = BASIS_NONE.to_string();

    for (index_ref, value_ref) in values.iter() {
        let index = *index_ref;
        let value = *value_ref;
        let mut hits: Vec<&str> = Vec::new();
        let mut rate_value: Option<f64> = None;
        if let Some(c) = &cum {
            if value.abs() >= c.value - d.ge_eps {
                hits.push(BASIS_CUM);
            }
        }
        if let Some(r) = &rate {
            rate_value = max_window_slope(&values, rounds, index, window_days.unwrap_or(0.0));
            if let Some(rv) = rate_value {
                if rv >= r.value - d.ge_eps {
                    hits.push(BASIS_RATE);
                }
            }
        }
        let mut prewarning_hit = false;
        if hits.is_empty() {
            if let (Some(pr), Some(c)) = (prewarning_ratio, &cum) {
                prewarning_hit = value.abs() + d.ge_eps >= pr * c.value;
            }
        }
        let (trigger, base_state) = settle(&hits, previous_state.as_deref(), prewarning_hit);
        let mut state = base_state.clone();
        let disposition = disposition_kind(dispositions, &code, &item.code, index);
        if disposition.as_deref() == Some("handle") {
            if !(is_unclosed_state(&base_state) || base_state == "alarm_handled") {
                return Err(util::contract(format!(
                    "处置记录指向未报警的判定行：{} R{} {}（状态 {}）",
                    code, index, item.code, base_state
                )));
            }
            state = "alarm_handled".to_string();
        } else if disposition.as_deref() == Some("confirm") {
            if !(is_unclosed_state(&base_state) || base_state == "alarm_handled") {
                return Err(util::contract(format!(
                    "处置记录指向未报警的判定行：{} R{} {}（状态 {}）",
                    code, index, item.code, base_state
                )));
            }
            state = "alarm_confirmed".to_string();
        }
        if let Some(prev) = &previous_state {
            if !can_transition(prev, &base_state) {
                return Err(util::contract(format!(
                    "非法状态迁移：{} R{} {} 轮次间 {} -> {}",
                    code, index, item.code, prev, base_state
                )));
            }
        }
        if state != base_state && !can_transition(&base_state, &state) {
            return Err(util::contract(format!(
                "非法状态迁移：{} R{} {} 处置把 {} 改成了 {}",
                code, index, item.code, base_state, state
            )));
        }

        let continuing = is_unclosed_state(&state)
            && previous_state
                .as_deref()
                .map(is_unclosed_state)
                .unwrap_or(false);
        let carried: bool;
        if !is_unclosed_state(&state) {
            origin_round = None;
            origin_trigger = BASIS_NONE.to_string();
            carried = false;
        } else if continuing {
            carried = true;
        } else {
            origin_round = Some(index);
            origin_trigger = trigger.clone();
            carried = false;
        }
        let row_trigger = if trigger != BASIS_NONE {
            trigger.clone()
        } else {
            origin_trigger.clone()
        };

        states.insert(index, state.clone());
        let verdict = if is_unclosed_state(&state) {
            "rejected"
        } else {
            "ok"
        };
        let fell_back = is_unclosed_state(&state)
            && cum
                .as_ref()
                .map(|c| value.abs() < c.value - d.ge_eps)
                .unwrap_or(false);
        let msg = message(
            &state,
            value,
            cum.as_ref(),
            rate_value,
            rate.as_ref(),
            prewarning_hit,
        );

        let cumulative_json = match &cum {
            None => JsonValue::Null,
            Some(c) => JsonValue::Object(vec![
                ("limit".to_string(), JsonValue::Float(c.value)),
                ("unit".to_string(), JsonValue::Str(c.unit.clone())),
                (
                    "hit".to_string(),
                    JsonValue::Bool(hits.contains(&BASIS_CUM)),
                ),
                ("source".to_string(), JsonValue::Str(c.kind.clone())),
                ("evidence".to_string(), JsonValue::Str(c.evidence.clone())),
            ]),
        };
        let rate_json = match &rate {
            None => JsonValue::Null,
            Some(r) => JsonValue::Object(vec![
                ("limit".to_string(), JsonValue::Float(r.value)),
                ("unit".to_string(), JsonValue::Str(r.unit.clone())),
                (
                    "actual".to_string(),
                    rate_value.map(JsonValue::Float).unwrap_or(JsonValue::Null),
                ),
                (
                    "hit".to_string(),
                    JsonValue::Bool(hits.contains(&BASIS_RATE)),
                ),
                ("source".to_string(), JsonValue::Str(r.kind.clone())),
                ("evidence".to_string(), JsonValue::Str(r.evidence.clone())),
                (
                    "window_days".to_string(),
                    JsonValue::Float(window_days.unwrap_or(0.0)),
                ),
            ]),
        };
        let observed_on = rounds
            .get(&index)
            .map(|r| r.observed_on.clone())
            .unwrap_or_default();
        let evidence = vec![
            (
                "formula".to_string(),
                s("|value_cum| >= cum_limit；max_window_slope >= rate_limit；预警：|value_cum| >= ratio × cum_limit"),
            ),
            ("point".to_string(), JsonValue::Str(code.clone())),
            ("item_code".to_string(), JsonValue::Str(item.code.clone())),
            ("round".to_string(), JsonValue::Int(index)),
            ("observed_on".to_string(), JsonValue::Str(observed_on)),
            ("state".to_string(), JsonValue::Str(state.clone())),
            ("trigger_basis".to_string(), JsonValue::Str(row_trigger)),
            ("unclosed".to_string(), JsonValue::Bool(is_unclosed_state(&state))),
            ("unclosed_carried".to_string(), JsonValue::Bool(carried)),
            (
                "first_alarm_round".to_string(),
                origin_round.map(JsonValue::Int).unwrap_or(JsonValue::Null),
            ),
            ("fell_back".to_string(), JsonValue::Bool(fell_back)),
            ("value_cum".to_string(), JsonValue::Float(value)),
            ("cumulative".to_string(), cumulative_json),
            ("rate".to_string(), rate_json),
            (
                "prewarning_ratio".to_string(),
                if prewarning_hit {
                    prewarning_ratio.map(JsonValue::Float).unwrap_or(JsonValue::Null)
                } else {
                    JsonValue::Null
                },
            ),
            (
                "clause_ids".to_string(),
                JsonValue::Array(vec![
                    JsonValue::Str(d.alarm_cum_clause.clone()),
                    JsonValue::Str(d.alarm_rate_clause.clone()),
                ]),
            ),
        ];
        records.push(make_record(
            format!("{}.{}@R{}", code, item.code, index),
            verdict,
            msg,
            &clause,
            evidence,
        ));
        previous_state = Some(state);
    }
    Ok((records, states))
}

// ---------------------------------------------------------------------------
// Frequency / timeliness checks
// ---------------------------------------------------------------------------
/// _interval_band(depth)
fn interval_band(depth: Option<&JsonValue>) -> Result<Option<&'static Band>, OrganError> {
    let d = data();
    let fallback = || d.bands.iter().find(|b| b.depth_max.is_none());
    match depth {
        None => Ok(fallback()),
        Some(v) if v.is_null() => Ok(fallback()),
        Some(v) => {
            let depth_value = number(v, "rounds[].excavation_depth_m")?;
            let mut candidates: Vec<&'static Band> = d
                .bands
                .iter()
                .filter(|b| b.depth_max.map(|m| m >= depth_value).unwrap_or(false))
                .collect();
            if !candidates.is_empty() {
                candidates.sort_by(|a, b| {
                    a.depth_max
                        .partial_cmp(&b.depth_max)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                return Ok(Some(candidates[0]));
            }
            Ok(fallback())
        }
    }
}

struct Limit {
    max_interval_days: f64,
    kind: String,
    evidence: String,
}

/// _interval_limits(subject)
fn interval_limits(subject: &JsonValue) -> Result<Vec<(String, Limit)>, OrganError> {
    let frequency = subject.get("frequency").filter(|v| v.truthy());
    let block: &[(String, JsonValue)] = match frequency {
        Some(v) => match v {
            JsonValue::Object(pairs) => pairs.as_slice(),
            _ => return Err(ve("frequency 必须是对象")),
        },
        None => &[],
    };
    let raw: &[JsonValue] = match block
        .iter()
        .find(|(k, _)| k == "interval_limits")
        .map(|(_, v)| v)
    {
        Some(v) if v.truthy() => match v.as_array() {
            Some(a) => a,
            None => return Err(ve("frequency.interval_limits 必须是数组")),
        },
        _ => &[],
    };
    let d = data();
    let known: Vec<String> = d.bands.iter().map(|b| b.id.clone()).collect();
    let mut sorted_known = known.clone();
    sorted_known.sort();
    let mut out: Vec<(String, Limit)> = Vec::new();
    for entry in raw {
        let band_id = text(
            require(entry, "band", "frequency.interval_limits[]")?,
            "interval_limits[].band",
        )?;
        if !known.contains(&band_id) {
            return Err(ve(format!(
                "未知的间隔档位：{}（已知 {}）",
                py_repr_str(&band_id),
                util::repr_str_list(&sorted_known)
            )));
        }
        if util::str_or_empty(entry.get("status")) != "verified" {
            let shown = match entry.get("status") {
                Some(v) => util::repr(v),
                None => "None".to_string(),
            };
            return Err(ve(format!(
                "{} 未核对来源：status={}（{}）",
                band_id, shown, REASON_NOT_VERIFIED
            )));
        }
        let evidence_raw = entry.get("evidence");
        if !evidence_raw.map(|v| v.truthy()).unwrap_or(false) {
            return Err(ve(format!(
                "{} 缺出处凭证（{}）",
                band_id, REASON_EVIDENCE_MISSING
            )));
        }
        let max_interval_days = number(
            require(entry, "max_interval_days", "frequency.interval_limits[]")?,
            &format!("{}.max_interval_days", band_id),
        )?;
        let kind_value = match entry.get("kind") {
            Some(v) if v.truthy() => v.clone(),
            _ => JsonValue::Str(String::new()),
        };
        let kind = text(&kind_value, &format!("{}.kind", band_id))?;
        let evidence_text = util::pystr(evidence_raw.expect("checked above"));
        out.push((
            band_id,
            Limit {
                max_interval_days,
                kind,
                evidence: evidence_text,
            },
        ));
    }
    Ok(out)
}

enum Flags {
    All,
    Only(Vec<String>),
}

/// flags = block.get("enabled") if isinstance(block, Mapping) else None
fn read_flags(block: Option<&JsonValue>) -> Result<Flags, OrganError> {
    let flags = match block {
        Some(b) if b.as_object().is_some() => b.get("enabled"),
        _ => None,
    };
    match flags {
        None | Some(JsonValue::Null) => Ok(Flags::All),
        Some(JsonValue::Array(items)) => Ok(Flags::Only(items.iter().map(util::pystr).collect())),
        Some(_) => Err(ve("frequency.enabled 必须是数组")),
    }
}

/// _enabled(key, flags)
fn enabled(key: &str, flags: &Flags) -> bool {
    match flags {
        Flags::All => true,
        Flags::Only(items) => items.iter().any(|f| f == key),
    }
}

struct Anchor {
    code: String,
    item: String,
    active_from: Option<JsonValue>,
    active_to: Option<JsonValue>,
}

/// _active_on(point, day)
fn active_on(point: &Anchor, day: i64) -> Result<bool, OrganError> {
    if let Some(start) = &point.active_from {
        if day < day_of(start)? {
            return Ok(false);
        }
    }
    if let Some(end) = &point.active_to {
        if day > day_of(end)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// _frequency_records(subject, rounds, points, observations, states, basis)
fn frequency_records(
    subject: &JsonValue,
    rounds: &BTreeMap<i64, RoundRow>,
    points: &[Anchor],
    observations: &BTreeMap<String, BTreeMap<i64, Obs>>,
    states: &BTreeMap<String, BTreeMap<i64, String>>,
    basis: &Basis,
) -> Result<Vec<Record>, OrganError> {
    let d = data();
    let block = match subject.get("frequency") {
        None | Some(JsonValue::Null) => return Ok(vec![]),
        Some(v) => v,
    };
    if rounds.is_empty() {
        return Err(ve(
            "启用 frequency 时必须给 rounds（排定轮次是频率检核的锚点）",
        ));
    }
    let flags = read_flags(Some(block))?;
    let limits = interval_limits(subject)?;

    let missed_clause = clause_ref(basis, &d.freq_missed_clause)?;
    let interval_clause = clause_ref(basis, &d.freq_interval_clause)?;
    let intensify_clause = clause_ref(basis, &d.intensify_clause)?;

    let scheduled: Vec<&RoundRow> = rounds.values().filter(|r| r.scheduled).collect();
    let mut out: Vec<Record> = Vec::new();

    // 1) missed rounds
    if enabled("missed", &flags) {
        for round_row in &scheduled {
            let index = round_row.index;
            let mut active_points: Vec<&Anchor> = Vec::new();
            for point in points {
                if active_on(point, round_row.day)? {
                    active_points.push(point);
                }
            }
            let mut gaps: Vec<(String, &'static str)> = Vec::new();
            let mut present: i64 = 0;
            for point in &active_points {
                let code = point.code.clone();
                let observation = observations.get(&code).and_then(|m| m.get(&index));
                match observation {
                    None => gaps.push((code, GAP_NO_OBSERVATION)),
                    Some(obs) => {
                        present += 1;
                        if obs.missing {
                            gaps.push((code, GAP_MARKED_MISSING));
                        }
                    }
                }
            }
            let mut evidence: Vec<(String, JsonValue)> = vec![
                ("formula".to_string(), s("排定轮次缺少链上有效读数即漏测")),
                ("round".to_string(), JsonValue::Int(index)),
                (
                    "observed_on".to_string(),
                    JsonValue::Str(round_row.observed_on.clone()),
                ),
                (
                    "points_expected".to_string(),
                    JsonValue::Int(active_points.len() as i64),
                ),
                ("rows_present".to_string(), JsonValue::Int(present)),
            ];
            if !gaps.is_empty() && present == 0 {
                evidence.push(("gap".to_string(), s(GAP_ROUND_NOT_IMPORTED)));
                out.push(make_record(
                    format!("freq.missed@R{}", index),
                    "rejected",
                    format!(
                        "R{}（{}）整轮无观测：应核实是没测还是没导入",
                        index, round_row.observed_on
                    ),
                    &missed_clause,
                    evidence,
                ));
            } else if !gaps.is_empty() {
                evidence.push(("gap".to_string(), s("point_level")));
                let missing_points: Vec<JsonValue> = gaps
                    .iter()
                    .map(|(code, gap)| {
                        JsonValue::Object(vec![
                            ("point".to_string(), JsonValue::Str(code.clone())),
                            ("gap".to_string(), s(gap)),
                        ])
                    })
                    .collect();
                evidence.push((
                    "missing_points".to_string(),
                    JsonValue::Array(missing_points),
                ));
                out.push(make_record(
                    format!("freq.missed@R{}", index),
                    "rejected",
                    format!(
                        "R{} 有 {} 个测点缺测（应核实 {} 个）",
                        index,
                        gaps.len(),
                        active_points.len()
                    ),
                    &missed_clause,
                    evidence,
                ));
            } else {
                out.push(make_record(
                    format!("freq.missed@R{}", index),
                    "ok",
                    format!(
                        "R{} 排定轮次 {} 个测点均有有效读数",
                        index,
                        active_points.len()
                    ),
                    &missed_clause,
                    evidence,
                ));
            }
        }
    }

    // 2) interval between consecutive scheduled rounds
    if enabled("interval", &flags) {
        for pair in scheduled.windows(2) {
            let previous = pair[0];
            let current = pair[1];
            let gap_days = (current.day - previous.day) as f64;
            let band = match interval_band(Some(&current.excavation_depth_m))? {
                Some(b) => b,
                None => return Err(ve("no_applicable_interval_band")),
            };
            let limit = match limits.iter().find(|(id, _)| *id == band.id) {
                Some((_, l)) => l,
                None => {
                    return Err(ve(format!(
                        "R{} 需要间隔上限但未给已核对值：{}（{}）",
                        current.index, band.id, REASON_VALUE_MISSING
                    )))
                }
            };
            let over = gap_days > limit.max_interval_days;
            let changed = match (&previous.condition_code, &current.condition_code) {
                (Some(a), Some(b)) => !py_eq(a, b),
                _ => false,
            };
            let category = if over && changed {
                CATEGORY_STALE_FREQUENCY
            } else {
                CATEGORY_OVER_INTERVAL
            };
            let evidence = vec![
                (
                    "formula".to_string(),
                    s("gap_days <= max_interval_days（按后一轮生效工况的开挖深度取档）"),
                ),
                ("from_round".to_string(), JsonValue::Int(previous.index)),
                ("to_round".to_string(), JsonValue::Int(current.index)),
                ("gap_days".to_string(), JsonValue::Float(gap_days)),
                ("band".to_string(), JsonValue::Str(band.id.clone())),
                (
                    "depth_max".to_string(),
                    band.depth_max
                        .map(JsonValue::Float)
                        .unwrap_or(JsonValue::Null),
                ),
                (
                    "excavation_depth_m".to_string(),
                    current.excavation_depth_m.clone(),
                ),
                (
                    "max_interval_days".to_string(),
                    JsonValue::Float(limit.max_interval_days),
                ),
                ("category".to_string(), s(category)),
                ("condition_changed".to_string(), JsonValue::Bool(changed)),
                ("source".to_string(), JsonValue::Str(limit.kind.clone())),
                (
                    "evidence".to_string(),
                    JsonValue::Str(limit.evidence.clone()),
                ),
            ];
            let item_id = format!("freq.interval@R{}->R{}", previous.index, current.index);
            if over {
                let label = if changed {
                    "工况变更后仍按旧频率"
                } else {
                    "观测间隔超上限"
                };
                out.push(make_record(
                    item_id,
                    "rejected",
                    format!(
                        "{}：R{}→R{} 间隔 {} 天 > 上限 {} 天（{}）",
                        label,
                        previous.index,
                        current.index,
                        fmt4(gap_days),
                        fmt4(limit.max_interval_days),
                        band.id
                    ),
                    &interval_clause,
                    evidence,
                ));
            } else {
                out.push(make_record(
                    item_id,
                    "ok",
                    format!(
                        "R{}→R{} 间隔 {} 天 ≤ 上限 {} 天（{}）",
                        previous.index,
                        current.index,
                        fmt4(gap_days),
                        fmt4(limit.max_interval_days),
                        band.id
                    ),
                    &interval_clause,
                    evidence,
                ));
            }
        }
    }

    // 3) intensify-after-alarm
    if enabled("intensify-after-alarm", &flags) {
        let ordered: Vec<&RoundRow> = rounds.values().collect();
        for pair in ordered.windows(2) {
            let previous = pair[0];
            let current = pair[1];
            let mut unclosed_set: BTreeSet<String> = BTreeSet::new();
            for point in points {
                let state = states.get(&point.code).and_then(|m| m.get(&previous.index));
                if state.map(|s| is_unclosed_state(s)).unwrap_or(false) {
                    unclosed_set.insert(format!("{}.{}", point.code, point.item));
                }
            }
            let unclosed: Vec<String> = unclosed_set.into_iter().collect();
            if unclosed.is_empty() {
                continue;
            }
            let evidence = vec![
                (
                    "formula".to_string(),
                    s("上一轮存在未闭环报警 -> 本轮 intensified 必须为真"),
                ),
                ("round".to_string(), JsonValue::Int(current.index)),
                ("previous_round".to_string(), JsonValue::Int(previous.index)),
                (
                    "unclosed_points".to_string(),
                    JsonValue::Array(unclosed.iter().map(|u| JsonValue::Str(u.clone())).collect()),
                ),
                (
                    "intensified".to_string(),
                    JsonValue::Bool(current.intensified),
                ),
                (
                    "clause_ids".to_string(),
                    JsonValue::Array(
                        d.intensify_clause_ids
                            .iter()
                            .map(|c| JsonValue::Str(c.clone()))
                            .collect(),
                    ),
                ),
            ];
            let item_id = format!("freq.intensify@R{}", current.index);
            if current.intensified {
                out.push(make_record(
                    item_id,
                    "ok",
                    format!(
                        "R{} 报警后已加密观测（未闭环 {} 处）",
                        current.index,
                        unclosed.len()
                    ),
                    &intensify_clause,
                    evidence,
                ));
            } else {
                out.push(make_record(
                    item_id,
                    "rejected",
                    format!(
                        "R{} 上一轮有未闭环报警（{} 处）但未加密观测",
                        current.index,
                        unclosed.len()
                    ),
                    &intensify_clause,
                    evidence,
                ));
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Organ entry
// ---------------------------------------------------------------------------
pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if subject.as_object().is_none() {
        return Err(ve("subject 必须是 JSON 对象"));
    }
    let project = text(require(subject, "project", "subject")?, "subject.project")?;
    let raw_points_value = require(subject, "points", "subject")?;
    let raw_points: &[JsonValue] = match raw_points_value.as_array() {
        Some(a) if !a.is_empty() => a,
        _ => return Err(ve("points 必须是非空数组")),
    };
    let prewarning_ratio: Option<f64> = match subject.get("prewarning_ratio") {
        None | Some(JsonValue::Null) => None,
        Some(v) => {
            let ratio = number(v, "subject.prewarning_ratio")?;
            if !(ratio > 0.0 && ratio <= 1.0) {
                return Err(ve(format!(
                    "prewarning_ratio 必须在 (0, 1]：{}",
                    py_float_repr(ratio)
                )));
            }
            Some(ratio)
        }
    };
    let window_days: Option<f64> = match subject.get("rate_window_days") {
        None | Some(JsonValue::Null) => None,
        Some(v) => {
            let days = number(v, "subject.rate_window_days")?;
            if days <= 0.0 {
                return Err(ve(format!(
                    "rate_window_days 必须为正（{}）",
                    REASON_WINDOW_UNCONFIGURED
                )));
            }
            Some(days)
        }
    };

    let rounds = read_rounds(subject)?;
    let dispositions = read_dispositions(subject)?;
    let mut points: Vec<Anchor> = Vec::new();
    let mut observations: BTreeMap<String, BTreeMap<i64, Obs>> = BTreeMap::new();
    let mut records: Vec<Record> = Vec::new();
    let mut states: BTreeMap<String, BTreeMap<i64, String>> = BTreeMap::new();
    let mut seen: Vec<(String, String)> = Vec::new();

    for raw in raw_points {
        if raw.as_object().is_none() {
            return Err(ve("points[] 必须是对象"));
        }
        let code = text(require(raw, "code", "points[]")?, "points[].code")?;
        let item_code = text(require(raw, "item_code", "points[]")?, "points[].item_code")?;
        let item = item_lookup(&item_code, &format!("测点 {}", code))?;
        if seen.iter().any(|(c, i)| c == &code && i == &item_code) {
            return Err(ve(format!("测点重复：{} / {}", code, item_code)));
        }
        seen.push((code.clone(), item_code.clone()));
        let (point_records, point_states) = judge_point(
            raw,
            item,
            &rounds,
            &dispositions,
            window_days,
            prewarning_ratio,
            basis,
        )?;
        records.extend(point_records);
        let active_from = raw.get("active_from").filter(|v| !v.is_null()).cloned();
        let active_to = raw.get("active_to").filter(|v| !v.is_null()).cloned();
        points.push(Anchor {
            code: code.clone(),
            item: item_code.clone(),
            active_from,
            active_to,
        });
        let obs = read_observations(raw, &format!("测点 {}（{}）", code, item_code))?;
        observations.insert(code.clone(), obs);
        states.insert(code, point_states);
    }

    records.extend(frequency_records(
        subject,
        &rounds,
        &points,
        &observations,
        &states,
        basis,
    )?);
    if records.is_empty() {
        return Err(ve(format!(
            "工程 {} 在给定输入上没有任何可判行：至少要有带有效读数的测点，或启用 frequency",
            project
        )));
    }
    Ok(records)
}
