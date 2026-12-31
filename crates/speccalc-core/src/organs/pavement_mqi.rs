//! Organ: pavement-mqi（公路技术状况评定）— 1:1 port of
//! src/speccalc/engines/pavement_mqi.py on top of organ-core.
//!
//! Everything is deliberately literal: same validation order, same messages,
//! same arithmetic order (including CPython 3.12+ compensated sum() for
//! floats), same evidence key order. The frozen data pack
//! data/pavement-mqi.json is byte-identical to the legacy repo's.

use crate::util;
use organ_core::basis::{Basis, ClauseRef};
use organ_core::exit::OrganError;
use organ_core::json::{py_float_repr, py_repr_str, JsonValue};
use organ_core::ledger::Record;
use organ_core::num::py_round;
use std::sync::OnceLock;

pub const SLUG: &str = "pavement-mqi";
pub const VERSION: &str = "0.1.0";
pub const SUMMARY: &str =
    "公路技术状况评定：PCI / 路况等级 / 养护对策 / 路线 MQI（JTG 5210-2018 口径）";
pub const INPUT_FIELDS: &[&str] = &["project", "minimum_grade", "segments", "coefficients"];

const DATA_JSON: &str = include_str!("../../data/pavement-mqi.json");

const REASON_NOT_VERIFIED: &str = "source_not_confirmed";
const REASON_VALUE_MISSING: &str = "value_missing";
const REASON_EVIDENCE_MISSING: &str = "evidence_missing";
const REASON_KEY_MISSING: &str = "coefficient_missing";
const REASON_UNIT_UNMAPPED: &str = "unit_unmapped";

// ---------------------------------------------------------------------------
// Frozen data pack
// ---------------------------------------------------------------------------
struct Data {
    floor: f64,
    ceil: f64,
    digits: usize,
    grade_order: Vec<String>,
    boundaries: Vec<String>,
    components: Vec<String>,
    operators: Vec<String>,
    /// clause anchors: (key, code, clause)
    clauses: Vec<(String, String, String)>,
}

fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    DATA.get_or_init(|| {
        let root = organ_core::json::parse(DATA_JSON).expect("pavement-mqi.json must parse");
        let strs = |path: &[&str]| -> Vec<String> {
            let mut cur = &root;
            for key in path {
                cur = cur
                    .get(key)
                    .unwrap_or_else(|| panic!("pavement-mqi.json missing {path:?}"));
            }
            cur.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default()
        };
        let f = |key: &str| -> f64 {
            root.get("constants")
                .and_then(|c| c.get(key))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
        };
        let digits = root
            .get("constants")
            .and_then(|c| c.get("round_digits"))
            .and_then(|v| v.as_i64())
            .unwrap_or(2) as usize;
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
            floor: f("score_floor"),
            ceil: f("score_ceiling"),
            digits,
            grade_order: strs(&["grades", "order"]),
            boundaries: strs(&["grades", "boundaries"]),
            components: strs(&["metrics", "pci_components"]),
            operators: strs(&["metrics", "operators"]),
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

/// _require(mapping, key, where)
fn require<'a>(
    mapping: &'a JsonValue,
    key: &str,
    where_: &str,
) -> Result<&'a JsonValue, OrganError> {
    util::require(mapping, key, where_)
}

/// _require over an already-known object's pairs.
fn require_pairs<'a>(
    pairs: &'a [(String, JsonValue)],
    key: &str,
    where_: &str,
) -> Result<&'a JsonValue, OrganError> {
    match pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v) {
        Some(v) if !v.is_null() => Ok(v),
        _ => Err(ve(format!("{} 缺少必填字段：{}", where_, key))),
    }
}

/// _text(value, where)
fn text(value: &JsonValue, where_: &str) -> Result<String, OrganError> {
    util::text(value, where_)
}

/// _number(value, where)
fn number(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    util::number(value, where_)
}

/// _mapping(value, where)
fn mapping<'a>(
    value: &'a JsonValue,
    where_: &str,
) -> Result<&'a [(String, JsonValue)], OrganError> {
    match value {
        JsonValue::Object(pairs) => Ok(pairs),
        _ => Err(ve(format!("{} 必须是对象", where_))),
    }
}

