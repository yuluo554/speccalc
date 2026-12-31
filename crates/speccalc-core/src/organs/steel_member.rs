//! Organ: steel-member (钢结构验算) — 1:1 port of
//! `repos/speccalc/src/speccalc/engines/steel_member.py` on top of organ-core.
//!
//! Everything here is deliberately literal: same validation order, same
//! messages, same arithmetic order (so every `ratio` is bit-identical), same
//! evidence key order. The frozen data pack `data/steel-member.json` is
//! byte-identical to the legacy repo's `src/speccalc/data/steel-member.json`.

use organ_core::basis::{Basis, ClauseRef};
use organ_core::exit::OrganError;
use organ_core::json::{py_repr_str, py_str, JsonValue};
use organ_core::ledger::{Record, SPECCALC};
use organ_core::num::{py_format_fixed, py_round, py_strip_fixed4};
use std::sync::OnceLock;

pub const SLUG: &str = "steel-member";
pub const VERSION: &str = "0.1.0";
pub const SUMMARY: &str =
    "钢结构验算：对接/角焊缝、普通/高强螺栓、轴压稳定与长细比（GB 50017-2017）";
pub const INPUT_FIELDS: &[&str] = &["module", "case_id", "params", "forces", "design_values"];

const DATA_JSON: &str = include_str!("../../data/steel-member.json");

const REASON_NOT_VERIFIED: &str = "source_not_confirmed";
const REASON_VALUE_MISSING: &str = "value_missing";
const REASON_EVIDENCE_MISSING: &str = "evidence_missing";
const REASON_DESIGN_VALUE_MISSING: &str = "design_value_missing";
const REASON_MODULE_UNKNOWN: &str = "module_unknown";

const VERDICT_RULE: &str =
    "ratio <= 1 + 1e-3 记 ok；否则 rejected（need_adjust 只作提示，不改结论）";

// ---------------------------------------------------------------------------
// Frozen data pack
// ---------------------------------------------------------------------------
struct ClauseEntry {
    clause: String,
    topic: String,
}

struct Data {
    code: String,
    clauses: Vec<(String, ClauseEntry)>,
    ratio_tol: f64,
    need_adjust_floor: f64,
    fillet_factor: f64,
    /// module keys, sorted (Python `sorted(MODULES)`)
    sorted_modules: Vec<String>,
}

fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    DATA.get_or_init(|| {
        let root = organ_core::json::parse(DATA_JSON).expect("steel-member.json must parse");
        let f = |path: &[&str]| -> f64 {
            let mut cur = &root;
            for key in path {
                cur = cur
                    .get(key)
                    .unwrap_or_else(|| panic!("steel-member.json missing {path:?}"));
            }
            cur.as_f64().expect("numeric data constant")
        };
        let mut clauses: Vec<(String, ClauseEntry)> = Vec::new();
        if let Some(JsonValue::Object(pairs)) = root.get("clauses") {
            for (key, entry) in pairs {
                let clause = entry
                    .get("clause")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let topic = entry
                    .get("topic")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                clauses.push((key.clone(), ClauseEntry { clause, topic }));
            }
        }
        let mut sorted_modules: Vec<String> = Vec::new();
        if let Some(JsonValue::Object(pairs)) = root.get("modules") {
            sorted_modules = pairs.iter().map(|(k, _)| k.clone()).collect();
        }
        sorted_modules.sort();
        Data {
            code: root
                .get("code")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            clauses,
            ratio_tol: f(&["constants", "ratio_tol"]),
            need_adjust_floor: f(&["constants", "need_adjust_floor"]),
            fillet_factor: f(&["constants", "fillet_effective_factor"]),
            sorted_modules,
        }
    })
}

fn clause_entry(key: &str) -> &'static ClauseEntry {
    let d = data();
    &d.clauses
        .iter()
        .find(|(k, _)| k == key)
        .unwrap_or_else(|| panic!("steel-member.json has no clause entry {key}"))
        .1
}

