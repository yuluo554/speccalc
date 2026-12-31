//! Organ: member-strengthening (既有混凝土构件加固) — 1:1 port of
//! src/speccalc/engines/member_strengthening.py on top of organ-core.
//!
//! Everything here is deliberately literal: same validation order, same
//! messages (%r / %s exactly like the legacy code), same arithmetic order (so
//! every ratio is bit-identical), same evidence key order. The frozen data
//! pack data/member-strengthening.json is read through the same lookups the
//! legacy Rules view performs.

use crate::util;
use organ_core::basis::{Basis, ClauseRef};
use organ_core::exit::OrganError;
use organ_core::json::{parse, py_float_repr, py_repr_str, py_str, JsonValue};
use organ_core::ledger::{Record, SPECCALC};
use organ_core::num::{py_format_fixed, py_round};
use std::sync::OnceLock;

pub const SLUG: &str = "member-strengthening";
pub const VERSION: &str = "0.1.0";
pub const SUMMARY: &str =
    "既有混凝土构件加固：CFRP/粘钢/增大截面/植筋验算 + 方案规则核查 + GB55021 检查单";
pub const INPUT_FIELDS: &[&str] = &["mode", "case_id"];

const DATA_JSON: &str = include_str!("../../data/member-strengthening.json");

const MODE_CALC: &str = "calc";
const MODE_SCHEME: &str = "scheme";
const MODE_CHECKLIST: &str = "checklist";
const MODES: [&str; 3] = [MODE_CALC, MODE_SCHEME, MODE_CHECKLIST];

const PLAN_PASS: &str = "pass";
const PLAN_SUSPICIOUS: &str = "suspicious";
const PLAN_CONFIRM: &str = "needs_confirm";
const PLAN_FAIL: &str = "fail";

const CHECKLIST_OPTIONS: [&str; 4] = ["符合", "不符合", "不适用", "待确认"];

const VERDICT_RULE: &str = "作用/抗力 <= 1 + tol 记 ok；否则 rejected";

fn plan_label(verdict: &str) -> &'static str {
    match verdict {
        PLAN_FAIL => "不符合",
        PLAN_SUSPICIOUS => "疑似",
        PLAN_CONFIRM => "待人工确认",
        PLAN_PASS => "通过",
        _ => panic!("unknown plan verdict: {verdict}"),
    }
}

// ---------------------------------------------------------------------------
// Frozen data pack (Rules view)
// ---------------------------------------------------------------------------
fn data() -> &'static JsonValue {
    static DATA: OnceLock<JsonValue> = OnceLock::new();
    DATA.get_or_init(|| parse(DATA_JSON).expect("member-strengthening.json must parse"))
}

fn constant_f64(pack: &JsonValue, name: &str) -> f64 {
    pack.get("constants")
        .and_then(|c| c.get(name))
        .and_then(|v| v.as_f64())
        .unwrap_or_else(|| panic!("member-strengthening.json constants.{name}"))
}

fn table<'a>(pack: &'a JsonValue, name: &str) -> &'a JsonValue {
    pack.get("tables")
        .and_then(|t| t.get(name))
        .unwrap_or_else(|| panic!("member-strengthening.json tables.{name}"))
}

/// Rules.clause(key)
fn clause_entry<'a>(pack: &'a JsonValue, key: &str) -> Result<&'a JsonValue, OrganError> {
    match pack.get("clauses").and_then(|c| c.get(key)) {
        Some(entry) if !entry.is_null() => Ok(entry),
        _ => Err(contract(format!("规则包缺条款键：{}", key))),
    }
}

/// Rules.ref(basis, key)
fn pack_ref(pack: &JsonValue, basis: &Basis, key: &str) -> Result<ClauseRef, OrganError> {
    let entry = clause_entry(pack, key)?;
    let status = entry.get("status");
    let verified = matches!(status, Some(JsonValue::Str(s)) if s == "已核对");
    if !verified {
        let shown = status.map(py_str).unwrap_or_else(|| "None".to_string());
        return Err(contract(format!(
            "条款 {} status={}，不得进入计算路径",
            key, shown
        )));
    }
    let code = entry
        .get("code")
        .map(py_str)
        .unwrap_or_else(|| "None".to_string());
    let clause = entry
        .get("clause")
        .map(py_str)
        .unwrap_or_else(|| "None".to_string());
    basis.clause_ref(&code, &clause)
}

/// Rules.module(module_id)
fn pack_module<'a>(pack: &'a JsonValue, module_id: &str) -> Result<&'a JsonValue, OrganError> {
    match pack.get("modules").and_then(|m| m.get(module_id)) {
        Some(entry) if !entry.is_null() => Ok(entry),
        _ => {
            let mut names: Vec<String> = pack
                .get("modules")
                .and_then(|m| m.as_object())
                .map(|pairs| pairs.iter().map(|(k, _)| k.clone()).collect())
                .unwrap_or_default();
            names.sort();
            Err(ve(format!(
                "未知验算模块：{}（可用 {}）",
                py_repr_str(module_id),
                names.join(", ")
            )))
        }
    }
}

/// Rules.rule(rule_id)
#[allow(dead_code)]
fn pack_rule<'a>(pack: &'a JsonValue, rule_id: &str) -> Result<&'a JsonValue, OrganError> {
    if let Some(rules) = pack.get("rules").and_then(|r| r.as_array()) {
        for entry in rules {
            if entry.get("id").and_then(|v| v.as_str()) == Some(rule_id) {
                return Ok(entry);
            }
        }
    }
    Err(contract(format!("规则包缺 rule_id：{}", rule_id)))
}

/// Rules.checklist_item(item_id)
#[allow(dead_code)]
fn pack_checklist_item<'a>(
    pack: &'a JsonValue,
    item_id: &str,
) -> Result<&'a JsonValue, OrganError> {
    if let Some(items) = pack.get("checklist").and_then(|c| c.as_array()) {
        for entry in items {
            if entry.get("item_id").and_then(|v| v.as_str()) == Some(item_id) {
                return Ok(entry);
            }
        }
    }
    Err(ve(format!("检查单无此条目：{}", item_id)))
}

// ---------------------------------------------------------------------------
// Small shared helpers
// ---------------------------------------------------------------------------
fn ve(message: impl Into<String>) -> OrganError {
    util::ve(message)
}

fn contract(message: impl Into<String>) -> OrganError {
    util::contract(message)
}

static NULL_VALUE: JsonValue = JsonValue::Null;

/// Python params[key] (after validate_params has proven the key exists).
fn pval<'a>(params: &'a JsonValue, key: &str) -> &'a JsonValue {
    params.get(key).unwrap_or(&NULL_VALUE)
}

fn fnum(value: &JsonValue) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

/// Python params.get(key) with None == absent.
fn praw<'a>(params: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    params.get(key).filter(|v| !v.is_null())
}

/// Python params.get(key, default) converted to float.
fn pnum(params: &JsonValue, key: &str, default: f64) -> f64 {
    praw(params, key).map(fnum).unwrap_or(default)
}

/// Python int(value).
fn py_int(value: &JsonValue) -> Result<i64, OrganError> {
    match value {
        JsonValue::Bool(b) => Ok(if *b { 1 } else { 0 }),
        JsonValue::Int(i) => Ok(*i),
        JsonValue::BigInt(s) => s.parse::<i64>().map_err(|_| {
            ve(format!(
                "invalid literal for int() with base 10: {}",
                py_repr_str(s)
            ))
        }),
        JsonValue::Float(f) => {
            if !f.is_finite() {
                let shown = if f.is_nan() {
                    "NaN"
                } else if *f > 0.0 {
                    "infinity"
                } else {
                    "-infinity"
                };
                return Err(ve(format!("cannot convert float {} to integer", shown)));
            }
            Ok(*f as i64)
        }
        JsonValue::Str(s) => {
            let t = util::py_strip(s);
            t.parse::<i64>().map_err(|_| {
                ve(format!(
                    "invalid literal for int() with base 10: {}",
                    py_repr_str(s)
                ))
            })
        }
        other => Err(ve(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            other.type_name()
        ))),
    }
}

fn str_array(items: &[String]) -> JsonValue {
    JsonValue::Array(items.iter().map(|s| JsonValue::str(s.clone())).collect())
}

// ---------------------------------------------------------------------------
// _require / _text / _number / _positive / _check_range / validate_params / _fmt
// ---------------------------------------------------------------------------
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

fn number(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    util::number(value, where_)
}

#[allow(dead_code)]
fn positive(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    let n = number(value, where_)?;
    if n <= 0.0 {
        return Err(ve(format!("{} 必须为正：{}", where_, py_float_repr(n))));
    }
    Ok(n)
}

fn check_range(sym: &str, value: &JsonValue, rng: &JsonValue, problems: &mut Vec<String>) {
    if value.is_null() {
        return;
    }
    let num = match value {
        JsonValue::Int(i) => *i as f64,
        JsonValue::Float(f) => *f,
        other => {
            problems.push(format!("{}: 期望数值，得到 {}", sym, other.type_name()));
            return;
        }
    };
    if !num.is_finite() {
        problems.push(format!("{} 必须是有限数值：{}", sym, py_float_repr(num)));
        return;
    }
    let exclusive = rng.get("exclusive").map(|v| v.truthy()).unwrap_or(false);
    let lo = rng.get("min").filter(|v| !v.is_null());
    let hi = rng.get("max").filter(|v| !v.is_null());
    if let Some(lo) = lo {
        let bound = fnum(lo);
        if num < bound || (exclusive && num == bound) {
            problems.push(format!(
                "{}={} 超出合法范围（下限 {}{}）",
                sym,
                py_str(value),
                py_str(lo),
                if exclusive { "（不含）" } else { "" }
            ));
        }
    }
    if let Some(hi) = hi {
        let bound = fnum(hi);
        if num > bound || (exclusive && num == bound) {
            problems.push(format!(
                "{}={} 超出合法范围（上限 {}{}）",
                sym,
                py_str(value),
                py_str(hi),
                if exclusive { "（不含）" } else { "" }
            ));
        }
    }
}

/// validate_params(params, schema): 缺字段/越界/类型逐项列出后一次抛出。
fn validate_params(params: &JsonValue, schema: &JsonValue) -> Result<(), OrganError> {
    if params.as_object().is_none() {
        return Err(ve("params 必须是对象"));
    }
    let empty_pairs: &[(String, JsonValue)] = &[];
    let schema_pairs = schema.as_object().unwrap_or(empty_pairs);
    let mut missing: Vec<String> = Vec::new();
    for (sym, spec) in schema_pairs {
        let required = spec.get("required").map(|v| v.truthy()).unwrap_or(true);
        if required && !params.contains_key(sym) {
            missing.push(sym.clone());
        }
    }
    let mut problems: Vec<String> = Vec::new();
    if !missing.is_empty() {
        problems.push(format!("缺少参数: {}", missing.join(", ")));
    }
    let empty_obj = JsonValue::Object(Vec::new());
    for (sym, spec) in schema_pairs {
        if let Some(value) = params.get(sym) {
            let rng = spec
                .get("range")
                .filter(|r| r.truthy())
                .unwrap_or(&empty_obj);
            check_range(sym, value, rng, &mut problems);
        }
    }
    if !problems.is_empty() {
        return Err(ve(format!("参数卡校验失败: {}", problems.join("；"))));
    }
    Ok(())
}

/// _fmt: ("%.6f" % float(value)).rstrip("0").rstrip(".")
fn fmt(value: f64) -> String {
    util::fmt_strip(value, 6)
}

// ---------------------------------------------------------------------------
// 通用账本行
// ---------------------------------------------------------------------------
fn set_field(fields: &mut Vec<(String, JsonValue)>, key: &str, value: JsonValue) {
    if let Some(slot) = fields.iter_mut().find(|(k, _)| k == key) {
        slot.1 = value;
    } else {
        fields.push((key.to_string(), value));
    }
}