/// Python float(x) for the small set of inputs the engine feeds it.
fn float_of(value: &JsonValue) -> f64 {
    match value {
        JsonValue::Int(i) => *i as f64,
        JsonValue::BigInt(s) => s.parse::<f64>().unwrap_or(0.0),
        JsonValue::Float(f) => *f,
        JsonValue::Bool(b) if *b => 1.0,
        JsonValue::Str(s) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// CPython 3.12+ sum() float fast path (Neumaier compensated summation).
fn py_sum<I: IntoIterator<Item = f64>>(items: I) -> f64 {
    let mut hi = 0.0f64;
    let mut lo = 0.0f64;
    for x in items {
        let t = hi + x;
        if hi.abs() >= x.abs() {
            lo += (hi - t) + x;
        } else {
            lo += (x - t) + hi;
        }
        hi = t;
    }
    hi + lo
}

fn clamp(value: f64) -> f64 {
    let d = data();
    d.floor.max(d.ceil.min(value))
}

fn round_digits(value: f64) -> f64 {
    py_round(value, data().digits)
}

// ---------------------------------------------------------------------------
// Coefficient grid
// ---------------------------------------------------------------------------
struct Coef {
    value: JsonValue,
    #[allow(dead_code)]
    evidence: String,
}

/// _coefficients(subject)
fn read_coefficients(subject: &JsonValue) -> Result<Vec<(String, Coef)>, OrganError> {
    let raw = require(subject, "coefficients", "subject")?;
    let entries: &[JsonValue] = match raw.as_array() {
        Some(a) if !a.is_empty() => a,
        _ => return Err(ve("coefficients 必须是非空数组")),
    };
    let mut out: Vec<(String, Coef)> = Vec::new();
    for entry in entries {
        let key = text(
            require(entry, "key", "coefficients[]")?,
            "coefficients[].key",
        )?;
        if out.iter().any(|(k, _)| *k == key) {
            return Err(ve(format!("系数格重复：{}", key)));
        }
        if util::str_or_empty(entry.get("status")) != "verified" {
            let shown = match entry.get("status") {
                Some(v) => util::repr(v),
                None => "None".to_string(),
            };
            return Err(ve(format!(
                "系数格 {} 未核对来源：status={}（{}）",
                key, shown, REASON_NOT_VERIFIED
            )));
        }
        let evidence = entry.get("evidence");
        if !evidence.map(|v| v.truthy()).unwrap_or(false) {
            return Err(ve(format!(
                "系数格 {} 缺出处凭证（{}）",
                key, REASON_EVIDENCE_MISSING
            )));
        }
        let value = match entry.get("value") {
            Some(v) if !v.is_null() => v.clone(),
            _ => {
                return Err(ve(format!(
                    "系数格 {} 缺数值（{}）",
                    key, REASON_VALUE_MISSING
                )))
            }
        };
        let ev_text = util::pystr(evidence.expect("checked above"));
        out.push((
            key,
            Coef {
                value,
                evidence: ev_text,
            },
        ));
    }
    Ok(out)
}

/// _coefficient(coefficients, key)
fn coefficient<'a>(coefficients: &'a [(String, Coef)], key: &str) -> Result<&'a Coef, OrganError> {
    coefficients
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, c)| c)
        .ok_or_else(|| ve(format!("缺少系数格：{}（{}）", key, REASON_KEY_MISSING)))
}

/// _basis_ref(basis, key)
fn basis_ref(basis: &Basis, key: &str) -> Result<ClauseRef, OrganError> {
    let d = data();
    match d.clauses.iter().find(|(k, _, _)| k == key) {
        Some((_, code, clause)) => basis.clause_ref(code, clause),
        None => Err(OrganError::contract_error(format!(
            "pavement-mqi.json 无此条款键：{}",
            key
        ))),
    }
}

// ---------------------------------------------------------------------------
// Component scores / PCI
// ---------------------------------------------------------------------------
struct Score {
    name: &'static str,
    value: f64,
}

fn two_point_score(actual: f64, ideal: f64, zero: f64, where_: &str) -> Result<f64, OrganError> {
    if ideal == zero {
        return Err(ve(format!("{} 的 ideal 与 zero 不能相等", where_)));
    }
    Ok(clamp(100.0 * (actual - zero) / (ideal - zero)))
}