// ---------------------------------------------------------------------------
// Errors / input validation (mirrors the Python helpers)
// ---------------------------------------------------------------------------
fn ve(message: String) -> OrganError {
    OrganError::value_error(message)
}

fn contract(message: String) -> OrganError {
    OrganError::contract_error(message)
}

/// `_require(mapping, key, where)`
fn require<'a>(
    mapping: &'a JsonValue,
    key: &str,
    where_: &str,
) -> Result<&'a JsonValue, OrganError> {
    let obj = match mapping {
        JsonValue::Object(pairs) => pairs,
        _ => return Err(ve(format!("{} 必须是对象", where_))),
    };
    match obj.iter().find(|(k, _)| k == key).map(|(_, v)| v) {
        Some(v) if !v.is_null() => Ok(v),
        _ => Err(ve(format!("{} 缺少必填字段：{}", where_, key))),
    }
}

/// `_number(value, where)`
fn number(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    let num = match value {
        JsonValue::Int(i) => *i as f64,
        JsonValue::Float(f) => *f,
        other => return Err(ve(format!("{} 必须是数值：{}", where_, other.py_repr()))),
    };
    if !num.is_finite() {
        return Err(ve(format!(
            "{} 必须是有限数值：{}",
            where_,
            organ_core::json::py_float_repr(num)
        )));
    }
    Ok(num)
}

/// `_positive(value, where)`
fn positive(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    let n = number(value, where_)?;
    if n <= 0.0 {
        return Err(ve(format!(
            "{} 必须为正：{}",
            where_,
            organ_core::json::py_float_repr(n)
        )));
    }
    Ok(n)
}

/// `_text(value, where)`
fn text(value: &JsonValue, where_: &str) -> Result<String, OrganError> {
    if value.is_null() {
        return Err(ve(format!("{} 不能为空", where_)));
    }
    let s = py_str(value);
    if s.trim().is_empty() {
        return Err(ve(format!("{} 不能为空", where_)));
    }
    Ok(s)
}

struct DesignValue {
    value: f64,
}

type Values = Vec<(String, DesignValue)>;

/// `_values(subject)`: only verified design values with evidence and number.
fn read_values(subject: &JsonValue) -> Result<Values, OrganError> {
    let raw = require(subject, "design_values", "subject")?;
    let pairs = match raw {
        JsonValue::Object(p) if !p.is_empty() => p,
        _ => return Err(ve("design_values 必须是非空对象".to_string())),
    };
    let mut out: Values = Vec::new();
    for (key, block) in pairs {
        let obj = match block {
            JsonValue::Object(p) => p,
            _ => return Err(ve(format!("design_values.{} 必须是对象", key))),
        };
        let raw_status = obj.iter().find(|(k, _)| k == "status").map(|(_, v)| v);
        let status_str = match raw_status {
            Some(v) if v.truthy() => py_str(v),
            _ => String::new(),
        };
        if status_str != "verified" {
            let shown = raw_status
                .map(|v| v.py_repr())
                .unwrap_or_else(|| "None".to_string());
            return Err(ve(format!(
                "设计值 {} 未核对来源：status={}（{}）",
                key, shown, REASON_NOT_VERIFIED
            )));
        }
        let evidence = obj.iter().find(|(k, _)| k == "evidence").map(|(_, v)| v);
        if !evidence.map(|v| v.truthy()).unwrap_or(false) {
            return Err(ve(format!(
                "设计值 {} 缺出处凭证（{}）",
                key, REASON_EVIDENCE_MISSING
            )));
        }
        let value = obj.iter().find(|(k, _)| k == "value").map(|(_, v)| v);
        let value = match value {
            Some(v) if !v.is_null() => v,
            _ => {
                return Err(ve(format!(
                    "设计值 {} 缺数值（{}）",
                    key, REASON_VALUE_MISSING
                )))
            }
        };
        let parsed = number(value, &format!("design_values.{}", key))?;
        // kind / evidence are validated (str() of them never fails) but unused by checks
        let _kind = obj
            .iter()
            .find(|(k, _)| k == "kind")
            .map(|(_, v)| if v.truthy() { py_str(v) } else { String::new() })
            .unwrap_or_default();
        let _evidence_text = py_str(evidence.expect("checked above"));
        out.push((key.clone(), DesignValue { value: parsed }));
    }
    Ok(out)
}