/// Python CalculationRecord(...) construction + validation.
fn make_record(
    item_id: &str,
    verdict: &str,
    message: String,
    basis_ref: &ClauseRef,
    evidence: Vec<(String, JsonValue)>,
) -> Result<Record, OrganError> {
    if item_id.trim().is_empty() {
        return Err(contract("计算项 id 为空"));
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

/// _record(item_id, ok, ratio, message, clause_key, basis, pack, extra=None, formula="")
#[allow(clippy::too_many_arguments)]
fn record(
    item_id: &str,
    ok: bool,
    ratio: Option<f64>,
    message: String,
    clause_key: &str,
    basis: &Basis,
    pack: &JsonValue,
    extra: Vec<(String, JsonValue)>,
    formula: &str,
) -> Result<Record, OrganError> {
    let mut evidence: Vec<(String, JsonValue)> = vec![
        ("formula".to_string(), JsonValue::str(formula)),
        (
            "ratio".to_string(),
            ratio.map(JsonValue::Float).unwrap_or(JsonValue::Null),
        ),
        (
            "ratio_tol".to_string(),
            JsonValue::Float(constant_f64(pack, "ratio_tol")),
        ),
        ("verdict_rule".to_string(), JsonValue::str(VERDICT_RULE)),
    ];
    if !extra.is_empty() {
        for (k, v) in extra {
            set_field(&mut evidence, &k, v);
        }
    }
    let verdict = if ok { "ok" } else { "rejected" };
    let basis_ref = pack_ref(pack, basis, clause_key)?;
    make_record(item_id, verdict, message, &basis_ref, evidence)
}

/// _info_record(item_id, clause_key, message, basis, pack, extra, formula="")
#[allow(clippy::too_many_arguments)]
fn info_record(
    item_id: &str,
    clause_key: &str,
    message: String,
    basis: &Basis,
    pack: &JsonValue,
    extra: Vec<(String, JsonValue)>,
    formula: &str,
) -> Result<Record, OrganError> {
    let mut evidence = extra;
    set_field(&mut evidence, "formula", JsonValue::str(formula));
    set_field(&mut evidence, "plan_verdict", JsonValue::str(PLAN_PASS));
    let basis_ref = pack_ref(pack, basis, clause_key)?;
    make_record(item_id, "ok", message, &basis_ref, evidence)
}

// ---------------------------------------------------------------------------
// 规范查表（表值来自规则包，不写死在代码里）
// ---------------------------------------------------------------------------
fn lookup_alpha_f(
    rho_te: f64,
    rebar_rows: i64,
    pack: &JsonValue,
) -> Result<(f64, bool), OrganError> {
    let tbl = table(pack, "alpha_f");
    let row_json = if rebar_rows > 1 {
        tbl.get("double_row")
    } else {
        tbl.get("single_row")
    }
    .expect("alpha_f row");
    let row: Vec<f64> = row_json
        .as_array()
        .expect("alpha_f row array")
        .iter()
        .map(fnum)
        .collect();
    let bands: Vec<f64> = tbl
        .get("rho_te_bands")
        .expect("rho_te_bands")
        .as_array()
        .expect("rho_te_bands array")
        .iter()
        .map(fnum)
        .collect();
    if rho_te <= bands[0] {
        return Ok((row[0], false));
    }
    let last = bands.len() - 1;
    if rho_te >= bands[last] {
        return Ok((row[row.len() - 1], false));
    }
    for i in 0..(bands.len() - 1) {
        let (lo, hi) = (bands[i], bands[i + 1]);
        if lo <= rho_te && rho_te <= hi {
            let t = (rho_te - lo) / (hi - lo);
            return Ok((row[i] + t * (row[i + 1] - row[i]), true));
        }
    }
    unreachable!("alpha_f bands cover every rho_te in range")
}

fn alpha_spt_from_table(
    cover_mm: f64,
    stirrup_dia: f64,
    d: f64,
    pack: &JsonValue,
) -> Result<(f64, Vec<String>), OrganError> {
    let rows = table(pack, "alpha_spt")
        .get("rows")
        .expect("alpha_spt rows");
    let mut warnings: Vec<String> = Vec::new();
    let row_key: &str;
    let frac: f64;
    if d <= 20.0 {
        row_key = "le20";
        frac = 0.0;
    } else if d <= 25.0 {
        row_key = "le20";
        frac = (d - 20.0) / 5.0;
    } else if d <= 32.0 {
        row_key = "d25";
        frac = (d - 25.0) / 7.0;
    } else {
        return Err(ve("表15.2.3 仅覆盖 d≤32（更大直径请直接给定 alpha_spt）"));
    }
    let mut col: usize;
    if cover_mm <= 25.0 {
        col = if stirrup_dia >= 8.0 { 1 } else { 0 };
    } else if cover_mm < 30.0 {
        warnings.push(format!(
            "保护层 {}mm 介于 25/30 之间，保守取 c=25 列",
            py_format_fixed(cover_mm, 1)
        ));
        col = if stirrup_dia >= 8.0 { 1 } else { 0 };
    } else if cover_mm <= 30.0 {
        col = if stirrup_dia >= 8.0 { 3 } else { 2 };
    } else if cover_mm < 35.0 {
        warnings.push(format!(
            "保护层 {}mm 介于 30/35 之间，保守取 c=30 列",
            py_format_fixed(cover_mm, 1)
        ));
        col = if stirrup_dia >= 8.0 { 3 } else { 2 };
    } else if cover_mm <= 35.0 {
        col = 4;
        if stirrup_dia < 6.0 {
            warnings.push(format!(
                "c=35 列要求箍筋≥6mm，实际 {}mm 超出表列，保守取 c=30/φ6 列",
                py_format_fixed(stirrup_dia, 1)
            ));
            col = 2;
        }
    } else {
        col = 5;
        if stirrup_dia < 6.0 {
            warnings.push(format!(
                "c≥40 列要求箍筋≥6mm，实际 {}mm 超出表列，保守取 c=35 列",
                py_format_fixed(stirrup_dia, 1)
            ));
            col = 4;
        }
    }
    let cell = |key: &str| -> f64 {
        rows.get(key)
            .and_then(|r| r.get_idx(col))
            .map(fnum)
            .expect("alpha_spt cell")
    };
    let lo = cell(row_key);
    if frac <= 0.0 {
        return Ok((lo, warnings));
    }
    let hi = cell(if row_key == "le20" { "d25" } else { "d32" });
    Ok((lo + frac * (hi - lo), warnings))
}

fn fbd_from_table(
    adhesive_grade: &str,
    s1: &JsonValue,
    s2: &JsonValue,
    d: &JsonValue,
    fc_grade: &str,
    pack: &JsonValue,
) -> Result<(f64, Vec<String>), OrganError> {
    let grade = util::py_strip(adhesive_grade).to_uppercase();
    let key = util::py_strip(fc_grade).to_uppercase();
    let warnings: Vec<String> = Vec::new();
    let rows = table(pack, "fbd").as_array().expect("fbd rows");
    let s1v = fnum(s1);
    let s2v = fnum(s2);
    let dv = fnum(d);
    for row in rows.iter().rev() {
        if grade == "B" && !json_str_list_contains(row.get("grades"), "B") {
            continue;
        }
        let min_s1 = row.get("min_s1_over_d").map(fnum).unwrap_or(0.0);
        let min_s2 = row.get("min_s2_over_d").map(fnum).unwrap_or(0.0);
        if s1v >= min_s1 * dv - 1e-9 && s2v >= min_s2 * dv - 1e-9 {
            match row.get("values").and_then(|v| v.get(&key)) {
                Some(v) => return Ok((fnum(v), warnings)),
                None => return Err(ve(format!("表15.2.4 无该基材强度等级列：{}", fc_grade))),
            }
        }
    }
    Err(ve(format!(
        "表15.2.4 无满足的构造条件行（grade={}, s1={}, s2={}, d={}）",
        grade,
        py_str(s1),
        py_str(s2),
        py_str(d)
    )))
}

fn json_str_list_contains(list: Option<&JsonValue>, needle: &str) -> bool {
    match list {
        Some(JsonValue::Array(items)) => items
            .iter()
            .any(|v| matches!(v, JsonValue::Str(s) if s == needle)),
        _ => false,
    }
}

fn alpha_spt_min(d: f64, pack: &JsonValue) -> Option<f64> {
    if d <= 0.0 {
        return None;
    }
    let rows = table(pack, "alpha_spt").get("rows")?;
    let (lo_row, hi_row, frac): (&JsonValue, &JsonValue, f64) = if d <= 20.0 {
        (rows.get("le20")?, rows.get("le20")?, 0.0)
    } else if d <= 25.0 {
        (rows.get("le20")?, rows.get("d25")?, (d - 20.0) / 5.0)
    } else if d <= 32.0 {
        (rows.get("d25")?, rows.get("d32")?, (d - 25.0) / 7.0)
    } else {
        return None;
    };
    let lo_items = lo_row.as_array()?;
    let hi_items = hi_row.as_array()?;
    let mut best: Option<f64> = None;
    for (lo, hi) in lo_items.iter().zip(hi_items.iter()) {
        let v = fnum(lo) + frac * (fnum(hi) - fnum(lo));
        best = Some(match best {
            Some(cur) if cur <= v => cur,
            _ => v,
        });
    }
    best
}

fn fbd_max(grade: &str, fc_grade: &str, pack: &JsonValue) -> Option<f64> {
    if grade.is_empty() || fc_grade.is_empty() {
        return None;
    }
    let key = util::py_strip(fc_grade).to_uppercase();
    let rows = table(pack, "fbd").as_array()?;
    let mut values: Vec<f64> = Vec::new();
    for row in rows {
        if grade == "B" && !json_str_list_contains(row.get("grades"), "B") {
            continue;
        }
        if let Some(v) = row.get("values").and_then(|vals| vals.get(&key)) {
            values.push(fnum(v));
        }
    }
    let mut best: Option<f64> = None;
    for v in values {
        best = Some(match best {
            Some(cur) if cur >= v => cur,
            _ => v,
        });
    }
    best
}

/// 解式(10.2.3-2/3) 或式(9.2.3-2/3) 的受压区高度 x 与强度利用系数 ψ。
#[allow(clippy::too_many_arguments)]
fn solve_flexure_x(
    a_fc_b: f64,
    t_net: f64,
    k_coupling: f64,
    eps_lag: f64,
    h: f64,
    f_full: f64,
    eps_cu: f64,
) -> (f64, f64) {
    let b_coef = t_net - k_coupling * (eps_cu + eps_lag);
    let c_coef = 0.8 * k_coupling * eps_cu * h;
    let disc = b_coef * b_coef + 4.0 * a_fc_b * c_coef;
    let x_uncapped = (b_coef + disc.sqrt()) / (2.0 * a_fc_b);
    let eps_design = f_full / k_coupling;
    let psi_raw = (0.8 * eps_cu * h / x_uncapped - eps_cu - eps_lag) / eps_design;
    if psi_raw < 0.0 {
        return (t_net / a_fc_b, 0.0);
    }
    if psi_raw <= 1.0 {
        return (x_uncapped, psi_raw);
    }
    ((t_net + f_full) / a_fc_b, 1.0)
}

fn solve_x_from_moment(a_fc_b: f64, m_res: f64, h: f64) -> Option<f64> {
    let disc = h * h - 2.0 * m_res / a_fc_b;
    if disc < 0.0 {
        return None;
    }
    Some(h - disc.sqrt())
}

// ---------------------------------------------------------------------------
// 四个验算模块
// ---------------------------------------------------------------------------
#[allow(clippy::unnecessary_unwrap, clippy::manual_clamp)]
fn calc_cfrp(
    params: &JsonValue,
    basis: &Basis,
    pack: &JsonValue,
) -> Result<Vec<Record>, OrganError> {
    let schema = pack_module(pack, "cfrp_beam_flexure")?;
    validate_params(params, schema.get("params").unwrap_or(&NULL_VALUE))?;
    let b = fnum(pval(params, "b"));
    let h = fnum(pval(params, "h"));
    let fc = fnum(pval(params, "fc"));
    let as_area = fnum(pval(params, "As"));
    let fy = fnum(pval(params, "fy"));
    let afe = fnum(pval(params, "Afe"));
    let m0 = fnum(pval(params, "M0"));
    let m = fnum(pval(params, "M"));
    let ff = fnum(pval(params, "ff"));
    let ef = fnum(pval(params, "ef"));
    let a_s = fnum(pval(params, "as"));
    let asc = pnum(params, "Asc", 0.0);
    let ap = pnum(params, "ap", 0.0);
    let fyp = praw(params, "fyp").map(fnum).unwrap_or(fy);
    let xi_b_raw: Option<JsonValue> = praw(params, "xi_b").cloned();
    let xi_b = xi_b_raw.as_ref().map(fnum);
    let alpha1 = pnum(params, "alpha1", 1.0);
    let es = pnum(params, "Es", constant_f64(pack, "es_default"));
    let rebar_rows = py_int(
        &praw(params, "rebar_rows")
            .cloned()
            .unwrap_or(JsonValue::Int(1)),
    )?;
    let rho_te: Option<f64> = praw(params, "rho_te").map(fnum);
    let sigma_s0: Option<f64> = praw(params, "sigma_s0").map(fnum);
    let eps_cu = constant_f64(pack, "eps_cu");
    let mut warnings: Vec<String> = Vec::new();
    let h0 = h - a_s;
    if h0 <= 0.0 {
        let shown = match (pval(params, "h"), pval(params, "as")) {
            (JsonValue::Int(a), JsonValue::Int(bb)) => (a - bb).to_string(),
            _ => py_float_repr(h0),
        };
        return Err(ve(format!("几何参数无效：h−as={} ≤ 0", shown)));
    }
    if asc > 0.0 && ap <= 0.0 {
        return Err(ve("提供 Asc 时必须同时提供 ap（a′）"));
    }
    if fc > constant_f64(pack, "fc_c50_limit") && params.get("alpha1").is_none() {
        warnings.push("fc 超过 C50，alpha1 应内插，当前默认 1.0 偏于不安全".to_string());
    }
    if params.get("Es").is_none() {
        warnings.push("Es 未提供，默认取 2.0e5 MPa，请按实际钢筋牌号复核".to_string());
    }

    let mut alpha_f = 0.0f64;
    let mut interpolated = false;
    let mut eps_f0 = 0.0f64;
    if m0 > 0.0 {
        let rho = match rho_te {
            Some(v) => v,
            None => {
                let v = as_area / (0.5 * b * h);
                warnings.push("rho_te 未提供，按 Ate=0.5bh 计算".to_string());
                v
            }
        };
        let (a_f, interp) = lookup_alpha_f(rho, rebar_rows, pack)?;
        alpha_f = a_f;
        interpolated = interp;
        if interpolated {
            warnings.push("rho_te 落在表10.2.8 分档之间，alpha_f 线性内插".to_string());
        }
        if sigma_s0.map(|s| s <= 150.0).unwrap_or(false) && rho <= 0.05 {
            alpha_f *= constant_f64(pack, "alpha_f_adjust");
            warnings.push("sigma_s0≤150MPa 且 rho_te≤0.05，alpha_f×0.9".to_string());
        }
        eps_f0 = alpha_f * (m0 * 1.0e6) / (es * as_area * h0);
    }

    let a_fc_b = alpha1 * fc * b;
    let t_net = fy * as_area - fyp * asc;
    let m_res = m * 1.0e6 + fy * as_area * (h - h0) - fyp * asc * (h - ap);
    let x_m = solve_x_from_moment(a_fc_b, m_res, h);
    let xi_bf = xi_b.map(|v| 0.85 * v);
    let mut infeasible = false;
    if let Some(xbf) = xi_bf {
        if x_m.map(|xm| xm > xbf * h0).unwrap_or(true) {
            infeasible = true;
            warnings.push(format!(
                "需求受压区高度超出 xi_b,f·h0={}mm（式10.2.2），方法不可行",
                py_format_fixed(xbf * h0, 2)
            ));
        }
    }

    let k_coupling = ff * afe / ef;
    let f_full = ff * afe;
    let (mut x, psi_f) = solve_flexure_x(a_fc_b, t_net, k_coupling, eps_f0, h, f_full, eps_cu);
    if x > h {
        infeasible = true;
        warnings.push(format!(
            "受压区高度 x={}mm 超过截面高度 h",
            py_format_fixed(x, 2)
        ));
    }
    if asc > 0.0 && x < 2.0 * ap {
        warnings.push("x<2a′（式10.2.3-4），按条文近似取 x=2a′ 重算承载力".to_string());
        x = 2.0 * ap;
    }

    let mu = a_fc_b * x * (h - x / 2.0) + fyp * asc * (h - ap) - fy * as_area * (h - h0);
    let mu_knm = mu / 1.0e6;
    let mut afe_req: Option<f64> = None;
    if let Some(xm) = x_m {
        if !infeasible {
            let psi_m_raw = (0.8 * eps_cu * h / xm - eps_cu - eps_f0) / ef;
            let psi_m = psi_m_raw.max(0.0).min(1.0);
            if psi_m > 0.0 {
                afe_req = Some(((a_fc_b * xm - t_net) / (psi_m * ff)).max(0.0));
            }
        }
    }

    let mut increase: Option<f64> = None;
    let x0 = t_net / a_fc_b;
    let mut increase_ok = true;
    let mut skipped = false;
    if let Some(xb) = xi_b {
        if x0 > xb * h0 {
            warnings.push("原截面 x0>xi_b·h0，跳过 40% 提高幅度检查".to_string());
            skipped = true;
        }
    }
    if !skipped {
        if asc > 0.0 && x0 < 2.0 * ap {
            warnings.push("原截面 x0<2a′，跳过 40% 提高幅度检查".to_string());
        } else {
            let mu0 = a_fc_b * x0 * (h0 - x0 / 2.0) + fyp * asc * (h0 - ap);
            let inc = mu_knm / (mu0 / 1.0e6) - 1.0;
            increase = Some(inc);
            increase_ok = inc <= constant_f64(pack, "capacity_increase_max");
        }
    }

    let nf_raw: Option<JsonValue> = praw(params, "nf").cloned();
    let tf_raw: Option<JsonValue> = praw(params, "tf").cloned();
    let mut km: Option<f64> = None;
    if let (Some(nf_v), Some(tf_v)) = (nf_raw.as_ref(), tf_raw.as_ref()) {
        let ecf = fnum(pval(params, "Ecf"));
        km = Some((1.16 - fnum(nf_v) * ecf * fnum(tf_v) / 308000.0).min(0.90));
    }

    let ratio = if mu_knm > 0.0 { Some(m / mu_knm) } else { None };
    let ok = !infeasible && m <= mu_knm + 1e-9;
    let mut message = format!(
        "M={} kN·m / Mu={} kN·m = {}（x={} mm，ψf={}）",
        fmt(m),
        fmt(mu_knm),
        ratio.map(fmt).unwrap_or_else(|| "无解".to_string()),
        fmt(x),
        fmt(psi_f)
    );
    if infeasible {
        message.push_str("；需求受压区高度越限，粘贴纤维复合材加固不可行");
    }
    let m_raw = pval(params, "M").clone();
    let afe_raw = pval(params, "Afe").clone();
    let mut records = vec![record(
        "cfrp.flexure",
        ok,
        ratio,
        message,
        "cfrp.10.2.3",
        basis,
        pack,
        vec![
            ("module".to_string(), JsonValue::str("cfrp_beam_flexure")),
            ("M_kNm".to_string(), m_raw),
            ("Mu_kNm".to_string(), JsonValue::Float(mu_knm)),
            ("x_mm".to_string(), JsonValue::Float(x)),
            (
                "x_M_mm".to_string(),
                x_m.map(JsonValue::Float).unwrap_or(JsonValue::Null),
            ),
            ("psi_f".to_string(), JsonValue::Float(psi_f)),
            (
                "Afe_req_mm2".to_string(),
                afe_req.map(JsonValue::Float).unwrap_or(JsonValue::Null),
            ),
            ("infeasible".to_string(), JsonValue::Bool(infeasible)),
            ("warnings".to_string(), str_array(&warnings)),
        ],
        "Mu = α1·fc0·b·x·(h−x/2) + f'y0·As0·(h−a′) − fy0·As0·(h−h0)",
    )?];

    if xi_b_raw.is_none() {
        records.push(info_record(
            "cfrp.xi-limit",
            "cfrp.10.2.2",
            "未提供 xi_b，跳过 ξb,f=0.85ξb 上限检查".to_string(),
            basis,
            pack,
            vec![
                ("checked".to_string(), JsonValue::Bool(false)),
                ("xi_b".to_string(), JsonValue::Null),
                ("xi_bf".to_string(), JsonValue::Null),
            ],
            "",
        )?);
    } else {
        let xbf = xi_bf.expect("xi_bf follows xi_b");
        let xi_ratio = x / (xbf * h0);
        let xi_ok = x <= xbf * h0 + 1e-9 && x_m.map(|xm| xm <= xbf * h0 + 1e-9).unwrap_or(true);
        records.push(record(
            "cfrp.xi-limit",
            xi_ok,
            Some(xi_ratio),
            format!(
                "x={} mm / ξb,f·h0={} mm = {}",
                fmt(x),
                fmt(xbf * h0),
                fmt(xi_ratio)
            ),
            "cfrp.10.2.2",
            basis,
            pack,
            vec![
                ("x_mm".to_string(), JsonValue::Float(x)),
                (
                    "x_M_mm".to_string(),
                    x_m.map(JsonValue::Float).unwrap_or(JsonValue::Null),
                ),
                ("xi_b".to_string(), xi_b_raw.clone().unwrap()),
                ("xi_bf".to_string(), JsonValue::Float(xbf)),
                ("limit_mm".to_string(), JsonValue::Float(xbf * h0)),
            ],
            "",
        )?);
    }

    if increase.is_none() {
        records.push(info_record(
            "cfrp.capacity-increase",
            "cfrp.10.2.10",
            "原截面条件不满足近似前提，跳过 40% 提高幅度检查".to_string(),
            basis,
            pack,
            vec![
                ("checked".to_string(), JsonValue::Bool(false)),
                ("increase".to_string(), JsonValue::Null),
            ],
            "",
        )?);
    } else {
        let inc = increase.unwrap();
        let limit = constant_f64(pack, "capacity_increase_max");
        let inc_ratio = inc / limit;
        records.push(record(
            "cfrp.capacity-increase",
            increase_ok,
            Some(inc_ratio),
            format!(
                "提高幅度 {}% / 限值 40% = {}",
                fmt(inc * 100.0),
                fmt(inc_ratio)
            ),
            "cfrp.10.2.10",
            basis,
            pack,
            vec![
                ("increase".to_string(), JsonValue::Float(inc)),
                ("limit".to_string(), JsonValue::Float(limit)),
            ],
            "",
        )?);
    }

    records.push(info_record(
        "cfrp.secondary-strain",
        "cfrp.10.2.8",
        format!(
            "二次受力 αf={}，εf0={}（M0={} kN·m）",
            fmt(alpha_f),
            fmt(eps_f0),
            fmt(m0)
        ),
        basis,
        pack,
        vec![
            ("activated".to_string(), JsonValue::Bool(m0 > 0.0)),
            ("alpha_f".to_string(), JsonValue::Float(alpha_f)),
            ("epsilon_f0".to_string(), JsonValue::Float(eps_f0)),
            ("interpolated".to_string(), JsonValue::Bool(interpolated)),
        ],
        "εf0 = αf·M0k/(Es·As·h0)",
    )?);

    if let Some(km_v) = km {
        records.push(info_record(
            "cfrp.km",
            "cfrp.10.2.4",
            format!("多层折减 km={}（Af=Afe/km）", fmt(km_v)),
            basis,
            pack,
            vec![
                ("nf".to_string(), nf_raw.clone().unwrap()),
                ("tf".to_string(), tf_raw.clone().unwrap()),
                ("km".to_string(), JsonValue::Float(km_v)),
                ("Afe_mm2".to_string(), afe_raw),
                ("Af_mm2".to_string(), JsonValue::Float(afe / km_v)),
            ],
            "km = 1.16 − nf·Ef·tf/308000（≤0.90）",
        )?);
    }
    Ok(records)
}

#[allow(clippy::unnecessary_unwrap, clippy::manual_clamp)]
fn calc_steel_plate(
    params: &JsonValue,
    basis: &Basis,
    pack: &JsonValue,
) -> Result<Vec<Record>, OrganError> {
    let schema = pack_module(pack, "steel_plate_flexure")?;
    validate_params(params, schema.get("params").unwrap_or(&NULL_VALUE))?;
    let b = fnum(pval(params, "b"));
    let h = fnum(pval(params, "h"));
    let fc = fnum(pval(params, "fc"));
    let as_area = fnum(pval(params, "As"));
    let fy = fnum(pval(params, "fy"));
    let ap_area = fnum(pval(params, "Ap"));
    let fp = fnum(pval(params, "fp"));
    let m0 = fnum(pval(params, "M0"));
    let m = fnum(pval(params, "M"));
    let a_s = fnum(pval(params, "as"));
    let asc = pnum(params, "Asc", 0.0);
    let apc = pnum(params, "Apc", 0.0);
    let ap = pnum(params, "ap", 0.0);
    let fyp = praw(params, "fyp").map(fnum).unwrap_or(fy);
    let fpp = praw(params, "fpp").map(fnum).unwrap_or(fp);
    let xi_b_raw: Option<JsonValue> = praw(params, "xi_b").cloned();
    let xi_b = xi_b_raw.as_ref().map(fnum);
    let alpha1 = pnum(params, "alpha1", 1.0);
    let es = pnum(params, "Es", constant_f64(pack, "es_default"));
    let esp = pnum(params, "Esp", constant_f64(pack, "esp_default"));
    let rebar_rows = py_int(
        &praw(params, "rebar_rows")
            .cloned()
            .unwrap_or(JsonValue::Int(1)),
    )?;
    let rho_te: Option<f64> = praw(params, "rho_te").map(fnum);
    let sigma_s0: Option<f64> = praw(params, "sigma_s0").map(fnum);
    let eps_cu = constant_f64(pack, "eps_cu");
    let mut warnings: Vec<String> = Vec::new();
    let h0 = h - a_s;
    if h0 <= 0.0 {
        let shown = match (pval(params, "h"), pval(params, "as")) {
            (JsonValue::Int(a), JsonValue::Int(bb)) => (a - bb).to_string(),
            _ => py_float_repr(h0),
        };
        return Err(ve(format!("几何参数无效：h−as={} ≤ 0", shown)));
    }
    if (asc > 0.0 || apc > 0.0) && ap <= 0.0 {
        return Err(ve("提供 Asc 或 Apc 时必须同时提供 ap（a′）"));
    }
    if params.get("Es").is_none() {
        warnings.push("Es 未提供，默认取 2.0e5 MPa".to_string());
    }
    if params.get("Esp").is_none() {
        warnings.push("Esp 未提供，默认取 2.06e5 MPa".to_string());
    }

    let mut alpha_sp = 0.0f64;
    let mut interpolated = false;
    let mut eps_sp0 = 0.0f64;
    if m0 > 0.0 {
        let rho = match rho_te {
            Some(v) => v,
            None => {
                let v = as_area / (0.5 * b * h);
                warnings.push("rho_te 未提供，按 Ate=0.5bh 计算".to_string());
                v
            }
        };
        let (a_sp, interp) = lookup_alpha_f(rho, rebar_rows, pack)?;
        alpha_sp = a_sp;
        interpolated = interp;
        if interpolated {
            warnings.push("rho_te 落在表9.2.9 分档之间，alpha_sp 线性内插".to_string());
        }
        if sigma_s0.map(|s| s <= 150.0).unwrap_or(false) && rho <= 0.05 {
            alpha_sp *= constant_f64(pack, "alpha_f_adjust");
            warnings.push("sigma_s0≤150MPa 且 rho_te≤0.05，alpha_sp×0.9".to_string());
        }
        eps_sp0 = alpha_sp * (m0 * 1.0e6) / (es * as_area * h0);
    }

    let a_fc_b = alpha1 * fc * b;
    let t_net = fy * as_area - fyp * asc - fpp * apc;
    let m_res = m * 1.0e6 + fy * as_area * (h - h0) - fyp * asc * (h - ap) - fpp * apc * h;
    let x_m = solve_x_from_moment(a_fc_b, m_res, h);
    let xi_bsp = xi_b.map(|v| 0.85 * v);
    let mut infeasible = false;
    if let Some(xbsp) = xi_bsp {
        if x_m.map(|xm| xm > xbsp * h0).unwrap_or(true) {
            infeasible = true;
            warnings.push(format!(
                "需求受压区高度超出 xi_b,sp·h0={}mm（式9.2.2），方法不可行",
                py_format_fixed(xbsp * h0, 2)
            ));
        }
    }

    let (mut x, psi_sp) = solve_flexure_x(
        a_fc_b,
        t_net,
        esp * ap_area,
        eps_sp0,
        h,
        fp * ap_area,
        eps_cu,
    );
    if x > h {
        infeasible = true;
        warnings.push(format!(
            "受压区高度 x={}mm 超过截面高度 h",
            py_format_fixed(x, 2)
        ));
    }
    if (asc > 0.0 || apc > 0.0) && x < 2.0 * ap {
        warnings.push("x<2a′（式9.2.3-4），近似取 x=2a′ 重算承载力".to_string());
        x = 2.0 * ap;
    }

    let mu =
        a_fc_b * x * (h - x / 2.0) + fyp * asc * (h - ap) + fpp * apc * h - fy * as_area * (h - h0);
    let mu_knm = mu / 1.0e6;
    let mut ap_req: Option<f64> = None;
    if let Some(xm) = x_m {
        if !infeasible {
            let psi_m_raw = (0.8 * eps_cu * h / xm - eps_cu - eps_sp0) * esp / fp;
            let psi_m = psi_m_raw.max(0.0).min(1.0);
            if psi_m > 0.0 {
                ap_req = Some(((a_fc_b * xm - t_net) / (psi_m * fp)).max(0.0));
            }
        }
    }

    let mut increase: Option<f64> = None;
    let x0 = (fy * as_area - fyp * asc) / a_fc_b;
    let mut increase_ok = true;
    let mut skipped = false;
    if let Some(xb) = xi_b {
        if x0 > xb * h0 {
            warnings.push("原截面 x0>xi_b·h0，跳过 40% 提高幅度检查".to_string());
            skipped = true;
        }
    }
    if !skipped {
        if asc > 0.0 && x0 < 2.0 * ap {
            warnings.push("原截面 x0<2a′，跳过 40% 提高幅度检查".to_string());
        } else {
            let mu0 = a_fc_b * x0 * (h0 - x0 / 2.0) + fyp * asc * (h0 - ap);
            let inc = mu_knm / (mu0 / 1.0e6) - 1.0;
            increase = Some(inc);
            increase_ok = inc <= constant_f64(pack, "capacity_increase_max");
        }
    }

    let ratio = if mu_knm > 0.0 { Some(m / mu_knm) } else { None };
    let ok = !infeasible && m <= mu_knm + 1e-9;
    let mut message = format!(
        "M={} kN·m / Mu={} kN·m = {}（x={} mm，ψsp={}）",
        fmt(m),
        fmt(mu_knm),
        ratio.map(fmt).unwrap_or_else(|| "无解".to_string()),
        fmt(x),
        fmt(psi_sp)
    );
    if infeasible {
        message.push_str("；需求受压区高度越限，粘贴钢板加固不可行");
    }
    let m_raw = pval(params, "M").clone();
    let mut records = vec![record(
        "plate.flexure",
        ok,
        ratio,
        message,
        "plate.9.2.3",
        basis,
        pack,
        vec![
            ("module".to_string(), JsonValue::str("steel_plate_flexure")),
            ("M_kNm".to_string(), m_raw),
            ("Mu_kNm".to_string(), JsonValue::Float(mu_knm)),
            ("x_mm".to_string(), JsonValue::Float(x)),
            (
                "x_M_mm".to_string(),
                x_m.map(JsonValue::Float).unwrap_or(JsonValue::Null),
            ),
            ("psi_sp".to_string(), JsonValue::Float(psi_sp)),
            (
                "Asp_req_mm2".to_string(),
                ap_req.map(JsonValue::Float).unwrap_or(JsonValue::Null),
            ),
            ("infeasible".to_string(), JsonValue::Bool(infeasible)),
            ("warnings".to_string(), str_array(&warnings)),
        ],
        "",
    )?];

    if xi_b_raw.is_none() {
        records.push(info_record(
            "plate.xi-limit",
            "plate.9.2.2",
            "未提供 xi_b，跳过 ξb,sp=0.85ξb 上限检查".to_string(),
            basis,
            pack,
            vec![
                ("checked".to_string(), JsonValue::Bool(false)),
                ("xi_b".to_string(), JsonValue::Null),
                ("xi_bsp".to_string(), JsonValue::Null),
            ],
            "",
        )?);
    } else {
        let xbsp = xi_bsp.expect("xi_bsp follows xi_b");
        let xi_ratio = x / (xbsp * h0);
        let xi_ok = x <= xbsp * h0 + 1e-9 && x_m.map(|xm| xm <= xbsp * h0 + 1e-9).unwrap_or(true);
        records.push(record(
            "plate.xi-limit",
            xi_ok,
            Some(xi_ratio),
            format!(
                "x={} mm / ξb,sp·h0={} mm = {}",
                fmt(x),
                fmt(xbsp * h0),
                fmt(xi_ratio)
            ),
            "plate.9.2.2",
            basis,
            pack,
            vec![
                ("x_mm".to_string(), JsonValue::Float(x)),
                (
                    "x_M_mm".to_string(),
                    x_m.map(JsonValue::Float).unwrap_or(JsonValue::Null),
                ),
                ("xi_b".to_string(), xi_b_raw.clone().unwrap()),
                ("xi_bsp".to_string(), JsonValue::Float(xbsp)),
                ("limit_mm".to_string(), JsonValue::Float(xbsp * h0)),
            ],
            "",
        )?);
    }

    if increase.is_none() {
        records.push(info_record(
            "plate.capacity-increase",
            "plate.9.2.11",
            "原截面条件不满足近似前提，跳过 40% 提高幅度检查".to_string(),
            basis,
            pack,
            vec![
                ("checked".to_string(), JsonValue::Bool(false)),
                ("increase".to_string(), JsonValue::Null),
            ],
            "",
        )?);
    } else {
        let inc = increase.unwrap();
        let limit = constant_f64(pack, "capacity_increase_max");
        let inc_ratio = inc / limit;
        records.push(record(
            "plate.capacity-increase",
            increase_ok,
            Some(inc_ratio),
            format!(
                "提高幅度 {}% / 限值 40% = {}",
                fmt(inc * 100.0),
                fmt(inc_ratio)
            ),
            "plate.9.2.11",
            basis,
            pack,
            vec![
                ("increase".to_string(), JsonValue::Float(inc)),
                ("limit".to_string(), JsonValue::Float(limit)),
            ],
            "",
        )?);
    }

    records.push(info_record(
        "plate.secondary-strain",
        "plate.9.2.9",
        format!(
            "二次受力 αsp={}，εsp,0={}（M0={} kN·m）",
            fmt(alpha_sp),
            fmt(eps_sp0),
            fmt(m0)
        ),
        basis,
        pack,
        vec![
            ("activated".to_string(), JsonValue::Bool(m0 > 0.0)),
            ("alpha_sp".to_string(), JsonValue::Float(alpha_sp)),
            ("epsilon_sp0".to_string(), JsonValue::Float(eps_sp0)),
            ("interpolated".to_string(), JsonValue::Bool(interpolated)),
        ],
        "εsp,0 = αsp·M0k/(Es·As·h0)",
    )?);
    Ok(records)
}

fn calc_section_enlarge(
    params: &JsonValue,
    basis: &Basis,
    pack: &JsonValue,
) -> Result<Vec<Record>, OrganError> {
    let schema = pack_module(pack, "section_enlarge_flexure")?;
    validate_params(params, schema.get("params").unwrap_or(&NULL_VALUE))?;
    let b = fnum(pval(params, "b"));
    let h = fnum(pval(params, "h"));
    let fc = fnum(pval(params, "fc"));
    let as_area = fnum(pval(params, "As"));
    let fy = fnum(pval(params, "fy"));
    let as2 = fnum(pval(params, "As2"));
    let fy2 = fnum(pval(params, "fy2"));
    let a_s = fnum(pval(params, "as"));
    let m0 = fnum(pval(params, "M0"));
    let m = fnum(pval(params, "M"));
    let asc = pnum(params, "Asc", 0.0);
    let ap = pnum(params, "ap", 0.0);
    let fyp = praw(params, "fyp").map(fnum).unwrap_or(fy);
    let alpha1 = pnum(params, "alpha1", 1.0);
    let beta1 = pnum(params, "beta1", 0.8);
    let es = pnum(params, "Es", constant_f64(pack, "es_default"));
    let xi_b0: Option<f64> = praw(params, "xi_b0").map(fnum);
    let alpha_s = constant_f64(pack, "alpha_s");
    let eps_cu = constant_f64(pack, "eps_cu");
    let mut warnings: Vec<String> = Vec::new();
    let h01 = h - a_s;
    // Python int arithmetic stays int: h0 is echoed in evidence (h0_mm)
    let h0_raw = num_sub(
        &num_add(pval(params, "h"), pval(params, "hf")),
        pval(params, "as2"),
    );
    let h0 = fnum(&h0_raw);
    if h01 <= 0.0 || h0 <= h01 {
        return Err(ve(format!(
            "几何参数无效：h01=h−as={}, h0=h+hf−as2={}（加固后有效高度必须更大）",
            py_format_fixed(h01, 2),
            py_format_fixed(h0, 2)
        )));
    }
    if asc > 0.0 && ap <= 0.0 {
        return Err(ve("提供 Asc 时必须同时提供 ap（a′）"));
    }
    if params.get("Es").is_none() {
        warnings.push("Es 未提供，默认取 2.0e5 MPa".to_string());
    }

    let eps_s0 = if m0 > 0.0 {
        (m0 * 1.0e6) / (0.85 * h01 * as_area * es)
    } else {
        0.0
    };
    let eps_s1 = (1.6 * h0 / h01 - 0.6) * eps_s0;
    let xi_b = beta1 / (1.0 + alpha_s * fy2 / (eps_cu * es) + eps_s1 / eps_cu);

    let a_fc_b = alpha1 * fc * b;
    // Python min(raw, fy) returns fy itself (possibly an int) when fy < raw
    let fy_raw = pval(params, "fy").clone();
    let mut sigma_s0_raw = fy_raw.clone();
    let mut sigma_s0 = fy;
    let mut sigma_path = false;
    let x_lin = (fy * as_area + alpha_s * fy2 * as2 - fyp * asc) / a_fc_b;
    let mut x;
    if xi_b0.map(|xb0| x_lin / h01 > xb0).unwrap_or(false) {
        sigma_path = true;
        let b_coef = alpha_s * fy2 * as2 - fyp * asc - as_area * es * eps_cu;
        let c_coef = 0.8 * as_area * es * eps_cu * h01;
        x = (b_coef + (b_coef * b_coef + 4.0 * a_fc_b * c_coef).sqrt()) / (2.0 * a_fc_b);
        let raw = (0.8 * h01 / x - 1.0) * eps_cu * es;
        if fy < raw {
            sigma_s0_raw = fy_raw;
            sigma_s0 = fy;
            warnings.push("式(5.2.5) σs0 计算值超过 fy0，已按 fy0 封顶".to_string());
        } else {
            sigma_s0_raw = JsonValue::Float(raw);
            sigma_s0 = raw;
        }
    } else {
        x = x_lin;
    }
    let mut infeasible = false;
    if x > xi_b * h0 {
        infeasible = true;
        warnings.push(format!(
            "x={}mm 超过 ξb·h0={}mm（式5.2.3-3），超筋",
            py_format_fixed(x, 2),
            py_format_fixed(xi_b * h0, 2)
        ));
    }
    if asc > 0.0 && x < 2.0 * ap {
        warnings.push("x<2a′（式5.2.3-3），近似取 x=2a′ 重算承载力".to_string());
        x = 2.0 * ap;
    }

    let fy0_eff = if sigma_path { sigma_s0 } else { fy };
    let mu = alpha_s * fy2 * as2 * (h0 - x / 2.0)
        + fy0_eff * as_area * (h01 - x / 2.0)
        + fyp * asc * (x / 2.0 - ap);
    let mu_knm = mu / 1.0e6;
    let ratio = if mu_knm > 0.0 { Some(m / mu_knm) } else { None };
    let ok = !infeasible && m <= mu_knm + 1e-9;
    let m_raw = pval(params, "M").clone();
    let mut records = vec![record(
        "enlarge.flexure",
        ok,
        ratio,
        format!(
            "M={} kN·m / Mu={} kN·m = {}（x={} mm，αs={}）",
            fmt(m),
            fmt(mu_knm),
            ratio.map(fmt).unwrap_or_else(|| "无解".to_string()),
            fmt(x),
            fmt(alpha_s)
        ),
        "enlarge.5.2.3",
        basis,
        pack,
        vec![
            (
                "module".to_string(),
                JsonValue::str("section_enlarge_flexure"),
            ),
            ("M_kNm".to_string(), m_raw),
            ("Mu_kNm".to_string(), JsonValue::Float(mu_knm)),
            ("x_mm".to_string(), JsonValue::Float(x)),
            ("xi_b".to_string(), JsonValue::Float(xi_b)),
            ("infeasible".to_string(), JsonValue::Bool(infeasible)),
            ("warnings".to_string(), str_array(&warnings)),
        ],
        "",
    )?];

    let xi_ratio = x / (xi_b * h0);
    records.push(record(
        "enlarge.xi-limit",
        x <= xi_b * h0 + 1e-9 && !infeasible,
        Some(xi_ratio),
        format!(
            "x={} mm / ξb·h0={} mm = {}",
            fmt(x),
            fmt(xi_b * h0),
            fmt(xi_ratio)
        ),
        "enlarge.5.2.3",
        basis,
        pack,
        vec![
            ("x_mm".to_string(), JsonValue::Float(x)),
            ("xi_b".to_string(), JsonValue::Float(xi_b)),
            ("h0_mm".to_string(), h0_raw),
            ("limit_mm".to_string(), JsonValue::Float(xi_b * h0)),
        ],
        "",
    )?);

    if sigma_path {
        let capped = warnings.iter().any(|w| w.contains("封顶"));
        records.push(info_record(
            "enlarge.sigma-s0",
            "enlarge.5.2.5",
            format!(
                "x/h01>ξb0，按式(5.2.5) 以 σs0={} MPa 替代 fy0",
                fmt(sigma_s0)
            ),
            basis,
            pack,
            vec![
                (
                    "xi_b0".to_string(),
                    praw(params, "xi_b0").cloned().unwrap_or(JsonValue::Null),
                ),
                ("sigma_s0_MPa".to_string(), sigma_s0_raw),
                ("capped".to_string(), JsonValue::Bool(capped)),
            ],
            "σs0=(0.8·h01/x−1)·εcu·Es ≤ fy0",
        )?);
    }
    records.push(info_record(
        "enlarge.secondary-strain",
        "enlarge.5.2.4",
        format!(
            "初始应变 εs0={}、εs1={}；ξb={}（M0={} kN·m）",
            fmt(eps_s0),
            fmt(eps_s1),
            fmt(xi_b),
            fmt(m0)
        ),
        basis,
        pack,
        vec![
            ("activated".to_string(), JsonValue::Bool(m0 > 0.0)),
            ("epsilon_s0".to_string(), JsonValue::Float(eps_s0)),
            ("epsilon_s1".to_string(), JsonValue::Float(eps_s1)),
            ("xi_b".to_string(), JsonValue::Float(xi_b)),
        ],
        "εs1=(1.6·h0/h01−0.6)·εs0；ξb=β1/(1+αs·fy/(εcu·Es)+εs1/εcu)",
    )?);
    Ok(records)
}

/// Python numeric multiplication that keeps int-ness: int * int -> int.
fn num_mul_json(a: &JsonValue, b: &JsonValue) -> JsonValue {
    match (a, b) {
        (JsonValue::Int(x), JsonValue::Int(y)) => JsonValue::Int(x * y),
        _ => JsonValue::Float(fnum(a) * fnum(b)),
    }
}

/// Python numeric addition that keeps int-ness: int + int -> int.
fn num_add(a: &JsonValue, b: &JsonValue) -> JsonValue {
    match (a, b) {
        (JsonValue::Int(x), JsonValue::Int(y)) => JsonValue::Int(x + y),
        _ => JsonValue::Float(fnum(a) + fnum(b)),
    }
}

/// Python numeric subtraction that keeps int-ness: int - int -> int.
fn num_sub(a: &JsonValue, b: &JsonValue) -> JsonValue {
    match (a, b) {
        (JsonValue::Int(x), JsonValue::Int(y)) => JsonValue::Int(x - y),
        _ => JsonValue::Float(fnum(a) - fnum(b)),
    }
}

fn calc_post_rebar(
    params: &JsonValue,
    basis: &Basis,
    pack: &JsonValue,
) -> Result<Vec<Record>, OrganError> {
    let schema = pack_module(pack, "post_rebar_anchor")?;
    validate_params(params, schema.get("params").unwrap_or(&NULL_VALUE))?;
    let _fc = fnum(pval(params, "fc"));
    let fy_raw = pval(params, "fy").clone();
    let d_raw = pval(params, "d").clone();
    let ld_raw = pval(params, "ld").clone();
    let fy = fnum(&fy_raw);
    let d = fnum(&d_raw);
    let ld = fnum(&ld_raw);
    let alpha_spt_param = praw(params, "alpha_spt").cloned();
    let has_table_aspt = praw(params, "cover").is_some() || praw(params, "stirrup_dia").is_some();
    if alpha_spt_param.is_some() && has_table_aspt {
        return Err(ve("alpha_spt 与查表路径（cover/stirrup_dia）互斥"));
    }
    let mut warnings: Vec<String> = Vec::new();
    let alpha_spt_raw: JsonValue = match alpha_spt_param {
        Some(v) => v,
        None => {
            let cover = praw(params, "cover");
            let stirrup = praw(params, "stirrup_dia");
            if cover.is_none() || stirrup.is_none() {
                return Err(ve(
                    "缺少 alpha_spt：请直接给定，或同时提供 cover 与 stirrup_dia",
                ));
            }
            let (value, tw) = alpha_spt_from_table(
                fnum(pval(params, "cover")),
                fnum(pval(params, "stirrup_dia")),
                d,
                pack,
            )?;
            warnings.extend(tw);
            JsonValue::Float(value)
        }
    };
    let alpha_spt = fnum(&alpha_spt_raw);

    let fbd_param = praw(params, "fbd").cloned();
    let has_table_fbd = praw(params, "adhesive_grade").is_some() || praw(params, "s1").is_some();
    if fbd_param.is_some() && has_table_fbd {
        return Err(ve("fbd 与查表路径（adhesive_grade/s1/s2/fc_grade）互斥"));
    }
    let fbd_raw: JsonValue = match fbd_param {
        Some(v) => v,
        None => {
            let need = ["adhesive_grade", "s1", "s2", "fc_grade"];
            if need.iter().any(|k| praw(params, k).is_none()) {
                return Err(ve(
                    "缺少 fbd：请直接给定，或同时提供 adhesive_grade/s1/s2/fc_grade",
                ));
            }
            let grade_code = py_int(pval(params, "adhesive_grade"))?;
            if grade_code != 1 && grade_code != 2 {
                return Err(ve("adhesive_grade 仅支持 1（A 级）或 2（B 级）"));
            }
            let fcg = py_int(pval(params, "fc_grade"))?;
            if ![20, 25, 30, 40, 60].contains(&fcg) {
                return Err(ve("fc_grade 仅支持 20/25/30/40/60"));
            }
            let grade = if grade_code == 1 { "A" } else { "B" };
            let (value, tw) = fbd_from_table(
                grade,
                pval(params, "s1"),
                pval(params, "s2"),
                pval(params, "d"),
                &format!("C{}", fcg),
                pack,
            )?;
            warnings.extend(tw);
            JsonValue::Float(value)
        }
    };

    let psi_br_raw = params
        .get("psi_br")
        .cloned()
        .unwrap_or_else(|| JsonValue::Float(constant_f64(pack, "psi_br_default")));
    let psi_w_raw = params
        .get("psi_w")
        .cloned()
        .unwrap_or_else(|| JsonValue::Float(constant_f64(pack, "psi_w_default")));
    let psi_t_raw = params
        .get("psi_T")
        .cloned()
        .unwrap_or_else(|| JsonValue::Float(constant_f64(pack, "psi_T_default")));
    let psi_ae_raw = params
        .get("psi_ae")
        .cloned()
        .unwrap_or_else(|| JsonValue::Float(constant_f64(pack, "psi_ae_default")));
    for key in ["psi_br", "psi_w", "psi_T", "psi_ae"] {
        if !params.contains_key(key) {
            warnings.push(format!("{} 未提供，按规范下限取默认值", key));
        }
    }
    let mut fbd_used_raw = fbd_raw.clone();
    let fc_grade_raw: Option<JsonValue> = praw(params, "fc_grade").cloned();
    let mut adjusted = false;
    let fast_cure = params.get("fast_cure").map(|v| v.truthy()).unwrap_or(false);
    if fast_cure {
        if let Some(fcg_raw) = fc_grade_raw.as_ref() {
            if py_int(fcg_raw)? > 30 {
                fbd_used_raw =
                    JsonValue::Float(constant_f64(pack, "fbd_fast_cure_factor") * fnum(&fbd_raw));
                adjusted = true;
                warnings.push("基材>C30 且快固型胶粘剂，fbd×0.8（第15.2.4条）".to_string());
            }
        } else {
            warnings.push("声明快固型但未提供 fc_grade，未做 fbd×0.8 调整".to_string());
        }
    }
    let fbd_used = fnum(&fbd_used_raw);
    let psi_ae = fnum(&psi_ae_raw);
    let psi_n_raw = num_mul_json(&num_mul_json(&psi_br_raw, &psi_w_raw), &psi_t_raw);
    let psi_n = fnum(&psi_n_raw);
    let ls = 0.2 * alpha_spt * d * fy / fbd_used;
    let ld_req = psi_n * psi_ae * ls;
    let ratio = ld_req / ld;
    let ok = ld >= ld_req - 1e-9;
    Ok(vec![
        record(
            "anchor.depth",
            ok,
            Some(ratio),
            format!(
                "ld={} mm / ld_req=ψN·ψae·ls={} mm = {}（反向比值 ld/ld_req={}）",
                fmt(ld),
                fmt(ld_req),
                fmt(ratio),
                fmt(ld / ld_req)
            ),
            "anchor.15.2.2",
            basis,
            pack,
            vec![
                ("module".to_string(), JsonValue::str("post_rebar_anchor")),
                ("ld_mm".to_string(), ld_raw),
                ("ls_mm".to_string(), JsonValue::Float(ls)),
                ("ld_required_mm".to_string(), JsonValue::Float(ld_req)),
                ("psi_N".to_string(), psi_n_raw.clone()),
                ("psi_ae".to_string(), psi_ae_raw),
                ("alpha_spt".to_string(), alpha_spt_raw.clone()),
                ("fbd_used_MPa".to_string(), fbd_used_raw.clone()),
                ("warnings".to_string(), str_array(&warnings)),
            ],
            "ld ≥ ψN·ψae·ls",
        )?,
        info_record(
            "anchor.fbd",
            "anchor.15.2.4",
            format!(
                "fbd={} MPa（快固型调整{}）",
                fmt(fbd_used),
                if adjusted { "已执行" } else { "未执行" }
            ),
            basis,
            pack,
            vec![
                ("fbd_MPa".to_string(), fbd_raw),
                ("fbd_used_MPa".to_string(), fbd_used_raw.clone()),
                ("fast_cure".to_string(), JsonValue::Bool(fast_cure)),
                ("adjusted".to_string(), JsonValue::Bool(adjusted)),
            ],
            "",
        )?,
        info_record(
            "anchor.psi",
            "anchor.15.2.5",
            format!("ψN=ψbr·ψw·ψT={}", fmt(psi_n)),
            basis,
            pack,
            vec![
                ("psi_br".to_string(), psi_br_raw),
                ("psi_w".to_string(), psi_w_raw),
                ("psi_T".to_string(), psi_t_raw),
                ("psi_N".to_string(), psi_n_raw),
            ],
            "ψN = ψbr·ψw·ψT",
        )?,
        info_record(
            "anchor.ls",
            "anchor.15.2.3",
            format!("基本锚固深度 ls={} mm", fmt(ls)),
            basis,
            pack,
            vec![
                ("alpha_spt".to_string(), alpha_spt_raw),
                ("d_mm".to_string(), d_raw),
                ("fy_MPa".to_string(), fy_raw),
                ("fbd_MPa".to_string(), fbd_used_raw),
                ("ls_mm".to_string(), JsonValue::Float(ls)),
            ],
            "ls = 0.2·αspt·d·fy/fbd",
        )?,
    ])
}

fn run_calc(
    module_id: &str,
    params: &JsonValue,
    basis: &Basis,
    pack: &JsonValue,
) -> Result<Vec<Record>, OrganError> {
    let handler: fn(&JsonValue, &Basis, &JsonValue) -> Result<Vec<Record>, OrganError> =
        match module_id {
            "cfrp_beam_flexure" => calc_cfrp,
            "steel_plate_flexure" => calc_steel_plate,
            "section_enlarge_flexure" => calc_section_enlarge,
            "post_rebar_anchor" => calc_post_rebar,
            _ => {
                let names = [
                    "cfrp_beam_flexure",
                    "post_rebar_anchor",
                    "section_enlarge_flexure",
                    "steel_plate_flexure",
                ];
                return Err(ve(format!(
                    "未知验算模块：{}（可用 {}）",
                    py_repr_str(module_id),
                    names.join(", ")
                )));
            }
        };
    handler(params, basis, pack)
}

// ---------------------------------------------------------------------------
// 方案规则层（参数卡由调用方给出；器官不解析 docx/PDF）
// ---------------------------------------------------------------------------
#[derive(Clone, Debug)]
struct CardItem {
    kind: String,
    value: JsonValue,
    unit: JsonValue,
    label: JsonValue,
    quote: JsonValue,
    para: JsonValue,
    /// raw `page` (kept for parity with the legacy card view; not serialised)
    #[allow(dead_code)]
    page: JsonValue,
    where_: String,
}

fn or_empty_json(v: Option<&JsonValue>) -> JsonValue {
    match v {
        Some(x) if x.truthy() => x.clone(),
        _ => JsonValue::str(""),
    }
}

fn py_list(v: &JsonValue) -> Vec<JsonValue> {
    match v {
        JsonValue::Array(items) => items.clone(),
        JsonValue::Str(s) => s.chars().map(|c| JsonValue::str(c.to_string())).collect(),
        JsonValue::Object(pairs) => pairs
            .iter()
            .map(|(k, _)| JsonValue::str(k.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

/// _value_item(raw, where)
fn value_item(raw: &JsonValue, where_: &str) -> Result<CardItem, OrganError> {
    if raw.as_object().is_none() {
        return Err(ve(format!("{} 必须是对象", where_)));
    }
    let kind_raw = raw.get("kind").cloned().unwrap_or(JsonValue::Null);
    let kind = if kind_raw.truthy() {
        py_str(&kind_raw)
    } else {
        String::new()
    };
    let quote_raw = raw.get("quote");
    Ok(CardItem {
        kind,
        value: raw.get("value").cloned().unwrap_or(JsonValue::Null),
        unit: or_empty_json(raw.get("unit")),
        label: or_empty_json(raw.get("label")),
        quote: or_empty_json(quote_raw),
        para: raw.get("para").cloned().unwrap_or(JsonValue::Null),
        page: raw.get("page").cloned().unwrap_or(JsonValue::Null),
        where_: where_.to_string(),
    })
}

/// _value_number(item)
fn value_number(item: &CardItem) -> Result<Option<f64>, OrganError> {
    if item.value.is_null() {
        return Ok(None);
    }
    Ok(Some(number(
        &item.value,
        &format!("{}.value", item.where_),
    )?))
}

#[derive(Clone, Debug)]
struct Card {
    /// `_text(raw.get("doc_name") or case_id or "scheme", ...)` (validated, unused)
    #[allow(dead_code)]
    doc_name: String,
    source_text: String,
    degraded: bool,
    methods: Vec<CardItem>,
    adhesive_indices: Vec<CardItem>,
    anchor_depths: Vec<CardItem>,
    design_params: Vec<CardItem>,
    unloading: Vec<CardItem>,
    appraisal_first: Option<CardItem>,
    notes: Vec<JsonValue>,
    issues: Vec<JsonValue>,
    full_text: String,
}

/// make_card(raw, case_id): 把调用方给的结构化参数卡规范化。
fn make_card(raw: &JsonValue, case_id: &str) -> Result<Card, OrganError> {
    if raw.as_object().is_none() {
        return Err(ve("scheme 必须是对象"));
    }
    let source_text = match raw.get("source_text") {
        Some(JsonValue::Str(s)) => s.clone(),
        _ => return Err(ve("scheme.source_text 必须是字符串（可为空=降级）")),
    };
    let doc_raw: JsonValue = match raw.get("doc_name") {
        Some(v) if v.truthy() => v.clone(),
        _ => {
            if !case_id.is_empty() {
                JsonValue::str(case_id)
            } else {
                JsonValue::str("scheme")
            }
        }
    };
    let doc_name = text(&doc_raw, "scheme.doc_name")?;
    let degraded = raw.get("degraded").map(|v| v.truthy()).unwrap_or(false)
        || util::py_strip(&source_text).is_empty();
    let notes_val = raw
        .get("notes")
        .filter(|v| v.truthy())
        .cloned()
        .unwrap_or_else(|| JsonValue::Array(Vec::new()));
    let mut card = Card {
        doc_name,
        source_text,
        degraded,
        methods: Vec::new(),
        adhesive_indices: Vec::new(),
        anchor_depths: Vec::new(),
        design_params: Vec::new(),
        unloading: Vec::new(),
        appraisal_first: None,
        notes: py_list(&notes_val),
        issues: Vec::new(),
        full_text: String::new(),
    };
    let empty_arr = JsonValue::Array(Vec::new());
    for key in [
        "methods",
        "adhesive_indices",
        "anchor_depths",
        "design_params",
        "unloading",
    ] {
        let items_val = raw.get(key).filter(|v| v.truthy()).unwrap_or(&empty_arr);
        let arr = match items_val {
            JsonValue::Array(a) => a,
            _ => return Err(ve(format!("scheme.{} 必须是数组", key))),
        };
        let mut out: Vec<CardItem> = Vec::new();
        for (i, item) in arr.iter().enumerate() {
            out.push(value_item(item, &format!("scheme.{}[{}]", key, i))?);
        }
        match key {
            "methods" => card.methods = out,
            "adhesive_indices" => card.adhesive_indices = out,
            "anchor_depths" => card.anchor_depths = out,
            "design_params" => card.design_params = out,
            _ => card.unloading = out,
        }
    }
    if let Some(appraisal) = raw.get("appraisal_first").filter(|v| !v.is_null()) {
        card.appraisal_first = Some(value_item(appraisal, "scheme.appraisal_first")?);
    }
    let mut issues: Vec<JsonValue> = Vec::new();
    {
        let mut quoted: Vec<&CardItem> = Vec::new();
        for item in card
            .methods
            .iter()
            .chain(card.adhesive_indices.iter())
            .chain(card.anchor_depths.iter())
            .chain(card.design_params.iter())
            .chain(card.unloading.iter())
        {
            quoted.push(item);
        }
        if let Some(item) = card.appraisal_first.as_ref() {
            quoted.push(item);
        }
        for item in quoted {
            if item.quote.truthy() {
                let q = py_str(&item.quote);
                if !card.source_text.contains(&q) {
                    let kind = if item.kind.is_empty() {
                        "appraisal"
                    } else {
                        item.kind.as_str()
                    };
                    issues.push(JsonValue::str(format!(
                        "{}[{}]: 摘录不是原文子串",
                        item.where_, kind
                    )));
                }
            }
        }
    }
    let mut all_issues = issues;
    all_issues.extend(card.notes.iter().cloned());
    card.issues = all_issues;
    let full_text = {
        let mut parts: Vec<&str> = vec![card.source_text.as_str()];
        for item in &card.methods {
            if !item.kind.is_empty() {
                parts.push(item.kind.as_str());
            }
        }
        parts.join("\n")
    };
    card.full_text = full_text;
    Ok(card)
}

#[derive(Clone, Debug)]
struct Finding {
    rule_id: String,
    verdict: String,
    message: String,
    evidence: Vec<(String, JsonValue)>,
}

fn finding(
    rule_id: &str,
    verdict: &str,
    message: String,
    evidence: Vec<(String, JsonValue)>,
) -> Finding {
    Finding {
        rule_id: rule_id.to_string(),
        verdict: verdict.to_string(),
        message,
        evidence,
    }
}

/// _gate_evidence(rule)
fn gate_evidence(rule: &JsonValue) -> Vec<(String, JsonValue)> {
    let keywords = rule
        .get("only_if_keywords")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    vec![("gate_keywords".to_string(), JsonValue::Array(keywords))]
}

/// _design_param(card, kind)
fn design_param<'a>(card: &'a Card, kind: &str) -> Option<&'a CardItem> {
    card.design_params.iter().find(|item| item.kind == kind)
}

/// _grade_label(label)
fn grade_label(label: &JsonValue) -> Option<String> {
    let base = if label.truthy() {
        label.clone()
    } else {
        JsonValue::str("")
    };
    let text = py_str(&base);
    let upper = util::py_strip(&text).to_uppercase();
    let first: String = upper.chars().take(1).collect();
    if first == "A" || first == "B" {
        Some(first)
    } else {
        None
    }
}

fn worst_verdict(verdicts: &[&str]) -> &'static str {
    for v in [PLAN_FAIL, PLAN_SUSPICIOUS, PLAN_CONFIRM, PLAN_PASS] {
        if verdicts.contains(&v) {
            return v;
        }
    }
    PLAN_CONFIRM
}

fn rule_text(rule: &JsonValue, key: &str) -> String {
    rule.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// _check_adhesive(rule, card, pack)
#[allow(clippy::type_complexity)]
fn check_adhesive(rule: &JsonValue, card: &Card, pack: &JsonValue) -> Result<Finding, OrganError> {
    let rule_id = rule_text(rule, "id");
    let rule_message = rule_text(rule, "message");
    let target = rule_text(rule, "target");
    let mut index_name = String::new();
    if let Some(pos) = target.find("index=") {
        let rest = &target[pos + "index=".len()..];
        let rest = rest.trim_end_matches(']');
        index_name = util::py_strip(rest).to_string();
    }
    let items: Vec<&CardItem> = card
        .adhesive_indices
        .iter()
        .filter(|item| index_name.is_empty() || item.kind == index_name)
        .collect();
    if items.is_empty() {
        return Ok(finding(
            &rule_id,
            PLAN_FAIL,
            format!("{}（方案提及结构胶但未标注该指标值）", rule_message),
            gate_evidence(rule),
        ));
    }
    let limits = table(pack, "adhesive_limits");
    let mut verdicts: Vec<&str> = Vec::new();
    let mut messages: Vec<String> = Vec::new();
    let mut evidences: Vec<JsonValue> = Vec::new();
    for item in items {
        let grade = grade_label(&item.label);
        let mut bounds: Option<(f64, f64, Vec<(String, JsonValue)>)> = None;
        if let Some(g) = grade.as_ref() {
            let mut values: Vec<f64> = Vec::new();
            let mut source: Vec<(String, JsonValue)> = Vec::new();
            for key in [
                "steel_to_steel_shear_std_MPa_steel_pasting",
                "steel_to_steel_shear_std_MPa_frp_pasting",
            ] {
                let row = limits.get(key).filter(|v| v.truthy());
                let field = format!("grade_{}", g);
                if let Some(row) = row {
                    if let Some(v) = row.get(&field) {
                        values.push(fnum(v));
                        source.push((key.to_string(), v.clone()));
                    }
                }
            }
            if !values.is_empty() {
                let mut lo = values[0];
                let mut hi = values[0];
                for v in values.iter().skip(1) {
                    if *v < lo {
                        lo = *v;
                    }
                    if *v > hi {
                        hi = *v;
                    }
                }
                bounds = Some((lo, hi, source));
            }
        }
        let mut ev: Vec<(String, JsonValue)> = vec![
            ("quote".to_string(), item.quote.clone()),
            ("value".to_string(), item.value.clone()),
            ("unit".to_string(), item.unit.clone()),
            (
                "grade".to_string(),
                grade
                    .as_ref()
                    .map(|g| JsonValue::str(g.clone()))
                    .unwrap_or(JsonValue::Null),
            ),
        ];
        match bounds {
            None => {
                verdicts.push(PLAN_CONFIRM);
                let shown_grade = grade.clone().unwrap_or_else(|| "未标注".to_string());
                messages.push(format!(
                    "{}={}{}（等级{}）无法确定适用限值",
                    item.kind,
                    py_str(&item.value),
                    py_str(&item.unit),
                    shown_grade
                ));
            }
            Some((lo, hi, source)) => {
                let g = grade.clone().unwrap_or_default();
                let value = value_number(item)?;
                set_field(&mut ev, "limit_min", JsonValue::Float(lo));
                set_field(&mut ev, "limit_max", JsonValue::Float(hi));
                set_field(&mut ev, "limit_source", JsonValue::Object(source));
                match value {
                    None => {
                        verdicts.push(PLAN_CONFIRM);
                        messages.push(format!("{} 无有效数值", item.kind));
                    }
                    Some(v) if v < lo => {
                        verdicts.push(PLAN_FAIL);
                        messages.push(format!(
                            "{}={}{} 低于 {}级胶适用下限 {}MPa",
                            item.kind,
                            py_float_repr(v),
                            py_str(&item.unit),
                            g,
                            py_float_repr(lo)
                        ));
                    }
                    Some(v) if v >= hi => {
                        verdicts.push(PLAN_PASS);
                        messages.push(format!(
                            "{}={}{} 不低于 {}级胶全部适用限值（上限 {}MPa）",
                            item.kind,
                            py_float_repr(v),
                            py_str(&item.unit),
                            g,
                            py_float_repr(hi)
                        ));
                    }
                    Some(v) => {
                        verdicts.push(PLAN_SUSPICIOUS);
                        messages.push(format!(
                            "{}={}{} 介于 {} 档限值 {}~{}MPa 之间，疑似不足",
                            item.kind,
                            py_float_repr(v),
                            py_str(&item.unit),
                            g,
                            py_float_repr(lo),
                            py_float_repr(hi)
                        ));
                    }
                }
            }
        }
        evidences.push(JsonValue::Object(ev));
    }
    let worst = worst_verdict(&verdicts);
    let evidence: Vec<(String, JsonValue)> = if evidences.len() > 1 {
        vec![("items".to_string(), JsonValue::Array(evidences))]
    } else if evidences.len() == 1 {
        match &evidences[0] {
            JsonValue::Object(pairs) => pairs.clone(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    Ok(finding(&rule_id, worst, messages.join("；"), evidence))
}

/// _check_anchor_depth(rule, card, pack, basis)
fn check_anchor_depth(
    rule: &JsonValue,
    card: &Card,
    pack: &JsonValue,
    basis: &Basis,
) -> Result<Finding, OrganError> {
    let rule_id = rule_text(rule, "id");
    let rule_message = rule_text(rule, "message");
    let depths = &card.anchor_depths;
    if depths.is_empty() {
        return Ok(finding(
            &rule_id,
            PLAN_FAIL,
            format!("{}（方案未标注植筋/锚固深度）", rule_message),
            gate_evidence(rule),
        ));
    }
    if let Some(keys) = rule.get("support_clause_keys").and_then(|v| v.as_array()) {
        for key in keys {
            let key_str = py_str(key);
            pack_ref(pack, basis, &key_str)?;
        }
    }
    let dia = design_param(card, "植筋直径");
    let grade_item = design_param(card, "钢筋牌号");
    let fc_item = design_param(card, "混凝土强度等级");
    let adh_item = design_param(card, "胶粘剂等级");
    let fy_item = design_param(card, "钢筋强度设计值");
    let mut missing: Vec<String> = Vec::new();
    let d: Option<f64> = match dia {
        Some(item) => value_number(item)?,
        None => None,
    };
    if d.is_none() {
        missing.push("植筋直径 d".to_string());
    }
    let fc_grade: Option<String> = match fc_item {
        Some(item) if !item.value.is_null() => {
            let v = value_number(item)?.unwrap();
            Some(format!("C{}", py_int(&JsonValue::Float(v))?))
        }
        _ => None,
    };
    if fc_grade.is_none() {
        missing.push("基材混凝土强度等级".to_string());
    }
    let adh_grade: Option<String> = adh_item.and_then(|item| grade_label(&item.label));
    if adh_grade.is_none() {
        missing.push("胶粘剂等级（A/B）".to_string());
    }
    let mut fy: Option<f64> = match fy_item {
        Some(item) if !item.value.is_null() => value_number(item)?,
        _ => None,
    };
    let mut fy_source = "方案标注钢筋强度设计值".to_string();
    if fy.is_none() {
        if let Some(item) = grade_item {
            if item.label.truthy() {
                let label = py_str(&item.label);
                if let Some(v) = table(pack, "rebar_fy").get(&label) {
                    fy = Some(fnum(v));
                    fy_source = format!("牌号 {} 按 GB50010-2010 4.2.3 映射", label);
                }
            }
        }
    }
    if fy.is_none() {
        missing.push("钢筋强度设计值 fy（牌号无法映射）".to_string());
    }
    if !missing.is_empty() {
        return Ok(finding(
            &rule_id,
            PLAN_CONFIRM,
            format!(
                "{}（无法建立需求下限，缺少：{}）",
                rule_message,
                missing.join("、")
            ),
            vec![
                ("quote".to_string(), depths[0].quote.clone()),
                ("missing".to_string(), str_array(&missing)),
            ],
        ));
    }
    let d = d.unwrap();
    let alpha_min = alpha_spt_min(d, pack);
    let adh_grade_str = adh_grade.clone().unwrap_or_default();
    let fc_grade_str = fc_grade.clone().unwrap_or_default();
    let fbd_top = fbd_max(&adh_grade_str, &fc_grade_str, pack);
    if alpha_min.is_none() || fbd_top.is_none() {
        let reason = if alpha_min.is_none() {
            "植筋直径超出表15.2.3 范围".to_string()
        } else {
            format!("表15.2.4 无 {}级胶/{} 列值", adh_grade_str, fc_grade_str)
        };
        return Ok(finding(
            &rule_id,
            PLAN_CONFIRM,
            format!("{}（无法建立需求下限：{}）", rule_message, reason),
            vec![("quote".to_string(), depths[0].quote.clone())],
        ));
    }
    let alpha_min = alpha_min.unwrap();
    let fbd_top = fbd_top.unwrap();
    let fy = fy.unwrap();
    let ls_min = 0.2 * alpha_min * d * fy / fbd_top;
    let psi_w_min = constant_f64(pack, "psi_w_default");
    let ld_lower = 1.0 * psi_w_min * 1.0 * 1.0 * ls_min;
    let assumptions: Vec<JsonValue> = vec![
        JsonValue::str(format!("αspt 取表15.2.3 该直径全列最小 {}", fmt(alpha_min))),
        JsonValue::str(format!(
            "fbd 取表15.2.4 {}级胶/{} 最高档 {}MPa",
            adh_grade_str,
            fc_grade_str,
            fmt(fbd_top)
        )),
        JsonValue::str(format!(
            "ψbr=ψT=1.0、ψw={}、ψae=1.0（规范下限）",
            fmt(psi_w_min)
        )),
        JsonValue::str(fy_source.clone()),
    ];
    let mut verdicts: Vec<&str> = Vec::new();
    let mut messages: Vec<String> = Vec::new();
    let mut evidences: Vec<JsonValue> = Vec::new();
    for item in depths {
        let value = value_number(item)?;
        let ev = JsonValue::Object(vec![
            ("quote".to_string(), item.quote.clone()),
            (
                "stated_mm".to_string(),
                value.map(JsonValue::Float).unwrap_or(JsonValue::Null),
            ),
            (
                "ld_required_lower_mm".to_string(),
                JsonValue::Float(py_round(ld_lower, 2)),
            ),
            (
                "assumptions".to_string(),
                JsonValue::Array(assumptions.clone()),
            ),
        ]);
        evidences.push(ev);
        match value {
            None => {
                verdicts.push(PLAN_CONFIRM);
                messages.push(format!("{} 锚固深度无有效数值", item.kind));
            }
            Some(v) if v < ld_lower => {
                verdicts.push(PLAN_FAIL);
                messages.push(format!(
                    "{}锚固深度 {}mm 低于最有利假设下限 {}mm（式15.2.2-2）",
                    item.kind,
                    fmt(v),
                    fmt(ld_lower)
                ));
            }
            Some(v) => {
                verdicts.push(PLAN_PASS);
                messages.push(format!(
                    "{}锚固深度 {}mm 不低于最有利假设下限 {}mm（筛查通过）",
                    item.kind,
                    fmt(v),
                    fmt(ld_lower)
                ));
            }
        }
    }
    let worst = worst_verdict(&verdicts);
    let evidence: Vec<(String, JsonValue)> = if evidences.len() > 1 {
        vec![("items".to_string(), JsonValue::Array(evidences))]
    } else if evidences.len() == 1 {
        match &evidences[0] {
            JsonValue::Object(pairs) => pairs.clone(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    Ok(finding(&rule_id, worst, messages.join("；"), evidence))
}

/// _check_one(rule, card, pack, basis)
fn check_one(
    rule: &JsonValue,
    card: &Card,
    pack: &JsonValue,
    basis: &Basis,
) -> Result<Finding, OrganError> {
    let rule_id = rule_text(rule, "id");
    let rule_message = rule_text(rule, "message");
    let status = rule.get("status").and_then(|v| v.as_str()).unwrap_or("");
    if status != "已核对" {
        return Ok(finding(
            &rule_id,
            PLAN_CONFIRM,
            format!("{}（规则依据未核对，不产生自动不符合）", rule_message),
            gate_evidence(rule),
        ));
    }
    if card.degraded {
        return Ok(finding(
            &rule_id,
            PLAN_CONFIRM,
            "方案文本解析失败/无可解析段落，整体降级待人工确认".to_string(),
            gate_evidence(rule),
        ));
    }
    let target = rule.get("target").and_then(|v| v.as_str()).unwrap_or("");
    let check_type = rule
        .get("check_type")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if check_type == "checklist" && target.starts_with("appraisal_first") {
        if let Some(ev) = card.appraisal_first.as_ref() {
            if ev.quote.truthy() {
                let q = py_str(&ev.quote);
                if card.source_text.contains(&q) {
                    return Ok(finding(
                        &rule_id,
                        PLAN_PASS,
                        "方案含检测鉴定环节证据（先鉴定、后加固）".to_string(),
                        vec![
                            ("quote".to_string(), ev.quote.clone()),
                            ("para".to_string(), ev.para.clone()),
                        ],
                    ));
                }
            }
        }
        return Ok(finding(
            &rule_id,
            PLAN_FAIL,
            format!("{}（未检出鉴定结论/鉴定报告证据）", rule_message),
            gate_evidence(rule),
        ));
    }
    if check_type == "param_required" && target.starts_with("unloading") {
        for item in &card.unloading {
            if item.quote.truthy() {
                let q = py_str(&item.quote);
                if card.source_text.contains(&q) {
                    return Ok(finding(
                        &rule_id,
                        PLAN_PASS,
                        "方案写明加固前卸载/支撑构造措施".to_string(),
                        vec![
                            ("quote".to_string(), item.quote.clone()),
                            ("para".to_string(), item.para.clone()),
                        ],
                    ));
                }
            }
        }
        return Ok(finding(
            &rule_id,
            PLAN_FAIL,
            format!("{}（门控命中加固方法但未检出卸载/支撑描述）", rule_message),
            gate_evidence(rule),
        ));
    }
    if check_type == "param_range" && target.starts_with("adhesive_indices") {
        return check_adhesive(rule, card, pack);
    }
    if check_type == "param_range" && target.starts_with("anchor_depths") {
        return check_anchor_depth(rule, card, pack, basis);
    }
    Ok(finding(
        &rule_id,
        PLAN_CONFIRM,
        format!("{}（目标暂不支持自动判定，请人工核对）", rule_message),
        gate_evidence(rule),
    ))
}

/// _scheme_record(rule, finding, basis, pack)
fn scheme_record(
    rule: &JsonValue,
    find: &Finding,
    basis: &Basis,
    pack: &JsonValue,
) -> Result<Record, OrganError> {
    let verdict = find.verdict.as_str();
    let ok = verdict != PLAN_FAIL && verdict != PLAN_SUSPICIOUS;
    let mut evidence = find.evidence.clone();
    let degraded = evidence
        .iter()
        .find(|(k, _)| k == "degraded")
        .map(|(_, v)| v.truthy())
        .unwrap_or(false);
    let rule_id = rule_text(rule, "id");
    let category = rule.get("category").cloned().unwrap_or(JsonValue::Null);
    set_field(&mut evidence, "rule_id", JsonValue::str(rule_id.clone()));
    set_field(&mut evidence, "category", category);
    set_field(&mut evidence, "plan_verdict", JsonValue::str(verdict));
    set_field(
        &mut evidence,
        "plan_label",
        JsonValue::str(plan_label(verdict)),
    );
    set_field(&mut evidence, "degraded", JsonValue::Bool(degraded));
    let message = format!("[{}] {}", plan_label(verdict), find.message);
    let check_type = rule_text(rule, "check_type");
    let clause_key = rule_text(rule, "clause_key");
    record(
        &format!("scheme.{}", rule_id),
        ok,
        None,
        message,
        &clause_key,
        basis,
        pack,
        evidence,
        &format!("规则 {}（{}）", rule_id, check_type),
    )
}

/// run_scheme(card, basis, pack)
fn run_scheme(card: &Card, basis: &Basis, pack: &JsonValue) -> Result<Vec<Record>, OrganError> {
    let mut records: Vec<Record> = Vec::new();
    let rules = pack
        .get("rules")
        .and_then(|r| r.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for rule in &rules {
        let keywords = rule
            .get("only_if_keywords")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default();
        let hit = keywords.iter().any(|k| {
            let kw = py_str(k);
            card.full_text.contains(&kw)
        });
        if !hit {
            continue;
        }
        let mut find = check_one(rule, card, pack, basis)?;
        if !card.issues.is_empty() {
            let mut ev = find.evidence.clone();
            set_field(
                &mut ev,
                "evidence_issues",
                JsonValue::Array(card.issues.clone()),
            );
            find = finding(
                &find.rule_id,
                PLAN_CONFIRM,
                "抽取证据子串校验未通过，规则整体降级待人工确认".to_string(),
                ev,
            );
        }
        records.push(scheme_record(rule, &find, basis, pack)?);
    }
    Ok(records)
}

// ---------------------------------------------------------------------------
// GB 55021 检查单逐项判定
// ---------------------------------------------------------------------------
fn run_checklist(
    answers: &JsonValue,
    basis: &Basis,
    pack: &JsonValue,
) -> Result<Vec<Record>, OrganError> {
    if answers.as_object().is_none() {
        return Err(ve("checklist 必须是对象"));
    }
    let items = pack
        .get("checklist")
        .and_then(|c| c.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let mut known: Vec<String> = Vec::new();
    for item in &items {
        known.push(
            item.get("item_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        );
    }
    let mut unknown: Vec<String> = Vec::new();
    if let Some(pairs) = answers.as_object() {
        for (k, _) in pairs {
            if !known.contains(k) && !unknown.contains(k) {
                unknown.push(k.clone());
            }
        }
    }
    unknown.sort();
    if !unknown.is_empty() {
        return Err(ve(format!("检查单无此条目：{}", unknown.join(", "))));
    }
    let mut records: Vec<Record> = Vec::new();
    for item in &items {
        let item_id = item.get("item_id").and_then(|v| v.as_str()).unwrap_or("");
        let option = answers
            .get(item_id)
            .cloned()
            .unwrap_or_else(|| JsonValue::str("待确认"));
        let option_str = option.as_str();
        let valid = option_str
            .map(|s| CHECKLIST_OPTIONS.contains(&s))
            .unwrap_or(false);
        if !valid {
            return Err(ve(format!(
                "检查项 {} 的判定非法：{}（允许 {}）",
                item_id,
                util::repr(&option),
                CHECKLIST_OPTIONS.join("/")
            )));
        }
        let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("");
        if status != "已核对" {
            let shown = item
                .get("status")
                .map(py_str)
                .unwrap_or_else(|| "None".to_string());
            return Err(contract(format!(
                "检查项 {} status={}，不得进入判定路径",
                item_id, shown
            )));
        }
        let ok = option_str != Some("不符合");
        let keywords = item
            .get("keywords")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default();
        let evidence = vec![
            (
                "item_id".to_string(),
                item.get("item_id").cloned().unwrap_or(JsonValue::Null),
            ),
            ("option".to_string(), option.clone()),
            (
                "check_mode".to_string(),
                item.get("check_mode").cloned().unwrap_or(JsonValue::Null),
            ),
            ("keywords".to_string(), JsonValue::Array(keywords)),
            (
                "gist".to_string(),
                item.get("gist").cloned().unwrap_or(JsonValue::Null),
            ),
        ];
        let gist = item.get("gist").and_then(|v| v.as_str()).unwrap_or("");
        let gist48: String = gist.chars().take(48).collect();
        let clause_key = item
            .get("clause_key")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        records.push(record(
            &format!("checklist.{}", item_id),
            ok,
            None,
            format!("{}：{}（{}）", item_id, py_str(&option), gist48),
            clause_key,
            basis,
            pack,
            evidence,
            "GB 55021-2021 检查单",
        )?);
    }
    Ok(records)
}

// ---------------------------------------------------------------------------
// R2.2a：CFRP 单场景计算册行（公式/IR/条款映射全部在器官内构造）
// ---------------------------------------------------------------------------
fn cfrp_case_param_id(source_id: &str) -> &'static str {
    match source_id {
        "b" => "b_width",
        "h" => "h_depth",
        "fc" => "fc_design",
        "As" => "as_rebar",
        "fy" => "fy_rebar",
        "Afe" => "afe_cfrp",
        "Ecf" => "ecf_cfrp",
        "M0" => "m0_preload",
        "M" => "m_design",
        "ff" => "ff_cfrp",
        "ef" => "ef_cfrp",
        "as" => "as_cover",
        "xi_b" => "xi_b",
        "Es" => "es_rebar",
        other => panic!("unknown cfrp case param id: {other}"),
    }
}

const CFRP_BOOK_PARAMS: [(&str, &str, &str, &str, &str); 14] = [
    ("b", "b_width", "b", "mm", "length"),
    ("h", "h_depth", "h", "mm", "length"),
    ("fc", "fc_design", "fc0", "N/mm2", "stress"),
    ("As", "as_rebar", "As0", "mm2", "area"),
    ("fy", "fy_rebar", "fy0", "N/mm2", "stress"),
    ("Afe", "afe_cfrp", "Afe", "mm2", "area"),
    ("Ecf", "ecf_cfrp", "Ecf", "N/mm2", "stress"),
    ("M0", "m0_preload", "M0k", "kN.m", "moment"),
    ("M", "m_design", "M", "kN.m", "moment"),
    ("ff", "ff_cfrp", "ff", "N/mm2", "stress"),
    ("ef", "ef_cfrp", "εf", "-", "ratio"),
    ("as", "as_cover", "as", "mm", "length"),
    ("xi_b", "xi_b", "ξb", "-", "ratio"),
    ("Es", "es_rebar", "Es", "N/mm2", "stress"),
];

fn cfrp_item_alias(item_id: &str) -> Option<&'static str> {
    match item_id {
        "cfrp.flexure" => Some("cfrp_flexure"),
        "cfrp.xi-limit" => Some("cfrp_xi_limit"),
        "cfrp.capacity-increase" => Some("cfrp_capacity_increase"),
        "cfrp.secondary-strain" => Some("cfrp_secondary_strain"),
        _ => None,
    }
}

fn cfrp_line_section(item_key: &str) -> &'static str {
    match item_key {
        "cfrp.flexure" => "CF-1",
        "cfrp.xi-limit" => "CF-1",
        "cfrp.capacity-increase" => "CF-1",
        "cfrp.secondary-strain" => "CF-2",
        other => panic!("unknown cfrp line: {other}"),
    }
}

fn cfrp_ref_key(ref_id: &str) -> &'static str {
    match ref_id {
        "GB50367-2013-10.2.1" => "cfrp.10.2.1",
        "GB50367-2013-10.2.2" => "cfrp.10.2.2",
        "GB50367-2013-10.2.3" => "cfrp.10.2.3",
        "GB50367-2013-10.2.4" => "cfrp.10.2.4",
        "GB50367-2013-10.2.8" => "cfrp.10.2.8",
        "GB50367-2013-10.2.10" => "cfrp.10.2.10",
        other => panic!("unknown cfrp ref: {other}"),
    }
}

/// default `line_key` of the upstream flexure row (used when no scenario map)
#[allow(dead_code)]
const CFRP_FLEXURE_LINE_KEY: &str = "CF-1.cfrp_flexure@GB 50367-2013:10.2.3";

const CFRP_FLEXURE_REFS: [&str; 4] = [
    "GB50367-2013-10.2.1",
    "GB50367-2013-10.2.3",
    "GB50367-2013-10.2.4",
    "GB50367-2013-10.2.8",
];

fn ir_num(value: f64, unit: &str, dimension: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", JsonValue::str("num")),
        ("value", JsonValue::Float(value)),
        ("unit", JsonValue::str(unit)),
        ("dimension", JsonValue::str(dimension)),
    ])
}

fn ir_param(param_id: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", JsonValue::str("param")),
        ("param_id", JsonValue::str(param_id)),
    ])
}

fn ir_cparam(source_id: &str) -> JsonValue {
    ir_param(cfrp_case_param_id(source_id))
}

fn ir_intermediate(id: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", JsonValue::str("intermediate")),
        ("id", JsonValue::str(id)),
    ])
}

fn ir_const(name: &str, value: f64, unit: &str, dimension: &str, source_ref: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", JsonValue::str("const")),
        ("name", JsonValue::str(name)),
        ("value", JsonValue::Float(value)),
        ("unit", JsonValue::str(unit)),
        ("dimension", JsonValue::str(dimension)),
        ("source_ref", JsonValue::str(source_ref)),
    ])
}

fn ir_op(op: &str, args: Vec<JsonValue>) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", JsonValue::str("op")),
        ("op", JsonValue::str(op)),
        ("args", JsonValue::Array(args)),
    ])
}