/// _component_scores(segment, weights, coefficients)
fn component_scores(
    segment: &JsonValue,
    weights: &[(String, JsonValue)],
    coefficients: &[(String, Coef)],
) -> Result<Vec<Score>, OrganError> {
    let measured: Vec<(String, JsonValue)> = match segment.get("measured") {
        Some(v) if v.truthy() => match v {
            JsonValue::Object(pairs) => pairs.clone(),
            _ => return Err(ve("segment.measured 必须是对象")),
        },
        _ => Vec::new(),
    };
    let weight_of = |name: &str| -> f64 {
        weights
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| float_of(v))
            .unwrap_or(0.0)
    };
    let mut scores: Vec<Score> = Vec::new();
    if weight_of("ride_quality") > 0.0 {
        let block = &coefficient(coefficients, "pci_component.ride_quality")?.value;
        let ideal = number(
            require(block, "ideal_value", "pci_component.ride_quality")?,
            "ride_quality.ideal_value",
        )?;
        let zero = number(
            require(block, "zero_value", "pci_component.ride_quality")?,
            "ride_quality.zero_value",
        )?;
        let actual = number(require_pairs(&measured, "rqi", "measured")?, "measured.rqi")?;
        let score = two_point_score(actual, ideal, zero, "ride_quality")?;
        scores.push(Score {
            name: "ride_quality",
            value: score,
        });
    }
    if weight_of("rutting") > 0.0 {
        let block = &coefficient(coefficients, "pci_component.rutting")?.value;
        let ideal = number(
            require(block, "ideal_mm", "pci_component.rutting")?,
            "rutting.ideal_mm",
        )?;
        let zero = number(
            require(block, "zero_mm", "pci_component.rutting")?,
            "rutting.zero_mm",
        )?;
        let actual = number(
            require_pairs(&measured, "rut_depth_mm", "measured")?,
            "measured.rut_depth_mm",
        )?;
        if zero == ideal {
            return Err(ve("rutting 的 ideal 与 zero 不能相等（分母为 0）"));
        }
        let score = clamp(100.0 * (zero - actual) / (zero - ideal));
        scores.push(Score {
            name: "rutting",
            value: score,
        });
    }
    if weight_of("skid_resistance") > 0.0 {
        let block = &coefficient(coefficients, "pci_component.skid_resistance")?.value;
        let ideal = number(
            require(block, "ideal_value", "pci_component.skid_resistance")?,
            "skid_resistance.ideal_value",
        )?;
        let zero = number(
            require(block, "zero_value", "pci_component.skid_resistance")?,
            "skid_resistance.zero_value",
        )?;
        let actual = number(
            require_pairs(&measured, "skid", "measured")?,
            "measured.skid",
        )?;
        let score = two_point_score(actual, ideal, zero, "skid_resistance")?;
        scores.push(Score {
            name: "skid_resistance",
            value: score,
        });
    }
    Ok(scores)
}

struct Contribution {
    kind: String,
    severity: String,
    unit: String,
    quantity: f64,
    denominator: f64,
    denominator_field: String,
    ratio: f64,
    deducted: f64,
}

impl Contribution {
    fn to_json(&self) -> JsonValue {
        JsonValue::Object(vec![
            ("type".to_string(), JsonValue::Str(self.kind.clone())),
            (
                "severity".to_string(),
                JsonValue::Str(self.severity.clone()),
            ),
            ("unit".to_string(), JsonValue::Str(self.unit.clone())),
            ("quantity".to_string(), JsonValue::Float(self.quantity)),
            (
                "denominator".to_string(),
                JsonValue::Float(self.denominator),
            ),
            (
                "denominator_field".to_string(),
                JsonValue::Str(self.denominator_field.clone()),
            ),
            ("ratio".to_string(), JsonValue::Float(self.ratio)),
            ("deducted".to_string(), JsonValue::Float(self.deducted)),
        ])
    }
}