/// `_value(values, key)`
fn value(values: &Values, key: &str) -> Result<f64, OrganError> {
    values
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.value)
        .ok_or_else(|| {
            ve(format!(
                "缺少设计值：{}（{}）",
                key, REASON_DESIGN_VALUE_MISSING
            ))
        })
}

// ---------------------------------------------------------------------------
// Ledger rows
// ---------------------------------------------------------------------------
fn set_field(fields: &mut Vec<(String, JsonValue)>, key: &str, value: JsonValue) {
    if let Some(slot) = fields.iter_mut().find(|(k, _)| k == key) {
        slot.1 = value;
    } else {
        fields.push((key.to_string(), value));
    }
}

/// Python `CalculationRecord(...)` construction + validation.
fn make_record(
    item_id: &str,
    verdict: &str,
    message: String,
    basis_ref: &ClauseRef,
    evidence: Vec<(String, JsonValue)>,
) -> Result<Record, OrganError> {
    if item_id.trim().is_empty() {
        return Err(contract("计算项 id 为空".to_string()));
    }
    if verdict != "ok" && verdict != "rejected" {
        return Err(contract(format!(
            "非法结论：{}（允许 {}）",
            verdict,
            SPECCALC.python_tuple()
        )));
    }
    Ok(Record::new("item_id", item_id, verdict, message)
        .id_suffix(basis_ref.id_suffix())
        .clause_basis(basis_ref)
        .evidence_entries(evidence))
}

/// `_row(item_id, ratio, message, clause_key, basis, evidence)`
fn row<K: Into<String>>(
    item_id: &str,
    ratio: f64,
    message: String,
    clause_key: &str,
    basis: &Basis,
    evidence: Vec<(K, JsonValue)>,
) -> Result<Record, OrganError> {
    let d = data();
    let entry = clause_entry(clause_key);
    let basis_ref = basis.clause_ref(&d.code, &entry.clause)?;
    let verdict = if ratio > 1.0 + d.ratio_tol {
        "rejected"
    } else {
        "ok"
    };
    let mut payload: Vec<(String, JsonValue)> = vec![
        ("formula".to_string(), JsonValue::str(entry.topic.clone())),
        ("check".to_string(), JsonValue::str(clause_key)),
        ("ratio".to_string(), JsonValue::Float(ratio)),
        ("ratio_tol".to_string(), JsonValue::Float(d.ratio_tol)),
        (
            "need_adjust".to_string(),
            JsonValue::Bool(ratio > d.need_adjust_floor),
        ),
        ("verdict_rule".to_string(), JsonValue::str(VERDICT_RULE)),
    ];
    for (k, v) in evidence {
        let key: String = k.into();
        set_field(&mut payload, &key, v);
    }
    make_record(item_id, verdict, message, &basis_ref, payload)
}

#[allow(clippy::too_many_arguments)]
fn ratio_check(
    item_id: &str,
    demand: f64,
    capacity: f64,
    clause_key: &str,
    basis: &Basis,
    unit: &str,
    formula: &str,
    extra: Vec<(&str, JsonValue)>,
) -> Result<Record, OrganError> {
    let ratio = demand / capacity;
    let mut evidence: Vec<(String, JsonValue)> = vec![
        ("demand".to_string(), JsonValue::Float(demand)),
        ("capacity".to_string(), JsonValue::Float(capacity)),
        ("unit".to_string(), JsonValue::str(unit)),
        ("expression".to_string(), JsonValue::str(formula)),
    ];
    for (k, v) in extra {
        set_field(&mut evidence, k, v);
    }
    let message = format!(
        "{}：作用 {} {} / 抗力 {} {} = {}",
        item_id,
        py_strip_fixed4(demand),
        unit,
        py_strip_fixed4(capacity),
        unit,
        py_format_fixed(ratio, 4)
    );
    row(item_id, ratio, message, clause_key, basis, evidence)
}