fn ir_convert(value: JsonValue, from_unit: &str, to_unit: &str, factor: f64) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", JsonValue::str("convert")),
        ("value", value),
        ("from_unit", JsonValue::str(from_unit)),
        ("to_unit", JsonValue::str(to_unit)),
        ("factor", JsonValue::Float(factor)),
    ])
}

fn inter_row(
    id: &str,
    symbol: &str,
    expr: JsonValue,
    value: f64,
    unit: &str,
    dimension: &str,
) -> JsonValue {
    JsonValue::obj(vec![
        ("id", JsonValue::str(id)),
        ("symbol", JsonValue::str(symbol)),
        ("expr", expr),
        ("value", JsonValue::Float(value)),
        ("unit", JsonValue::str(unit)),
        ("dimension", JsonValue::str(dimension)),
    ])
}

/// _review_payload(pack, key) -> (status, review_ref, reviewed_on)
fn review_payload(
    pack: &JsonValue,
    key: &str,
) -> Result<(String, Option<JsonValue>, Option<JsonValue>), OrganError> {
    let entry = clause_entry(pack, key)?;
    let status = match entry.get("review_status") {
        Some(JsonValue::Str(s)) if s == "verified" || s == "unverified" => s.clone(),
        _ => "unverified".to_string(),
    };
    let review_ref = entry.get("review_ref").filter(|v| !v.is_null()).cloned();
    let reviewed_on = entry.get("reviewed_on").filter(|v| !v.is_null()).cloned();
    if status == "verified" && !review_ref.as_ref().map(|v| v.truthy()).unwrap_or(false) {
        return Err(contract(format!(
            "条款 {} review_status=verified 但缺 review_ref",
            key
        )));
    }
    Ok((status, review_ref, reviewed_on))
}