/// _deductions(segment, surface, coefficients)
fn deductions(
    segment: &JsonValue,
    surface: &str,
    coefficients: &[(String, Coef)],
) -> Result<Vec<Contribution>, OrganError> {
    let block = &coefficient(coefficients, &format!("deduct_ratio.{}_distress", surface))?.value;
    let ratios = mapping(
        require(block, "ratios", "deduct_ratio")?,
        "deduct_ratio.ratios",
    )?;
    let denominators = mapping(
        require(block, "denominator", "deduct_ratio")?,
        "deduct_ratio.denominator",
    )?;
    let distresses: Vec<JsonValue> = match segment.get("distresses") {
        Some(v) if v.truthy() => match v {
            JsonValue::Array(items) => items.clone(),
            _ => return Err(ve("segment.distresses[] 必须是对象")),
        },
        _ => Vec::new(),
    };
    let mut out: Vec<Contribution> = Vec::new();
    for entry in &distresses {
        if entry.as_object().is_none() {
            return Err(ve("segment.distresses[] 必须是对象"));
        }
        let kind = text(require(entry, "type", "distresses[]")?, "distresses[].type")?;
        let severity = text(
            require(entry, "severity", "distresses[]")?,
            "distresses[].severity",
        )?;
        let unit = text(require(entry, "unit", "distresses[]")?, "distresses[].unit")?;
        let quantity = number(
            require(entry, "quantity", "distresses[]")?,
            "distresses[].quantity",
        )?;
        if quantity < 0.0 {
            return Err(ve(format!(
                "distresses[].quantity 不能为负：{}",
                py_float_repr(quantity)
            )));
        }
        let per_type = match ratios.iter().find(|(k, _)| *k == kind).map(|(_, v)| v) {
            Some(v) => v,
            None => {
                return Err(ve(format!(
                    "破损类型 {} 不在扣分比率表里（{}）",
                    py_repr_str(&kind),
                    REASON_KEY_MISSING
                )))
            }
        };
        let per_type = mapping(
            per_type,
            &format!("deduct_ratio.ratios[{}]", py_repr_str(&kind)),
        )?;
        let ratio = match per_type
            .iter()
            .find(|(k, _)| *k == severity)
            .map(|(_, v)| v)
        {
            Some(v) => v,
            None => {
                return Err(ve(format!(
                    "破损程度 {} 不在 {} 的比率档里（{}）",
                    py_repr_str(&severity),
                    py_repr_str(&kind),
                    REASON_KEY_MISSING
                )))
            }
        };
        let field_value = match denominators
            .iter()
            .find(|(k, _)| *k == unit)
            .map(|(_, v)| v)
        {
            Some(v) => v,
            None => {
                return Err(ve(format!(
                    "破损单位 {} 没有几何分母映射（{}）",
                    py_repr_str(&unit),
                    REASON_UNIT_UNMAPPED
                )))
            }
        };
        let field = util::pystr(field_value);
        let denominator = number(
            require(segment, &field, "segment")?,
            &format!("segment.{}", field),
        )?;
        if denominator <= 0.0 {
            return Err(ve(format!(
                "segment.{} 必须为正（几何分母不能是 0）",
                field
            )));
        }
        let ratio_value = number(ratio, &format!("deduct_ratio.{}.{}", kind, severity))?;
        let raw_ratio = number(ratio, "ratio")?;
        let deducted = round_digits(clamp(raw_ratio * (quantity / denominator) * 100.0));
        out.push(Contribution {
            kind,
            severity,
            unit,
            quantity,
            denominator,
            denominator_field: field,
            ratio: ratio_value,
            deducted,
        });
    }
    out.sort_by(|a, b| {
        (a.kind.as_str(), a.severity.as_str(), a.unit.as_str()).cmp(&(
            b.kind.as_str(),
            b.severity.as_str(),
            b.unit.as_str(),
        ))
    });
    Ok(out)
}

/// _grade(value, bands_block, where)
fn grade_of(value: f64, bands_block: &JsonValue, where_: &str) -> Result<String, OrganError> {
    let d = data();
    let boundary = util::pystr(require(bands_block, "boundary", where_)?);
    if !d.boundaries.contains(&boundary) {
        return Err(ve(format!(
            "{}.boundary 非法：{}（允许 {}）",
            where_,
            py_repr_str(&boundary),
            util::repr_str_list(&d.boundaries)
        )));
    }
    let bands_value = require(bands_block, "bands", where_)?;
    let bands: &[JsonValue] = match bands_value.as_array() {
        Some(a) if !a.is_empty() => a,
        _ => return Err(ve(format!("{}.bands 必须是非空数组", where_))),
    };
    let band_where = format!("{}.bands[]", where_);
    let min_where = format!("{}.bands[].min", where_);
    let mut keyed: Vec<(usize, f64)> = Vec::with_capacity(bands.len());
    for (index, band) in bands.iter().enumerate() {
        let min_value = number(require(band, "min", &band_where)?, &min_where)?;
        keyed.push((index, min_value));
    }
    keyed.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    for (index, _) in keyed {
        let band = &bands[index];
        let grade = text(
            require(band, "grade", &band_where)?,
            &format!("{}.bands[].grade", where_),
        )?;
        if !d.grade_order.contains(&grade) {
            return Err(ve(format!(
                "{}.bands[].grade 非法：{}（允许 {}）",
                where_,
                py_repr_str(&grade),
                util::repr_str_list(&d.grade_order)
            )));
        }
        let minimum = number(band.get("min").unwrap_or(&JsonValue::Null), &min_where)?;
        if boundary == "lower_inclusive" {
            if value >= minimum {
                return Ok(grade);
            }
        } else if value > minimum {
            return Ok(grade);
        }
    }
    Ok(d.grade_order[d.grade_order.len() - 1].clone())
}

/// _rank(grade)
fn rank(grade: &str) -> usize {
    data()
        .grade_order
        .iter()
        .position(|g| g == grade)
        .unwrap_or(0)
}