fn f(x: f64) -> JsonValue {
    JsonValue::Float(x)
}

// ---------------------------------------------------------------------------
// Five check families
// ---------------------------------------------------------------------------
fn butt_weld(
    params: &JsonValue,
    forces: &JsonValue,
    values: &Values,
    basis: &Basis,
) -> Result<Vec<Record>, OrganError> {
    let l_w = positive(require(params, "l_w", "params")?, "params.l_w")?;
    let t = positive(require(params, "t", "params")?, "params.t")?;
    let area = l_w * t;
    let mut out = Vec::new();
    if let Some(v) = forces.get("N") {
        if !v.is_null() {
            let f_t_w = value(values, "f_t_w")?;
            out.push(ratio_check(
                "butt.tension",
                number(v, "forces.N")?,
                area * f_t_w,
                "butt.tension",
                basis,
                "N",
                "N / (l_w × t × f_t^w)",
                vec![
                    ("l_w", f(l_w)),
                    ("t", f(t)),
                    ("A_w", f(area)),
                    ("limit_key", JsonValue::str("f_t_w")),
                    ("limit_value", f(f_t_w)),
                ],
            )?);
        }
    }
    if let Some(v) = forces.get("V") {
        if !v.is_null() {
            let f_v_w = value(values, "f_v_w")?;
            out.push(ratio_check(
                "butt.shear",
                number(v, "forces.V")?,
                area * f_v_w,
                "butt.shear",
                basis,
                "N",
                "V / (l_w × t × f_v^w)",
                vec![
                    ("l_w", f(l_w)),
                    ("t", f(t)),
                    ("A_w", f(area)),
                    ("limit_key", JsonValue::str("f_v_w")),
                    ("limit_value", f(f_v_w)),
                ],
            )?);
        }
    }
    Ok(out)
}

fn fillet_weld(
    params: &JsonValue,
    forces: &JsonValue,
    values: &Values,
    basis: &Basis,
) -> Result<Vec<Record>, OrganError> {
    let d = data();
    let h_f = positive(require(params, "h_f", "params")?, "params.h_f")?;
    let l_w = positive(require(params, "l_w", "params")?, "params.l_w")?;
    let n_welds = positive(require(params, "n_welds", "params")?, "params.n_welds")?;
    let direction = text(
        require(params, "load_direction", "params")?,
        "params.load_direction",
    )?;
    if direction != "side" && direction != "front" {
        return Err(ve(format!(
            "params.load_direction 非法：{}（允许 side / front）",
            py_repr_str(&direction)
        )));
    }
    let h_e = d.fillet_factor * h_f;
    let l_total = n_welds * l_w;
    let capacity_area = h_e * l_total;
    let demand = number(require(forces, "N", "forces")?, "forces.N")?;
    let f_f_w = value(values, "f_f_w")?;
    if direction == "side" {
        return Ok(vec![ratio_check(
            "fillet.side",
            demand,
            capacity_area * f_f_w,
            "fillet.side",
            basis,
            "N",
            "N / (h_e × l_w总 × f_f^w)，h_e = 0.7 × h_f",
            vec![
                ("h_f", f(h_f)),
                ("h_e", f(py_round(h_e, 6))),
                ("n_welds", f(n_welds)),
                ("l_w_total", f(l_total)),
                ("A_e", f(py_round(capacity_area, 6))),
                ("limit_key", JsonValue::str("f_f_w")),
                ("limit_value", f(f_f_w)),
            ],
        )?]);
    }
    let beta_f = value(values, "beta_f")?;
    Ok(vec![ratio_check(
        "fillet.front",
        demand,
        capacity_area * beta_f * f_f_w,
        "fillet.front",
        basis,
        "N",
        "N / (β_f × h_e × l_w总 × f_f^w)，h_e = 0.7 × h_f",
        vec![
            ("h_f", f(h_f)),
            ("h_e", f(py_round(h_e, 6))),
            ("n_welds", f(n_welds)),
            ("l_w_total", f(l_total)),
            ("A_e", f(py_round(capacity_area, 6))),
            ("beta_f", f(beta_f)),
            ("limit_key", JsonValue::str("f_f_w")),
            ("limit_value", f(f_f_w)),
        ],
    )?])
}