/// _book_basis(pack, basis, key)
fn book_basis(pack: &JsonValue, basis: &Basis, key: &str) -> Result<JsonValue, OrganError> {
    let entry = clause_entry(pack, key)?;
    let code = entry
        .get("code")
        .map(py_str)
        .unwrap_or_else(|| "None".to_string());
    let clause_name = entry
        .get("clause")
        .map(py_str)
        .unwrap_or_else(|| "None".to_string());
    let clause = basis.clause_ref(&code, &clause_name)?;
    let (status, review_ref, reviewed_on) = review_payload(pack, key)?;
    let mut payload: Vec<(String, JsonValue)> = vec![
        ("code".to_string(), JsonValue::str(clause.code)),
        ("clause".to_string(), JsonValue::str(clause.clause)),
        ("version".to_string(), JsonValue::str(clause.version)),
        ("text".to_string(), JsonValue::str(clause.text)),
        ("review_status".to_string(), JsonValue::str(status)),
    ];
    if let Some(v) = review_ref {
        payload.push(("review_ref".to_string(), v));
    }
    if let Some(v) = reviewed_on {
        payload.push(("reviewed_on".to_string(), v));
    }
    Ok(JsonValue::Object(payload))
}

/// _clause_review(pack, basis, key, ref)
fn clause_review(
    pack: &JsonValue,
    basis: &Basis,
    key: &str,
    ref_text: &str,
) -> Result<JsonValue, OrganError> {
    let entry = clause_entry(pack, key)?;
    let code = entry
        .get("code")
        .map(py_str)
        .unwrap_or_else(|| "None".to_string());
    let clause_name = entry
        .get("clause")
        .map(py_str)
        .unwrap_or_else(|| "None".to_string());
    let clause = basis.clause_ref(&code, &clause_name)?;
    let (status, review_ref, reviewed_on) = review_payload(pack, key)?;
    let mut payload: Vec<(String, JsonValue)> = vec![
        ("code".to_string(), JsonValue::str(clause.code)),
        ("clause".to_string(), JsonValue::str(clause.clause)),
        ("version".to_string(), JsonValue::str(clause.version)),
        ("review_status".to_string(), JsonValue::str(status)),
        ("ref".to_string(), JsonValue::str(ref_text)),
    ];
    if let Some(v) = review_ref {
        payload.push(("review_ref".to_string(), v));
    }
    if let Some(v) = reviewed_on {
        payload.push(("reviewed_on".to_string(), v));
    }
    Ok(JsonValue::Object(payload))
}