struct ActionHit {
    rule_id: String,
    metric: String,
    op: String,
    threshold: f64,
    metric_value: f64,
    action_class: String,
    scale_band: JsonValue,
}

impl ActionHit {
    fn to_json(&self) -> JsonValue {
        JsonValue::Object(vec![
            ("rule_id".to_string(), JsonValue::Str(self.rule_id.clone())),
            ("metric".to_string(), JsonValue::Str(self.metric.clone())),
            ("op".to_string(), JsonValue::Str(self.op.clone())),
            ("threshold".to_string(), JsonValue::Float(self.threshold)),
            (
                "metric_value".to_string(),
                JsonValue::Float(self.metric_value),
            ),
            (
                "action_class".to_string(),
                JsonValue::Str(self.action_class.clone()),
            ),
            ("scale_band".to_string(), self.scale_band.clone()),
        ])
    }
}

/// _action_class(metric_value, metric, rules)
fn action_class(
    metric_value: f64,
    metric: &str,
    rules: &[JsonValue],
) -> Result<Option<ActionHit>, OrganError> {
    let d = data();
    for rule in rules {
        if rule.as_object().is_none() {
            return Err(ve("action_rule.rules[] 必须是对象"));
        }
        let rule_metric = util::str_or_empty(rule.get("metric"));
        if rule_metric != metric {
            continue;
        }
        let op = util::pystr(require(rule, "op", "action_rule.rules[]")?);
        if !d.operators.contains(&op) {
            return Err(ve(format!(
                "action_rule.rules[].op 非法：{}（允许 {}）",
                py_repr_str(&op),
                util::repr_str_list(&d.operators)
            )));
        }
        let threshold = number(
            require(rule, "threshold", "action_rule.rules[]")?,
            "rules[].threshold",
        )?;
        let hit = match op.as_str() {
            "lt" => metric_value < threshold,
            "le" => metric_value <= threshold,
            "gt" => metric_value > threshold,
            "ge" => metric_value >= threshold,
            _ => false,
        };
        if hit {
            let rule_id = text(
                require(rule, "rule_id", "action_rule.rules[]")?,
                "rules[].rule_id",
            )?;
            let action_class = text(
                require(rule, "action_class", "action_rule.rules[]")?,
                "rules[].action_class",
            )?;
            let scale_band = rule.get("scale_band").cloned().unwrap_or(JsonValue::Null);
            return Ok(Some(ActionHit {
                rule_id,
                metric: metric.to_string(),
                op,
                threshold,
                metric_value,
                action_class,
                scale_band,
            }));
        }
    }
    Ok(None)
}

/// _fmt(value): ("%.2f" % v).rstrip("0").rstrip(".")
fn fmt(value: f64) -> String {
    util::fmt_strip(value, 2)
}

fn make_record(
    item_id: String,
    verdict: &str,
    message: String,
    basis_ref: &ClauseRef,
    evidence: Vec<(String, JsonValue)>,
) -> Record {
    Record::new("item_id", item_id, verdict, message)
        .id_suffix(basis_ref.id_suffix())
        .clause_basis(basis_ref)
        .evidence_entries(evidence)
}

fn s(text: &str) -> JsonValue {
    JsonValue::str(text)
}