fn bolt_normal(
    params: &JsonValue,
    forces: &JsonValue,
    values: &Values,
    basis: &Basis,
) -> Result<Vec<Record>, OrganError> {
    let d = positive(require(params, "d", "params")?, "params.d")?;
    let count = positive(
        require(params, "bolt_count", "params")?,
        "params.bolt_count",
    )?;
    let t_sum = positive(require(params, "t_sum", "params")?, "params.t_sum")?;
    let shear = number(require(forces, "V", "forces")?, "forces.V")?;
    let per_bolt = shear / count;
    let area = std::f64::consts::PI * d * d / 4.0;
    let f_v_b = value(values, "f_v_b")?;
    let f_c_b = value(values, "f_c_b")?;
    let records = vec![
        ratio_check(
            "bolt.shear",
            per_bolt,
            area * f_v_b,
            "bolt.shear",
            basis,
            "N",
            "N_v / (A_s × f_v^b)，N_v = V / n，A_s = π d² / 4",
            vec![
                ("d", f(d)),
                ("bolt_count", f(count)),
                ("A_s", f(py_round(area, 6))),
                ("N_v", f(per_bolt)),
                ("limit_key", JsonValue::str("f_v_b")),
                ("limit_value", f(f_v_b)),
            ],
        )?,
        ratio_check(
            "bolt.bearing",
            per_bolt,
            d * t_sum * f_c_b,
            "bolt.bearing",
            basis,
            "N",
            "N_v / (d × Σt × f_c^b)",
            vec![
                ("d", f(d)),
                ("t_sum", f(t_sum)),
                ("N_v", f(per_bolt)),
                ("limit_key", JsonValue::str("f_c_b")),
                ("limit_value", f(f_c_b)),
            ],
        )?,
    ];
    Ok(records)
}

fn bolt_hsb(
    params: &JsonValue,
    forces: &JsonValue,
    values: &Values,
    basis: &Basis,
) -> Result<Vec<Record>, OrganError> {
    let n_f = positive(require(params, "n_f", "params")?, "params.n_f")?;
    let count = positive(
        require(params, "bolt_count", "params")?,
        "params.bolt_count",
    )?;
    let shear = number(require(forces, "V", "forces")?, "forces.V")?;
    let per_bolt = shear / count;
    let k = value(values, "k_hsb")?;
    let mu = value(values, "mu_hsb")?;
    let preload = value(values, "P_hsb")?;
    let capacity = k * n_f * mu * preload;
    Ok(vec![ratio_check(
        "hsb.friction",
        per_bolt,
        capacity,
        "hsb.friction",
        basis,
        "N",
        "N_v ≤ k × n_f × μ × P（ratio = N_v / 抗力）",
        vec![
            ("n_f", f(n_f)),
            ("bolt_count", f(count)),
            ("N_v", f(per_bolt)),
            ("k", f(k)),
            ("mu", f(mu)),
            ("P", f(preload)),
            ("limit_key", JsonValue::str("P_hsb")),
            ("limit_value", f(preload)),
        ],
    )?])
}