/// _book_inputs(book_params)
fn book_inputs(book_params: &JsonValue) -> Result<Vec<JsonValue>, OrganError> {
    if book_params.as_object().is_none() {
        return Err(contract("book build 未提供 case 参数视图"));
    }
    let mut inputs: Vec<JsonValue> = Vec::new();
    for (_source_id, param_id, symbol, unit, dimension) in CFRP_BOOK_PARAMS {
        let view = match book_params.get(param_id) {
            Some(v) if v.as_object().is_some() => v,
            _ => return Err(contract(format!("case 参数视图缺 {}", param_id))),
        };
        let view_unit = view.get("unit");
        let view_dim = view.get("dimension");
        let unit_ok = matches!(view_unit, Some(JsonValue::Str(s)) if s == unit);
        let dim_ok = matches!(view_dim, Some(JsonValue::Str(s)) if s == dimension);
        if !unit_ok || !dim_ok {
            let shown_unit = view_unit
                .map(util::repr)
                .unwrap_or_else(|| "None".to_string());
            let shown_dim = view_dim
                .map(util::repr)
                .unwrap_or_else(|| "None".to_string());
            return Err(ve(format!(
                "参数 {} 单位/量纲不符：case={}/{}，器官={}/{}",
                param_id,
                shown_unit,
                shown_dim,
                py_repr_str(unit),
                py_repr_str(dimension)
            )));
        }
        let source = view.get("source").cloned().unwrap_or(JsonValue::Null);
        let source_ok = matches!(
            &source,
            JsonValue::Str(s)
                if s == "case" || s == "derived" || s == "table" || s == "code_default"
        );
        if !source_ok {
            return Err(contract(format!(
                "参数 {} source 非法：{}",
                param_id,
                util::repr(&source)
            )));
        }
        inputs.push(JsonValue::obj(vec![
            ("param_id", JsonValue::str(param_id)),
            ("symbol", JsonValue::str(symbol)),
            (
                "value",
                view.get("value").cloned().unwrap_or(JsonValue::Null),
            ),
            ("unit", view.get("unit").cloned().unwrap_or(JsonValue::Null)),
            (
                "dimension",
                view.get("dimension").cloned().unwrap_or(JsonValue::Null),
            ),
            ("source", source),
        ]));
    }
    Ok(inputs)
}