// ---------------------------------------------------------------------------
// One segment
// ---------------------------------------------------------------------------
fn judge_segment(
    segment: &JsonValue,
    coefficients: &[(String, Coef)],
    minimum_grade: &str,
    basis: &Basis,
) -> Result<Vec<Record>, OrganError> {
    let d = data();
    let segment_id = text(
        require(segment, "segment_id", "segments[]")?,
        "segments[].segment_id",
    )?;
    let surface = text(
        require(segment, "surface_type", "segments[]")?,
        "segments[].surface_type",
    )?;
    let where_ = format!("路段 {}", segment_id);

    let weights_block = coefficient(coefficients, &format!("pci_weight.{}", surface))?;
    let weights_value = require(&weights_block.value, "weights", "pci_weight")?;
    let weights: Vec<(String, JsonValue)> = mapping(weights_value, "pci_weight.weights")?.to_vec();

    let mut unknown: Vec<String> = weights
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !d.components.iter().any(|c| c == k))
        .collect();
    if !unknown.is_empty() {
        unknown.sort();
        return Err(ve(format!(
            "{} 的权重出现未知分项：{}",
            where_,
            util::repr_str_list(&unknown)
        )));
    }
    let mut weight_values: Vec<f64> = Vec::with_capacity(weights.len());
    for (_, wv) in &weights {
        weight_values.push(number(wv, "weight")?);
    }
    let total_weight = py_sum(weight_values);
    if (total_weight - 1.0).abs() > 1e-6 {
        return Err(ve(format!(
            "{} 的分项权重之和必须为 1（实为 {}）",
            where_,
            py_float_repr(total_weight)
        )));
    }

    let contributions = deductions(segment, &surface, coefficients)?;
    // Python: sum over an empty generator yields int 0, and round(0, 2) stays int 0.
    let deducted_total = round_digits(py_sum(contributions.iter().map(|c| c.deducted)));
    let deducted_total_json = if contributions.is_empty() {
        JsonValue::Int(0)
    } else {
        JsonValue::Float(deducted_total)
    };
    let mut components = component_scores(segment, &weights, coefficients)?;
    let distress_score = clamp(round_digits(d.ceil - deducted_total));
    components.push(Score {
        name: "distress",
        value: distress_score,
    });

    let component_of = |name: &str| -> f64 {
        components
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.value)
            .unwrap_or(0.0)
    };
    let mut terms: Vec<f64> = Vec::with_capacity(weights.len());
    for (name, wv) in &weights {
        terms.push(float_of(wv) * component_of(name));
    }
    let pci = clamp(round_digits(py_sum(terms)));

    let grade_block = &coefficient(coefficients, "grade_threshold.pci")?.value;
    let grade = grade_of(pci, grade_block, "grade_threshold.pci")?;

    let action_block = &coefficient(coefficients, "action_rule.maintenance_trigger")?.value;
    let rules_value = require(action_block, "rules", "action_rule")?;
    let rules: &[JsonValue] = match rules_value.as_array() {
        Some(a) => a,
        None => return Err(ve("action_rule.rules 必须是数组")),
    };
    let fired: Option<ActionHit> = match action_class(pci, "pci", rules)? {
        Some(hit) => Some(hit),
        None => action_class(pci, "mqi", rules)?,
    };

    let mut records: Vec<Record> = Vec::new();

    // --- pci record ---
    let weights_json: Vec<(String, JsonValue)> = d
        .components
        .iter()
        .filter(|name| weights.iter().any(|(k, _)| k == *name))
        .map(|name| {
            let w = weights
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| float_of(v))
                .unwrap_or(0.0);
            (name.clone(), JsonValue::Float(w))
        })
        .collect();
    let scores_json: Vec<(String, JsonValue)> = d
        .components
        .iter()
        .filter(|name| components.iter().any(|c| c.name == name.as_str()))
        .map(|name| {
            (
                name.clone(),
                JsonValue::Float(round_digits(component_of(name))),
            )
        })
        .collect();
    let pci_evidence: Vec<(String, JsonValue)> = vec![
        (
            "formula".to_string(),
            s("PCI = Σ 权重 × 分项得分；distress = 100 − Σ(比率 × 数量/几何分母 × 100)"),
        ),
        ("segment_id".to_string(), JsonValue::Str(segment_id.clone())),
        ("surface_type".to_string(), JsonValue::Str(surface.clone())),
        ("pci".to_string(), JsonValue::Float(pci)),
        ("weights".to_string(), JsonValue::Object(weights_json)),
        (
            "component_scores".to_string(),
            JsonValue::Object(scores_json),
        ),
        (
            "contributions".to_string(),
            JsonValue::Array(contributions.iter().map(|c| c.to_json()).collect()),
        ),
        ("deducted_total".to_string(), deducted_total_json),
        (
            "clause_ids".to_string(),
            JsonValue::Array(vec![
                JsonValue::Str(format!("deduct_ratio.{}_distress", surface)),
                JsonValue::Str(format!("pci_weight.{}", surface)),
                s("pci_component.ride_quality"),
                s("pci_component.rutting"),
                s("pci_component.skid_resistance"),
            ]),
        ),
    ];
    let component_parts: Vec<String> = d
        .components
        .iter()
        .filter(|name| components.iter().any(|c| c.name == name.as_str()))
        .map(|name| format!("{}={}", name, fmt(component_of(name))))
        .collect();
    let pci_message = format!(
        "PCI {}（{}），扣分合计 {}，分项 {}",
        fmt(pci),
        grade,
        fmt(deducted_total),
        component_parts.join("，")
    );
    let pci_ref = basis_ref(basis, &format!("pci_weight.{}", surface))?;
    records.push(make_record(
        format!("pci.{}", segment_id),
        "ok",
        pci_message,
        &pci_ref,
        pci_evidence,
    ));

    // --- grade record ---
    let grade_rejected = rank(&grade) > rank(minimum_grade);
    let bands_count = grade_block
        .get("bands")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0) as i64;
    let boundary_text = grade_block
        .get("boundary")
        .map(util::pystr)
        .unwrap_or_default();
    let grade_evidence: Vec<(String, JsonValue)> = vec![
        (
            "formula".to_string(),
            s("按 grade_threshold.pci 的 bands + boundary 查档"),
        ),
        ("segment_id".to_string(), JsonValue::Str(segment_id.clone())),
        ("pci".to_string(), JsonValue::Float(pci)),
        ("grade".to_string(), JsonValue::Str(grade.clone())),
        (
            "minimum_grade".to_string(),
            JsonValue::Str(minimum_grade.to_string()),
        ),
        ("boundary".to_string(), JsonValue::Str(boundary_text)),
        ("bands".to_string(), JsonValue::Int(bands_count)),
        (
            "grade_rank".to_string(),
            JsonValue::Int(rank(&grade) as i64),
        ),
        (
            "minimum_rank".to_string(),
            JsonValue::Int(rank(minimum_grade) as i64),
        ),
        (
            "clause_ids".to_string(),
            JsonValue::Array(vec![s("grade_threshold.pci")]),
        ),
    ];
    let grade_message = format!(
        "路况等级 {}（基线 {}，PCI {}）{}",
        grade,
        minimum_grade,
        fmt(pci),
        if grade_rejected {
            "：低于项目基线"
        } else {
            ""
        }
    );
    let grade_ref = basis_ref(basis, "grade_threshold.pci")?;
    records.push(make_record(
        format!("grade.{}", segment_id),
        if grade_rejected { "rejected" } else { "ok" },
        grade_message,
        &grade_ref,
        grade_evidence,
    ));

    // --- action record ---
    let action_evidence: Vec<(String, JsonValue)> = vec![
        (
            "formula".to_string(),
            s("IF 指标（pci|mqi） op 阈值 THEN 工程类别 + 规模档"),
        ),
        ("segment_id".to_string(), JsonValue::Str(segment_id.clone())),
        ("pci".to_string(), JsonValue::Float(pci)),
        ("mqi_partial".to_string(), JsonValue::Float(pci)),
        (
            "metric_basis".to_string(),
            s("路段层 mqi 只有路面分项，取 PCI 等值（部分口径）"),
        ),
        (
            "action".to_string(),
            match &fired {
                Some(hit) => hit.to_json(),
                None => JsonValue::Null,
            },
        ),
        (
            "clause_ids".to_string(),
            JsonValue::Array(vec![s("action_rule.maintenance_trigger")]),
        ),
    ];
    let (action_verdict, action_message) = match &fired {
        Some(hit) => (
            "rejected",
            format!(
                "触发养护对策：{}（{} {} {}）",
                hit.action_class,
                hit.metric,
                hit.op,
                fmt(hit.threshold)
            ),
        ),
        None => (
            "ok",
            format!("未触发养护对策（PCI {} 高于全部触发阈值）", fmt(pci)),
        ),
    };
    let action_ref = basis_ref(basis, "action_rule.maintenance_trigger")?;
    records.push(make_record(
        format!("action.{}", segment_id),
        action_verdict,
        action_message,
        &action_ref,
        action_evidence,
    ));

    Ok(records)
}