fn column_buckling(
    params: &JsonValue,
    forces: &JsonValue,
    values: &Values,
    basis: &Basis,
) -> Result<Vec<Record>, OrganError> {
    let area = positive(require(params, "A", "params")?, "params.A")?;
    let l_0x = positive(require(params, "l_0x", "params")?, "params.l_0x")?;
    let l_0y = positive(require(params, "l_0y", "params")?, "params.l_0y")?;
    let i_x = positive(require(params, "i_x", "params")?, "params.i_x")?;
    let i_y = positive(require(params, "i_y", "params")?, "params.i_y")?;
    let axial = number(require(forces, "N", "forces")?, "forces.N")?;
    let phi = value(values, "phi")?;
    let f_y = value(values, "f_y")?;
    let lambda_x = l_0x / i_x;
    let lambda_y = l_0y / i_y;
    let lam = lambda_x.max(lambda_y);
    let mut records = vec![ratio_check(
        "column.stability",
        axial,
        phi * area * f_y,
        "column.stability",
        basis,
        "N",
        "N / (φ × A × f)",
        vec![
            ("A", f(area)),
            ("phi", f(phi)),
            ("f", f(f_y)),
            ("lambda", f(lam)),
        ],
    )?];
    let lambda_max = value(values, "lambda_max")?;
    let ratio = lam / lambda_max;
    let message = format!(
        "长细比 λ = {}／容许 {} = {}（控制轴 {}）",
        py_strip_fixed4(lam),
        py_strip_fixed4(lambda_max),
        py_format_fixed(ratio, 4),
        if lambda_x >= lambda_y { "x" } else { "y" }
    );
    let entry = clause_entry("column.slenderness");
    records.push(row(
        "column.slenderness",
        ratio,
        message,
        "column.slenderness",
        basis,
        vec![
            ("formula", JsonValue::str(entry.topic.clone())),
            ("lambda_x", f(lambda_x)),
            ("lambda_y", f(lambda_y)),
            ("lambda", f(lam)),
            ("limit_key", JsonValue::str("lambda_max")),
            ("limit_value", f(lambda_max)),
            ("expression", JsonValue::str("λ = max(l_0x/i_x, l_0y/i_y)")),
        ],
    )?);
    Ok(records)
}

// ---------------------------------------------------------------------------
// Organ entry
// ---------------------------------------------------------------------------
pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if subject.as_object().is_none() {
        return Err(ve("subject 必须是 JSON 对象".to_string()));
    }
    let module = text(require(subject, "module", "subject")?, "subject.module")?;
    let d = data();
    if !d.sorted_modules.contains(&module) {
        let allowed: Vec<String> = d.sorted_modules.iter().map(|m| py_repr_str(m)).collect();
        return Err(ve(format!(
            "未知模块：{}（允许 [{}]，{}）",
            py_repr_str(&module),
            allowed.join(", "),
            REASON_MODULE_UNKNOWN
        )));
    }
    let case_id = text(require(subject, "case_id", "subject")?, "subject.case_id")?;
    let params = require(subject, "params", "subject")?;
    let forces = require(subject, "forces", "subject")?;
    if forces.as_object().is_none() {
        return Err(ve("forces 必须是对象".to_string()));
    }
    let values = read_values(subject)?;
    let mut records = match module.as_str() {
        "butt_weld" => butt_weld(params, forces, &values, basis)?,
        "fillet_weld" => fillet_weld(params, forces, &values, basis)?,
        "bolt_normal" => bolt_normal(params, forces, &values, basis)?,
        "bolt_hsb_friction" => bolt_hsb(params, forces, &values, basis)?,
        "column_buckling" => column_buckling(params, forces, &values, basis)?,
        other => {
            // unreachable: membership checked above (kept for total coverage)
            return Err(ve(format!(
                "未知模块：{}（{}）",
                other, REASON_MODULE_UNKNOWN
            )));
        }
    };
    if records.is_empty() {
        return Err(ve(format!(
            "模块 {} 的输入里没有任何可验算的内力（forces 至少要给一项）",
            module
        )));
    }
    for record in records.iter_mut() {
        record.set_evidence("module", JsonValue::str(module.clone()));
        record.set_evidence("case_id", JsonValue::str(case_id.clone()));
    }
    Ok(records)
}