struct CfrpChain {
    eps_cu: f64,
    h0: f64,
    a_fc_b: f64,
    t_net: f64,
    k_coupling: f64,
    f_full: f64,
    b_coef: f64,
    c_coef: f64,
    x_uncapped: f64,
    eps_design: f64,
    psi_raw: f64,
    x: f64,
    psi_f: f64,
    mu: f64,
    mu_knm: f64,
    x0: f64,
    mu0: f64,
    mu0_knm: f64,
    increase: f64,
    xi_b: f64,
    m: f64,
}

/// _cfrp_chain(params, pack): 本切片的活动分支（M0=0、ψf∈[0,1]）链值。
fn cfrp_chain(params: &JsonValue, pack: &JsonValue) -> Result<CfrpChain, OrganError> {
    let b = number(pval(params, "b"), "params.b")?;
    let h = number(pval(params, "h"), "params.h")?;
    let fc = number(pval(params, "fc"), "params.fc")?;
    let as_area = number(pval(params, "As"), "params.As")?;
    let fy = number(pval(params, "fy"), "params.fy")?;
    let afe = number(pval(params, "Afe"), "params.Afe")?;
    let m0 = number(pval(params, "M0"), "params.M0")?;
    let m = number(pval(params, "M"), "params.M")?;
    let ff = number(pval(params, "ff"), "params.ff")?;
    let ef = number(pval(params, "ef"), "params.ef")?;
    let as_ = number(pval(params, "as"), "params.as")?;
    let xi_b = number(pval(params, "xi_b"), "params.xi_b")?;
    if m0 != 0.0 {
        return Err(contract("本切片 book_line 只支持 M0=0 一次受力分支"));
    }
    let alpha1 = number(
        &params
            .get("alpha1")
            .cloned()
            .unwrap_or(JsonValue::Float(1.0)),
        "params.alpha1",
    )?;
    let asc = number(
        &params.get("Asc").cloned().unwrap_or(JsonValue::Float(0.0)),
        "params.Asc",
    )?;
    let ap = number(
        &params.get("ap").cloned().unwrap_or(JsonValue::Float(0.0)),
        "params.ap",
    )?;
    let fyp = number(
        &params.get("fyp").cloned().unwrap_or(JsonValue::Float(fy)),
        "params.fyp",
    )?;
    let eps_cu = constant_f64(pack, "eps_cu");

    let h0 = h - as_;
    if h0 <= 0.0 {
        return Err(ve(format!("几何参数无效：h−as={} ≤ 0", py_float_repr(h0))));
    }
    let a_fc_b = alpha1 * fc * b;
    let t_net = fy * as_area - fyp * asc;
    let k_coupling = ff * afe / ef;
    let f_full = ff * afe;
    let b_coef = t_net - k_coupling * (eps_cu + 0.0);
    let c_coef = 0.8 * k_coupling * eps_cu * h;
    let disc = b_coef * b_coef + 4.0 * a_fc_b * c_coef;
    let x_uncapped = (b_coef + disc.sqrt()) / (2.0 * a_fc_b);
    let eps_design = f_full / k_coupling;
    let psi_raw = (0.8 * eps_cu * h / x_uncapped - eps_cu) / eps_design;
    let (x, psi_f) = solve_flexure_x(a_fc_b, t_net, k_coupling, 0.0, h, f_full, eps_cu);
    let mu = a_fc_b * x * (h - x / 2.0) + fyp * asc * (h - ap) - fy * as_area * (h - h0);
    let mu_knm = mu / 1.0e6;
    let x0 = t_net / a_fc_b;
    let mu0 = a_fc_b * x0 * (h0 - x0 / 2.0) + fyp * asc * (h0 - ap);
    let increase = mu_knm / (mu0 / 1.0e6) - 1.0;
    Ok(CfrpChain {
        eps_cu,
        h0,
        a_fc_b,
        t_net,
        k_coupling,
        f_full,
        b_coef,
        c_coef,
        x_uncapped,
        eps_design,
        psi_raw,
        x,
        psi_f,
        mu,
        mu_knm,
        x0,
        mu0,
        mu0_knm: mu0 / 1.0e6,
        increase,
        xi_b,
        m,
    })
}