// ---------------------------------------------------------------------------
// Route summary (MQI)
// ---------------------------------------------------------------------------
struct RouteRow {
    segment_id: String,
    length_m: f64,
    pci: f64,
}

fn judge_route(
    route_id: &str,
    rows: &[RouteRow],
    coefficients: &[(String, Coef)],
    minimum_grade: &str,
    basis: &Basis,
) -> Result<Record, OrganError> {
    let total_length = py_sum(rows.iter().map(|r| r.length_m));
    if total_length <= 0.0 {
        return Err(ve(format!("路线 {} 的长度合计必须为正", route_id)));
    }
    let weighted = py_sum(rows.iter().map(|r| r.length_m * r.pci));
    let mqi = clamp(round_digits(weighted / total_length));
    let block = &coefficient(coefficients, "grade_threshold.mqi")?.value;
    let grade = grade_of(mqi, block, "grade_threshold.mqi")?;
    let rejected = rank(&grade) > rank(minimum_grade);
    let segments_json: Vec<JsonValue> = rows
        .iter()
        .map(|r| {
            JsonValue::Object(vec![
                (
                    "segment_id".to_string(),
                    JsonValue::Str(r.segment_id.clone()),
                ),
                ("length_m".to_string(), JsonValue::Float(r.length_m)),
                ("pci".to_string(), JsonValue::Float(r.pci)),
            ])
        })
        .collect();
    let evidence: Vec<(String, JsonValue)> = vec![
        (
            "formula".to_string(),
            s("MQI = Σ(路段长度 × PCI) / Σ 路段长度（首期只有路面分项，partial）"),
        ),
        ("route_id".to_string(), JsonValue::Str(route_id.to_string())),
        ("level".to_string(), s("route")),
        (
            "scope_note".to_string(),
            s("只有 pavement 分项：MQI 等同长度加权 PCI，未套完整分项加权"),
        ),
        ("mqi".to_string(), JsonValue::Float(mqi)),
        ("grade".to_string(), JsonValue::Str(grade.clone())),
        (
            "minimum_grade".to_string(),
            JsonValue::Str(minimum_grade.to_string()),
        ),
        (
            "weighted_length_m".to_string(),
            JsonValue::Float(round_digits(total_length)),
        ),
        ("segments".to_string(), JsonValue::Array(segments_json)),
        (
            "clause_ids".to_string(),
            JsonValue::Array(vec![s("mqi_weight.pavement"), s("grade_threshold.mqi")]),
        ),
    ];
    let message = format!(
        "MQI {}（{}：{} 路段 / {} m）",
        fmt(mqi),
        grade,
        rows.len(),
        fmt(total_length)
    );
    let basis_ref = basis_ref(basis, "mqi_weight.pavement")?;
    Ok(make_record(
        format!("mqi.{}", route_id),
        if rejected { "rejected" } else { "ok" },
        message,
        &basis_ref,
        evidence,
    ))
}