fn cfrp_flexure_line(
    chain: &CfrpChain,
    inputs: &[JsonValue],
    basis: &Basis,
    pack: &JsonValue,
    section_id: &str,
) -> Result<JsonValue, OrganError> {
    let eps_cu = ir_const(
        "eps_cu",
        chain.eps_cu,
        "-",
        "ratio",
        "GB50367-10.2.3-eps_cu",
    );
    let h = ir_cparam("h");
    let x_node = ir_intermediate("x");
    let h0_node = ir_intermediate("h0");
    let a_fc_b_node = ir_convert(
        ir_op(
            "*",
            vec![ir_num(1.0, "-", "ratio"), ir_cparam("fc"), ir_cparam("b")],
        ),
        "kN/m",
        "N/mm",
        1.0,
    );
    let t_net_node = ir_op(
        "-",
        vec![
            ir_op("*", vec![ir_cparam("fy"), ir_cparam("As")]),
            ir_num(0.0, "N", "force"),
        ],
    );
    let k_node = ir_op(
        "/",
        vec![
            ir_op("*", vec![ir_cparam("ff"), ir_cparam("Afe")]),
            ir_cparam("ef"),
        ],
    );
    let f_full_node = ir_op("*", vec![ir_cparam("ff"), ir_cparam("Afe")]);
    let b_coef_node = ir_op(
        "-",
        vec![
            ir_intermediate("t_net"),
            ir_op(
                "*",
                vec![
                    ir_intermediate("k_coupling"),
                    ir_op("+", vec![eps_cu.clone(), ir_num(0.0, "-", "ratio")]),
                ],
            ),
        ],
    );
    let c_coef_node = ir_op(
        "*",
        vec![
            ir_num(0.8, "-", "ratio"),
            ir_intermediate("k_coupling"),
            eps_cu.clone(),
            h.clone(),
        ],
    );
    let b_scaled_node = ir_op(
        "/",
        vec![ir_intermediate("b_coef"), ir_intermediate("a_fc_b")],
    );
    let c_scaled_node = ir_op(
        "/",
        vec![ir_intermediate("c_coef"), ir_intermediate("a_fc_b")],
    );
    let disc_node = ir_op(
        "+",
        vec![
            ir_op(
                "*",
                vec![
                    ir_intermediate("b_coef_scaled"),
                    ir_intermediate("b_coef_scaled"),
                ],
            ),
            ir_op(
                "*",
                vec![ir_num(4.0, "-", "count"), ir_intermediate("c_coef_scaled")],
            ),
        ],
    );
    let x_uncapped_node = ir_op(
        "/",
        vec![
            ir_op(
                "+",
                vec![
                    ir_intermediate("b_coef_scaled"),
                    ir_op(
                        "pow",
                        vec![ir_intermediate("disc"), ir_num(0.5, "-", "ratio")],
                    ),
                ],
            ),
            ir_num(2.0, "-", "count"),
        ],
    );
    let eps_design_node = ir_op(
        "/",
        vec![ir_intermediate("f_full"), ir_intermediate("k_coupling")],
    );
    let psi_raw_node = ir_op(
        "/",
        vec![
            ir_op(
                "-",
                vec![
                    ir_op(
                        "-",
                        vec![
                            ir_op(
                                "/",
                                vec![
                                    ir_op(
                                        "*",
                                        vec![ir_num(0.8, "-", "ratio"), eps_cu.clone(), h.clone()],
                                    ),
                                    ir_intermediate("x_uncapped"),
                                ],
                            ),
                            eps_cu.clone(),
                        ],
                    ),
                    ir_num(0.0, "-", "ratio"),
                ],
            ),
            ir_intermediate("eps_design"),
        ],
    );
    let mu_node = ir_op(
        "-",
        vec![
            ir_op(
                "*",
                vec![
                    ir_intermediate("a_fc_b"),
                    x_node.clone(),
                    ir_op(
                        "-",
                        vec![
                            h.clone(),
                            ir_op("/", vec![x_node.clone(), ir_num(2.0, "-", "count")]),
                        ],
                    ),
                ],
            ),
            ir_op(
                "*",
                vec![
                    ir_cparam("fy"),
                    ir_cparam("As"),
                    ir_op("-", vec![h.clone(), h0_node.clone()]),
                ],
            ),
        ],
    );
    let mu_knm_node = ir_convert(mu_node.clone(), "N.mm", "kN.m", 1.0e-6);

    let scaled_b = chain.b_coef / chain.a_fc_b;
    let scaled_c = chain.c_coef / chain.a_fc_b;
    let disc_value = scaled_b.powf(2.0) + 4.0 * scaled_c;
    let intermediates = JsonValue::Array(vec![
        inter_row(
            "h0",
            "h0",
            ir_op("-", vec![h.clone(), ir_cparam("as")]),
            chain.h0,
            "mm",
            "length",
        ),
        inter_row(
            "a_fc_b",
            "α1·fc0·b",
            a_fc_b_node,
            chain.a_fc_b,
            "N/mm",
            "line_load",
        ),
        inter_row("t_net", "fy0·As0", t_net_node, chain.t_net, "N", "force"),
        inter_row("k_coupling", "k", k_node, chain.k_coupling, "N", "force"),
        inter_row("f_full", "ff·Afe", f_full_node, chain.f_full, "N", "force"),
        inter_row("b_coef", "b", b_coef_node, chain.b_coef, "N", "force"),
        inter_row("c_coef", "c", c_coef_node, chain.c_coef, "N.mm", "moment"),
        inter_row(
            "b_coef_scaled",
            "b/a",
            b_scaled_node,
            scaled_b,
            "mm",
            "length",
        ),
        inter_row(
            "c_coef_scaled",
            "c/a",
            c_scaled_node,
            scaled_c,
            "mm2",
            "area",
        ),
        inter_row("disc", "Δ", disc_node, disc_value, "mm2", "area"),
        inter_row(
            "x_uncapped",
            "x",
            x_uncapped_node,
            chain.x_uncapped,
            "mm",
            "length",
        ),
        inter_row(
            "eps_design",
            "εf_design",
            eps_design_node,
            chain.eps_design,
            "-",
            "ratio",
        ),
        inter_row(
            "psi_raw",
            "ψf,raw",
            psi_raw_node,
            chain.psi_raw,
            "-",
            "ratio",
        ),
        inter_row(
            "x",
            "x",
            ir_intermediate("x_uncapped"),
            chain.x,
            "mm",
            "length",
        ),
        inter_row(
            "psi_f",
            "ψf",
            ir_intermediate("psi_raw"),
            chain.psi_f,
            "-",
            "ratio",
        ),
        inter_row("mu", "Mu", mu_node, chain.mu, "N.mm", "moment"),
    ]);
    let clause_refs: Vec<&str> = CFRP_FLEXURE_REFS.to_vec();
    let mut clause_reviews: Vec<JsonValue> = Vec::new();
    for r in &clause_refs {
        clause_reviews.push(clause_review(pack, basis, cfrp_ref_key(r), r)?);
    }
    let depends_on: Vec<JsonValue> = CFRP_BOOK_PARAMS
        .iter()
        .map(|spec| JsonValue::str(spec.1))
        .collect();
    Ok(JsonValue::obj(vec![
        ("section_id", JsonValue::str(section_id)),
        ("item_id", JsonValue::str("cfrp_flexure")),
        ("title", JsonValue::str("CFRP 布加固梁正截面受弯承载力")),
        ("kind", JsonValue::str("check")),
        ("basis", book_basis(pack, basis, "cfrp.10.2.3")?),
        ("inputs", JsonValue::Array(inputs.to_vec())),
        (
            "formula",
            JsonValue::obj(vec![
                (
                    "readable",
                    JsonValue::str("Mu = α1·fc0·b·x·(h−x/2) + f'y0·A's0·(h−a′) − fy0·As0·(h−h0)；x 由式(10.2.3-2/3)求解，ψf=(0.8εcu·h/x−εcu−εf0)/εf（本算例 εf0=0）"),
                ),
                (
                    "ir",
                    JsonValue::obj(vec![
                        ("kind", JsonValue::str("compare")),
                        ("comparator", JsonValue::str(">=")),
                        ("lhs", mu_knm_node),
                        ("rhs", ir_cparam("M")),
                    ]),
                ),
            ]),
        ),
        ("intermediates", intermediates),
        (
            "result",
            JsonValue::obj(vec![
                ("value", JsonValue::Float(chain.mu_knm)),
                ("unit", JsonValue::str("kN.m")),
                ("dimension", JsonValue::str("moment")),
            ]),
        ),
        (
            "limit",
            JsonValue::obj(vec![
                ("value", JsonValue::Float(chain.m)),
                ("unit", JsonValue::str("kN.m")),
                ("dimension", JsonValue::str("moment")),
                ("comparator", JsonValue::str(">=")),
                (
                    "source",
                    JsonValue::obj(vec![
                        ("kind", JsonValue::str("clause")),
                        ("ref", JsonValue::str("GB50367-2013-10.2.3")),
                    ]),
                ),
            ]),
        ),
        ("ratio", JsonValue::Float(chain.m / chain.mu_knm)),
        ("verdict", JsonValue::str("ok")),
        ("depends_on", JsonValue::Array(depends_on)),
        (
            "clause_refs",
            JsonValue::Array(clause_refs.iter().map(|r| JsonValue::str(*r)).collect()),
        ),
        ("clause_reviews", JsonValue::Array(clause_reviews)),
    ]))
}

fn cfrp_xi_line(
    chain: &CfrpChain,
    inputs: &[JsonValue],
    basis: &Basis,
    pack: &JsonValue,
    section_id: &str,
) -> Result<JsonValue, OrganError> {
    let eps_cu = ir_const(
        "eps_cu",
        chain.eps_cu,
        "-",
        "ratio",
        "GB50367-10.2.3-eps_cu",
    );
    let h = ir_cparam("h");
    let h0_node = ir_intermediate("h0");
    let a_fc_b_node = ir_convert(
        ir_op(
            "*",
            vec![ir_num(1.0, "-", "ratio"), ir_cparam("fc"), ir_cparam("b")],
        ),
        "kN/m",
        "N/mm",
        1.0,
    );
    let t_net_node = ir_op(
        "-",
        vec![
            ir_op("*", vec![ir_cparam("fy"), ir_cparam("As")]),
            ir_num(0.0, "N", "force"),
        ],
    );
    let k_node = ir_op(
        "/",
        vec![
            ir_op("*", vec![ir_cparam("ff"), ir_cparam("Afe")]),
            ir_cparam("ef"),
        ],
    );
    let b_coef_node = ir_op(
        "-",
        vec![
            ir_intermediate("t_net"),
            ir_op(
                "*",
                vec![
                    ir_intermediate("k_coupling"),
                    ir_op("+", vec![eps_cu.clone(), ir_num(0.0, "-", "ratio")]),
                ],
            ),
        ],
    );
    let c_coef_node = ir_op(
        "*",
        vec![
            ir_num(0.8, "-", "ratio"),
            ir_intermediate("k_coupling"),
            eps_cu.clone(),
            h.clone(),
        ],
    );
    let b_scaled_node = ir_op(
        "/",
        vec![ir_intermediate("b_coef"), ir_intermediate("a_fc_b")],
    );
    let c_scaled_node = ir_op(
        "/",
        vec![ir_intermediate("c_coef"), ir_intermediate("a_fc_b")],
    );
    let disc_node = ir_op(
        "+",
        vec![
            ir_op(
                "*",
                vec![
                    ir_intermediate("b_coef_scaled"),
                    ir_intermediate("b_coef_scaled"),
                ],
            ),
            ir_op(
                "*",
                vec![ir_num(4.0, "-", "count"), ir_intermediate("c_coef_scaled")],
            ),
        ],
    );
    let x_uncapped_node = ir_op(
        "/",
        vec![
            ir_op(
                "+",
                vec![
                    ir_intermediate("b_coef_scaled"),
                    ir_op(
                        "pow",
                        vec![ir_intermediate("disc"), ir_num(0.5, "-", "ratio")],
                    ),
                ],
            ),
            ir_num(2.0, "-", "count"),
        ],
    );
    let xi_bf_node = ir_op("*", vec![ir_num(0.85, "-", "ratio"), ir_cparam("xi_b")]);
    let xi_limit_node = ir_op("*", vec![ir_intermediate("xi_bf"), h0_node.clone()]);

    let scaled_b = chain.b_coef / chain.a_fc_b;
    let scaled_c = chain.c_coef / chain.a_fc_b;
    let disc_value = scaled_b.powf(2.0) + 4.0 * scaled_c;
    let xi_bf_value = 0.85 * chain.xi_b;
    let intermediates = JsonValue::Array(vec![
        inter_row(
            "h0",
            "h0",
            ir_op("-", vec![h.clone(), ir_cparam("as")]),
            chain.h0,
            "mm",
            "length",
        ),
        inter_row(
            "a_fc_b",
            "α1·fc0·b",
            a_fc_b_node,
            chain.a_fc_b,
            "N/mm",
            "line_load",
        ),
        inter_row("t_net", "fy0·As0", t_net_node, chain.t_net, "N", "force"),
        inter_row("k_coupling", "k", k_node, chain.k_coupling, "N", "force"),
        inter_row("b_coef", "b", b_coef_node, chain.b_coef, "N", "force"),
        inter_row("c_coef", "c", c_coef_node, chain.c_coef, "N.mm", "moment"),
        inter_row(
            "b_coef_scaled",
            "b/a",
            b_scaled_node,
            scaled_b,
            "mm",
            "length",
        ),
        inter_row(
            "c_coef_scaled",
            "c/a",
            c_scaled_node,
            scaled_c,
            "mm2",
            "area",
        ),
        inter_row("disc", "Δ", disc_node, disc_value, "mm2", "area"),
        inter_row(
            "x_uncapped",
            "x",
            x_uncapped_node,
            chain.x_uncapped,
            "mm",
            "length",
        ),
        inter_row(
            "x",
            "x",
            ir_intermediate("x_uncapped"),
            chain.x,
            "mm",
            "length",
        ),
        inter_row("xi_bf", "ξb,f", xi_bf_node, xi_bf_value, "-", "ratio"),
        inter_row(
            "xi_limit",
            "ξb,f·h0",
            xi_limit_node,
            0.85 * chain.xi_b * chain.h0,
            "mm",
            "length",
        ),
    ]);
    let clause_refs = ["GB50367-2013-10.2.2", "GB50367-2013-10.2.3"];
    let mut clause_reviews: Vec<JsonValue> = Vec::new();
    for r in clause_refs {
        clause_reviews.push(clause_review(pack, basis, cfrp_ref_key(r), r)?);
    }
    let depends_on = [
        "b_width",
        "h_depth",
        "fc_design",
        "as_rebar",
        "fy_rebar",
        "afe_cfrp",
        "ff_cfrp",
        "ef_cfrp",
        "as_cover",
        "xi_b",
    ];
    Ok(JsonValue::obj(vec![
        ("section_id", JsonValue::str(section_id)),
        ("item_id", JsonValue::str("cfrp_xi_limit")),
        ("title", JsonValue::str("CFRP 加固后相对界限受压区高度校核")),
        ("kind", JsonValue::str("check")),
        ("basis", book_basis(pack, basis, "cfrp.10.2.2")?),
        ("inputs", JsonValue::Array(inputs.to_vec())),
        (
            "formula",
            JsonValue::obj(vec![
                (
                    "readable",
                    JsonValue::str("x ≤ ξb,f·h0，ξb,f=0.85ξb；x 由式(10.2.3-2/3)的二次方程自含求解（不引用上游行中间量）"),
                ),
                (
                    "ir",
                    JsonValue::obj(vec![
                        ("kind", JsonValue::str("compare")),
                        ("comparator", JsonValue::str("<=")),
                        ("lhs", ir_intermediate("x")),
                        ("rhs", ir_intermediate("xi_limit")),
                    ]),
                ),
            ]),
        ),
        ("intermediates", intermediates),
        (
            "result",
            JsonValue::obj(vec![
                ("value", JsonValue::Float(chain.x)),
                ("unit", JsonValue::str("mm")),
                ("dimension", JsonValue::str("length")),
            ]),
        ),
        (
            "limit",
            JsonValue::obj(vec![
                (
                    "value",
                    JsonValue::Float(0.85 * chain.xi_b * chain.h0),
                ),
                ("unit", JsonValue::str("mm")),
                ("dimension", JsonValue::str("length")),
                ("comparator", JsonValue::str("<=")),
                (
                    "source",
                    JsonValue::obj(vec![
                        ("kind", JsonValue::str("clause")),
                        ("ref", JsonValue::str("GB50367-2013-10.2.2")),
                    ]),
                ),
            ]),
        ),
        (
            "ratio",
            JsonValue::Float(chain.x / (0.85 * chain.xi_b * chain.h0)),
        ),
        ("verdict", JsonValue::str("ok")),
        (
            "depends_on",
            JsonValue::Array(depends_on.iter().map(|s| JsonValue::str(*s)).collect()),
        ),
        (
            "clause_refs",
            JsonValue::Array(clause_refs.iter().map(|r| JsonValue::str(*r)).collect()),
        ),
        ("clause_reviews", JsonValue::Array(clause_reviews)),
    ]))
}

fn cfrp_capacity_line(
    chain: &CfrpChain,
    inputs: &[JsonValue],
    basis: &Basis,
    pack: &JsonValue,
    section_id: &str,
    flexure_line_key: &str,
) -> Result<JsonValue, OrganError> {
    let h = ir_cparam("h");
    let h0_node = ir_intermediate("h0");
    let a_fc_b_node = ir_convert(
        ir_op(
            "*",
            vec![ir_num(1.0, "-", "ratio"), ir_cparam("fc"), ir_cparam("b")],
        ),
        "kN/m",
        "N/mm",
        1.0,
    );
    let t_net_node = ir_op(
        "-",
        vec![
            ir_op("*", vec![ir_cparam("fy"), ir_cparam("As")]),
            ir_num(0.0, "N", "force"),
        ],
    );
    let x0_node = ir_op(
        "/",
        vec![ir_intermediate("t_net"), ir_intermediate("a_fc_b")],
    );
    let mu0_node = ir_op(
        "*",
        vec![
            ir_intermediate("a_fc_b"),
            ir_intermediate("x0"),
            ir_op(
                "-",
                vec![
                    h0_node.clone(),
                    ir_op("/", vec![ir_intermediate("x0"), ir_num(2.0, "-", "count")]),
                ],
            ),
        ],
    );
    let mu0_knm_node = ir_convert(mu0_node.clone(), "N.mm", "kN.m", 1.0e-6);
    let mu_upstream_node = JsonValue::obj(vec![
        ("kind", JsonValue::str("line")),
        ("line_key", JsonValue::str(flexure_line_key)),
    ]);
    let increase_node = ir_op(
        "-",
        vec![
            ir_op(
                "/",
                vec![mu_upstream_node.clone(), ir_intermediate("mu0_knm")],
            ),
            ir_num(1.0, "-", "ratio"),
        ],
    );
    let inc_limit = constant_f64(pack, "capacity_increase_max");
    let limit_node = ir_const(
        "capacity_increase_max",
        inc_limit,
        "-",
        "ratio",
        "GB50367-10.2.10-limit",
    );

    let intermediates = JsonValue::Array(vec![
        inter_row(
            "h0",
            "h0",
            ir_op("-", vec![h.clone(), ir_cparam("as")]),
            chain.h0,
            "mm",
            "length",
        ),
        inter_row(
            "a_fc_b",
            "α1·fc0·b",
            a_fc_b_node,
            chain.a_fc_b,
            "N/mm",
            "line_load",
        ),
        inter_row("t_net", "fy0·As0", t_net_node, chain.t_net, "N", "force"),
        inter_row("x0", "x0", x0_node, chain.x0, "mm", "length"),
        inter_row("mu0", "Mu0", mu0_node, chain.mu0, "N.mm", "moment"),
        inter_row(
            "mu0_knm",
            "Mu0(kN·m)",
            mu0_knm_node,
            chain.mu0_knm,
            "kN.m",
            "moment",
        ),
        inter_row(
            "mu_upstream",
            "Mu",
            mu_upstream_node,
            chain.mu_knm,
            "kN.m",
            "moment",
        ),
        inter_row(
            "increase",
            "ΔMu/Mu0",
            increase_node.clone(),
            chain.increase,
            "-",
            "ratio",
        ),
    ]);
    let clause_refs = ["GB50367-2013-10.2.10", "GB50367-2013-10.2.3"];
    let mut clause_reviews: Vec<JsonValue> = Vec::new();
    for r in clause_refs {
        clause_reviews.push(clause_review(pack, basis, cfrp_ref_key(r), r)?);
    }
    let depends_on = [
        flexure_line_key,
        "b_width",
        "h_depth",
        "fc_design",
        "as_rebar",
        "fy_rebar",
        "afe_cfrp",
        "ff_cfrp",
        "ef_cfrp",
        "as_cover",
        "m_design",
    ];
    Ok(JsonValue::obj(vec![
        ("section_id", JsonValue::str(section_id)),
        ("item_id", JsonValue::str("cfrp_capacity_increase")),
        ("title", JsonValue::str("CFRP 受弯承载力提高幅度校核")),
        ("kind", JsonValue::str("check")),
        ("basis", book_basis(pack, basis, "cfrp.10.2.10")?),
        ("inputs", JsonValue::Array(inputs.to_vec())),
        (
            "formula",
            JsonValue::obj(vec![
                (
                    "readable",
                    JsonValue::str("提高幅度 = Mu/Mu0 − 1 ≤ 40%；Mu 引用上游 cfrp_flexure 行结果，Mu0 由原截面 x0 链本地重算"),
                ),
                (
                    "ir",
                    JsonValue::obj(vec![
                        ("kind", JsonValue::str("compare")),
                        ("comparator", JsonValue::str("<=")),
                        ("lhs", increase_node),
                        ("rhs", limit_node),
                    ]),
                ),
            ]),
        ),
        ("intermediates", intermediates),
        (
            "result",
            JsonValue::obj(vec![
                ("value", JsonValue::Float(chain.increase)),
                ("unit", JsonValue::str("-")),
                ("dimension", JsonValue::str("ratio")),
            ]),
        ),
        (
            "limit",
            JsonValue::obj(vec![
                ("value", JsonValue::Float(inc_limit)),
                ("unit", JsonValue::str("-")),
                ("dimension", JsonValue::str("ratio")),
                ("comparator", JsonValue::str("<=")),
                (
                    "source",
                    JsonValue::obj(vec![
                        ("kind", JsonValue::str("constant")),
                        (
                            "ref",
                            JsonValue::str("GB50367-2013-10.2.10/capacity_increase_max"),
                        ),
                    ]),
                ),
            ]),
        ),
        ("ratio", JsonValue::Float(chain.increase / inc_limit)),
        ("verdict", JsonValue::str("ok")),
        (
            "depends_on",
            JsonValue::Array(depends_on.iter().map(|s| JsonValue::str(*s)).collect()),
        ),
        (
            "clause_refs",
            JsonValue::Array(clause_refs.iter().map(|r| JsonValue::str(*r)).collect()),
        ),
        ("clause_reviews", JsonValue::Array(clause_reviews)),
    ]))
}

fn cfrp_secondary_line(
    inputs: &[JsonValue],
    basis: &Basis,
    pack: &JsonValue,
    section_id: &str,
) -> Result<JsonValue, OrganError> {
    let clause_refs = ["GB50367-2013-10.2.8"];
    let mut clause_reviews: Vec<JsonValue> = Vec::new();
    for r in clause_refs {
        clause_reviews.push(clause_review(pack, basis, cfrp_ref_key(r), r)?);
    }
    let depends_on = ["m0_preload", "es_rebar", "as_rebar", "h_depth"];
    Ok(JsonValue::obj(vec![
        ("section_id", JsonValue::str(section_id)),
        ("item_id", JsonValue::str("cfrp_secondary_strain")),
        ("title", JsonValue::str("二次受力滞后应变说明")),
        ("kind", JsonValue::str("narrative")),
        ("basis", book_basis(pack, basis, "cfrp.10.2.8")?),
        ("inputs", JsonValue::Array(inputs.to_vec())),
        (
            "formula",
            JsonValue::obj(vec![(
                "readable",
                JsonValue::str("εf0 = αf·M0k/(Es·As·h0)；本算例 M0k=0 → αf=0、εf0=0（activated=false，二次受力未激活）"),
            )]),
        ),
        ("verdict", JsonValue::str("ok")),
        (
            "depends_on",
            JsonValue::Array(depends_on.iter().map(|s| JsonValue::str(*s)).collect()),
        ),
        (
            "clause_refs",
            JsonValue::Array(clause_refs.iter().map(|r| JsonValue::str(*r)).collect()),
        ),
        ("clause_reviews", JsonValue::Array(clause_reviews)),
        (
            "warnings",
            JsonValue::Array(vec![JsonValue::str(
                "activated=false：M0k=0，αf=0，εf0=0（二次受力未激活）",
            )]),
        ),
    ]))
}

/// _scenario_section_map(scenario)
fn scenario_section_map(scenario: &JsonValue) -> Result<Vec<(String, String)>, OrganError> {
    if scenario.as_object().is_none() {
        return Err(contract("book_scenario 必须是对象"));
    }
    let scenario_id = scenario.get("scenario_id");
    let id_ok = matches!(scenario_id, Some(JsonValue::Str(s)) if !util::py_strip(s).is_empty());
    if !id_ok {
        let shown = scenario_id
            .map(util::repr)
            .unwrap_or_else(|| "None".to_string());
        return Err(contract(format!(
            "book_scenario.scenario_id 非法：{}",
            shown
        )));
    }
    let raw = scenario.get("sections");
    let raw = match raw {
        Some(v) if v.as_object().is_some() => v,
        _ => return Err(contract("book_scenario.sections 必须是对象")),
    };
    let mut map: Vec<(String, String)> = Vec::new();
    for base in ["CF-1", "CF-2"] {
        let section_id = raw.get(base);
        let ok = matches!(section_id, Some(JsonValue::Str(s)) if !util::py_strip(s).is_empty());
        if !ok {
            let shown = section_id
                .map(util::repr)
                .unwrap_or_else(|| "None".to_string());
            return Err(contract(format!(
                "book_scenario.sections[{}] 非法：{}",
                base, shown
            )));
        }
        map.push((
            base.to_string(),
            section_id
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        ));
    }
    Ok(map)
}

/// book_line(module_id, params, records, basis, book_params, pack, scenario)
#[allow(clippy::too_many_arguments)]
fn book_line(
    module_id: &str,
    params: &JsonValue,
    records: &[Record],
    basis: &Basis,
    book_params: &JsonValue,
    pack: &JsonValue,
    scenario: Option<&JsonValue>,
) -> Result<Vec<JsonValue>, OrganError> {
    if module_id != "cfrp_beam_flexure" {
        return Err(contract(format!(
            "本切片只为 cfrp_beam_flexure 提供 book_line，得到 {}",
            module_id
        )));
    }
    let section_map: Vec<(String, String)> = match scenario {
        Some(s) if !s.is_null() => scenario_section_map(s)?,
        _ => Vec::new(),
    };
    let section_for = |item_key: &str| -> String {
        let base = cfrp_line_section(item_key);
        section_map
            .iter()
            .find(|(k, _)| k == base)
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| base.to_string())
    };
    let chain = cfrp_chain(params, pack)?;
    let inputs = book_inputs(book_params)?;
    let flexure_section = section_for("cfrp.flexure");
    let flexure = cfrp_flexure_line(&chain, &inputs, basis, pack, &flexure_section)?;
    let flexure_key = format!(
        "{}.{}@{}:{}",
        flexure
            .get("section_id")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
        flexure
            .get("item_id")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
        flexure
            .get("basis")
            .and_then(|b| b.get("code"))
            .and_then(|v| v.as_str())
            .unwrap_or(""),
        flexure
            .get("basis")
            .and_then(|b| b.get("clause"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
    );
    let secondary_inputs: Vec<JsonValue> = inputs
        .iter()
        .filter(|item| {
            matches!(
                item.get("param_id").and_then(|v| v.as_str()),
                Some("m0_preload") | Some("es_rebar") | Some("as_rebar") | Some("h_depth")
            )
        })
        .cloned()
        .collect();
    let lines: Vec<JsonValue> = vec![
        flexure,
        cfrp_xi_line(&chain, &inputs, basis, pack, &section_for("cfrp.xi-limit"))?,
        cfrp_capacity_line(
            &chain,
            &inputs,
            basis,
            pack,
            &section_for("cfrp.capacity-increase"),
            &flexure_key,
        )?,
        cfrp_secondary_line(
            &secondary_inputs,
            basis,
            pack,
            &section_for("cfrp.secondary-strain"),
        )?,
    ];
    let alias_items = [
        "cfrp.flexure",
        "cfrp.xi-limit",
        "cfrp.capacity-increase",
        "cfrp.secondary-strain",
    ];
    let mut out: Vec<JsonValue> = Vec::new();
    for line in lines {
        let line_item = line
            .get("item_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let record_item = alias_items
            .iter()
            .find(|key| cfrp_item_alias(key) == Some(line_item.as_str()))
            .copied();
        let rec = record_item.and_then(|key| records.iter().rev().find(|r| r.key == key));
        let rec = match rec {
            Some(r) => r,
            None => {
                return Err(contract(format!(
                    "book_line 缺对应的器官记录：{}",
                    line_item
                )))
            }
        };
        let mapped = if rec.verdict == "ok" {
            "ok"
        } else {
            "rejected"
        };
        let line_verdict = line.get("verdict").and_then(|v| v.as_str()).unwrap_or("");
        if line_verdict != mapped {
            return Err(contract(format!(
                "book_line.verdict 与器官记录不一致：{}",
                line_item
            )));
        }
        let mut line = line;
        line.set("verdict", JsonValue::str(mapped));
        out.push(line);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 器官入口
// ---------------------------------------------------------------------------
pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if subject.as_object().is_none() {
        return Err(ve("subject 必须是 JSON 对象"));
    }
    let mode = text(require(subject, "mode", "subject")?, "subject.mode")?;
    if !MODES.contains(&mode.as_str()) {
        return Err(ve(format!(
            "subject.mode 非法：{}（允许 {}）",
            py_repr_str(&mode),
            MODES.join("/")
        )));
    }
    let case_id = text(require(subject, "case_id", "subject")?, "subject.case_id")?;
    let pack = data();
    if mode == MODE_CALC {
        let calc = require(subject, "calc", "subject")?;
        let module_id = text(require(calc, "module", "calc")?, "calc.module")?;
        let params = require(calc, "params", "calc")?;
        let records = run_calc(&module_id, params, basis, pack)?;
        let book_params = calc.get("book_params").filter(|v| !v.is_null());
        if let Some(book_params) = book_params {
            let scenario = calc.get("book_scenario");
            let lines = book_line(
                &module_id,
                params,
                &records,
                basis,
                book_params,
                pack,
                scenario,
            )?;
            let mut output: Vec<Record> = Vec::new();
            for mut rec in records {
                let alias = cfrp_item_alias(&rec.key);
                let line = alias.and_then(|a| {
                    lines
                        .iter()
                        .find(|l| l.get("item_id").and_then(|v| v.as_str()) == Some(a))
                });
                let line = match line {
                    Some(l) => l.clone(),
                    None => return Err(contract(format!("器官记录缺 book_line：{}", rec.key))),
                };
                rec.set_evidence("book_line", line);
                output.push(rec);
            }
            return Ok(output);
        }
        return Ok(records);
    }
    if mode == MODE_SCHEME {
        let raw_scheme = require(subject, "scheme", "subject")?;
        let card = make_card(raw_scheme, &case_id)?;
        return run_scheme(&card, basis, pack);
    }
    let answers = require(subject, "checklist", "subject")?;
    run_checklist(answers, basis, pack)
}

/// 默认条文库：直接取器官 data 的 clauses（去重，text 用 topic）。
pub fn default_basis() -> Result<Basis, OrganError> {
    let pack = data();
    let empty: &[(String, JsonValue)] = &[];
    let entries = pack
        .get("clauses")
        .and_then(|c| c.as_object())
        .unwrap_or(empty)
        .to_vec();
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut clauses: Vec<JsonValue> = Vec::new();
    for (_key, entry) in entries {
        let version = entry.get("version").cloned().unwrap_or(JsonValue::Null);
        if !version.truthy() {
            let code = entry
                .get("code")
                .map(py_str)
                .unwrap_or_else(|| "None".to_string());
            let clause = entry
                .get("clause")
                .map(py_str)
                .unwrap_or_else(|| "None".to_string());
            return Err(contract(format!("条款 {} {} 缺 version", code, clause)));
        }
        let code = entry
            .get("code")
            .map(py_str)
            .unwrap_or_else(|| "None".to_string());
        let clause = entry
            .get("clause")
            .map(py_str)
            .unwrap_or_else(|| "None".to_string());
        let key = (code.clone(), clause.clone());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let topic = entry
            .get("topic")
            .filter(|v| v.truthy())
            .map(py_str)
            .unwrap_or_default();
        clauses.push(JsonValue::obj(vec![
            ("code", JsonValue::str(code)),
            ("clause", JsonValue::str(clause)),
            ("version", version),
            ("text", JsonValue::str(topic)),
        ]));
    }
    let json = JsonValue::obj(vec![
        (
            "version",
            JsonValue::str(format!("member-strengthening-{}", VERSION)),
        ),
        ("clauses", JsonValue::Array(clauses)),
    ]);
    Basis::from_clauses_json(&json)
}