// ---------------------------------------------------------------------------
// Organ entry
// ---------------------------------------------------------------------------
pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if subject.as_object().is_none() {
        return Err(ve("subject 必须是 JSON 对象"));
    }
    let project = text(require(subject, "project", "subject")?, "subject.project")?;
    let minimum_grade = text(
        require(subject, "minimum_grade", "subject")?,
        "subject.minimum_grade",
    )?;
    let d = data();
    if !d.grade_order.contains(&minimum_grade) {
        return Err(ve(format!(
            "minimum_grade 非法：{}（允许 {}）",
            py_repr_str(&minimum_grade),
            util::repr_str_list(&d.grade_order)
        )));
    }
    let segments_value = require(subject, "segments", "subject")?;
    let segments: &[JsonValue] = match segments_value.as_array() {
        Some(a) if !a.is_empty() => a,
        _ => return Err(ve("segments 必须是非空数组")),
    };
    let coefficients = read_coefficients(subject)?;

    let mut records: Vec<Record> = Vec::new();
    let mut by_route: Vec<(String, Vec<RouteRow>)> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for segment in segments {
        if segment.as_object().is_none() {
            return Err(ve("segments[] 必须是对象"));
        }
        let segment_id = text(
            require(segment, "segment_id", "segments[]")?,
            "segments[].segment_id",
        )?;
        if seen.contains(&segment_id) {
            return Err(ve(format!("路段重复：{}", segment_id)));
        }
        seen.push(segment_id.clone());
        let route_id = text(
            require(segment, "route_id", "segments[]")?,
            "segments[].route_id",
        )?;
        let length_m = number(
            require(segment, "length_m", "segments[]")?,
            "segments[].length_m",
        )?;
        if length_m <= 0.0 {
            return Err(ve(format!(
                "segments[].length_m 必须为正：{}",
                py_float_repr(length_m)
            )));
        }
        let segment_records = judge_segment(segment, &coefficients, &minimum_grade, basis)?;
        let pci_value = segment_records
            .iter()
            .find(|r| r.key.starts_with("pci."))
            .and_then(|r| r.evidence_get("pci"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        records.extend(segment_records);
        match by_route.iter_mut().find(|(r, _)| *r == route_id) {
            Some((_, rows)) => rows.push(RouteRow {
                segment_id,
                length_m,
                pci: pci_value,
            }),
            None => by_route.push((
                route_id,
                vec![RouteRow {
                    segment_id,
                    length_m,
                    pci: pci_value,
                }],
            )),
        }
    }

    let mut route_ids: Vec<String> = by_route.iter().map(|(r, _)| r.clone()).collect();
    route_ids.sort();
    for route_id in route_ids {
        let rows = &by_route
            .iter()
            .find(|(r, _)| *r == route_id)
            .expect("route collected")
            .1;
        records.push(judge_route(
            &route_id,
            rows,
            &coefficients,
            &minimum_grade,
            basis,
        )?);
    }

    if records.is_empty() {
        return Err(ve(format!("工程 {} 在给定输入上没有任何可判行", project)));
    }
    Ok(records)
}
