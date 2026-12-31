//! Organ: formwork-scaffold — 1:1 port of
//! src/speccalc/engines/formwork_scaffold.py on top of organ-core.
//!
//! Modes: calc (M-1..M-6), grade, review; M-1 carries evidence["book_line"].

use crate::util::{contract, fmt_strip, py_strip, ve};
use organ_core::basis::{Basis, ClauseRef};
use organ_core::exit::OrganError;
use organ_core::json::{parse, py_float_repr, py_repr_str, py_str, JsonValue};
use organ_core::ledger::{Record, SPECCALC};
use organ_core::num::py_format_fixed;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

pub const SLUG: &str = "formwork-scaffold";
pub const VERSION: &str = "0.1.0";
pub const SUMMARY: &str =
    "脚手架与模板支架：JGJ 130/162 验算 + 危大分级 + 构造限值核查 + 两张皮一致性";
pub const INPUT_FIELDS: &[&str] = &["mode", "case_id"];

const DATA_JSON: &str = include_str!("../../data/formwork-scaffold.json");

const MODE_CALC: &str = "calc";
const MODE_GRADE: &str = "grade";
const MODE_REVIEW: &str = "review";
const MODES: &[&str] = &[MODE_CALC, MODE_GRADE, MODE_REVIEW];
const LEVELS: &[&str] = &["none", "weida", "chaoguimo"];

const WALL_TIES: &[&str] = &["two_step_three_span", "three_step_three_span"];
const PIPE_SPECS: &[&str] = &["48.3x3.6"];
const SCAFFOLD_STATES: &[&str] = &["enclosed_net", "semi_enclosed", "open"];

const CODE_TEXT_WARNING: &str = "code_text_authenticity 未检查：basis.text 为公式摘要，不是规范逐字原文；structural_safety / engineering_judgement 不在本册证明范围。";

// ---------------------------------------------------------------------------
// Frozen data pack + tiny helpers
// ---------------------------------------------------------------------------
fn data() -> &'static JsonValue {
    static DATA: OnceLock<JsonValue> = OnceLock::new();
    DATA.get_or_init(|| parse(DATA_JSON).expect("formwork-scaffold.json must parse"))
}

fn null_ref() -> &'static JsonValue {
    static NULL: JsonValue = JsonValue::Null;
    &NULL
}

fn getv<'a>(v: &'a JsonValue, key: &str) -> &'a JsonValue {
    match v.get(key) {
        Some(x) => x,
        None => null_ref(),
    }
}

fn get_nonnull<'a>(v: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    match v.get(key) {
        None | Some(JsonValue::Null) => None,
        Some(x) => Some(x),
    }
}

fn eq_str(v: &JsonValue, s: &str) -> bool {
    matches!(v, JsonValue::Str(x) if x == s)
}

fn has_key(v: &JsonValue, key: &str) -> bool {
    matches!(v, JsonValue::Object(pairs) if pairs.iter().any(|(k, _)| k == key))
}

fn set_field(fields: &mut Vec<(String, JsonValue)>, key: &str, value: JsonValue) {
    if let Some(slot) = fields.iter_mut().find(|(k, _)| k == key) {
        slot.1 = value;
    } else {
        fields.push((key.to_string(), value));
    }
}

fn jstr<S: Into<String>>(s: S) -> JsonValue {
    JsonValue::Str(s.into())
}

fn jf(x: f64) -> JsonValue {
    JsonValue::Float(x)
}

fn jarr_strs(items: &[&str]) -> JsonValue {
    JsonValue::Array(
        items
            .iter()
            .map(|s| JsonValue::Str((*s).to_string()))
            .collect(),
    )
}

fn fnum(v: &JsonValue, key: &str) -> f64 {
    v.get(key)
        .and_then(|x| x.as_f64())
        .unwrap_or_else(|| panic!("missing numeric field {key}"))
}

fn sstr(v: &JsonValue, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// CPython x ** y calls libm pow; keep LLVM from strength-reducing
/// pow(x, 2.0) into x * x (they can differ in the last bit).
fn py_pow(x: f64, y: f64) -> f64 {
    x.powf(std::hint::black_box(y))
}

/// Python _fmt: ("%.4f" % float(value)).rstrip("0").rstrip(".").
fn fmt4(value: f64) -> String {
    fmt_strip(value, 4)
}

/// Python _num: same as _fmt but falls back to "0" when empty.
fn num_fmt(value: f64) -> String {
    let text = fmt4(value);
    if text.is_empty() {
        "0".to_string()
    } else {
        text
    }
}

/// Python float(value) for JSON values; None when Python raises.
fn float_json(v: &JsonValue) -> Option<f64> {
    match v {
        JsonValue::Int(i) => Some(*i as f64),
        JsonValue::BigInt(s) => s.parse::<f64>().ok(),
        JsonValue::Float(f) => Some(*f),
        JsonValue::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        JsonValue::Str(s) => {
            let t = py_strip(s);
            if t.is_empty() {
                None
            } else {
                t.parse::<f64>().ok()
            }
        }
        _ => None,
    }
}

fn as_float_req(v: &JsonValue) -> Result<f64, OrganError> {
    float_json(v).ok_or_else(|| ve(format!("could not convert {} to float", v.py_repr())))
}

/// Python int(value) for JSON values (truncates floats, parses strings).
fn int_json(v: &JsonValue) -> Option<i64> {
    match v {
        JsonValue::Int(i) => Some(*i),
        JsonValue::BigInt(s) => s.parse::<i64>().ok(),
        JsonValue::Float(f) => {
            if f.is_finite() {
                Some(f.trunc() as i64)
            } else {
                None
            }
        }
        JsonValue::Bool(b) => Some(if *b { 1 } else { 0 }),
        JsonValue::Str(s) => py_strip(s).parse::<i64>().ok(),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 通用校验
// ---------------------------------------------------------------------------
fn require_field<'a>(
    mapping: &'a JsonValue,
    key: &str,
    where_: &str,
) -> Result<&'a JsonValue, OrganError> {
    match mapping {
        JsonValue::Object(pairs) => match pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v) {
            Some(v) if !v.is_null() => Ok(v),
            _ => Err(ve(format!("{} 缺少必填字段：{}", where_, key))),
        },
        _ => Err(ve(format!("{} 必须是对象", where_))),
    }
}

fn text_field(value: &JsonValue, where_: &str) -> Result<String, OrganError> {
    if value.is_null() {
        return Err(ve(format!("{} 不能为空", where_)));
    }
    let s = py_str(value);
    if py_strip(&s).is_empty() {
        return Err(ve(format!("{} 不能为空", where_)));
    }
    Ok(s)
}

fn number_val(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    let n = match value {
        JsonValue::Int(i) => *i as f64,
        JsonValue::BigInt(s) => s.parse::<f64>().unwrap_or(f64::INFINITY),
        JsonValue::Float(f) => *f,
        _ => return Err(ve(format!("{} 必须是数值：{}", where_, value.py_repr()))),
    };
    if !n.is_finite() {
        return Err(ve(format!(
            "{} 必须是有限数值：{}",
            where_,
            py_float_repr(n)
        )));
    }
    Ok(n)
}

fn positive(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    let n = number_val(value, where_)?;
    if n <= 0.0 {
        return Err(ve(format!("{} 必须为正：{}", where_, py_float_repr(n))));
    }
    Ok(n)
}

fn non_negative(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    let n = number_val(value, where_)?;
    if n < 0.0 {
        return Err(ve(format!("{} 不得为负：{}", where_, py_float_repr(n))));
    }
    Ok(n)
}

fn enum_str(value: &JsonValue, where_: &str, allowed: &[&str]) -> Result<String, OrganError> {
    if let JsonValue::Str(s) = value {
        if allowed.contains(&s.as_str()) {
            return Ok(s.clone());
        }
    }
    let list = allowed
        .iter()
        .map(|a| py_repr_str(a))
        .collect::<Vec<_>>()
        .join(", ");
    Err(ve(format!(
        "{} 须为 [{}] 之一，得到 {}",
        where_,
        list,
        value.py_repr()
    )))
}

// ---------------------------------------------------------------------------
// 查表（表A.0.6 / 表A.0.1 / 表5.2.8 / 表A.0.5）
// ---------------------------------------------------------------------------
fn phi_table() -> &'static HashMap<i64, f64> {
    static TABLE: OnceLock<HashMap<i64, f64>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut out: HashMap<i64, f64> = HashMap::new();
        let rows = getv(getv(getv(data(), "tables"), "phi"), "rows");
        if let JsonValue::Object(pairs) = rows {
            for (row, values) in pairs {
                let base: i64 = row.parse().expect("phi row key must be int");
                if let JsonValue::Array(vals) = values {
                    for (offset, value) in vals.iter().enumerate() {
                        out.insert(base + offset as i64, value.as_f64().expect("phi value"));
                    }
                }
            }
        }
        out
    })
}

#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn phi_of(lam: f64) -> Result<f64, OrganError> {
    if !(lam > 0.0) {
        return Err(ve(format!(
            "长细比 λ 必须为正数，得到 {}",
            py_float_repr(lam)
        )));
    }
    let phi = getv(getv(data(), "tables"), "phi");
    let max_lambda = fnum(phi, "max_lambda");
    if lam <= max_lambda {
        let key = lam.ceil() as i64;
        return phi_table()
            .get(&key)
            .copied()
            .ok_or_else(|| ve(format!("φ 表缺档：λ={}", key)));
    }
    let numerator = fnum(phi, "over_250_numerator");
    Ok(numerator / (lam * lam))
}

fn interp_1d(xs: &[f64], ys: &[f64], x: f64, eps: f64) -> Result<f64, OrganError> {
    if x < xs[0] - eps || x > xs[xs.len() - 1] + eps {
        return Err(ve(format!(
            "值 {} 超出查表域 [{}, {}]",
            py_float_repr(x),
            py_float_repr(xs[0]),
            py_float_repr(xs[xs.len() - 1])
        )));
    }
    for index in 0..xs.len() - 1 {
        let (x0, x1) = (xs[index], xs[index + 1]);
        if x0 - eps <= x && x <= x1 + eps {
            if x1 == x0 {
                return Ok(ys[index]);
            }
            let ratio = (x - x0) / (x1 - x0);
            return Ok(ys[index] + ratio * (ys[index + 1] - ys[index]));
        }
    }
    Ok(ys[ys.len() - 1])
}

fn eps_const() -> f64 {
    fnum(getv(data(), "constants"), "eps")
}

fn float_list(v: &JsonValue) -> Vec<f64> {
    match v {
        JsonValue::Array(items) => items
            .iter()
            .map(|x| x.as_f64().expect("float list"))
            .collect(),
        _ => Vec::new(),
    }
}

fn gk_of(h: f64, la: f64, rows: &str) -> Result<f64, OrganError> {
    let eps = eps_const();
    let table = getv(getv(data(), "tables"), "gk");
    if rows != "single" && rows != "double" {
        return Err(ve(format!(
            "脚手架排数须为 single/double，得到 {}",
            py_repr_str(rows)
        )));
    }
    if !(h > 0.0 && la > 0.0) {
        return Err(ve(format!(
            "步距/纵距必须为正数，得到 h={} la={}",
            py_float_repr(h),
            py_float_repr(la)
        )));
    }
    let h_rows = float_list(getv(table, "h_rows"));
    let la_cols = float_list(getv(table, "la_cols"));
    if h < h_rows[0] - eps || h > h_rows[h_rows.len() - 1] + eps {
        return Err(ve(format!(
            "步距 {} 超出表A.0.1 域 [{}, {}]",
            py_float_repr(h),
            py_float_repr(h_rows[0]),
            py_float_repr(h_rows[h_rows.len() - 1])
        )));
    }
    if la < la_cols[0] - eps || la > la_cols[la_cols.len() - 1] + eps {
        return Err(ve(format!(
            "纵距 {} 超出表A.0.1 域 [{}, {}]",
            py_float_repr(la),
            py_float_repr(la_cols[0]),
            py_float_repr(la_cols[la_cols.len() - 1])
        )));
    }
    let matrix = getv(table, rows);
    let mut column_values: Vec<f64> = Vec::new();
    for la_key in &la_cols {
        let la_key_str = py_float_repr(*la_key);
        let mut ys: Vec<f64> = Vec::new();
        for hh in &h_rows {
            let hh_str = py_float_repr(*hh);
            let cell = getv(getv(matrix, &hh_str), &la_key_str);
            ys.push(
                cell.as_f64()
                    .unwrap_or_else(|| panic!("gk table missing h={hh_str} la={la_key_str}")),
            );
        }
        column_values.push(interp_1d(&h_rows, &ys, h, eps)?);
    }
    interp_1d(&la_cols, &column_values, la, eps)
}

fn mu_of(rows: &str, wall_tie: &str, lb: f64) -> Result<f64, OrganError> {
    let eps = eps_const();
    let table = getv(getv(data(), "tables"), "mu");
    if !has_key(table, rows) {
        return Err(ve(format!(
            "脚手架排数须为 single/double，得到 {}",
            py_repr_str(rows)
        )));
    }
    if wall_tie != "two_step_three_span" && wall_tie != "three_step_three_span" {
        return Err(ve(format!("连墙件布置非法：{}", py_repr_str(wall_tie))));
    }
    if rows == "single" {
        if lb > 1.50 + eps {
            return Err(ve(format!(
                "单排架立杆横距 ≤1.50m（表5.2.8），得到 {}",
                py_float_repr(lb)
            )));
        }
        return Ok(fnum(getv(getv(table, "single"), "1.5"), wall_tie));
    }
    if let JsonValue::Object(entries) = getv(table, "double") {
        for (key, entry) in entries {
            let kf: f64 = key.parse().unwrap_or(f64::NAN);
            if (lb - kf).abs() < eps {
                return Ok(fnum(entry, wall_tie));
            }
        }
    }
    let mut keys: Vec<f64> = match getv(table, "double") {
        JsonValue::Object(entries) => entries
            .iter()
            .filter_map(|(k, _)| k.parse::<f64>().ok())
            .collect(),
        _ => Vec::new(),
    };
    keys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let list = format!(
        "[{}]",
        keys.iter()
            .map(|k| py_float_repr(*k))
            .collect::<Vec<_>>()
            .join(", ")
    );
    Err(ve(format!(
        "双排架立杆横距 {} 不在表5.2.8 离散档 {} 内（无插值注，须取表档值）",
        py_float_repr(lb),
        list
    )))
}

fn wind_phi_a05(h: f64, la: f64) -> Result<f64, OrganError> {
    let eps = eps_const();
    let table = getv(getv(data(), "tables"), "wind_phi_a05");
    let h_rows = float_list(getv(table, "h_rows"));
    let la_cols = float_list(getv(table, "la_cols"));
    for (index, h_key) in h_rows.iter().enumerate() {
        if (h - h_key).abs() < eps {
            for (column, la_key) in la_cols.iter().enumerate() {
                if (la - la_key).abs() < eps {
                    let matrix = getv(table, "matrix");
                    let row = matrix.get_idx(index).expect("wind matrix row");
                    let cell = row.get_idx(column).expect("wind matrix cell");
                    return Ok(cell.as_f64().expect("wind matrix value"));
                }
            }
            return Err(ve(format!("纵距 {} 不在表A.0.5 列档内", py_float_repr(la))));
        }
    }
    Err(ve(format!("步距 {} 不在表A.0.5 行档内", py_float_repr(h))))
}

// ---------------------------------------------------------------------------
// 规则包视图
// ---------------------------------------------------------------------------
struct Rules;
static PACK: Rules = Rules;

impl Rules {
    fn constants(&self) -> &'static JsonValue {
        getv(data(), "constants")
    }
    #[allow(dead_code)]
    fn tables(&self) -> &'static JsonValue {
        getv(data(), "tables")
    }
    fn grading(&self) -> &'static JsonValue {
        getv(data(), "grading")
    }
    fn checks(&self) -> &'static JsonValue {
        getv(data(), "checks")
    }
    fn consistency(&self) -> &'static JsonValue {
        getv(data(), "consistency")
    }
    fn thresholds(&self) -> &'static JsonValue {
        getv(data(), "thresholds")
    }

    fn threshold(&self, threshold_id: &str) -> Result<&'static JsonValue, OrganError> {
        let entry = match self.thresholds().get(threshold_id) {
            None | Some(JsonValue::Null) => {
                return Err(contract(format!("规则包缺阈值条目：{}", threshold_id)))
            }
            Some(v) => v,
        };
        let status_ok = entry.get("status").and_then(|v| v.as_str()) == Some("已核对");
        if !status_ok {
            let shown = entry
                .get("status")
                .map(py_str)
                .unwrap_or_else(|| "None".to_string());
            return Err(contract(format!(
                "阈值 {} status={}，不得进入计算路径",
                threshold_id, shown
            )));
        }
        Ok(entry)
    }

    fn threshold_value(&self, threshold_id: &str) -> Result<f64, OrganError> {
        let entry = self.threshold(threshold_id)?;
        let value = getv(entry, "value");
        if value.as_object().is_some() {
            return Err(contract(format!(
                "阈值 {} 是分支/结构值，须按键取用",
                threshold_id
            )));
        }
        as_float_req(value)
    }

    fn clause(&self, key: &str) -> Result<&'static JsonValue, OrganError> {
        match getv(data(), "clauses").get(key) {
            Some(v) => Ok(v),
            None => Err(contract(format!("规则包缺条款键：{}", key))),
        }
    }

    fn rule_ref(&self, basis: &Basis, key: &str) -> Result<ClauseRef, OrganError> {
        let entry = self.clause(key)?;
        let code = py_str(getv(entry, "code"));
        let clause = py_str(getv(entry, "clause"));
        basis.clause_ref(&code, &clause)
    }
}

fn section_props() -> Result<(f64, f64, f64, f64), OrganError> {
    let value = getv(PACK.threshold("T-JGJ130-section-props")?, "value");
    Ok((
        fnum(value, "A_mm2"),
        fnum(value, "I_mm4"),
        fnum(value, "W_mm3"),
        fnum(value, "i_mm"),
    ))
}

fn steel_f130() -> Result<f64, OrganError> {
    PACK.threshold_value("T-JGJ130-steel-design")
}

fn steel_f162() -> Result<f64, OrganError> {
    PACK.threshold_value("T-JGJ162-steel-design")
}

fn coupler_rc() -> Result<f64, OrganError> {
    let value = getv(PACK.threshold("T-JGJ130-coupler-capacity")?, "value");
    Ok(fnum(value, "直角扣件抗滑"))
}

fn tie_n0(rows: &str) -> Result<f64, OrganError> {
    let value = getv(PACK.threshold("T-JGJ130-tie-N0")?, "value");
    let key = if rows == "single" {
        "单排架"
    } else {
        "双排架"
    };
    Ok(fnum(value, key))
}

fn partial_factors_130() -> Result<(f64, f64, f64), OrganError> {
    let value = getv(PACK.threshold("T-JGJ130-partial-factors")?, "value");
    Ok((
        fnum(value, "永久荷载"),
        fnum(value, "可变荷载"),
        fnum(value, "挠度标准组合"),
    ))
}

fn gamma0_162() -> Result<f64, OrganError> {
    let value = getv(PACK.threshold("T-JGJ162-partial-factors")?, "value");
    Ok(fnum(value, "结构重要性系数γ0"))
}

// ---------------------------------------------------------------------------
// 参数卡校验（与旧仓 CardError 同口径：非法即拒收 → 退出码 2）
// ---------------------------------------------------------------------------
fn loads_of(card: &JsonValue) -> Result<&JsonValue, OrganError> {
    let loads = require_field(card, "loads", "荷载参数")?;
    if loads.as_object().is_none() {
        return Err(ve(format!("loads 须为对象，得到 {}", loads.py_repr())));
    }
    Ok(loads)
}

fn board_layers(loads: &JsonValue) -> Result<i64, OrganError> {
    let raw = loads
        .get("board_layers")
        .cloned()
        .unwrap_or(JsonValue::Int(0));
    match &raw {
        JsonValue::Int(i) if *i >= 0 => Ok(*i),
        JsonValue::BigInt(s) => match s.parse::<i64>() {
            Ok(v) if v >= 0 => Ok(v),
            _ => Err(ve(format!(
                "loads.board_layers 须为非负整数，得到 {}",
                raw.py_repr()
            ))),
        },
        _ => Err(ve(format!(
            "loads.board_layers 须为非负整数，得到 {}",
            raw.py_repr()
        ))),
    }
}

fn scaffold_loads(
    loads: &JsonValue,
    live_where: &str,
    live_positive: bool,
) -> Result<JsonValue, OrganError> {
    let mut pairs: Vec<(String, JsonValue)> = Vec::new();
    let gk = match get_nonnull(loads, "gk_struct_kN_per_m") {
        Some(v) => jf(positive(v, "loads.gk_struct_kN_per_m")?),
        None => JsonValue::Null,
    };
    pairs.push(("gk_struct_kN_per_m".to_string(), gk));
    let board_v = loads.get("board_kN_per_m2").cloned().unwrap_or(jf(0.0));
    let board = non_negative(&board_v, "loads.board_kN_per_m2")?;
    pairs.push(("board_kN_per_m2".to_string(), jf(board)));
    let layers = board_layers(loads)?;
    pairs.push(("board_layers".to_string(), JsonValue::Int(layers)));
    let rail_v = loads.get("rail_kN_per_m").cloned().unwrap_or(jf(0.0));
    let rail = non_negative(&rail_v, "loads.rail_kN_per_m")?;
    pairs.push(("rail_kN_per_m".to_string(), jf(rail)));
    let net_v = loads
        .get("safety_net_kN_per_m2")
        .cloned()
        .unwrap_or(jf(0.0));
    let net = non_negative(&net_v, "loads.safety_net_kN_per_m2")?;
    pairs.push(("safety_net_kN_per_m2".to_string(), jf(net)));
    if live_positive {
        let live = positive(
            require_field(loads, "live_kN_per_m2", live_where)?,
            "loads.live_kN_per_m2",
        )?;
        pairs.push(("live_kN_per_m2".to_string(), jf(live)));
    } else {
        let live_v = loads.get("live_kN_per_m2").cloned().unwrap_or(jf(0.0));
        let live = non_negative(&live_v, "loads.live_kN_per_m2")?;
        pairs.push(("live_kN_per_m2".to_string(), jf(live)));
    }
    Ok(JsonValue::Object(pairs))
}

fn common_scaffold(
    card: &JsonValue,
    require_cross: bool,
) -> Result<Vec<(String, JsonValue)>, OrganError> {
    let mut out: Vec<(String, JsonValue)> = Vec::new();
    let category = enum_str(
        getv(card, "category"),
        "category",
        &["coupler_steel_pipe_scaffold"],
    )?;
    out.push(("category".to_string(), jstr(category)));
    let rows = enum_str(
        getv(card, "rows"),
        "rows（单排 single/双排 double）",
        &["single", "double"],
    )?;
    out.push(("rows".to_string(), jstr(rows)));
    let step_m = positive(require_field(card, "step_m", "几何参数")?, "step_m")?;
    out.push(("step_m".to_string(), jf(step_m)));
    let long_spacing_m = positive(
        require_field(card, "long_spacing_m", "几何参数")?,
        "long_spacing_m",
    )?;
    out.push(("long_spacing_m".to_string(), jf(long_spacing_m)));
    let pipe_default = JsonValue::str("48.3x3.6");
    let pipe_val = card.get("pipe_spec").unwrap_or(&pipe_default);
    let pipe_spec = enum_str(pipe_val, "pipe_spec（暂只支持 48.3x3.6）", PIPE_SPECS)?;
    out.push(("pipe_spec".to_string(), jstr(pipe_spec)));
    if require_cross {
        let cross = positive(
            require_field(card, "cross_spacing_m", "几何参数")?,
            "cross_spacing_m",
        )?;
        out.push(("cross_spacing_m".to_string(), jf(cross)));
    }
    Ok(out)
}

fn wind_not_combined(card: &JsonValue, module_id: &str) -> Result<(), OrganError> {
    let default_wind = JsonValue::str("不组合");
    let wind = card.get("wind").unwrap_or(&default_wind);
    if !eq_str(wind, "不组合") {
        return Err(ve(format!(
            "{} 参数卡 wind 须为 \"不组合\"，组合风请用对应模块（得到 {}）",
            module_id,
            wind.py_repr()
        )));
    }
    Ok(())
}

fn wind_dict(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let wind = require_field(card, "wind", "组合风工况")?;
    if wind.as_object().is_none() {
        return Err(ve(format!(
            "组合风工况下 wind 须为对象（w0/mu_z/...），得到 {}",
            wind.py_repr()
        )));
    }
    if let Some(wk) = get_nonnull(wind, "wk_kN_per_m2") {
        let v = positive(wk, "wind.wk_kN_per_m2")?;
        return Ok(JsonValue::obj(vec![("wk_kN_per_m2", jf(v))]));
    }
    let mut out: Vec<(String, JsonValue)> = Vec::new();
    let w0 = positive(
        require_field(wind, "w0_kN_per_m2", "风荷载")?,
        "wind.w0_kN_per_m2",
    )?;
    out.push(("w0_kN_per_m2".to_string(), jf(w0)));
    let mu_z = positive(require_field(wind, "mu_z", "风荷载")?, "wind.mu_z")?;
    out.push(("mu_z".to_string(), jf(mu_z)));
    let state_default = JsonValue::str("enclosed_net");
    let state_val = wind.get("scaffold_state").unwrap_or(&state_default);
    let state = enum_str(state_val, "wind.scaffold_state", SCAFFOLD_STATES)?;
    out.push(("scaffold_state".to_string(), jstr(state.clone())));
    out.push((
        "back_wall".to_string(),
        wind.get("back_wall").cloned().unwrap_or(JsonValue::Null),
    ));
    if let Some(mus) = get_nonnull(wind, "shape_mu_s") {
        let v = positive(mus, "wind.shape_mu_s")?;
        out.push(("shape_mu_s".to_string(), jf(v)));
    } else if let Some(phi) = get_nonnull(wind, "shape_phi") {
        let v = positive(phi, "wind.shape_phi")?;
        out.push(("shape_phi".to_string(), jf(v)));
    }
    let has_mus = out.iter().any(|(k, _)| k == "shape_mu_s");
    let has_phi = out.iter().any(|(k, _)| k == "shape_phi");
    if !has_mus && !has_phi && state != "open" {
        return Err(ve(
            "wind.shape_phi 缺失：enclosed_net/semi_enclosed 须显式给出挡风系数".to_string(),
        ));
    }
    Ok(JsonValue::Object(out))
}

fn validate_m1(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let mut out = common_scaffold(card, true)?;
    wind_not_combined(card, "M-1")?;
    let bh = positive(
        require_field(card, "build_height_m", "M-1 需搭设高度")?,
        "build_height_m",
    )?;
    out.push(("build_height_m".to_string(), jf(bh)));
    let wall_tie = enum_str(
        require_field(card, "wall_tie", "M-1 需连墙件布置")?,
        "wall_tie",
        WALL_TIES,
    )?;
    out.push(("wall_tie".to_string(), jstr(wall_tie)));
    let loads = loads_of(card)?;
    let loads_obj = scaffold_loads(loads, "M-1 荷载", true)?;
    out.push(("loads".to_string(), loads_obj));
    Ok(JsonValue::Object(out))
}

fn validate_m2(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let mut out = common_scaffold(card, true)?;
    let wind = wind_dict(card)?;
    out.push(("wind".to_string(), wind));
    let bh = positive(
        require_field(card, "build_height_m", "M-2 需搭设高度")?,
        "build_height_m",
    )?;
    out.push(("build_height_m".to_string(), jf(bh)));
    let wall_tie = enum_str(
        require_field(card, "wall_tie", "M-2 需连墙件布置")?,
        "wall_tie",
        WALL_TIES,
    )?;
    out.push(("wall_tie".to_string(), jstr(wall_tie)));
    let loads = loads_of(card)?;
    let loads_obj = scaffold_loads(loads, "M-2 荷载", true)?;
    out.push(("loads".to_string(), loads_obj));
    Ok(JsonValue::Object(out))
}

fn validate_m3(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let mut out = common_scaffold(card, true)?;
    let member = enum_str(
        require_field(card, "member", "M-3 需杆件类型")?,
        "member（cross=横向水平杆/long=纵向水平杆）",
        &["cross", "long"],
    )?;
    out.push(("member".to_string(), jstr(member)));
    wind_not_combined(card, "M-3")?;
    let loads = loads_of(card)?;
    let mut lp: Vec<(String, JsonValue)> = Vec::new();
    let board_v = loads.get("board_kN_per_m2").cloned().unwrap_or(jf(0.0));
    let board = non_negative(&board_v, "loads.board_kN_per_m2")?;
    lp.push(("board_kN_per_m2".to_string(), jf(board)));
    let live = positive(
        require_field(loads, "live_kN_per_m2", "M-3 荷载")?,
        "loads.live_kN_per_m2",
    )?;
    lp.push(("live_kN_per_m2".to_string(), jf(live)));
    out.push(("loads".to_string(), JsonValue::Object(lp)));
    Ok(JsonValue::Object(out))
}

fn validate_m4(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let mut out = common_scaffold(card, false)?;
    let wall_tie = enum_str(
        require_field(card, "wall_tie", "M-4 需连墙件布置")?,
        "wall_tie",
        WALL_TIES,
    )?;
    out.push(("wall_tie".to_string(), jstr(wall_tie)));
    let tie_default = JsonValue::str("steel_pipe_coupler");
    let tie_val = card.get("tie_type").unwrap_or(&tie_default);
    let tie_type = enum_str(
        tie_val,
        "tie_type（暂只支持钢管扣件）",
        &["steel_pipe_coupler"],
    )?;
    out.push(("tie_type".to_string(), jstr(tie_type)));
    let tie_len = positive(
        require_field(card, "tie_length_m", "M-4 需连墙杆长度")?,
        "tie_length_m",
    )?;
    out.push(("tie_length_m".to_string(), jf(tie_len)));
    if let Some(bh) = get_nonnull(card, "build_height_m") {
        let v = positive(bh, "build_height_m")?;
        out.push(("build_height_m".to_string(), jf(v)));
    }
    let wind = require_field(card, "wind", "M-4 风荷载")?;
    if wind.as_object().is_none() {
        return Err(ve(format!(
            "M-4 wind 须为对象（wk 或 w0/mu_z/...），得到 {}",
            wind.py_repr()
        )));
    }
    let wd = wind_dict(card)?;
    out.push(("wind".to_string(), wd));
    Ok(JsonValue::Object(out))
}

#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn positive_pair(v: &JsonValue) -> bool {
    match v {
        JsonValue::Array(items) if items.len() == 2 => items.iter().all(|x| match x {
            JsonValue::Int(i) => *i > 0,
            JsonValue::BigInt(s) => {
                let f = s.parse::<f64>().unwrap_or(f64::INFINITY);
                !(f <= 0.0)
            }
            JsonValue::Float(f) => !(*f <= 0.0),
            _ => false,
        }),
        _ => false,
    }
}

fn foundation_of(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let foundation = require_field(card, "foundation", "地基参数")?;
    if foundation.as_object().is_none() {
        return Err(ve(format!(
            "foundation 须为对象，得到 {}",
            foundation.py_repr()
        )));
    }
    let pad = require_field(foundation, "pad_m", "foundation 垫板/垫木尺寸")?;
    if !positive_pair(pad) {
        return Err(ve(format!(
            "foundation.pad_m 须为 [长m, 宽m] 两个正数，得到 {}",
            pad.py_repr()
        )));
    }
    let items = pad.as_array().expect("pad_m validated");
    let pad_floats = JsonValue::Array(vec![
        jf(items[0].as_f64().unwrap()),
        jf(items[1].as_f64().unwrap()),
    ]);
    let mut pairs = foundation.as_object().expect("foundation object").to_vec();
    set_field(&mut pairs, "pad_m", pad_floats);
    if let Some(nk) = get_nonnull(foundation, "nk_kN") {
        let v = positive(nk, "foundation.nk_kN")?;
        set_field(&mut pairs, "nk_kN", jf(v));
    }
    if let Some(nd) = get_nonnull(foundation, "n_design_kN") {
        let v = positive(nd, "foundation.n_design_kN")?;
        set_field(&mut pairs, "n_design_kN", jf(v));
    }
    Ok(JsonValue::Object(pairs))
}

fn validate_m5(card: &JsonValue) -> Result<JsonValue, OrganError> {
    if !eq_str(getv(card, "category"), "coupler_steel_pipe_scaffold") {
        return Err(ve(format!(
            "M-5 参数卡 category 须为 coupler_steel_pipe_scaffold，得到 {}",
            getv(card, "category").py_repr()
        )));
    }
    let mut foundation = foundation_of(card)?;
    let fgk = require_field(&foundation, "fgk_kPa", "M-5 地基承载力特征值")?.clone();
    let reduction = match get_nonnull(&foundation, "reduction") {
        Some(v) => v.clone(),
        None => {
            return Err(ve(
                "M-5 缺 foundation.reduction（回填土 0.4 / 天然地基 1.0）".to_string(),
            ))
        }
    };
    let fgk_v = positive(&fgk, "foundation.fgk_kPa")?;
    let reduction_v = positive(&reduction, "foundation.reduction")?;
    let soil_type = match foundation.get("type") {
        Some(v) => v.clone(),
        None => jstr("天然地基"),
    };
    {
        let pairs = foundation.as_object_mut().expect("foundation object");
        set_field(pairs, "fgk_kPa", jf(fgk_v));
        set_field(pairs, "reduction", jf(reduction_v));
        set_field(pairs, "soil_type", soil_type);
    }
    let pipe_default = JsonValue::str("48.3x3.6");
    let pipe_val = card.get("pipe_spec").unwrap_or(&pipe_default);
    let pipe = enum_str(pipe_val, "pipe_spec（暂只支持 48.3x3.6）", PIPE_SPECS)?;
    let mut out: Vec<(String, JsonValue)> = vec![
        ("category".to_string(), jstr("coupler_steel_pipe_scaffold")),
        ("foundation".to_string(), foundation.clone()),
        ("pipe_spec".to_string(), jstr(pipe)),
    ];
    if has_key(&foundation, "nk_kN") || has_key(&foundation, "n_design_kN") {
        return Ok(JsonValue::Object(out));
    }
    for key in [
        "build_height_m",
        "step_m",
        "long_spacing_m",
        "cross_spacing_m",
        "rows",
    ] {
        if get_nonnull(card, key).is_none() {
            return Err(ve(format!(
                "M-5 缺 foundation.nk_kN，须提供完整架体参数（{} 等）现算",
                key
            )));
        }
    }
    let bh = positive(getv(card, "build_height_m"), "build_height_m")?;
    out.push(("build_height_m".to_string(), jf(bh)));
    let step = positive(getv(card, "step_m"), "step_m")?;
    out.push(("step_m".to_string(), jf(step)));
    let long = positive(getv(card, "long_spacing_m"), "long_spacing_m")?;
    out.push(("long_spacing_m".to_string(), jf(long)));
    let cross = positive(getv(card, "cross_spacing_m"), "cross_spacing_m")?;
    out.push(("cross_spacing_m".to_string(), jf(cross)));
    let rows = enum_str(
        getv(card, "rows"),
        "rows（单排 single/双排 double）",
        &["single", "double"],
    )?;
    out.push(("rows".to_string(), jstr(rows)));
    let wt_default = JsonValue::str("two_step_three_span");
    let wt_val = card.get("wall_tie").unwrap_or(&wt_default);
    let wall_tie = enum_str(wt_val, "wall_tie", WALL_TIES)?;
    out.push(("wall_tie".to_string(), jstr(wall_tie)));
    let loads = loads_of(card)?;
    let loads_obj = scaffold_loads(loads, "", false)?;
    let live = fnum(&loads_obj, "live_kN_per_m2");
    let board = fnum(&loads_obj, "board_kN_per_m2");
    if live <= 0.0 && board <= 0.0 {
        return Err(ve(
            "M-5 现算路径下 live_kN_per_m2 与 board_kN_per_m2 不能同时为 0".to_string(),
        ));
    }
    out.push(("loads".to_string(), loads_obj));
    Ok(JsonValue::Object(out))
}

fn validate_m6(card: &JsonValue) -> Result<JsonValue, OrganError> {
    if !eq_str(getv(card, "category"), "formwork_support") {
        return Err(ve(format!(
            "M-6 参数卡 category 须为 formwork_support，得到 {}",
            getv(card, "category").py_repr()
        )));
    }
    if get_nonnull(card, "foundation").is_some() {
        let mut foundation = foundation_of(card)?;
        if !has_key(&foundation, "n_design_kN") && !has_key(&foundation, "nk_kN") {
            return Err(ve(
                "M-6 地基验算缺 foundation.n_design_kN（立柱传至垫木顶面设计值）".to_string(),
            ));
        }
        let mf = match get_nonnull(&foundation, "mf") {
            Some(v) => v.clone(),
            None => {
                return Err(ve(
                    "M-6 地基验算缺 foundation.mf（表5.2.6 折减系数）".to_string()
                ))
            }
        };
        let mf_v = positive(&mf, "foundation.mf")?;
        let fak_v = positive(
            require_field(&foundation, "fak_kPa", "M-6 地基土承载力")?,
            "foundation.fak_kPa",
        )?;
        {
            let pairs = foundation.as_object_mut().expect("foundation object");
            set_field(pairs, "mf", jf(mf_v));
            set_field(pairs, "fak_kPa", jf(fak_v));
        }
        return Ok(JsonValue::obj(vec![
            ("category", jstr("formwork_support")),
            ("foundation", foundation),
        ]));
    }
    let wind_default = JsonValue::str("不组合");
    let wind_raw = card.get("wind").unwrap_or(&wind_default);
    if !eq_str(wind_raw, "不组合") && wind_raw.as_object().is_none() {
        return Err(ve(format!(
            "M-6 wind 须为 \"不组合\" 或风荷载对象，得到 {}",
            wind_raw.py_repr()
        )));
    }
    let spacing = require_field(card, "pole_spacing_m", "M-6 立杆间距")?;
    if !positive_pair(spacing) {
        return Err(ve(format!(
            "pole_spacing_m 须为 [la, lb] 两个正数，得到 {}",
            spacing.py_repr()
        )));
    }
    let loads = loads_of(card)?;
    let mut out: Vec<(String, JsonValue)> = Vec::new();
    out.push(("category".to_string(), jstr("formwork_support")));
    let step = positive(require_field(card, "step_m", "M-6 步距")?, "step_m")?;
    out.push(("step_m".to_string(), jf(step)));
    let sp = spacing.as_array().expect("spacing validated");
    out.push((
        "pole_spacing_m".to_string(),
        JsonValue::Array(vec![
            jf(sp[0].as_f64().unwrap()),
            jf(sp[1].as_f64().unwrap()),
        ]),
    ));
    let pipe_default = JsonValue::str("48.3x3.6");
    let pipe_val = card.get("pipe_spec").unwrap_or(&pipe_default);
    let pipe = enum_str(pipe_val, "pipe_spec（暂只支持 48.3x3.6）", PIPE_SPECS)?;
    out.push(("pipe_spec".to_string(), jstr(pipe)));
    let slab = positive(
        require_field(card, "slab_thickness_m", "M-6 板厚")?,
        "slab_thickness_m",
    )?;
    out.push(("slab_thickness_m".to_string(), jf(slab)));
    let story_v = card.get("story_height_m").cloned().unwrap_or(jf(4.0));
    let story = positive(&story_v, "story_height_m")?;
    out.push(("story_height_m".to_string(), jf(story)));
    let wind_out = if wind_raw.as_object().is_some() {
        wind_dict(card)?
    } else {
        jstr("不组合")
    };
    out.push(("wind".to_string(), wind_out));
    let mut lp: Vec<(String, JsonValue)> = Vec::new();
    let g1k = non_negative(
        require_field(loads, "g1k_kN_per_m2", "M-6 荷载")?,
        "loads.g1k_kN_per_m2",
    )?;
    lp.push(("g1k_kN_per_m2".to_string(), jf(g1k)));
    let concrete = positive(
        require_field(loads, "concrete_kN_per_m3", "M-6 荷载")?,
        "loads.concrete_kN_per_m3",
    )?;
    lp.push(("concrete_kN_per_m3".to_string(), jf(concrete)));
    let rebar_v = loads
        .get("rebar_kN_per_m3_slab")
        .cloned()
        .unwrap_or(jf(0.0));
    let rebar = non_negative(&rebar_v, "loads.rebar_kN_per_m3_slab")?;
    lp.push(("rebar_kN_per_m3_slab".to_string(), jf(rebar)));
    let q1k = non_negative(
        require_field(loads, "q1k_kN_per_m2", "M-6 荷载")?,
        "loads.q1k_kN_per_m2",
    )?;
    lp.push(("q1k_kN_per_m2".to_string(), jf(q1k)));
    out.push(("loads".to_string(), JsonValue::Object(lp)));
    Ok(JsonValue::Object(out))
}

fn detect_module(card: &JsonValue) -> Result<String, OrganError> {
    if card.as_object().is_none() {
        return Err(ve(format!(
            "参数卡须为 JSON 对象，得到 {}",
            card.type_name()
        )));
    }
    let category = getv(card, "category");
    if eq_str(category, "formwork_support") {
        return Ok("M-6".to_string());
    }
    if !eq_str(category, "coupler_steel_pipe_scaffold") {
        return Err(ve(format!(
            "无法识别 category={}（须为 coupler_steel_pipe_scaffold / formwork_support）",
            category.py_repr()
        )));
    }
    if get_nonnull(card, "foundation").is_some() {
        return Ok("M-5".to_string());
    }
    if let Some(member) = card.get("member") {
        if eq_str(member, "cross") || eq_str(member, "long") {
            return Ok("M-3".to_string());
        }
    }
    if get_nonnull(card, "tie_length_m").is_some() || get_nonnull(card, "tie_type").is_some() {
        return Ok("M-4".to_string());
    }
    let wind_default = JsonValue::str("不组合");
    let wind = card.get("wind").unwrap_or(&wind_default);
    if eq_str(wind, "不组合") {
        return Ok("M-1".to_string());
    }
    Ok("M-2".to_string())
}

// ---------------------------------------------------------------------------
// 验算：M-1 ~ M-6
// ---------------------------------------------------------------------------
fn mu_s(wind: &JsonValue, h: f64, la: f64, warnings: &mut Vec<String>) -> Result<f64, OrganError> {
    if has_key(wind, "shape_mu_s") {
        return as_float_req(getv(wind, "shape_mu_s"));
    }
    let state_default = JsonValue::str("enclosed_net");
    let state_val = wind.get("scaffold_state").unwrap_or(&state_default);
    let state = py_str(state_val);
    let back_wall: JsonValue = match wind.get("back_wall") {
        Some(v) if v.truthy() => v.clone(),
        _ => jstr("全封闭墙"),
    };
    let shape_phi: f64;
    if has_key(wind, "shape_phi") {
        shape_phi = as_float_req(getv(wind, "shape_phi"))?;
    } else if state == "open" {
        shape_phi = wind_phi_a05(h, la)?;
    } else {
        return Err(ve(format!(
            "wind.shape_phi 缺失且无法由表A.0.5 查取（state={}）",
            state
        )));
    }
    if state == "open" {
        return Ok(1.3 * shape_phi);
    }
    if (state == "enclosed_net" || state == "semi_enclosed") && eq_str(&back_wall, "全封闭墙") {
        if state == "enclosed_net" && shape_phi < 0.8 {
            warnings.push(
                "密目式安全立网全封闭脚手架挡风系数 φ 不宜小于 0.8（JGJ130-4.2.7）".to_string(),
            );
        }
        return Ok(1.0 * shape_phi);
    }
    if eq_str(&back_wall, "敞开框架开洞墙") || eq_str(&back_wall, "敞开框架、开洞墙")
    {
        return Ok(1.3 * shape_phi);
    }
    Err(ve(format!(
        "未支持的背靠墙面情形 {}（暂支持 全封闭墙/敞开框架开洞墙）",
        back_wall.py_repr()
    )))
}

fn wk(
    card: &JsonValue,
    warnings: &mut Vec<String>,
    h: f64,
    la: f64,
) -> Result<(f64, String), OrganError> {
    let wind = getv(card, "wind");
    if has_key(wind, "wk_kN_per_m2") {
        return Ok((
            as_float_req(getv(wind, "wk_kN_per_m2"))?,
            "输入值".to_string(),
        ));
    }
    let mu_s_v = mu_s(wind, h, la, warnings)?;
    let wk_v =
        as_float_req(getv(wind, "mu_z"))? * mu_s_v * as_float_req(getv(wind, "w0_kN_per_m2"))?;
    Ok((wk_v, format!("μz·μs·w0（μs={}）", fmt4(mu_s_v))))
}

fn axial_forces(
    card: &JsonValue,
    warnings: &mut Vec<String>,
) -> Result<(f64, f64, f64, f64), OrganError> {
    let loads = getv(card, "loads");
    let h = fnum(card, "step_m");
    let la = fnum(card, "long_spacing_m");
    let lb = fnum(card, "cross_spacing_m");
    let build_h = fnum(card, "build_height_m");
    let gk: f64 = if get_nonnull(loads, "gk_struct_kN_per_m").is_some() {
        as_float_req(getv(loads, "gk_struct_kN_per_m"))?
    } else {
        let rows = sstr(card, "rows");
        let v = gk_of(h, la, &rows)?;
        warnings.push(format!(
            "未提供 loads.gk_struct_kN_per_m，已按表A.0.1 查取（h={}, la={}, {} 排）",
            fmt4(h),
            fmt4(la),
            rows
        ));
        v
    };
    let ng1k = gk * build_h;
    let area = la * lb / 2.0;
    let board = fnum(loads, "board_kN_per_m2");
    let layers = fnum(loads, "board_layers");
    let rail = fnum(loads, "rail_kN_per_m");
    let net = fnum(loads, "safety_net_kN_per_m2");
    let ng2k = ((board * layers) * area + (rail * layers) * la) + (net * la) * build_h;
    let live = fnum(loads, "live_kN_per_m2");
    let nqk = live * area;
    Ok((gk, ng1k, ng2k, nqk))
}

fn slenderness(card: &JsonValue) -> Result<(f64, f64, f64), OrganError> {
    let mu = mu_of(
        &sstr(card, "rows"),
        &sstr(card, "wall_tie"),
        fnum(card, "cross_spacing_m"),
    )?;
    let k = fnum(PACK.constants(), "k_length_add");
    let l0_mm = k * mu * fnum(card, "step_m") * 1000.0;
    let (_, _, _, i_mm) = section_props()?;
    Ok((mu, l0_mm, l0_mm / i_mm))
}

fn check_json(
    item: &str,
    expr: &str,
    substituted: String,
    ratio: f64,
    limit: f64,
    clause_refs: &[&str],
) -> JsonValue {
    JsonValue::obj(vec![
        ("item", jstr(item)),
        ("expr", jstr(expr)),
        ("substituted", JsonValue::Str(substituted)),
        ("ratio", jf(ratio)),
        ("limit", jf(limit)),
        ("verdict", jstr(if ratio <= 1.0 { "pass" } else { "fail" })),
        ("clause_refs", jarr_strs(clause_refs)),
    ])
}

fn result_json(
    module_id: &str,
    checks: Vec<JsonValue>,
    detail: Vec<(String, JsonValue)>,
    warnings: Vec<String>,
) -> JsonValue {
    JsonValue::obj(vec![
        ("module_id", jstr(module_id)),
        ("status", jstr("ok")),
        ("checks", JsonValue::Array(checks)),
        (
            "warnings",
            JsonValue::Array(warnings.into_iter().map(JsonValue::Str).collect()),
        ),
        ("detail", JsonValue::Object(detail)),
    ])
}

fn d(k: &str, v: JsonValue) -> (String, JsonValue) {
    (k.to_string(), v)
}

fn calc_m1(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let mut warnings: Vec<String> = Vec::new();
    let (gk, ng1k, ng2k, nqk) = axial_forces(card, &mut warnings)?;
    let (gamma_g, gamma_q, _) = partial_factors_130()?;
    let n_design = gamma_g * (ng1k + ng2k) + gamma_q * nqk;
    let (mu, l0_mm, lam) = slenderness(card)?;
    let phi = phi_of(lam)?;
    let (a_mm2, _, _, _) = section_props()?;
    let f = steel_f130()?;
    let sigma = n_design * 1000.0 / (phi * a_mm2);
    let ratio = sigma / f;
    let check = check_json(
        "lizhigan_stability",
        "N/(φA) ≤ f",
        format!(
            "N={} kN, φ={}, A={} mm² → σ={} N/mm² ≤ f={} N/mm²",
            fmt4(n_design),
            fmt4(phi),
            fmt4(a_mm2),
            fmt4(sigma),
            fmt4(f)
        ),
        ratio,
        f,
        &[
            "JGJ130-5.2.6",
            "JGJ130-5.2.7",
            "JGJ130-5.2.8",
            "JGJ130-A.0.6",
            "JGJ130-5.1.6",
            "JGJ130-B.0.1",
        ],
    );
    let detail = vec![
        d("gk_kN_per_m", jf(gk)),
        d("NG1k_kN", jf(ng1k)),
        d("NG2k_kN", jf(ng2k)),
        d("NQk_kN", jf(nqk)),
        d("N_design_kN", jf(n_design)),
        d("mu", jf(mu)),
        d("l0_mm", jf(l0_mm)),
        d("lambda", jf(lam)),
        d("phi", jf(phi)),
        d("sigma_N_per_mm2", jf(sigma)),
        d("f", jf(f)),
    ];
    Ok(result_json("M-1", vec![check], detail, warnings))
}

fn calc_m2(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let mut warnings: Vec<String> = Vec::new();
    let (gk, ng1k, ng2k, nqk) = axial_forces(card, &mut warnings)?;
    let (gamma_g, gamma_q, _) = partial_factors_130()?;
    let (wk_v, _note) = wk(
        card,
        &mut warnings,
        fnum(card, "step_m"),
        fnum(card, "long_spacing_m"),
    )?;
    let n_design = gamma_g * (ng1k + ng2k) + 0.9 * gamma_q * nqk;
    let h = fnum(card, "step_m");
    let la = fnum(card, "long_spacing_m");
    let mwk = wk_v * la * py_pow(h, 2.0) / 10.0;
    let mw = 0.9 * 1.4 * mwk;
    let (mu, l0_mm, lam) = slenderness(card)?;
    let phi = phi_of(lam)?;
    let (a_mm2, _, w_mm3, _) = section_props()?;
    let f = steel_f130()?;
    let sigma_axial = n_design * 1000.0 / (phi * a_mm2);
    let sigma_bend = mw * 1e6 / w_mm3;
    let sigma = sigma_axial + sigma_bend;
    let ratio = sigma / f;
    let check = check_json(
        "lizhigan_stability",
        "N/(φA) + Mw/W ≤ f",
        format!(
            "N={} kN, φ={}, A={} mm², Mw={} kN·m, W={} mm³ → σ={} N/mm² ≤ f={} N/mm²",
            fmt4(n_design),
            fmt4(phi),
            fmt4(a_mm2),
            fmt4(mw),
            fmt4(w_mm3),
            fmt4(sigma),
            fmt4(f)
        ),
        ratio,
        f,
        &[
            "JGJ130-5.2.6",
            "JGJ130-5.2.7",
            "JGJ130-5.2.8",
            "JGJ130-A.0.6",
            "JGJ130-5.1.6",
            "JGJ130-B.0.1",
            "JGJ130-4.2.5",
            "JGJ130-4.2.6",
        ],
    );
    let detail = vec![
        d("gk_kN_per_m", jf(gk)),
        d("NG1k_kN", jf(ng1k)),
        d("NG2k_kN", jf(ng2k)),
        d("NQk_kN", jf(nqk)),
        d("wk_kN_per_m2", jf(wk_v)),
        d("N_design_kN", jf(n_design)),
        d("Mwk_kNm", jf(mwk)),
        d("Mw_kNm", jf(mw)),
        d("mu", jf(mu)),
        d("l0_mm", jf(l0_mm)),
        d("lambda", jf(lam)),
        d("phi", jf(phi)),
        d("sigma_bend_N_per_mm2", jf(sigma_bend)),
        d("sigma_N_per_mm2", jf(sigma)),
        d("f", jf(f)),
    ];
    Ok(result_json("M-2", vec![check], detail, warnings))
}

fn line_loads(card: &JsonValue) -> Result<(f64, f64), OrganError> {
    let loads = getv(card, "loads");
    let la = fnum(card, "long_spacing_m");
    let board = fnum(loads, "board_kN_per_m2");
    let live = fnum(loads, "live_kN_per_m2");
    let (gamma_g, gamma_q, _) = partial_factors_130()?;
    Ok((
        (board + live) * la,
        gamma_g * board * la + gamma_q * live * la,
    ))
}

#[allow(clippy::needless_late_init)]
fn calc_m3(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let la = fnum(card, "long_spacing_m");
    let lb = fnum(card, "cross_spacing_m");
    let (_, i_mm4, w_mm3, _) = section_props()?;
    let f = steel_f130()?;
    let rc = coupler_rc()?;
    let (qk, qd) = line_loads(card)?;
    let mut checks: Vec<JsonValue> = Vec::new();
    let mut detail: Vec<(String, JsonValue)> =
        vec![d("qk_kN_per_m", jf(qk)), d("qd_kN_per_m", jf(qd))];
    let member = sstr(card, "member");
    let r_force: f64;
    if member == "cross" {
        let span_mm = lb * 1000.0;
        let m_design = qd * py_pow(lb, 2.0) / 8.0;
        let sigma = m_design * 1e6 / w_mm3;
        checks.push(check_json(
            "bending_strength",
            "M/W ≤ f",
            format!(
                "M=q·l²/8={} kN·m, W={} mm³ → σ={} N/mm² ≤ f={} N/mm²",
                fmt4(m_design),
                fmt4(w_mm3),
                fmt4(sigma),
                fmt4(f)
            ),
            sigma / f,
            f,
            &[
                "JGJ130-5.2.1",
                "JGJ130-5.2.2",
                "JGJ130-5.1.6",
                "JGJ130-B.0.1",
            ],
        ));
        let e = fnum(PACK.constants(), "steel_e");
        let v = 5.0 * qk * py_pow(span_mm, 4.0) / (384.0 * e * i_mm4);
        let a = span_mm / 150.0;
        let v_allow = if 10.0 < a { 10.0 } else { a };
        checks.push(check_json(
            "deflection",
            "v ≤ [v]",
            format!(
                "v=5qk·l⁴/(384EI)={} mm ≤ [v]=min(l/150,10mm)={} mm",
                fmt4(v),
                fmt4(v_allow)
            ),
            v / v_allow,
            v_allow,
            &["JGJ130-5.2.3", "JGJ130-5.1.8", "JGJ130-5.1.3"],
        ));
        detail.push(d("M_design_kNm", jf(m_design)));
        detail.push(d("sigma_N_per_mm2", jf(sigma)));
        detail.push(d("v_mm", jf(v)));
        detail.push(d("v_allow_mm", jf(v_allow)));
        r_force = qd * lb / 2.0;
    } else {
        let p_design = qd * lb / 2.0;
        let m_design = 0.175 * p_design * la;
        let sigma = m_design * 1e6 / w_mm3;
        checks.push(check_json(
            "bending_strength",
            "M/W ≤ f",
            format!(
                "M=0.175·P·la={} kN·m（P={} kN）, W={} mm³ → σ={} N/mm² ≤ f={} N/mm²",
                fmt4(m_design),
                fmt4(p_design),
                fmt4(w_mm3),
                fmt4(sigma),
                fmt4(f)
            ),
            sigma / f,
            f,
            &[
                "JGJ130-5.2.1",
                "JGJ130-5.2.2",
                "JGJ130-5.1.6",
                "JGJ130-B.0.1",
            ],
        ));
        detail.push(d("P_design_kN", jf(p_design)));
        detail.push(d("M_design_kNm", jf(m_design)));
        detail.push(d("sigma_N_per_mm2", jf(sigma)));
        r_force = 1.15 * p_design;
    }
    checks.push(check_json(
        "antislip",
        "R ≤ Rc",
        format!(
            "R={} kN ≤ Rc={} kN（直角扣件抗滑）",
            fmt4(r_force),
            fmt4(rc)
        ),
        r_force / rc,
        rc,
        &["JGJ130-5.2.5", "JGJ130-5.1.7"],
    ));
    detail.push(d("R_kN", jf(r_force)));
    detail.push(d("Rc_kN", jf(rc)));
    Ok(result_json("M-3", checks, detail, Vec::new()))
}

fn coverage(card: &JsonValue, warnings: &mut Vec<String>) -> Result<(f64, String), OrganError> {
    let spec = getv(PACK.threshold("T-JGJ130-walltie-spacing")?, "value");
    let rows = sstr(card, "rows");
    let build_h: Option<f64> =
        get_nonnull(card, "build_height_m").map(|v| v.as_f64().expect("build_height_m numeric"));
    let h = fnum(card, "step_m");
    let la = fnum(card, "long_spacing_m");
    let key: String;
    if rows == "double" && build_h.map(|v| v > 50.0).unwrap_or(false) {
        key = "双排悬挑_H>50m".to_string();
    } else if rows == "double" {
        key = "双排落地_H≤50m".to_string();
    } else {
        key = "单排_H≤24m".to_string();
        if build_h.map(|v| v > 24.0).unwrap_or(false) {
            warnings.push(
                "单排架搭设高度不应超过 24m（JGJ130-6.1.2），连墙件覆盖面积仍按表6.4.2 单排档计"
                    .to_string(),
            );
        }
    }
    let entry = getv(spec, &key);
    let cap = as_float_req(getv(entry, "每根覆盖面积_m2"))?;
    let vertical = if py_strip(&py_str(getv(entry, "竖向"))).starts_with('3') {
        3.0
    } else {
        2.0
    };
    let horizontal = if py_strip(&py_str(getv(entry, "水平"))).starts_with('3') {
        3.0
    } else {
        2.0
    };
    let aw = vertical * h * horizontal * la;
    if build_h.is_none() {
        warnings.push(format!(
            "未提供 build_height_m，按 {} 档取 Aw=min({}·h×{}·la, {} m²)",
            key,
            fmt4(vertical),
            fmt4(horizontal),
            py_float_repr(cap)
        ));
    }
    let aw_final = if cap < aw { cap } else { aw };
    Ok((aw_final, key))
}

fn calc_m4(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let mut warnings: Vec<String> = Vec::new();
    let (aw, aw_key) = coverage(card, &mut warnings)?;
    let (wk_v, _note) = wk(
        card,
        &mut warnings,
        fnum(card, "step_m"),
        fnum(card, "long_spacing_m"),
    )?;
    let n0 = tie_n0(&sstr(card, "rows"))?;
    let nlw = 1.4 * wk_v * aw;
    let nl = nlw + n0;
    let (_, _, _, i_mm) = section_props()?;
    let (a_mm2, _, _, _) = section_props()?;
    let l0_mm = fnum(card, "tie_length_m") * 1000.0;
    let lam = (l0_mm / i_mm).ceil();
    let phi = phi_of(lam)?;
    let f = steel_f130()?;
    let f85 = 0.85 * f;
    let sigma_strength = nl * 1000.0 / a_mm2;
    let sigma_stab = nl * 1000.0 / (phi * a_mm2);
    let rc = coupler_rc()?;
    let checks = vec![
        check_json(
            "tie_strength",
            "Nl/Ac ≤ 0.85f",
            format!(
                "Nl={} kN, Ac={} mm² → σ={} N/mm² ≤ 0.85f={} N/mm²",
                fmt4(nl),
                fmt4(a_mm2),
                fmt4(sigma_strength),
                fmt4(f85)
            ),
            sigma_strength / f85,
            f85,
            &[
                "JGJ130-5.2.12",
                "JGJ130-5.2.13",
                "JGJ130-A.0.6",
                "JGJ130-5.1.6",
            ],
        ),
        check_json(
            "tie_stability",
            "Nl/(φA) ≤ 0.85f",
            format!(
                "Nl={} kN, φ={}（λ={}）, A={} mm² → σ={} N/mm² ≤ 0.85f={} N/mm²",
                fmt4(nl),
                fmt4(phi),
                lam as i64,
                fmt4(a_mm2),
                fmt4(sigma_stab),
                fmt4(f85)
            ),
            sigma_stab / f85,
            f85,
            &[
                "JGJ130-5.2.12",
                "JGJ130-5.2.13",
                "JGJ130-A.0.6",
                "JGJ130-5.1.6",
            ],
        ),
        check_json(
            "antislip",
            "Nl ≤ Rc",
            format!(
                "Nl={} kN ≤ Rc={} kN（直角扣件抗滑，钢管扣件连墙件）",
                fmt4(nl),
                fmt4(rc)
            ),
            nl / rc,
            rc,
            &["JGJ130-5.2.15", "JGJ130-5.1.7"],
        ),
    ];
    let detail = vec![
        d("Aw_m2", jf(aw)),
        d("Aw_rule", jstr(aw_key)),
        d("wk_kN_per_m2", jf(wk_v)),
        d("Nlw_kN", jf(nlw)),
        d("N0_kN", jf(n0)),
        d("Nl_kN", jf(nl)),
        d("l0_mm", jf(l0_mm)),
        d("lambda", jf(lam)),
        d("phi", jf(phi)),
        d("sigma_strength_N_per_mm2", jf(sigma_strength)),
        d("sigma_stab_N_per_mm2", jf(sigma_stab)),
        d("f85_N_per_mm2", jf(f85)),
        d("Rc_kN", jf(rc)),
    ];
    Ok(result_json("M-4", checks, detail, warnings))
}

fn calc_m5(card: &JsonValue) -> Result<JsonValue, OrganError> {
    let foundation = getv(card, "foundation");
    let mut warnings: Vec<String> = Vec::new();
    let nk: f64;
    if has_key(foundation, "nk_kN") {
        nk = as_float_req(getv(foundation, "nk_kN"))?;
    } else if has_key(foundation, "n_design_kN") {
        return Err(ve(
            "M-5 需要轴力标准值 foundation.nk_kN（5.5.1 用标准组合）；如只有设计值请补标准值或提供架体参数现算"
                .to_string(),
        ));
    } else {
        let (_gk, ng1k, ng2k, nqk) = axial_forces(card, &mut warnings)?;
        nk = ng1k + ng2k + nqk;
    }
    let pad = getv(foundation, "pad_m").as_array().expect("pad_m array");
    let pad_l = pad[0].as_f64().expect("pad_l");
    let pad_w = pad[1].as_f64().expect("pad_w");
    let area = pad_l * pad_w;
    let fgk = as_float_req(getv(foundation, "fgk_kPa"))?;
    let reduction = as_float_req(getv(foundation, "reduction"))?;
    let fg = fgk * reduction;
    let pk = nk / area;
    let check = check_json(
        "foundation_bearing",
        "pk=Nk/A ≤ fg",
        format!(
            "Nk={} kN, A={}×{}={} m² → pk={} kPa ≤ fg={}×{}={} kPa",
            fmt4(nk),
            fmt4(pad_l),
            fmt4(pad_w),
            fmt4(area),
            fmt4(pk),
            fmt4(fgk),
            fmt4(reduction),
            fmt4(fg)
        ),
        pk / fg,
        fg,
        &["JGJ130-5.5.1", "JGJ130-5.5.2"],
    );
    let detail = vec![
        d("Nk_kN", jf(nk)),
        d("A_m2", jf(area)),
        d("pk_kPa", jf(pk)),
        d("fg_kPa", jf(fg)),
        d("fgk_kPa", jf(fgk)),
        d("reduction", jf(reduction)),
    ];
    Ok(result_json("M-5", vec![check], detail, warnings))
}

fn wk_direct(card: &JsonValue, warnings: &mut Vec<String>, la: f64) -> Result<f64, OrganError> {
    let wind = getv(card, "wind");
    if has_key(wind, "wk_kN_per_m2") {
        return as_float_req(getv(wind, "wk_kN_per_m2"));
    }
    let mu_s_v = mu_s(wind, fnum(card, "step_m"), la, warnings)?;
    Ok(as_float_req(getv(wind, "mu_z"))? * mu_s_v * as_float_req(getv(wind, "w0_kN_per_m2"))?)
}

fn calc_m6(card: &JsonValue) -> Result<JsonValue, OrganError> {
    if has_key(card, "foundation") {
        let foundation = getv(card, "foundation");
        let n = match get_nonnull(foundation, "n_design_kN") {
            Some(v) => as_float_req(v)?,
            None => {
                return Err(ve(
                    "M-6 立柱地基需要轴向力设计值 foundation.n_design_kN（5.2.6）".to_string(),
                ))
            }
        };
        let pad = getv(foundation, "pad_m").as_array().expect("pad_m array");
        let pad_l = pad[0].as_f64().expect("pad_l");
        let pad_w = pad[1].as_f64().expect("pad_w");
        let area = pad_l * pad_w;
        let mf = as_float_req(getv(foundation, "mf"))?;
        let fak = as_float_req(getv(foundation, "fak_kPa"))?;
        let p = n / area;
        let limit = mf * fak;
        let check = check_json(
            "foundation_bearing",
            "p=N/A ≤ mf·fak",
            format!(
                "N={} kN, A={}×{}={} m² → p={} kPa ≤ mf·fak={}×{}={} kPa",
                fmt4(n),
                fmt4(pad_l),
                fmt4(pad_w),
                fmt4(area),
                fmt4(p),
                fmt4(mf),
                fmt4(fak),
                fmt4(limit)
            ),
            p / limit,
            limit,
            &["JGJ162-5.2.6"],
        );
        let detail = vec![
            d("N_kN", jf(n)),
            d("A_m2", jf(area)),
            d("p_kPa", jf(p)),
            d("mf", jf(mf)),
            d("fak_kPa", jf(fak)),
        ];
        return Ok(result_json("M-6", vec![check], detail, Vec::new()));
    }
    let mut warnings: Vec<String> = Vec::new();
    let step = fnum(card, "step_m");
    if step > fnum(PACK.constants(), "m6_step_max") + eps_const() {
        warnings.push(format!(
            "步距 {} m 超过 JGJ162-5.2.5 扣件钢管立柱最大步距 1.8m（T-JGJ162-column-step），计算仍按输入步距进行，构造整改见核查模块",
            fmt4(step)
        ));
    }
    let spacing = getv(card, "pole_spacing_m").as_array().expect("spacing");
    let la = spacing[0].as_f64().expect("la");
    let lb = spacing[1].as_f64().expect("lb");
    let loads = getv(card, "loads");
    let slab = fnum(card, "slab_thickness_m");
    let g1k = fnum(loads, "g1k_kN_per_m2");
    let concrete = fnum(loads, "concrete_kN_per_m3");
    let rebar = fnum(loads, "rebar_kN_per_m3_slab");
    let ng = ((g1k + concrete * slab + rebar * slab) * la) * lb;
    let q1k = fnum(loads, "q1k_kN_per_m2");
    let gamma0 = gamma0_162()?;
    let (a_mm2, _, w_mm3, i_mm) = section_props()?;
    let f = steel_f162()?;
    let l0_mm = step * 1000.0;
    let lam = (l0_mm / i_mm).ceil();
    let phi = phi_of(lam)?;
    let (expr, substituted, detail): (&str, String, Vec<(String, JsonValue)>);
    let sigma: f64;
    if eq_str(getv(card, "wind"), "不组合") {
        let n = gamma0 * (1.2 * ng + 1.4 * q1k * la * lb);
        sigma = n * 1000.0 / (phi * a_mm2);
        expr = "N/(φA) ≤ f";
        substituted = format!(
            "N={} kN（γ0={}）, φ={}（λ={}）, A={} mm² → σ={} N/mm² ≤ f={} N/mm²",
            fmt4(n),
            fmt4(gamma0),
            fmt4(phi),
            lam as i64,
            fmt4(a_mm2),
            fmt4(sigma),
            fmt4(f)
        );
        detail = vec![
            d("NG_kN", jf(ng)),
            d("N_design_kN", jf(n)),
            d("l0_mm", jf(l0_mm)),
            d("lambda", jf(lam)),
            d("phi", jf(phi)),
            d("sigma_N_per_mm2", jf(sigma)),
            d("f", jf(f)),
        ];
    } else {
        let wk_v = wk_direct(card, &mut warnings, la)?;
        let mwk = wk_v * la * py_pow(step, 2.0) / 10.0;
        let mw = py_pow(0.9, 2.0) * 1.4 * mwk;
        let nqik = q1k * la * lb + mw / lb;
        let nw = gamma0 * (1.2 * ng + 0.9 * 1.4 * nqik);
        sigma = nw * 1000.0 / (phi * a_mm2) + mw * 1e6 / w_mm3;
        expr = "Nw/(φA) + Mw/W ≤ f";
        substituted = format!(
            "Nw={} kN（γ0={}）, φ={}（λ={}）, A={} mm², Mw={} kN·m, W={} mm³ → σ={} N/mm² ≤ f={} N/mm²",
            fmt4(nw),
            fmt4(gamma0),
            fmt4(phi),
            lam as i64,
            fmt4(a_mm2),
            fmt4(mw),
            fmt4(w_mm3),
            fmt4(sigma),
            fmt4(f)
        );
        detail = vec![
            d("NG_kN", jf(ng)),
            d("wk_kN_per_m2", jf(wk_v)),
            d("Mwk_kNm", jf(mwk)),
            d("Mw_kNm", jf(mw)),
            d("NQik_kN", jf(nqik)),
            d("Nw_kN", jf(nw)),
            d("l0_mm", jf(l0_mm)),
            d("lambda", jf(lam)),
            d("phi", jf(phi)),
            d("sigma_N_per_mm2", jf(sigma)),
            d("f", jf(f)),
        ];
    }
    let check = check_json(
        "column_stability",
        expr,
        substituted,
        sigma / f,
        f,
        &[
            "JGJ162-5.2.5",
            "JGJ162-4.3.1",
            "JGJ162-4.2.3",
            "JGJ130-A.0.6",
            "JGJ162-A.1.1-1",
        ],
    );
    Ok(result_json("M-6", vec![check], detail, warnings))
}

const CALC_MODULES: &[&str] = &["M-1", "M-2", "M-3", "M-4", "M-5", "M-6"];

fn run_calc(module_id: &str, card_data: &JsonValue) -> Result<JsonValue, OrganError> {
    if !CALC_MODULES.contains(&module_id) {
        return Err(ve(format!(
            "未知验算模块 {}（可选：{}）",
            py_repr_str(module_id),
            CALC_MODULES.join(", ")
        )));
    }
    match module_id {
        "M-1" => calc_m1(&validate_m1(card_data)?),
        "M-2" => calc_m2(&validate_m2(card_data)?),
        "M-3" => calc_m3(&validate_m3(card_data)?),
        "M-4" => calc_m4(&validate_m4(card_data)?),
        "M-5" => calc_m5(&validate_m5(card_data)?),
        "M-6" => calc_m6(&validate_m6(card_data)?),
        _ => unreachable!(),
    }
}

// ---------------------------------------------------------------------------
// 危大分级（三值逻辑，不猜值）
// ---------------------------------------------------------------------------
fn is_word_char(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn skip_ws_chars(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    i
}

fn parse_operand_chars(chars: &[char], pos: usize) -> Option<(String, usize)> {
    if pos >= chars.len() {
        return None;
    }
    let c = chars[pos];
    if c == '-' || c.is_ascii_digit() {
        let mut i = pos;
        if chars[i] == '-' {
            i += 1;
        }
        let ds = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i == ds {
            return None;
        }
        let mut end = i;
        if i < chars.len()
            && chars[i] == '.'
            && i + 1 < chars.len()
            && chars[i + 1].is_ascii_digit()
        {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            end = j;
        }
        return Some((chars[pos..end].iter().collect(), end));
    }
    if c.is_ascii_alphabetic() || c == '_' {
        let mut i = pos + 1;
        while i < chars.len() && is_word_char(chars[i]) {
            i += 1;
        }
        return Some((chars[pos..i].iter().collect(), i));
    }
    None
}

fn parse_op_chars(chars: &[char], i: usize) -> Option<(String, usize)> {
    let is_pair = |a: char, b: char| i + 1 < chars.len() && chars[i] == a && chars[i + 1] == b;
    if is_pair('<', '=') {
        Some(("<=".to_string(), i + 2))
    } else if is_pair('>', '=') {
        Some((">=".to_string(), i + 2))
    } else if is_pair('=', '=') {
        Some(("==".to_string(), i + 2))
    } else if is_pair('!', '=') {
        Some(("!=".to_string(), i + 2))
    } else if i < chars.len() && chars[i] == '<' {
        Some(("<".to_string(), i + 1))
    } else if i < chars.len() && chars[i] == '>' {
        Some((">".to_string(), i + 1))
    } else {
        None
    }
}

struct CmpChain {
    g1: String,
    g2: String,
    g3: String,
    g4: Option<String>,
    g5: Option<String>,
}

fn match_cmp_chain(text: &str) -> Option<CmpChain> {
    let chars: Vec<char> = text.chars().collect();
    let (g1, p1) = parse_operand_chars(&chars, 0)?;
    let p1 = skip_ws_chars(&chars, p1);
    let (g2, p2) = parse_op_chars(&chars, p1)?;
    let p2 = skip_ws_chars(&chars, p2);
    let (g3, p3) = parse_operand_chars(&chars, p2)?;
    if p3 == chars.len() {
        return Some(CmpChain {
            g1,
            g2,
            g3,
            g4: None,
            g5: None,
        });
    }
    let p3 = skip_ws_chars(&chars, p3);
    let (g4, p4) = parse_op_chars(&chars, p3)?;
    let p4 = skip_ws_chars(&chars, p4);
    let (g5, p5) = parse_operand_chars(&chars, p4)?;
    if p5 != chars.len() {
        return None;
    }
    Some(CmpChain {
        g1,
        g2,
        g3,
        g4: Some(g4),
        g5: Some(g5),
    })
}

fn is_ident_str(text: &str) -> bool {
    let mut chars = text.chars();
    let first = match chars.next() {
        Some(c) => c,
        None => return false,
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(is_word_char)
}

fn is_num_str(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return false;
    }
    let mut i = 0;
    if chars[i] == '-' {
        i += 1;
    }
    let ds = i;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    if i == ds {
        return false;
    }
    if i == chars.len() {
        return true;
    }
    if chars[i] != '.' {
        return false;
    }
    i += 1;
    let fs = i;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    i > fs && i == chars.len()
}

fn match_formula_str(text: &str) -> Option<(String, String)> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let ds = i;
    while i < n && chars[i].is_ascii_digit() {
        i += 1;
    }
    if i == ds {
        return None;
    }
    if i < n && chars[i] == '.' && i + 1 < n && chars[i + 1].is_ascii_digit() {
        let mut j = i + 1;
        while j < n && chars[j].is_ascii_digit() {
            j += 1;
        }
        i = j;
    }
    let factor: String = chars[..i].iter().collect();
    i = skip_ws_chars(&chars, i);
    if i < n && chars[i] == '*' {
        i += 1;
    }
    i = skip_ws_chars(&chars, i);
    let rest: String = chars[i..].iter().collect();
    if rest == "h" || rest == "la" {
        Some((factor, rest))
    } else {
        None
    }
}

#[allow(dead_code)]
enum Operand {
    Num(f64),
    Bool(bool),
}

fn resolve_operand(token: &str, params: &JsonValue) -> Option<Operand> {
    let token = py_strip(token);
    if is_num_str(token) {
        return token.parse::<f64>().ok().map(Operand::Num);
    }
    let value = match params.get(token) {
        Some(v) if !v.is_null() => v,
        _ => return None,
    };
    if let JsonValue::Bool(b) = value {
        return Some(Operand::Bool(*b));
    }
    float_json(value).map(Operand::Num)
}

fn cmp_f64(left: f64, op: &str, right: f64) -> bool {
    match op {
        "<=" => left <= right,
        ">=" => left >= right,
        "<" => left < right,
        ">" => left > right,
        "==" => left == right,
        _ => left != right,
    }
}

fn eval_atom(atom: &str, params: &JsonValue) -> Result<Option<bool>, OrganError> {
    let text = py_strip(atom);
    if let Some(rest) = text.strip_prefix('!') {
        let mut inner = py_strip(rest);
        if inner.starts_with('(') && inner.ends_with(')') {
            inner = py_strip(&inner[1..inner.len() - 1]);
        }
        let value = eval_atom(inner, params)?;
        return Ok(value.map(|b| !b));
    }
    if text == "true" || text == "True" {
        return Ok(Some(true));
    }
    if text == "false" || text == "False" {
        return Ok(Some(false));
    }
    if let Some(m) = match_cmp_chain(text) {
        let mut operands = vec![m.g1, m.g3];
        let mut operators = vec![m.g2];
        if let Some(g4) = m.g4 {
            if let Some(g5) = m.g5 {
                operands.push(g5);
                operators.push(g4);
            }
        }
        let values: Vec<Option<Operand>> = operands
            .iter()
            .map(|token| resolve_operand(token, params))
            .collect();
        if values.iter().any(|v| v.is_none()) {
            return Ok(None);
        }
        let vals: Vec<&Operand> = values.iter().map(|v| v.as_ref().unwrap()).collect();
        let mut ok = true;
        for (index, op) in operators.iter().enumerate() {
            let (l, r) = match (vals[index], vals[index + 1]) {
                (Operand::Num(l), Operand::Num(r)) => (*l, *r),
                _ => return Ok(None),
            };
            ok = ok && cmp_f64(l, op, r);
        }
        return Ok(Some(ok));
    }
    if is_ident_str(text) {
        let value = match params.get(text) {
            Some(v) if !v.is_null() => v,
            _ => return Ok(None),
        };
        return Ok(Some(value.truthy()));
    }
    Err(ve(format!("无法解析分级条件原子 {}", py_repr_str(text))))
}

fn eval_and(part: &str, params: &JsonValue) -> Result<Option<bool>, OrganError> {
    let mut results: Vec<Option<bool>> = Vec::new();
    for atom in part.split("&&") {
        results.push(eval_atom(atom, params)?);
    }
    if results.contains(&Some(false)) {
        return Ok(Some(false));
    }
    if results.iter().all(|r| *r == Some(true)) {
        return Ok(Some(true));
    }
    Ok(None)
}

fn eval_cond(cond: &str, params: &JsonValue) -> Result<Option<bool>, OrganError> {
    let text = py_strip(cond);
    if text.starts_with("false") {
        return Ok(Some(false));
    }
    if text.starts_with("true") {
        return Ok(Some(true));
    }
    let mut results: Vec<Option<bool>> = Vec::new();
    for part in text.split("||") {
        results.push(eval_and(part, params)?);
    }
    if results.contains(&Some(true)) {
        return Ok(Some(true));
    }
    if results.iter().all(|r| *r == Some(false)) {
        return Ok(Some(false));
    }
    Ok(None)
}

fn recognize_item(project_type: Option<&str>) -> Option<String> {
    let text = project_type.unwrap_or("");
    let tk = getv(PACK.grading(), "type_keywords");
    if let JsonValue::Array(pairs) = tk {
        for pair in pairs {
            if let JsonValue::Array(kv) = pair {
                if kv.len() >= 2 {
                    if let (Some(item_id), JsonValue::Array(keywords)) = (kv[0].as_str(), &kv[1]) {
                        for keyword in keywords {
                            if let Some(k) = keyword.as_str() {
                                if text.contains(k) {
                                    return Some(item_id.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn find_item(item_id: &str) -> Option<&'static JsonValue> {
    if let Some(JsonValue::Array(items)) = PACK.grading().get("items") {
        for item in items {
            if item.get("item_id").and_then(|v| v.as_str()) == Some(item_id) {
                return Some(item);
            }
        }
    }
    None
}

fn pending_json(
    item: Option<&JsonValue>,
    note: &str,
    item_id: Option<&str>,
    unknown: Option<&[String]>,
    project_type: Option<&str>,
) -> JsonValue {
    let item_id_val = match item_id {
        Some(s) => jstr(s),
        None => JsonValue::Null,
    };
    let project_type_val = match project_type {
        Some(pt) => jstr(pt),
        None => match item {
            Some(it) => it.get("project_type").cloned().unwrap_or(JsonValue::Null),
            None => JsonValue::Null,
        },
    };
    let unknown_val = JsonValue::Array(
        unknown
            .map(|u| u.iter().map(|s| jstr(s.clone())).collect())
            .unwrap_or_default(),
    );
    let clause_val = match item {
        Some(it) => getv(getv(getv(it, "levels"), "weida"), "clause").clone(),
        None => jstr("31-scope"),
    };
    JsonValue::obj(vec![
        ("status", jstr("pending")),
        ("item_id", item_id_val),
        ("project_type", project_type_val),
        ("note", jstr(note)),
        ("unknown_params", unknown_val),
        ("clause", clause_val),
    ])
}

fn item_project_type(item: &JsonValue) -> Option<String> {
    item.get("project_type")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn judge(item_id: &str, params: &JsonValue) -> Result<JsonValue, OrganError> {
    let item = match find_item(item_id) {
        Some(it) => it,
        None => {
            return Ok(pending_json(
                None,
                &format!("清单条目不存在：{}", item_id),
                Some(item_id),
                None,
                None,
            ))
        }
    };
    let status_ok = item.get("status").and_then(|v| v.as_str()) == Some("已核对");
    let basis_ok = match item.get("basis") {
        Some(JsonValue::Array(entries)) => entries
            .iter()
            .all(|b| b.get("status").and_then(|v| v.as_str()) == Some("已核对")),
        _ => false,
    };
    if !status_ok || !basis_ok {
        let pt = item_project_type(item);
        return Ok(pending_json(
            Some(item),
            "分级依据待核对，暂不出确定结论",
            Some(item_id),
            None,
            pt.as_deref(),
        ));
    }
    let judge_params: Vec<String> = item
        .get("judge_params")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let unknown: Vec<String> = judge_params
        .iter()
        .filter(|name| match params.get(name) {
            Some(v) => v.is_null(),
            None => true,
        })
        .cloned()
        .collect();
    let levels = getv(item, "levels");
    let mut results: Vec<(&str, Option<bool>)> = Vec::new();
    for level in LEVELS {
        let cond = getv(getv(levels, level), "cond").as_str().unwrap_or("");
        let res = eval_cond(cond, params)?;
        results.push((level, res));
    }
    let result_of = |lvl: &str| -> Option<bool> {
        results
            .iter()
            .find(|(l, _)| *l == lvl)
            .and_then(|(_, r)| *r)
    };
    for level in ["chaoguimo", "weida", "none"] {
        if result_of(level) == Some(true) {
            let definition = getv(levels, level);
            let primary: Option<String> = judge_params.first().cloned();
            let actual = match &primary {
                Some(p) if !p.is_empty() => params.get(p).cloned().unwrap_or(JsonValue::Null),
                _ => JsonValue::Null,
            };
            let basis: Vec<JsonValue> = match item.get("basis") {
                Some(JsonValue::Array(entries)) => entries
                    .iter()
                    .map(|entry| {
                        JsonValue::obj(vec![
                            ("doc", getv(entry, "doc").clone()),
                            ("excerpt", getv(entry, "excerpt").clone()),
                        ])
                    })
                    .collect(),
                _ => Vec::new(),
            };
            return Ok(JsonValue::obj(vec![
                ("status", jstr("definite")),
                ("item_id", getv(item, "item_id").clone()),
                ("project_type", getv(item, "project_type").clone()),
                ("level", jstr(level)),
                ("label", getv(definition, "label").clone()),
                (
                    "duty",
                    definition.get("duty").cloned().unwrap_or(JsonValue::Null),
                ),
                ("cond", getv(definition, "cond").clone()),
                ("rule_id", getv(definition, "rule_id").clone()),
                (
                    "verdict",
                    jstr(if level == "none" { "pass" } else { "triggered" }),
                ),
                (
                    "param",
                    match &primary {
                        Some(p) => jstr(p.clone()),
                        None => JsonValue::Null,
                    },
                ),
                ("actual", actual),
                ("basis", JsonValue::Array(basis)),
                ("clause", getv(definition, "clause").clone()),
                ("note", item.get("note").cloned().unwrap_or(JsonValue::Null)),
            ]));
        }
    }
    if results.iter().any(|(_, r)| r.is_none()) {
        let joined = unknown.join(", ");
        let detail = if joined.is_empty() {
            "条件含未解析参数".to_string()
        } else {
            joined
        };
        let note = format!("分级参数缺失，待人工确认：{}", detail);
        let pt = item_project_type(item);
        return Ok(pending_json(
            Some(item),
            &note,
            Some(item_id),
            Some(&unknown),
            pt.as_deref(),
        ));
    }
    let pt = item_project_type(item);
    Ok(pending_json(
        Some(item),
        "清单条件未覆盖当前取值（条件全为假）",
        Some(item_id),
        None,
        pt.as_deref(),
    ))
}

fn grade_calc(subject: &JsonValue) -> Result<JsonValue, OrganError> {
    let grading = require_field(subject, "grading", "subject")?;
    if grading.as_object().is_none() {
        return Err(ve("grading 必须是对象".to_string()));
    }
    let item_id: String = if let Some(v) = get_nonnull(grading, "item_id") {
        text_field(v, "grading.item_id")?
    } else {
        let pv = require_field(grading, "project_type", "grading")?;
        let project_type = text_field(pv, "grading.project_type")?;
        match recognize_item(Some(&project_type)) {
            Some(id) => id,
            None => {
                return Err(ve(format!(
                    "工程类型未识别（无法匹配危大清单条目）：{}",
                    py_repr_str(&project_type)
                )))
            }
        }
    };
    let params_default = JsonValue::Object(vec![]);
    let params: &JsonValue = match grading.get("params") {
        Some(v) if v.truthy() => v,
        _ => &params_default,
    };
    if params.as_object().is_none() {
        return Err(ve("grading.params 必须是对象".to_string()));
    }
    let result = judge(&item_id, params)?;
    if result.get("status").and_then(|v| v.as_str()) != Some("definite") {
        let note = result.get("note").cloned().unwrap_or(JsonValue::Null);
        let unknown: Vec<String> = result
            .get("unknown_params")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        return Err(ve(format!(
            "危大分级参数不足：{}（缺 {}）",
            py_str(&note),
            unknown.join(", ")
        )));
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// 核查：构造限值 / 一致性 / 分级联动
// ---------------------------------------------------------------------------
struct Card {
    #[allow(dead_code)]
    card_type: String,
    project_type: String,
    #[allow(dead_code)]
    category: Option<String>,
    params: Vec<(String, JsonValue)>,
    unknown: Vec<JsonValue>,
}

impl Card {
    fn new(
        card_type: &str,
        project_type: &str,
        params: Vec<(String, JsonValue)>,
        unknown: Vec<JsonValue>,
        category: Option<String>,
    ) -> Result<Card, OrganError> {
        if card_type != "scheme" && card_type != "calcbook" {
            return Err(ve(format!(
                "card_type 须为 scheme/calcbook，得到 {}",
                py_repr_str(card_type)
            )));
        }
        Ok(Card {
            card_type: card_type.to_string(),
            project_type: project_type.to_string(),
            category,
            params,
            unknown,
        })
    }

    fn is_unknown(&self, name: &str) -> bool {
        self.unknown
            .iter()
            .any(|v| matches!(v, JsonValue::Str(s) if s == name))
    }

    fn is_known(&self, name: &str) -> bool {
        if self.is_unknown(name) {
            return false;
        }
        match self.params.iter().find(|(k, _)| k == name) {
            Some((_, v)) => !v.is_null(),
            None => false,
        }
    }

    fn value(&self, name: &str) -> JsonValue {
        if !self.is_known(name) {
            return JsonValue::Null;
        }
        self.params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .unwrap_or(JsonValue::Null)
    }
}

fn gate_passes(rule: &JsonValue, project_type: &str) -> bool {
    match rule.get("only_if") {
        Some(JsonValue::Array(keywords)) => keywords.iter().all(|kw| {
            kw.as_str()
                .map(|k| project_type.contains(k))
                .unwrap_or(false)
        }),
        Some(JsonValue::Str(s)) => s.chars().all(|c| project_type.contains(c)),
        Some(JsonValue::Object(pairs)) => {
            pairs.iter().all(|(k, _)| project_type.contains(k.as_str()))
        }
        _ => true,
    }
}

fn compare_num(actual: f64, op: &str, limit: f64) -> bool {
    let eps = eps_const();
    match op {
        "<=" => actual <= limit + eps,
        "<" => actual < limit + eps,
        ">=" => actual >= limit - eps,
        ">" => actual > limit - eps,
        "==" => (actual - limit).abs() <= eps,
        _ => (actual - limit).abs() > eps,
    }
}

enum RuleErr {
    Contract(OrganError),
    Skip(String),
    Input(OrganError),
}

fn eval_formula(raw: &str, scheme: &Card) -> Result<f64, RuleErr> {
    let stripped = py_strip(raw);
    let (factor_s, field_name) = match match_formula_str(stripped) {
        Some(x) => x,
        None => {
            return Err(RuleErr::Skip(format!(
                "限值表达式 {} 无法解析",
                py_repr_str(raw)
            )))
        }
    };
    let factor: f64 = factor_s
        .parse()
        .map_err(|_| RuleErr::Input(ve("限值系数无法解析".to_string())))?;
    let field = if field_name == "h" {
        "step"
    } else {
        "long_spacing"
    };
    if !scheme.is_known(field) {
        return Err(RuleErr::Skip(format!(
            "限值 {} 依赖字段 {} 未解析，待人工确认",
            py_repr_str(raw),
            field
        )));
    }
    let val = scheme.value(field);
    let fv = float_json(&val).ok_or_else(|| {
        RuleErr::Input(ve(format!("could not convert {} to float", val.py_repr())))
    })?;
    Ok(factor * fv)
}

fn walltie_branch(spacing_table: &JsonValue, scheme: &Card) -> Result<String, String> {
    let _ = spacing_table;
    let eps = eps_const();
    let rows = if scheme.is_known("rows") {
        Some(scheme.value("rows"))
    } else {
        None
    };
    let height = if scheme.is_known("build_height") {
        Some(scheme.value("build_height"))
    } else {
        None
    };
    let rows_double = matches!(&rows, Some(v) if eq_str(v, "double"));
    if rows_double {
        let h = match &height {
            Some(v) => v,
            None => return Err("连墙件间距分支不可定：搭设高度未解析，待人工确认".to_string()),
        };
        let hv = float_json(h)
            .ok_or_else(|| "连墙件间距分支不可定：搭设高度未解析，待人工确认".to_string())?;
        return Ok(if hv > 50.0 + eps {
            "双排悬挑_H>50m".to_string()
        } else {
            "双排落地_H≤50m".to_string()
        });
    }
    if matches!(&rows, Some(v) if eq_str(v, "single")) {
        let h = match &height {
            Some(v) => v,
            None => return Err("连墙件间距分支不可定：搭设高度未解析，待人工确认".to_string()),
        };
        let hv = float_json(h)
            .ok_or_else(|| "连墙件间距分支不可定：搭设高度未解析，待人工确认".to_string())?;
        if hv > 24.0 + eps {
            return Err("单排架 H>24m 超出表6.4.2 覆盖范围，待人工确认".to_string());
        }
        return Ok("单排_H≤24m".to_string());
    }
    Err("连墙件间距分支不可定：排数未解析，待人工确认".to_string())
}

fn resolve_limit(rule: &JsonValue, scheme: &Card) -> Result<(f64, String), RuleErr> {
    let ref_id = py_str(getv(rule, "limit_ref"));
    let threshold = PACK.threshold(&ref_id).map_err(RuleErr::Contract)?;
    let value = getv(threshold, "value");
    let key = rule.get("limit_key");
    match key {
        None | Some(JsonValue::Null) => {
            if value.as_object().is_some() {
                return Err(RuleErr::Contract(contract(format!(
                    "阈值 {} 为分支表，规则 {} 须给 limit_key",
                    ref_id,
                    py_str(getv(rule, "rule_id"))
                ))));
            }
            let v = as_float_req(value).map_err(RuleErr::Input)?;
            Ok((v, ref_id))
        }
        Some(key_val) => {
            if value.as_object().is_none() {
                return Err(RuleErr::Contract(contract(format!(
                    "阈值 {} 非分支表，规则 {} 不应给 limit_key",
                    ref_id,
                    py_str(getv(rule, "rule_id"))
                ))));
            }
            let branch_name = walltie_branch(value, scheme).map_err(RuleErr::Skip)?;
            let branch = value.get(&branch_name);
            let (raw, source) = match (branch, key_val) {
                (Some(JsonValue::Object(pairs)), JsonValue::Str(ks)) => {
                    match pairs.iter().find(|(k, _)| k == ks) {
                        Some((_, raw)) => (
                            raw.clone(),
                            format!("{}.{}.{}={}", ref_id, branch_name, ks, py_str(raw)),
                        ),
                        None => {
                            return Err(RuleErr::Skip(format!(
                                "阈值 {} 分支 {} 缺键 {}，待人工确认",
                                ref_id,
                                branch_name,
                                py_repr_str(ks)
                            )))
                        }
                    }
                }
                _ => {
                    return Err(RuleErr::Skip(format!(
                        "阈值 {} 分支 {} 缺键 {}，待人工确认",
                        ref_id,
                        branch_name,
                        key_val.py_repr()
                    )))
                }
            };
            if let JsonValue::Str(raw_s) = &raw {
                let v = eval_formula(raw_s, scheme)?;
                Ok((v, source))
            } else {
                let v = as_float_req(&raw).map_err(RuleErr::Input)?;
                Ok((v, source))
            }
        }
    }
}

fn check_consistency(
    rule: &JsonValue,
    scheme: &Card,
    calcbook: &Card,
) -> Result<(bool, JsonValue), OrganError> {
    let param = sstr(rule, "param");
    let scheme_known = scheme.is_known(&param);
    let calcbook_known = calcbook.is_known(&param);
    if !scheme_known || !calcbook_known {
        let mut missing: Vec<&str> = Vec::new();
        if !scheme_known {
            missing.push("方案卡");
        }
        if !calcbook_known {
            missing.push("验算书卡");
        }
        let reason = format!("{}缺少字段 {}，待人工确认", missing.join("与"), param);
        let payload = JsonValue::obj(vec![
            (
                "rule_id",
                rule.get("rule_id").cloned().unwrap_or(JsonValue::Null),
            ),
            ("name", rule.get("name").cloned().unwrap_or(JsonValue::Null)),
            ("check_type", jstr("consistency")),
            ("param", jstr(param.clone())),
            ("reason", jstr(reason)),
        ]);
        return Ok((false, payload));
    }
    let scheme_value = as_float_req(&scheme.value(&param))?;
    let calcbook_value = as_float_req(&calcbook.value(&param))?;
    let config = PACK.consistency();
    let tolerance_val: JsonValue = match rule.get("tolerance") {
        Some(v) => v.clone(),
        None => match getv(config, "tolerances").get(&param) {
            Some(v) => v.clone(),
            None => getv(config, "default_tolerance").clone(),
        },
    };
    let tolerance = as_float_req(&tolerance_val)?;
    let delta = calcbook_value - scheme_value;
    let mut base: Vec<(String, JsonValue)> = vec![
        ("rule_id".to_string(), getv(rule, "rule_id").clone()),
        (
            "name".to_string(),
            rule.get("name").cloned().unwrap_or(JsonValue::Null),
        ),
        ("check_type".to_string(), jstr("consistency")),
        ("param".to_string(), jstr(param.clone())),
        ("scheme_value".to_string(), jf(scheme_value)),
        ("calcbook_value".to_string(), jf(calcbook_value)),
        ("delta".to_string(), jf(delta)),
        ("tolerance".to_string(), jf(tolerance)),
        (
            "clause_refs".to_string(),
            rule.get("clause_refs")
                .cloned()
                .unwrap_or(JsonValue::Array(vec![])),
        ),
        (
            "advice".to_string(),
            rule.get("advice").cloned().unwrap_or(JsonValue::Null),
        ),
    ];
    let abs_delta = delta.abs();
    if abs_delta <= tolerance + eps_const() {
        set_field(&mut base, "verdict", jstr("pass"));
        set_field(&mut base, "level", JsonValue::Null);
        set_field(
            &mut base,
            "note",
            jstr(format!(
                "两卡取值一致（容差 {} 内）",
                py_format_fixed(tolerance, 3)
            )),
        );
        set_field(
            &mut base,
            "expr",
            jstr(format!(
                "方案={} vs 验算书={}（|Δ|={} ≤ 容差 {}）",
                fmt4(scheme_value),
                fmt4(calcbook_value),
                py_format_fixed(abs_delta, 3),
                py_format_fixed(tolerance, 3)
            )),
        );
        return Ok((true, JsonValue::Object(base)));
    }
    let worse_sign: i64 = match rule.get("worse_sign") {
        Some(v) => {
            int_json(v).ok_or_else(|| ve(format!("could not convert {} to int", v.py_repr())))?
        }
        None => match getv(config, "worse_sign").get(&param) {
            Some(v) => int_json(v)
                .ok_or_else(|| ve(format!("could not convert {} to int", v.py_repr())))?,
            None => 1,
        },
    };
    let scheme_worse = (scheme_value - calcbook_value) * (worse_sign as f64) > 0.0;
    let module_val = getv(config, "param_modules")
        .get(&param)
        .cloned()
        .unwrap_or_else(|| jstr("相关验算模块"));
    let module_str = py_str(&module_val);
    if scheme_worse {
        set_field(&mut base, "level", jstr("不合格"));
        set_field(
            &mut base,
            "impact",
            jstr(format!(
                "方案实况劣于验算书取值，实况未被验算覆盖（影响：{}）",
                module_str
            )),
        );
    } else {
        set_field(&mut base, "level", jstr("提示"));
        set_field(
            &mut base,
            "impact",
            jstr(format!(
                "验算书取值劣于方案实况（验算偏保守），两卡仍需统一（影响：{}）",
                module_str
            )),
        );
    }
    set_field(&mut base, "verdict", jstr("violation"));
    set_field(
        &mut base,
        "note",
        jstr("方案正文与验算书取值不一致；按影响方向定级（劣于=不合格）"),
    );
    set_field(
        &mut base,
        "expr",
        jstr(format!(
            "方案={} vs 验算书={}（|Δ|={} > 容差 {}）",
            fmt4(scheme_value),
            fmt4(calcbook_value),
            py_format_fixed(abs_delta, 3),
            py_format_fixed(tolerance, 3)
        )),
    );
    Ok((true, JsonValue::Object(base)))
}

fn confirmation_json(rule: &JsonValue, param: Option<&JsonValue>, reason: &str) -> JsonValue {
    JsonValue::obj(vec![
        (
            "rule_id",
            rule.get("rule_id").cloned().unwrap_or(JsonValue::Null),
        ),
        ("name", rule.get("name").cloned().unwrap_or(JsonValue::Null)),
        (
            "check_type",
            rule.get("check_type").cloned().unwrap_or(JsonValue::Null),
        ),
        ("param", param.cloned().unwrap_or(JsonValue::Null)),
        ("reason", jstr(reason)),
    ])
}

#[allow(clippy::needless_late_init)]
fn run_threshold(
    rule: &JsonValue,
    scheme: &Card,
    findings: &mut Vec<JsonValue>,
    confirmations: &mut Vec<JsonValue>,
) -> Result<(), OrganError> {
    let param_val = rule.get("param").cloned().unwrap_or(JsonValue::Null);
    let param = param_val.as_str().unwrap_or("").to_string();
    let computed = rule.get("computed");
    let actual: f64;
    if computed.map(|v| v.truthy()).unwrap_or(false) {
        let computed_str = computed.and_then(|v| v.as_str()).unwrap_or("");
        let names: Vec<String> = computed_str
            .split('*')
            .map(|s| py_strip(s).to_string())
            .collect();
        let missing: Vec<String> = names
            .iter()
            .filter(|n| !scheme.is_known(n))
            .cloned()
            .collect();
        if !missing.is_empty() {
            confirmations.push(confirmation_json(
                rule,
                Some(&param_val),
                &format!("计算字段 {} 未解析，待人工确认", missing.join(", ")),
            ));
            return Ok(());
        }
        let mut acc = 1.0;
        for name in &names {
            acc *= as_float_req(&scheme.value(name))?;
        }
        actual = acc;
    } else {
        if !scheme.is_known(&param) {
            confirmations.push(confirmation_json(
                rule,
                Some(&param_val),
                &format!("参数 {} 未解析/低置信度，待人工确认", py_str(&param_val)),
            ));
            return Ok(());
        }
        actual = as_float_req(&scheme.value(&param))?;
    }
    match resolve_limit(rule, scheme) {
        Err(RuleErr::Contract(e)) => {
            confirmations.push(confirmation_json(
                rule,
                Some(&param_val),
                &format!("限值依据不可用：{}", e.message),
            ));
            Ok(())
        }
        Err(RuleErr::Skip(reason)) => {
            confirmations.push(confirmation_json(rule, Some(&param_val), &reason));
            Ok(())
        }
        Err(RuleErr::Input(e)) => Err(e),
        Ok((limit, limit_source)) => {
            let op = sstr(rule, "op");
            let ok = compare_num(actual, &op, limit);
            let level_val = if ok {
                JsonValue::Null
            } else {
                rule.get("level").cloned().unwrap_or(JsonValue::Null)
            };
            let finding = JsonValue::obj(vec![
                ("rule_id", getv(rule, "rule_id").clone()),
                ("name", rule.get("name").cloned().unwrap_or(JsonValue::Null)),
                ("check_type", jstr("threshold")),
                ("param", param_val.clone()),
                ("verdict", jstr(if ok { "pass" } else { "violation" })),
                ("level", level_val),
                (
                    "expr",
                    jstr(format!("{} {} {}", num_fmt(actual), op, num_fmt(limit))),
                ),
                ("actual", jf(actual)),
                ("op", jstr(op)),
                ("limit_value", jf(limit)),
                ("limit_source", jstr(limit_source)),
                (
                    "clause_refs",
                    rule.get("clause_refs")
                        .cloned()
                        .unwrap_or(JsonValue::Array(vec![])),
                ),
                (
                    "advice",
                    rule.get("advice").cloned().unwrap_or(JsonValue::Null),
                ),
            ]);
            findings.push(finding);
            Ok(())
        }
    }
}

fn run_presence(
    rule: &JsonValue,
    scheme: &Card,
    findings: &mut Vec<JsonValue>,
    confirmations: &mut Vec<JsonValue>,
) {
    let param_val = rule.get("param").cloned().unwrap_or(JsonValue::Null);
    let param = param_val.as_str().unwrap_or("").to_string();
    if !scheme.is_known(&param) {
        confirmations.push(confirmation_json(
            rule,
            Some(&param_val),
            &format!("参数 {} 未解析/低置信度，待人工确认", py_str(&param_val)),
        ));
        return;
    }
    let present = scheme.value(&param).truthy();
    let level_val = if present {
        JsonValue::Null
    } else {
        rule.get("level").cloned().unwrap_or(JsonValue::Null)
    };
    let finding = JsonValue::obj(vec![
        ("rule_id", getv(rule, "rule_id").clone()),
        ("name", rule.get("name").cloned().unwrap_or(JsonValue::Null)),
        ("check_type", jstr("presence")),
        ("param", param_val.clone()),
        ("verdict", jstr(if present { "pass" } else { "violation" })),
        ("level", level_val),
        (
            "expr",
            jstr(format!(
                "{} 在位={}",
                py_str(&param_val),
                if present { "是" } else { "否" }
            )),
        ),
        (
            "clause_refs",
            rule.get("clause_refs")
                .cloned()
                .unwrap_or(JsonValue::Array(vec![])),
        ),
        (
            "advice",
            rule.get("advice").cloned().unwrap_or(JsonValue::Null),
        ),
    ]);
    findings.push(finding);
}

fn run_grading_rule(
    rule: &JsonValue,
    scheme: &Card,
    grading_result: &JsonValue,
    findings: &mut Vec<JsonValue>,
    confirmations: &mut Vec<JsonValue>,
) -> Result<(), OrganError> {
    let require_level = rule
        .get("require_level")
        .cloned()
        .unwrap_or(JsonValue::Null);
    let evidence_param_val = rule
        .get("evidence_param")
        .cloned()
        .unwrap_or(JsonValue::Null);
    let evidence_param_s = evidence_param_val.as_str().map(|s| s.to_string());
    if eq_str(getv(grading_result, "status"), "pending") {
        let note = grading_result
            .get("note")
            .cloned()
            .unwrap_or(JsonValue::Null);
        let reason = format!("分级判定待人工确认（{}），本条暂不执行", py_str(&note));
        confirmations.push(confirmation_json(rule, Some(&evidence_param_val), &reason));
        return Ok(());
    }
    let gr_level = get_nonnull(grading_result, "level");
    let req_level_s = require_level.as_str();
    let levels_equal = match (gr_level, req_level_s) {
        (None, None) => true,
        (Some(v), Some(s)) => eq_str(v, s),
        _ => false,
    };
    if !levels_equal {
        let gr_level_text = match grading_result.get("level") {
            Some(v) => py_str(v),
            None => "None".to_string(),
        };
        let req_text = py_str(&require_level);
        let finding = JsonValue::obj(vec![
            ("rule_id", getv(rule, "rule_id").clone()),
            ("name", rule.get("name").cloned().unwrap_or(JsonValue::Null)),
            ("check_type", jstr("grading")),
            (
                "param",
                grading_result
                    .get("param")
                    .cloned()
                    .unwrap_or(JsonValue::Null),
            ),
            ("verdict", jstr("pass")),
            ("level", JsonValue::Null),
            (
                "expr",
                jstr(format!(
                    "当前分级={}，不适用本条（要求={}）",
                    gr_level_text, req_text
                )),
            ),
            (
                "actual",
                grading_result
                    .get("actual")
                    .cloned()
                    .unwrap_or(JsonValue::Null),
            ),
            (
                "clause_refs",
                rule.get("clause_refs")
                    .cloned()
                    .unwrap_or(JsonValue::Array(vec![])),
            ),
        ]);
        findings.push(finding);
        return Ok(());
    }
    let known = evidence_param_s
        .as_ref()
        .map(|s| scheme.is_known(s))
        .unwrap_or(false);
    if !known {
        let label = rule
            .get("evidence_label")
            .map(py_str)
            .unwrap_or_else(|| "None".to_string());
        confirmations.push(confirmation_json(
            rule,
            Some(&evidence_param_val),
            &format!("方案未解析到{}关键词，待人工确认", label),
        ));
        return Ok(());
    }
    let ev_s = evidence_param_s.unwrap_or_default();
    let evidenced = scheme.value(&ev_s).truthy();
    let actual_val = grading_result
        .get("actual")
        .cloned()
        .unwrap_or(JsonValue::Null);
    let actual_f = as_float_req(&actual_val)?;
    let gr_param_text = match grading_result.get("param") {
        Some(v) => py_str(v),
        None => "None".to_string(),
    };
    let label_suffix = match rule.get("evidence_label") {
        Some(v) => py_str(v),
        None => String::new(),
    };
    let expr = format!(
        "分级={}（{}={}）且方案{}{}",
        py_str(&require_level),
        gr_param_text,
        num_fmt(actual_f),
        if evidenced { "已载明" } else { "未载明" },
        label_suffix
    );
    let level_val = if evidenced {
        JsonValue::Null
    } else {
        rule.get("level").cloned().unwrap_or(JsonValue::Null)
    };
    let finding = JsonValue::obj(vec![
        ("rule_id", getv(rule, "rule_id").clone()),
        ("name", rule.get("name").cloned().unwrap_or(JsonValue::Null)),
        ("check_type", jstr("grading")),
        (
            "param",
            grading_result
                .get("param")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        ("evidence_param", evidence_param_val.clone()),
        ("evidenced", JsonValue::Bool(evidenced)),
        (
            "verdict",
            jstr(if evidenced { "pass" } else { "violation" }),
        ),
        ("level", level_val),
        ("expr", jstr(expr)),
        ("actual", actual_val),
        (
            "clause_refs",
            rule.get("clause_refs")
                .cloned()
                .unwrap_or(JsonValue::Array(vec![])),
        ),
        (
            "advice",
            rule.get("advice").cloned().unwrap_or(JsonValue::Null),
        ),
    ]);
    findings.push(finding);
    Ok(())
}

fn run_checks(
    scheme: &Card,
    calcbook: &Card,
    grading_result: &JsonValue,
) -> Result<(Vec<JsonValue>, Vec<JsonValue>), OrganError> {
    let mut findings: Vec<JsonValue> = Vec::new();
    let mut confirmations: Vec<JsonValue> = Vec::new();
    if let Some(JsonValue::Array(rules)) = PACK.checks().get("rules") {
        for rule in rules {
            let status = rule.get("status");
            if status.and_then(|v| v.as_str()) != Some("已核对") {
                let status_text = status.map(py_str).unwrap_or_else(|| "None".to_string());
                let param_val = rule.get("param").cloned().unwrap_or(JsonValue::Null);
                confirmations.push(confirmation_json(
                    rule,
                    Some(&param_val),
                    &format!("规则 status={}（未核对），不得执行", status_text),
                ));
                continue;
            }
            if !gate_passes(rule, &scheme.project_type) {
                continue;
            }
            let check_type_val = getv(rule, "check_type");
            match check_type_val.as_str() {
                Some("threshold") => {
                    run_threshold(rule, scheme, &mut findings, &mut confirmations)?
                }
                Some("presence") => run_presence(rule, scheme, &mut findings, &mut confirmations),
                Some("consistency") => {
                    let (is_finding, payload) = check_consistency(rule, scheme, calcbook)?;
                    if is_finding {
                        findings.push(payload);
                    } else {
                        confirmations.push(payload);
                    }
                }
                Some("grading") => run_grading_rule(
                    rule,
                    scheme,
                    grading_result,
                    &mut findings,
                    &mut confirmations,
                )?,
                _ => {
                    return Err(contract(format!(
                        "未知 check_type {}",
                        check_type_val.py_repr()
                    )))
                }
            }
        }
    }
    Ok((findings, confirmations))
}

fn scheme_card(raw: &JsonValue, label: &str) -> Result<Card, OrganError> {
    if raw.as_object().is_none() {
        return Err(ve(format!("{} 必须是对象", label)));
    }
    let project_type: String = match get_nonnull(raw, "project_type") {
        Some(v) => text_field(v, &format!("{}.project_type", label))?,
        None => String::new(),
    };
    let params_default = JsonValue::Object(vec![]);
    let params_raw: &JsonValue = match raw.get("params") {
        Some(v) if v.truthy() => v,
        _ => &params_default,
    };
    if params_raw.as_object().is_none() {
        return Err(ve(format!("{}.params 必须是对象", label)));
    }
    let mut params: Vec<(String, JsonValue)> = Vec::new();
    if let JsonValue::Object(pairs) = params_raw {
        for (name, value) in pairs {
            if value.as_object().is_some() && has_key(value, "value") {
                params.push((name.clone(), getv(value, "value").clone()));
            } else {
                params.push((name.clone(), value.clone()));
            }
        }
    }
    let unknown_default = JsonValue::Array(vec![]);
    let unknown_raw: &JsonValue = match raw.get("unknown") {
        Some(v) if v.truthy() => v,
        _ => &unknown_default,
    };
    let unknown: Vec<JsonValue> = match unknown_raw {
        JsonValue::Array(items) => items.clone(),
        _ => return Err(ve(format!("{}.unknown 必须是数组", label))),
    };
    let category = match get_nonnull(raw, "category") {
        Some(v) => Some(enum_str(
            v,
            &format!("{}.category", label),
            &["coupler_steel_pipe_scaffold", "formwork_support"],
        )?),
        None => None,
    };
    let kind = if label.ends_with("calcbook") {
        "calcbook"
    } else {
        "scheme"
    };
    Card::new(kind, &project_type, params, unknown, category)
}

// ---------------------------------------------------------------------------
// M-1 计算册行素材：公式 IR / inputs / intermediates / review
// ---------------------------------------------------------------------------
fn ir_num(value: f64, unit: &str, dimension: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", jstr("num")),
        ("value", jf(value)),
        ("unit", jstr(unit)),
        ("dimension", jstr(dimension)),
    ])
}

fn ir_param(param_id: &str) -> JsonValue {
    JsonValue::obj(vec![("kind", jstr("param")), ("param_id", jstr(param_id))])
}

fn ir_intermediate(intermediate_id: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", jstr("intermediate")),
        ("id", jstr(intermediate_id)),
    ])
}

fn ir_const(name: &str, value: f64, unit: &str, dimension: &str, source_ref: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", jstr("const")),
        ("name", jstr(name)),
        ("value", jf(value)),
        ("unit", jstr(unit)),
        ("dimension", jstr(dimension)),
        ("source_ref", jstr(source_ref)),
    ])
}

fn ir_op(op: &str, args: Vec<JsonValue>) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", jstr("op")),
        ("op", jstr(op)),
        ("args", JsonValue::Array(args)),
    ])
}

fn ir_convert(value: JsonValue, from_unit: &str, to_unit: &str, factor: f64) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", jstr("convert")),
        ("value", value),
        ("from_unit", jstr(from_unit)),
        ("to_unit", jstr(to_unit)),
        ("factor", jf(factor)),
    ])
}

fn ir_table(
    table_id: &str,
    row: Vec<(&str, JsonValue)>,
    column: JsonValue,
    lookup_mode: &str,
) -> JsonValue {
    JsonValue::obj(vec![
        ("kind", jstr("table")),
        ("table_id", jstr(table_id)),
        ("row", JsonValue::obj(row)),
        ("column", column),
        ("lookup_mode", jstr(lookup_mode)),
    ])
}

fn review_payload(key: &str) -> Result<(String, Option<JsonValue>, Option<JsonValue>), OrganError> {
    let entry = PACK.clause(key)?;
    let status = match entry.get("review_status").and_then(|v| v.as_str()) {
        Some("verified") => "verified",
        Some("unverified") => "unverified",
        _ => "unverified",
    };
    let review_ref = match entry.get("review_ref") {
        None | Some(JsonValue::Null) => None,
        Some(v) => Some(v.clone()),
    };
    let reviewed_on = match entry.get("reviewed_on") {
        None | Some(JsonValue::Null) => None,
        Some(v) => Some(v.clone()),
    };
    if status == "verified" {
        let truthy = review_ref.as_ref().map(|v| v.truthy()).unwrap_or(false);
        if !truthy {
            return Err(contract(format!(
                "条款 {} review_status=verified 但缺 review_ref",
                key
            )));
        }
    }
    Ok((status.to_string(), review_ref, reviewed_on))
}

fn clause_reviews_json(key: &str, basis: &Basis) -> Result<JsonValue, OrganError> {
    let entry = PACK.clause(key)?;
    let code = py_str(getv(entry, "code"));
    let clause_name = py_str(getv(entry, "clause"));
    let clause = basis.clause_ref(&code, &clause_name)?;
    let (status, review_ref, reviewed_on) = review_payload(key)?;
    let mut pairs: Vec<(String, JsonValue)> = vec![
        ("code".to_string(), jstr(clause.code.clone())),
        ("clause".to_string(), jstr(clause.clause.clone())),
        ("version".to_string(), jstr(clause.version.clone())),
        ("review_status".to_string(), jstr(status)),
    ];
    if let Some(v) = review_ref {
        pairs.push(("review_ref".to_string(), v));
    }
    if let Some(v) = reviewed_on {
        pairs.push(("reviewed_on".to_string(), v));
    }
    Ok(JsonValue::Object(pairs))
}

fn inter_json(
    id: &str,
    symbol: &str,
    expr: JsonValue,
    value: JsonValue,
    unit: &str,
    dim: &str,
) -> JsonValue {
    JsonValue::obj(vec![
        ("id", jstr(id)),
        ("symbol", jstr(symbol)),
        ("expr", expr),
        ("value", value),
        ("unit", jstr(unit)),
        ("dimension", jstr(dim)),
    ])
}

fn book_line_m1(
    result: &JsonValue,
    card: &JsonValue,
    basis: &Basis,
    book_params: &JsonValue,
) -> Result<JsonValue, OrganError> {
    let meta = getv(getv(getv(data(), "modules"), "M-1"), "book");
    let detail = getv(result, "detail");
    let checks_arr = result
        .get("checks")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let check = checks_arr.first().expect("M-1 result has one check");
    if book_params.as_object().is_none() {
        return Err(contract("book build 未提供 case 参数视图".to_string()));
    }
    let mut inputs: Vec<JsonValue> = Vec::new();
    let params_meta = meta
        .get("params")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for spec in &params_meta {
        let param_id = sstr(spec, "param_id");
        let view = match book_params.get(&param_id) {
            Some(v) if v.as_object().is_some() => v,
            _ => return Err(contract(format!("case 参数视图缺 {}", param_id))),
        };
        let u = view.get("unit");
        let dim = view.get("dimension");
        let su = spec.get("unit");
        let sdim = spec.get("dimension");
        if u != su || dim != sdim {
            let rep = |o: Option<&JsonValue>| -> String {
                match o {
                    Some(v) => v.py_repr(),
                    None => "None".to_string(),
                }
            };
            return Err(ve(format!(
                "参数 {} 单位/量纲不符：case={}/{}，器官={}/{}",
                param_id,
                rep(u),
                rep(dim),
                rep(su),
                rep(sdim)
            )));
        }
        let source = view.get("source");
        let source_ok = matches!(
            source.and_then(|v| v.as_str()),
            Some("case") | Some("derived") | Some("table") | Some("code_default")
        );
        if !source_ok {
            let rep = match source {
                Some(v) => v.py_repr(),
                None => "None".to_string(),
            };
            return Err(contract(format!("参数 {} source 非法：{}", param_id, rep)));
        }
        let value = view.get("value").cloned().unwrap_or(JsonValue::Null);
        inputs.push(JsonValue::obj(vec![
            ("param_id", jstr(param_id.clone())),
            ("symbol", getv(spec, "symbol").clone()),
            ("value", value),
            ("unit", view.get("unit").cloned().unwrap_or(JsonValue::Null)),
            (
                "dimension",
                view.get("dimension").cloned().unwrap_or(JsonValue::Null),
            ),
            ("source", source.cloned().unwrap_or(JsonValue::Null)),
        ]));
    }

    let la_m = number_val(getv(card, "long_spacing_m"), "long_spacing_m")?;
    let lb_m = number_val(getv(card, "cross_spacing_m"), "cross_spacing_m")?;
    let h_m = number_val(getv(card, "build_height_m"), "build_height_m")?;
    let area_m2 = la_m * lb_m / 2.0;

    let k = fnum(PACK.constants(), "k_length_add");
    let (gamma_g, gamma_q, _) = partial_factors_130()?;
    let (a_mm2, _, _, i_mm) = section_props()?;
    let f = steel_f130()?;

    let la_node = ir_convert(ir_param("long_spacing"), "mm", "m", 0.001);
    let lb_node = ir_convert(ir_param("cross_spacing"), "mm", "m", 0.001);
    let h_node = ir_convert(ir_param("build_height"), "mm", "m", 0.001);
    let area_node = ir_op(
        "/",
        vec![
            ir_op("*", vec![la_node.clone(), lb_node.clone()]),
            ir_num(2.0, "-", "count"),
        ],
    );
    let board_term = ir_op(
        "*",
        vec![
            ir_op("*", vec![ir_param("board_load"), ir_param("board_layers")]),
            area_node.clone(),
        ],
    );
    let rail_term = ir_op(
        "*",
        vec![
            ir_op("*", vec![ir_param("rail_load"), ir_param("board_layers")]),
            la_node.clone(),
        ],
    );
    let net_term = ir_op(
        "*",
        vec![
            ir_op("*", vec![ir_param("safety_net_load"), la_node.clone()]),
            h_node.clone(),
        ],
    );
    let ng2k_node = ir_op("+", vec![ir_op("+", vec![board_term, rail_term]), net_term]);
    let ng1k_node = ir_op("*", vec![ir_param("gk_struct"), h_node.clone()]);
    let nqk_node = ir_op("*", vec![ir_param("live_load"), area_node.clone()]);
    let n_design_node = ir_op(
        "+",
        vec![
            ir_op(
                "*",
                vec![
                    ir_const("γG", gamma_g, "-", "ratio", "JGJ130-5.1.2"),
                    ir_op("+", vec![ng1k_node.clone(), ng2k_node.clone()]),
                ],
            ),
            ir_op(
                "*",
                vec![
                    ir_const("γQ", gamma_q, "-", "ratio", "JGJ130-5.1.2"),
                    nqk_node.clone(),
                ],
            ),
        ],
    );

    let mu_node = ir_table(
        "JGJ130-5.2.8-mu",
        vec![
            ("rows", getv(card, "rows").clone()),
            ("lb_mm", jf(lb_m * 1000.0)),
        ],
        getv(card, "wall_tie").clone(),
        "exact",
    );
    let l0_node = ir_op(
        "*",
        vec![
            ir_op(
                "*",
                vec![
                    ir_const("k", k, "-", "ratio", "JGJ130-5.2.8"),
                    mu_node.clone(),
                ],
            ),
            ir_param("step"),
        ],
    );
    let lambda_node = ir_op(
        "/",
        vec![
            ir_intermediate("l0"),
            ir_const("i", i_mm, "mm", "length", "JGJ130-B.0.1"),
        ],
    );
    let phi_node = ir_table(
        "JGJ130-A.0.6-phi",
        vec![("lambda", jstr("ceil"))],
        jstr("Q235"),
        "ceil",
    );
    let sigma_node = ir_op(
        "/",
        vec![
            ir_convert(ir_intermediate("N_design"), "kN", "N", 1000.0),
            ir_op(
                "*",
                vec![
                    ir_intermediate("phi"),
                    ir_const("A", a_mm2, "mm2", "area", "JGJ130-B.0.1"),
                ],
            ),
        ],
    );
    let f_node = ir_const("f", f, "N/mm2", "stress", "JGJ130-5.1.6");
    let formula_ir = JsonValue::obj(vec![
        ("kind", jstr("compare")),
        ("comparator", jstr("<=")),
        ("lhs", sigma_node.clone()),
        ("rhs", f_node),
    ]);

    let detail_val = |key: &str| -> JsonValue { getv(detail, key).clone() };
    let intermediates = vec![
        inter_json("la_m", "la", la_node.clone(), jf(la_m), "m", "length"),
        inter_json("lb_m", "lb", lb_node.clone(), jf(lb_m), "m", "length"),
        inter_json("H_m", "H", h_node.clone(), jf(h_m), "m", "length"),
        inter_json(
            "area_m2",
            "A_b",
            area_node.clone(),
            jf(area_m2),
            "m2",
            "area",
        ),
        inter_json(
            "NG1k",
            "NG1k",
            ng1k_node.clone(),
            detail_val("NG1k_kN"),
            "kN",
            "force",
        ),
        inter_json(
            "NG2k",
            "NG2k",
            ng2k_node.clone(),
            detail_val("NG2k_kN"),
            "kN",
            "force",
        ),
        inter_json(
            "NQk",
            "NQk",
            nqk_node.clone(),
            detail_val("NQk_kN"),
            "kN",
            "force",
        ),
        inter_json(
            "N_design",
            "N",
            n_design_node.clone(),
            detail_val("N_design_kN"),
            "kN",
            "force",
        ),
        inter_json("mu", "μ", mu_node.clone(), detail_val("mu"), "-", "ratio"),
        inter_json(
            "l0",
            "l0",
            l0_node.clone(),
            detail_val("l0_mm"),
            "mm",
            "length",
        ),
        inter_json(
            "lambda",
            "λ",
            lambda_node.clone(),
            detail_val("lambda"),
            "-",
            "ratio",
        ),
        inter_json(
            "phi",
            "φ",
            phi_node.clone(),
            detail_val("phi"),
            "-",
            "ratio",
        ),
        inter_json(
            "sigma",
            "σ",
            sigma_node.clone(),
            detail_val("sigma_N_per_mm2"),
            "N/mm2",
            "stress",
        ),
    ];

    let key = "m1.stability";
    let entry = PACK.clause(key)?;
    let clause = basis.clause_ref(&py_str(getv(entry, "code")), &py_str(getv(entry, "clause")))?;
    let (status, review_ref, reviewed_on) = review_payload(key)?;
    let mut basis_pairs: Vec<(String, JsonValue)> = vec![
        ("code".to_string(), jstr(clause.code.clone())),
        ("clause".to_string(), jstr(clause.clause.clone())),
        ("version".to_string(), jstr(clause.version.clone())),
        ("text".to_string(), jstr(clause.text.clone())),
        ("review_status".to_string(), jstr(status)),
    ];
    if let Some(v) = review_ref {
        basis_pairs.push(("review_ref".to_string(), v));
    }
    if let Some(v) = reviewed_on {
        basis_pairs.push(("reviewed_on".to_string(), v));
    }
    let basis_payload = JsonValue::Object(basis_pairs);

    let clause_refs_vals: Vec<JsonValue> = meta
        .get("clause_refs")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let clause_keys_vals: Vec<JsonValue> = meta
        .get("clause_keys")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    if clause_refs_vals.len() != clause_keys_vals.len() {
        return Err(contract(
            "M-1 book clause_refs 与 clause_keys 数量不一致".to_string(),
        ));
    }
    let mut clause_reviews: Vec<JsonValue> = Vec::new();
    for (ref_v, key_v) in clause_refs_vals.iter().zip(clause_keys_vals.iter()) {
        let clause_key = key_v.as_str().unwrap_or("");
        let mut payload = clause_reviews_json(clause_key, basis)?;
        payload.set("ref", ref_v.clone());
        clause_reviews.push(payload);
    }

    let verdict = if sstr(check, "verdict") == "pass" {
        "ok"
    } else {
        "rejected"
    };
    let expr_text = sstr(check, "expr");
    let readable = format!(
        "{}；N=1.2(NG1k+NG2k)+1.4ΣNQk；l0=k·μ·h；λ=l0/i；φ=表A.0.6[ceil(λ)]",
        expr_text
    );
    let mut warnings_vals: Vec<JsonValue> = result
        .get("warnings")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    warnings_vals.push(jstr(CODE_TEXT_WARNING));
    let sigma_val = getv(detail, "sigma_N_per_mm2")
        .as_f64()
        .expect("sigma detail numeric");
    let ratio_val = getv(check, "ratio").as_f64().expect("ratio numeric");

    Ok(JsonValue::obj(vec![
        ("section_id", getv(meta, "section_id").clone()),
        ("item_id", getv(check, "item").clone()),
        ("title", getv(meta, "title").clone()),
        ("kind", getv(meta, "kind").clone()),
        ("basis", basis_payload),
        ("inputs", JsonValue::Array(inputs)),
        (
            "formula",
            JsonValue::obj(vec![("readable", jstr(readable)), ("ir", formula_ir)]),
        ),
        ("intermediates", JsonValue::Array(intermediates)),
        (
            "result",
            JsonValue::obj(vec![
                ("value", jf(sigma_val)),
                ("unit", jstr("N/mm2")),
                ("dimension", jstr("stress")),
            ]),
        ),
        (
            "limit",
            JsonValue::obj(vec![
                ("value", jf(f)),
                ("unit", jstr("N/mm2")),
                ("dimension", jstr("stress")),
                ("comparator", jstr("<=")),
                (
                    "source",
                    JsonValue::obj(vec![
                        ("kind", jstr("table")),
                        ("ref", jstr("T-JGJ130-steel-design（JGJ130-5.1.6）")),
                    ]),
                ),
            ]),
        ),
        ("ratio", jf(ratio_val)),
        ("verdict", jstr(verdict)),
        (
            "depends_on",
            meta.get("depends_on_params")
                .cloned()
                .unwrap_or(JsonValue::Array(vec![])),
        ),
        ("clause_refs", JsonValue::Array(clause_refs_vals.clone())),
        ("clause_reviews", JsonValue::Array(clause_reviews)),
        ("warnings", JsonValue::Array(warnings_vals)),
    ]))
}

// ---------------------------------------------------------------------------
// 记录构造
// ---------------------------------------------------------------------------
fn calc_clause(module_id: &str, item: &str) -> &'static str {
    match (module_id, item) {
        ("M-1", "lizhigan_stability") => "m1.stability",
        ("M-2", "lizhigan_stability") => "m2.stability",
        ("M-3", "bending_strength") => "m3.bending",
        ("M-3", "deflection") => "m3.deflection",
        ("M-3", "antislip") => "m3.antislip",
        ("M-4", "tie_strength") => "m4.strength",
        ("M-4", "tie_stability") => "m4.stability",
        ("M-4", "antislip") => "m4.antislip",
        ("M-5", "foundation_bearing") => "m5.foundation",
        ("M-6", "column_stability") => "m6.column",
        ("M-6", "foundation_bearing") => "m6.foundation",
        _ => panic!("no calc clause for {module_id}.{item}"),
    }
}

fn make_record(
    item_id: &str,
    verdict: &str,
    message: String,
    basis_ref: &ClauseRef,
    evidence: Vec<(String, JsonValue)>,
) -> Result<Record, OrganError> {
    if item_id.is_empty() || item_id.trim().is_empty() {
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

fn calc_records(
    module_id: &str,
    result: &JsonValue,
    basis: &Basis,
    book_params: Option<&JsonValue>,
    card: Option<&JsonValue>,
) -> Result<Vec<Record>, OrganError> {
    let book_line: Option<JsonValue> = match book_params {
        None => None,
        Some(bp) => {
            if module_id != "M-1" {
                return Err(contract(format!(
                    "本切片只为 M-1 提供 book_line，得到 {}",
                    module_id
                )));
            }
            let card = match card {
                Some(c) if c.as_object().is_some() => c,
                _ => return Err(contract("book_line 缺少参数卡".to_string())),
            };
            Some(book_line_m1(result, card, basis, bp)?)
        }
    };
    let mut records: Vec<Record> = Vec::new();
    let checks = result
        .get("checks")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let module_field = getv(result, "module_id").clone();
    for check in &checks {
        let item = sstr(check, "item");
        let key = calc_clause(module_id, &item);
        let verdict = if sstr(check, "verdict") == "pass" {
            "ok"
        } else {
            "rejected"
        };
        let basis_ref = PACK.rule_ref(basis, key)?;
        let mut evidence: Vec<(String, JsonValue)> = vec![
            ("module".to_string(), jstr(module_id)),
            ("check".to_string(), jstr(item.clone())),
            ("formula".to_string(), getv(check, "expr").clone()),
            (
                "substituted".to_string(),
                getv(check, "substituted").clone(),
            ),
            ("ratio".to_string(), getv(check, "ratio").clone()),
            ("limit".to_string(), getv(check, "limit").clone()),
            (
                "clause_refs".to_string(),
                getv(check, "clause_refs").clone(),
            ),
            ("detail".to_string(), getv(result, "detail").clone()),
            ("warnings".to_string(), getv(result, "warnings").clone()),
        ];
        if let Some(bl) = &book_line {
            evidence.push(("book_line".to_string(), bl.clone()));
        }
        let item_id = format!("{}.{}", module_id, item);
        let message = format!(
            "{}：{}",
            py_str(&module_field),
            py_str(getv(check, "substituted"))
        );
        records.push(make_record(
            &item_id, verdict, message, &basis_ref, evidence,
        )?);
    }
    Ok(records)
}

fn grading_record(result: &JsonValue, basis: &Basis) -> Result<Record, OrganError> {
    if eq_str(getv(result, "status"), "pending") {
        let note = result.get("note").cloned().unwrap_or(JsonValue::Null);
        let clause_val = result.get("clause").cloned().unwrap_or(JsonValue::Null);
        let clause_key = if clause_val.truthy() {
            py_str(&clause_val)
        } else {
            "31-scope".to_string()
        };
        let basis_ref = PACK.rule_ref(basis, &clause_key)?;
        let message = format!("危大分级待人工确认：{}", py_str(&note));
        let evidence = vec![
            ("status".to_string(), jstr("pending")),
            (
                "item_id".to_string(),
                result.get("item_id").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "project_type".to_string(),
                result
                    .get("project_type")
                    .cloned()
                    .unwrap_or(JsonValue::Null),
            ),
            (
                "unknown_params".to_string(),
                result
                    .get("unknown_params")
                    .cloned()
                    .unwrap_or(JsonValue::Array(vec![])),
            ),
            ("note".to_string(), note),
        ];
        return make_record("grading.pending", "ok", message, &basis_ref, evidence);
    }
    let item_id_val = getv(result, "item_id").clone();
    let item_id_text = py_str(&item_id_val);
    let project_type = getv(result, "project_type").clone();
    let label = getv(result, "label").clone();
    let cond = result.get("cond").cloned().unwrap_or(JsonValue::Null);
    let message = format!(
        "{} → {}（{}）",
        py_str(&project_type),
        py_str(&label),
        py_str(&cond)
    );
    let clause_key = py_str(getv(result, "clause"));
    let basis_ref = PACK.rule_ref(basis, &clause_key)?;
    let evidence = vec![
        ("status".to_string(), jstr("definite")),
        ("item_id".to_string(), item_id_val.clone()),
        ("project_type".to_string(), project_type),
        ("level".to_string(), getv(result, "level").clone()),
        ("label".to_string(), label),
        (
            "duty".to_string(),
            result.get("duty").cloned().unwrap_or(JsonValue::Null),
        ),
        ("cond".to_string(), cond),
        ("rule_id".to_string(), getv(result, "rule_id").clone()),
        (
            "param".to_string(),
            result.get("param").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "actual".to_string(),
            result.get("actual").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "basis".to_string(),
            result
                .get("basis")
                .cloned()
                .unwrap_or(JsonValue::Array(vec![])),
        ),
        (
            "note".to_string(),
            result.get("note").cloned().unwrap_or(JsonValue::Null),
        ),
    ];
    make_record(
        &format!("grading.{}", item_id_text),
        "ok",
        message,
        &basis_ref,
        evidence,
    )
}

fn finding_record(
    rule: &JsonValue,
    finding: &JsonValue,
    basis: &Basis,
) -> Result<Record, OrganError> {
    let verdict = if sstr(finding, "verdict") == "pass" {
        "ok"
    } else {
        "rejected"
    };
    let left = match finding.get("name") {
        Some(v) if v.truthy() => v.clone(),
        _ => rule.get("rule_id").cloned().unwrap_or(JsonValue::Null),
    };
    let right = match finding.get("expr") {
        Some(v) if v.truthy() => v.clone(),
        _ => match finding.get("note") {
            Some(v) if v.truthy() => v.clone(),
            _ => jstr(""),
        },
    };
    let message = format!("{}：{}", py_str(&left), py_str(&right));
    let mut evidence: Vec<(String, JsonValue)> = vec![
        ("status".to_string(), jstr("definite")),
        ("rule_id".to_string(), getv(rule, "rule_id").clone()),
        (
            "check_type".to_string(),
            finding
                .get("check_type")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "param".to_string(),
            finding.get("param").cloned().unwrap_or(JsonValue::Null),
        ),
        ("verdict".to_string(), getv(finding, "verdict").clone()),
        (
            "level".to_string(),
            finding.get("level").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "clause_refs".to_string(),
            finding
                .get("clause_refs")
                .cloned()
                .unwrap_or(JsonValue::Array(vec![])),
        ),
        (
            "advice".to_string(),
            finding.get("advice").cloned().unwrap_or(JsonValue::Null),
        ),
    ];
    for key in [
        "actual",
        "op",
        "limit_value",
        "limit_source",
        "expr",
        "scheme_value",
        "calcbook_value",
        "delta",
        "tolerance",
        "impact",
        "note",
        "evidenced",
        "evidence_param",
    ] {
        if let Some(v) = finding.get(key) {
            set_field(&mut evidence, key, v.clone());
        }
    }
    let item_id = format!("rule.{}", py_str(getv(rule, "rule_id")));
    let basis_key = sstr(rule, "basis");
    let basis_ref = PACK.rule_ref(basis, &basis_key)?;
    make_record(&item_id, verdict, message, &basis_ref, evidence)
}

fn confirmation_record(
    rule: &JsonValue,
    confirmation: &JsonValue,
    basis: &Basis,
) -> Result<Record, OrganError> {
    let reason = confirmation
        .get("reason")
        .cloned()
        .unwrap_or(JsonValue::Null);
    let message = format!(
        "{}：待人工确认——{}",
        py_str(getv(rule, "rule_id")),
        py_str(&reason)
    );
    let evidence = vec![
        ("status".to_string(), jstr("pending")),
        ("rule_id".to_string(), getv(rule, "rule_id").clone()),
        (
            "check_type".to_string(),
            confirmation
                .get("check_type")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        (
            "param".to_string(),
            confirmation
                .get("param")
                .cloned()
                .unwrap_or(JsonValue::Null),
        ),
        ("reason".to_string(), reason),
    ];
    let item_id = format!("rule.{}", py_str(getv(rule, "rule_id")));
    let basis_key = sstr(rule, "basis");
    let basis_ref = PACK.rule_ref(basis, &basis_key)?;
    make_record(&item_id, "ok", message, &basis_ref, evidence)
}

fn rule_by_id(rule_id: &str) -> Result<&'static JsonValue, OrganError> {
    if let Some(JsonValue::Array(rules)) = PACK.checks().get("rules") {
        for rule in rules {
            if rule.get("rule_id").and_then(|v| v.as_str()) == Some(rule_id) {
                return Ok(rule);
            }
        }
    }
    Err(contract(format!("规则表缺 rule_id：{}", rule_id)))
}

// ---------------------------------------------------------------------------
// 器官入口
// ---------------------------------------------------------------------------
pub fn evaluate(subject: &JsonValue, basis: &Basis) -> Result<Vec<Record>, OrganError> {
    if subject.as_object().is_none() {
        return Err(ve("subject 必须是 JSON 对象".to_string()));
    }
    let mode = enum_str(
        require_field(subject, "mode", "subject")?,
        "subject.mode",
        MODES,
    )?;
    text_field(
        require_field(subject, "case_id", "subject")?,
        "subject.case_id",
    )?;

    if mode == MODE_CALC {
        let calc = require_field(subject, "calc", "subject")?;
        if calc.as_object().is_none() {
            return Err(ve("calc 必须是对象".to_string()));
        }
        let card_data = require_field(calc, "card", "calc")?;
        if card_data.as_object().is_none() {
            return Err(ve("calc.card 必须是对象".to_string()));
        }
        let explicit_default = jstr("auto");
        let explicit: &JsonValue = match calc.get("module") {
            Some(v) if v.truthy() => v,
            _ => &explicit_default,
        };
        let module_id = if eq_str(explicit, "auto") {
            detect_module(card_data)?
        } else {
            enum_str(explicit, "calc.module", CALC_MODULES)?
        };
        let result = run_calc(&module_id, card_data)?;
        return calc_records(
            &module_id,
            &result,
            basis,
            calc.get("book_params"),
            Some(card_data),
        );
    }

    if mode == MODE_GRADE {
        let result = grade_calc(subject)?;
        return Ok(vec![grading_record(&result, basis)?]);
    }

    let review = require_field(subject, "review", "subject")?;
    if review.as_object().is_none() {
        return Err(ve("review 必须是对象".to_string()));
    }
    let scheme = scheme_card(require_field(review, "scheme", "review")?, "review.scheme")?;
    let cb_default = JsonValue::obj(vec![("params", JsonValue::Object(vec![]))]);
    let calcbook_raw: &JsonValue = match review.get("calcbook") {
        Some(v) if v.truthy() => v,
        _ => &cb_default,
    };
    let calcbook = scheme_card(calcbook_raw, "review.calcbook")?;
    let project_type = scheme.project_type.clone();
    let item_id = recognize_item(Some(&project_type));
    let grading_result = match item_id {
        None => pending_json(
            None,
            "工程类型未识别（无法匹配危大清单条目）",
            None,
            None,
            Some(&project_type),
        ),
        Some(id) => {
            let mut params_pairs: Vec<(String, JsonValue)> = Vec::new();
            for (name, value) in &scheme.params {
                if !scheme.is_unknown(name) {
                    params_pairs.push((name.clone(), value.clone()));
                }
            }
            let params = JsonValue::Object(params_pairs);
            judge(&id, &params)?
        }
    };
    let mut records = vec![grading_record(&grading_result, basis)?];
    let (findings, confirmations) = run_checks(&scheme, &calcbook, &grading_result)?;
    for finding in &findings {
        let rule_id = sstr(finding, "rule_id");
        let rule = rule_by_id(&rule_id)?;
        records.push(finding_record(rule, finding, basis)?);
    }
    for confirmation in &confirmations {
        let rule_id = sstr(confirmation, "rule_id");
        let rule = rule_by_id(&rule_id)?;
        records.push(confirmation_record(rule, confirmation, basis)?);
    }
    Ok(records)
}

/// 默认条文库：直接取器官 data 的 clauses（去重，text 用 topic）。
pub fn default_basis() -> Result<Basis, OrganError> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut clauses: Vec<JsonValue> = Vec::new();
    if let Some(JsonValue::Object(entries)) = data().get("clauses") {
        for (_, entry) in entries {
            let code = sstr(entry, "code");
            let clause = sstr(entry, "clause");
            let version = sstr(entry, "version");
            let topic = sstr(entry, "topic");
            if !seen.insert((code.clone(), clause.clone())) {
                continue;
            }
            clauses.push(JsonValue::obj(vec![
                ("code", jstr(code)),
                ("clause", jstr(clause)),
                ("version", jstr(version)),
                ("text", jstr(topic)),
            ]));
        }
    }
    let doc = JsonValue::obj(vec![
        ("version", jstr(format!("formwork-scaffold-{}", VERSION))),
        ("clauses", JsonValue::Array(clauses)),
    ]);
    Basis::from_clauses_json(&doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::fs;

    fn pj(s: &str) -> JsonValue {
        parse(s).expect("test JSON must parse")
    }

    fn basis() -> Basis {
        default_basis().expect("default_basis")
    }

    fn base_m1() -> JsonValue {
        pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","build_height_m":12.0,"step_m":1.8,"long_spacing_m":1.5,"cross_spacing_m":1.05,"wall_tie":"two_step_three_span","pipe_spec":"48.3x3.6","steel_grade":"Q235A","wind":"不组合","loads":{"gk_struct_kN_per_m":0.1295,"board_kN_per_m2":0.3,"board_layers":2,"rail_kN_per_m":0.16,"safety_net_kN_per_m2":0.01,"live_kN_per_m2":2.0}}"#,
        )
    }

    fn base_m2() -> JsonValue {
        pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","build_height_m":12.0,"step_m":1.8,"long_spacing_m":1.5,"cross_spacing_m":1.05,"wall_tie":"two_step_three_span","pipe_spec":"48.3x3.6","steel_grade":"Q235A","wind":{"w0_kN_per_m2":0.4,"mu_z":1.0,"scaffold_state":"enclosed_net","shape_phi":0.8,"back_wall":"全封闭墙"},"loads":{"gk_struct_kN_per_m":0.1295,"board_kN_per_m2":0.3,"board_layers":2,"rail_kN_per_m":0.16,"safety_net_kN_per_m2":0.01,"live_kN_per_m2":2.0}}"#,
        )
    }

    fn base_m3() -> JsonValue {
        pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","member":"cross","step_m":1.8,"long_spacing_m":1.5,"cross_spacing_m":1.05,"pipe_spec":"48.3x3.6","loads":{"board_kN_per_m2":0.3,"live_kN_per_m2":2.0}}"#,
        )
    }

    fn base_m4() -> JsonValue {
        pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","build_height_m":12.0,"step_m":1.8,"long_spacing_m":1.5,"wall_tie":"two_step_three_span","tie_type":"steel_pipe_coupler","tie_length_m":1.35,"pipe_spec":"48.3x3.6","wind":{"wk_kN_per_m2":0.10}}"#,
        )
    }

    fn base_m5() -> JsonValue {
        pj(
            r#"{"category":"coupler_steel_pipe_scaffold","pipe_spec":"48.3x3.6","foundation":{"type":"回填土","fgk_kPa":180.0,"reduction":0.4,"pad_m":[0.4,0.2],"nk_kN":4.2615}}"#,
        )
    }

    fn base_m6() -> JsonValue {
        pj(
            r#"{"category":"formwork_support","slab_thickness_m":0.12,"story_height_m":3.9,"step_m":1.5,"pole_spacing_m":[1.0,1.0],"pipe_spec":"48.3x3.6","wind":"不组合","loads":{"g1k_kN_per_m2":0.75,"concrete_kN_per_m3":24.0,"rebar_kN_per_m3_slab":1.1,"q1k_kN_per_m2":1.0}}"#,
        )
    }

    fn calc_subject(card: JsonValue, module: &str) -> JsonValue {
        JsonValue::obj(vec![
            ("case_id", jstr("CASE-1")),
            ("mode", jstr("calc")),
            (
                "calc",
                JsonValue::obj(vec![("module", jstr(module)), ("card", card)]),
            ),
        ])
    }

    fn calc_subject_with_book(card: JsonValue, book_params: JsonValue) -> JsonValue {
        JsonValue::obj(vec![
            ("case_id", jstr("CASE-1")),
            ("mode", jstr("calc")),
            (
                "calc",
                JsonValue::obj(vec![
                    ("module", jstr("auto")),
                    ("card", card),
                    ("book_params", book_params),
                ]),
            ),
        ])
    }

    fn grade_subject(
        item_id: Option<&str>,
        project_type: Option<&str>,
        params: JsonValue,
    ) -> JsonValue {
        let mut g: Vec<(&str, JsonValue)> = Vec::new();
        if let Some(id) = item_id {
            g.push(("item_id", jstr(id)));
        }
        if let Some(pt) = project_type {
            g.push(("project_type", jstr(pt)));
        }
        g.push(("params", params));
        JsonValue::obj(vec![
            ("case_id", jstr("GRADE-1")),
            ("mode", jstr("grade")),
            ("grading", JsonValue::obj(g)),
        ])
    }

    fn sample_json(rel: &str) -> JsonValue {
        let path = format!(
            "{}/../../samples/formwork-scaffold/{}",
            env!("CARGO_MANIFEST_DIR"),
            rel
        );
        let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {}", path, e));
        parse(&text).expect("sample JSON must parse")
    }

    fn detail_f(result: &JsonValue, key: &str) -> f64 {
        getv(getv(result, "detail"), key)
            .as_f64()
            .unwrap_or_else(|| panic!("detail {key} missing"))
    }

    fn check_of<'a>(result: &'a JsonValue, item: &str) -> &'a JsonValue {
        result
            .get("checks")
            .and_then(|v| v.as_array())
            .and_then(|a| {
                a.iter()
                    .find(|c| c.get("item").and_then(|v| v.as_str()) == Some(item))
            })
            .unwrap_or_else(|| panic!("check {item} missing"))
    }

    // ---- constants / default_basis -------------------------------------

    #[test]
    fn exports_match_legacy() {
        assert_eq!(SLUG, "formwork-scaffold");
        assert_eq!(VERSION, "0.1.0");
        assert_eq!(
            SUMMARY,
            "脚手架与模板支架：JGJ 130/162 验算 + 危大分级 + 构造限值核查 + 两张皮一致性"
        );
        assert_eq!(INPUT_FIELDS, &["mode", "case_id"]);
    }

    #[test]
    fn default_basis_matches_data_clauses() {
        let b = default_basis().unwrap();
        assert_eq!(b.version(), "formwork-scaffold-0.1.0");
        let mut seen: HashSet<(String, String)> = HashSet::new();
        if let Some(JsonValue::Object(entries)) = data().get("clauses") {
            for (_, entry) in entries {
                seen.insert((sstr(entry, "code"), sstr(entry, "clause")));
            }
        }
        assert_eq!(b.len(), seen.len());
        let r = b.clause_ref("JGJ 130-2011", "5.2.6").unwrap();
        assert_eq!(r.version, "2011");
        assert_eq!(r.text, "立杆稳定性（不组合风）：N/(φA) ≤ f");
        assert_eq!(r.id_suffix(), "JGJ 130-2011:5.2.6");
    }

    // ---- phi / gk / mu / wind_phi --------------------------------------

    #[test]
    fn phi_table_anchors_and_over_250() {
        assert!((phi_of(84.1).unwrap() - 0.692).abs() < 1e-12);
        assert!((phi_of(190.2).unwrap() - 0.197).abs() < 1e-12);
        assert!((phi_of(250.0).unwrap() - phi_table()[&250]).abs() < 1e-12);
        let expected = 7320.0 / (251.0f64 * 251.0f64);
        assert_eq!(phi_of(251.0).unwrap(), expected);
        assert!(phi_of(0.0).is_err());
        assert!(phi_of(-1.0).is_err());
    }

    #[test]
    fn gk_interpolation_and_errors() {
        assert_eq!(gk_of(1.8, 1.5, "double").unwrap(), 0.1295);
        assert_eq!(gk_of(1.5, 1.8, "double").unwrap(), 0.1552);
        let mid = gk_of(1.65, 1.5, "double").unwrap();
        assert!((mid - (0.1444 + 0.1295) / 2.0).abs() < 1e-9);
        let e = gk_of(2.5, 1.5, "double").unwrap_err();
        assert!(e.message.contains("步距") && e.message.contains("超出表A.0.1 域"));
        assert!(gk_of(1.5, 1.5, "triple").is_err());
        let e = gk_of(1.5, 1.1, "double").unwrap_err();
        assert!(e.message.contains("纵距"));
    }

    #[test]
    fn mu_discrete_and_errors() {
        assert_eq!(mu_of("double", "two_step_three_span", 1.05).unwrap(), 1.5);
        assert_eq!(mu_of("double", "three_step_three_span", 1.55).unwrap(), 1.8);
        assert_eq!(mu_of("single", "two_step_three_span", 1.5).unwrap(), 1.8);
        let e = mu_of("double", "two_step_three_span", 1.2).unwrap_err();
        assert!(e.message.contains("[1.05, 1.3, 1.55]"));
        let e = mu_of("single", "two_step_three_span", 1.6).unwrap_err();
        assert!(e.message.contains("≤1.50m"));
        assert!(mu_of("double", "bad_tie", 1.05).is_err());
    }

    #[test]
    fn wind_phi_a05_exact_cells() {
        assert_eq!(wind_phi_a05(1.8, 1.5).unwrap(), 0.09);
        assert_eq!(wind_phi_a05(1.2, 1.5).unwrap(), 0.106);
        assert!(wind_phi_a05(3.0, 1.5).is_err());
        assert!(wind_phi_a05(1.5, 3.5).is_err());
    }

    // ---- eval_cond ------------------------------------------------------

    #[test]
    fn eval_cond_literals() {
        let empty = pj("{}");
        assert_eq!(eval_cond("true", &empty).unwrap(), Some(true));
        assert_eq!(eval_cond("false", &empty).unwrap(), Some(false));
        assert_eq!(
            eval_cond("false（该类型工程即为危大）", &empty).unwrap(),
            Some(false)
        );
        assert_eq!(eval_cond("true_extra", &empty).unwrap(), Some(true));
        assert_eq!(eval_cond("falseish", &empty).unwrap(), Some(false));
    }

    #[test]
    fn eval_cond_chained_comparison() {
        let params = pj(r#"{"build_height":30.0}"#);
        assert_eq!(
            eval_cond("24 <= build_height < 50", &params).unwrap(),
            Some(true)
        );
        assert_eq!(
            eval_cond("build_height >= 50", &params).unwrap(),
            Some(false)
        );
        assert_eq!(
            eval_cond("build_height < 24", &params).unwrap(),
            Some(false)
        );
        assert_eq!(
            eval_cond("24<=build_height<50", &params).unwrap(),
            Some(true)
        );
        assert_eq!(
            eval_cond("build_height == 30", &params).unwrap(),
            Some(true)
        );
        assert_eq!(
            eval_cond("build_height != 30", &params).unwrap(),
            Some(false)
        );
        assert_eq!(eval_cond("10 < 20 < 30", &params).unwrap(), Some(true));
        assert_eq!(eval_cond("-1 < 0", &params).unwrap(), Some(true));
    }

    #[test]
    fn eval_cond_and_or_not_three_valued() {
        let params = pj(r#"{"a":5.0,"b":1.0,"flag":false,"independent_member":true}"#);
        assert_eq!(eval_cond("a >= 5 && b >= 1", &params).unwrap(), Some(true));
        assert_eq!(eval_cond("a >= 5 || b >= 9", &params).unwrap(), Some(true));
        assert_eq!(eval_cond("!(flag)", &params).unwrap(), Some(true));
        assert_eq!(eval_cond("a >= 5 && !(flag)", &params).unwrap(), Some(true));
        assert_eq!(
            eval_cond("a >= 5 || missing >= 1", &params).unwrap(),
            Some(true)
        );
        assert_eq!(
            eval_cond("a >= 9 && missing >= 1", &params).unwrap(),
            Some(false)
        );
        assert_eq!(eval_cond("missing >= 1", &params).unwrap(), None);
        assert_eq!(eval_cond("a >= 9 || missing >= 1", &params).unwrap(), None);
        assert_eq!(eval_cond("!missing", &params).unwrap(), None);
        assert_eq!(
            eval_cond("independent_member", &params).unwrap(),
            Some(true)
        );
        assert_eq!(eval_cond("flag", &params).unwrap(), Some(false));
        assert_eq!(eval_cond("independent_member == 1", &params).unwrap(), None);
    }

    #[test]
    fn eval_cond_bad_atom_rejected() {
        let params = pj(r#"{"a":1.0}"#);
        let e = eval_cond("a ~~ 1", &params).unwrap_err();
        assert_eq!(e.code, 2);
        assert_eq!(e.name, "ValueError");
        assert_eq!(e.message, "无法解析分级条件原子 'a ~~ 1'");
    }

    // ---- recognize_item / judge ----------------------------------------

    #[test]
    fn recognize_each_item_and_unknown() {
        let cases = [
            (
                "某工程 落地式扣件钢管脚手架专项施工方案",
                "pan-luodi-gangguan-24",
            ),
            ("附着式升降脚手架工程专项施工方案", "pan-fuzhuo-shengjiang"),
            ("悬挑式脚手架专项施工方案", "pan-xuantiao-jiaoshoujia"),
            ("高处作业吊篮专项施工方案", "pan-gaochudiaolan"),
            ("卸料平台、操作平台工程专项施工方案", "pan-xieliao-pingtai"),
            ("异型脚手架工程专项施工方案", "pan-yixing-jiaoshoujia"),
            (
                "滑模、爬模工具式模板工程专项施工方案",
                "pan-gongjushi-muban",
            ),
            ("混凝土模板支撑工程专项施工方案", "pan-muban-zhicheng"),
            (
                "钢结构安装满堂支撑体系（承重支撑）方案",
                "pan-chengzhong-zhicheng",
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(
                recognize_item(Some(text)).as_deref(),
                Some(expected),
                "{text}"
            );
        }
        assert_eq!(recognize_item(Some("基坑支护及土方开挖专项施工方案")), None);
        assert_eq!(recognize_item(Some("")), None);
        assert_eq!(recognize_item(None), None);
    }

    #[test]
    fn judge_luodi_boundaries() {
        let level = |v: f64| -> String {
            let r = judge(
                "pan-luodi-gangguan-24",
                &pj(&format!(r#"{{"build_height":{}}}"#, v)),
            )
            .unwrap();
            assert_eq!(r.get("status").unwrap().as_str(), Some("definite"));
            r.get("level").unwrap().as_str().unwrap().to_string()
        };
        assert_eq!(level(23.9), "none");
        assert_eq!(level(24.0), "weida");
        assert_eq!(level(24.1), "weida");
        assert_eq!(level(49.9), "weida");
        assert_eq!(level(50.0), "chaoguimo");
        assert_eq!(level(50.1), "chaoguimo");
        assert_eq!(level(0.0), "none");
        assert_eq!(level(56.0), "chaoguimo");
    }

    #[test]
    fn judge_other_thresholds() {
        let lvl = |item: &str, js: &str| -> String {
            let r = judge(item, &pj(js)).unwrap();
            assert_eq!(
                r.get("status").unwrap().as_str(),
                Some("definite"),
                "{item} {js}: {r:?}"
            );
            r.get("level").unwrap().as_str().unwrap().to_string()
        };
        assert_eq!(
            lvl("pan-xuantiao-jiaoshoujia", r#"{"segment_height":19.9}"#),
            "weida"
        );
        assert_eq!(
            lvl("pan-xuantiao-jiaoshoujia", r#"{"segment_height":20.0}"#),
            "chaoguimo"
        );
        assert_eq!(
            lvl("pan-fuzhuo-shengjiang", r#"{"lift_height":149.9}"#),
            "weida"
        );
        assert_eq!(
            lvl("pan-fuzhuo-shengjiang", r#"{"lift_height":150.0}"#),
            "chaoguimo"
        );
        assert_eq!(
            lvl("pan-chengzhong-zhicheng", r#"{"single_point_load":6.9}"#),
            "weida"
        );
        assert_eq!(
            lvl("pan-chengzhong-zhicheng", r#"{"single_point_load":7.0}"#),
            "chaoguimo"
        );
        assert_eq!(lvl("pan-gaochudiaolan", "{}"), "weida");
        assert_eq!(lvl("pan-gongjushi-muban", "{}"), "weida");
    }

    #[test]
    fn judge_muban_or_semantics_and_pending() {
        let low = r#"{"support_height":0.1,"support_span":0.1,"total_load_design":0.1,"linear_load_design":0.1,"independent_member":false}"#;
        let r = judge("pan-muban-zhicheng", &pj(low)).unwrap();
        assert_eq!(r.get("level").unwrap().as_str(), Some("none"));
        assert_eq!(r.get("verdict").unwrap().as_str(), Some("pass"));
        let r = judge("pan-muban-zhicheng", &pj(r#"{"support_height":5.0}"#)).unwrap();
        assert_eq!(r.get("status").unwrap().as_str(), Some("definite"));
        assert_eq!(r.get("level").unwrap().as_str(), Some("weida"));
        let r = judge("pan-muban-zhicheng", &pj(r#"{"support_height":8.0}"#)).unwrap();
        assert_eq!(r.get("level").unwrap().as_str(), Some("chaoguimo"));
        let r = judge("pan-muban-zhicheng", &pj(r#"{"support_height":3.0}"#)).unwrap();
        assert_eq!(r.get("status").unwrap().as_str(), Some("pending"));
        let r = judge("pan-luodi-gangguan-24", &pj("{}")).unwrap();
        assert_eq!(r.get("status").unwrap().as_str(), Some("pending"));
        assert_eq!(
            r.get("unknown_params").unwrap().py_repr(),
            "['build_height']"
        );
        assert_eq!(r.get("clause").unwrap().as_str(), Some("31-annex1-4-1"));
        let r = judge("pan-no-such-item", &pj("{}")).unwrap();
        assert_eq!(r.get("status").unwrap().as_str(), Some("pending"));
        assert_eq!(
            r.get("note").unwrap().as_str(),
            Some("清单条目不存在：pan-no-such-item")
        );
        assert_eq!(r.get("clause").unwrap().as_str(), Some("31-scope"));
        assert!(r.get("project_type").unwrap().is_null());
    }

    #[test]
    fn judge_verdict_and_basis_fields() {
        let cg = judge("pan-luodi-gangguan-24", &pj(r#"{"build_height":56.0}"#)).unwrap();
        assert_eq!(cg.get("rule_id").unwrap().as_str(), Some("G-pan-luodi-50"));
        assert!(cg
            .get("duty")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("专家论证"));
        assert_eq!(
            cg.get("label").unwrap().as_str(),
            Some("超过一定规模的危大工程")
        );
        assert_eq!(cg.get("verdict").unwrap().as_str(), Some("triggered"));
        assert_eq!(cg.get("param").unwrap().as_str(), Some("build_height"));
        assert_eq!(cg.get("actual").unwrap().as_f64(), Some(56.0));
        let basis = cg.get("basis").unwrap().as_array().unwrap();
        assert!(!basis.is_empty());
        for entry in basis {
            assert!(entry.get("doc").unwrap().as_str().unwrap().contains("31号"));
        }
        let wd = judge("pan-luodi-gangguan-24", &pj(r#"{"build_height":30.0}"#)).unwrap();
        assert_eq!(wd.get("rule_id").unwrap().as_str(), Some("G-pan-luodi-24"));
        assert_eq!(wd.get("verdict").unwrap().as_str(), Some("triggered"));
        let none = judge("pan-luodi-gangguan-24", &pj(r#"{"build_height":12.0}"#)).unwrap();
        assert_eq!(none.get("verdict").unwrap().as_str(), Some("pass"));
    }

    // ---- calc M-1..M-6 --------------------------------------------------

    #[test]
    fn calc_m1_base_and_fail() {
        let r = run_calc("M-1", &base_m1()).unwrap();
        let c = check_of(&r, "lizhigan_stability");
        assert_eq!(c.get("verdict").unwrap().as_str(), Some("pass"));
        assert_eq!(detail_f(&r, "f"), 205.0);
        let r_fail = run_calc(
            "M-1",
            &pj(r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","build_height_m":12.0,"step_m":1.8,"long_spacing_m":1.5,"cross_spacing_m":1.05,"wall_tie":"two_step_three_span","pipe_spec":"48.3x3.6","wind":"不组合","loads":{"gk_struct_kN_per_m":0.1295,"board_kN_per_m2":0.3,"board_layers":2,"rail_kN_per_m":0.16,"safety_net_kN_per_m2":0.01,"live_kN_per_m2":40.0}}"#),
        )
        .unwrap();
        assert_eq!(
            check_of(&r_fail, "lizhigan_stability")
                .get("verdict")
                .unwrap()
                .as_str(),
            Some("fail")
        );
    }

    #[test]
    fn calc_m1_gk_lookup_warning_and_gk() {
        let card = pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","build_height_m":12.0,"step_m":1.5,"long_spacing_m":1.8,"cross_spacing_m":1.05,"wall_tie":"two_step_three_span","pipe_spec":"48.3x3.6","wind":"不组合","loads":{"board_kN_per_m2":0.3,"board_layers":2,"rail_kN_per_m":0.16,"safety_net_kN_per_m2":0.01,"live_kN_per_m2":2.0}}"#,
        );
        let r = run_calc("M-1", &card).unwrap();
        assert!((detail_f(&r, "gk_kN_per_m") - 0.1552).abs() < 1e-12);
        let warnings = r.get("warnings").unwrap().as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("表A.0.1")));
    }

    #[test]
    fn calc_m2_wind_path_and_warning() {
        let r = run_calc("M-2", &base_m2()).unwrap();
        assert_eq!(
            check_of(&r, "lizhigan_stability")
                .get("verdict")
                .unwrap()
                .as_str(),
            Some("pass")
        );
        let card = pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","build_height_m":12.0,"step_m":1.8,"long_spacing_m":1.5,"cross_spacing_m":1.05,"wall_tie":"two_step_three_span","pipe_spec":"48.3x3.6","wind":{"w0_kN_per_m2":0.4,"mu_z":1.0,"scaffold_state":"enclosed_net","shape_phi":0.5,"back_wall":"全封闭墙"},"loads":{"gk_struct_kN_per_m":0.1295,"board_kN_per_m2":0.3,"board_layers":2,"rail_kN_per_m":0.16,"safety_net_kN_per_m2":0.01,"live_kN_per_m2":2.0}}"#,
        );
        let r2 = run_calc("M-2", &card).unwrap();
        let warnings = r2.get("warnings").unwrap().as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("不宜小于 0.8")));
    }

    #[test]
    fn calc_m3_cross_and_long_records() {
        let r = run_calc("M-3", &base_m3()).unwrap();
        let checks = r.get("checks").unwrap().as_array().unwrap();
        assert_eq!(checks.len(), 3);
        assert_eq!(
            checks[0].get("item").unwrap().as_str(),
            Some("bending_strength")
        );
        assert_eq!(checks[1].get("item").unwrap().as_str(), Some("deflection"));
        assert_eq!(checks[2].get("item").unwrap().as_str(), Some("antislip"));
        let r_long = run_calc(
            "M-3",
            &pj(r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","member":"long","step_m":1.8,"long_spacing_m":1.5,"cross_spacing_m":1.05,"pipe_spec":"48.3x3.6","loads":{"board_kN_per_m2":0.3,"live_kN_per_m2":2.0}}"#),
        )
        .unwrap();
        let d = getv(&r_long, "detail");
        assert!(d.get("P_design_kN").is_some());
        let recs = evaluate(&calc_subject(base_m3(), "auto"), &basis()).unwrap();
        assert_eq!(recs.len(), 3);
        assert_eq!(recs[0].key, "M-3.bending_strength");
        assert_eq!(
            recs[0].basis_ref.as_ref().unwrap()[1].1.as_str(),
            Some("5.2.1")
        );
        assert_eq!(recs[2].key, "M-3.antislip");
    }

    #[test]
    fn calc_m4_coverage_branches_and_warnings() {
        let r = run_calc("M-4", &base_m4()).unwrap();
        assert_eq!(
            getv(getv(&r, "detail"), "Aw_rule").as_str(),
            Some("双排落地_H≤50m")
        );
        let card50 = pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","build_height_m":50.0,"step_m":1.8,"long_spacing_m":1.5,"wall_tie":"two_step_three_span","tie_type":"steel_pipe_coupler","tie_length_m":1.35,"pipe_spec":"48.3x3.6","wind":{"wk_kN_per_m2":0.10}}"#,
        );
        let r50 = run_calc("M-4", &card50).unwrap();
        assert_eq!(
            getv(getv(&r50, "detail"), "Aw_rule").as_str(),
            Some("双排落地_H≤50m")
        );
        let card51 = pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","build_height_m":50.1,"step_m":1.8,"long_spacing_m":1.5,"wall_tie":"two_step_three_span","tie_type":"steel_pipe_coupler","tie_length_m":1.35,"pipe_spec":"48.3x3.6","wind":{"wk_kN_per_m2":0.10}}"#,
        );
        let r51 = run_calc("M-4", &card51).unwrap();
        assert_eq!(
            getv(getv(&r51, "detail"), "Aw_rule").as_str(),
            Some("双排悬挑_H>50m")
        );
        let single = pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"single","build_height_m":24.1,"step_m":1.5,"long_spacing_m":1.5,"wall_tie":"two_step_three_span","tie_type":"steel_pipe_coupler","tie_length_m":1.35,"cross_spacing_m":1.5,"pipe_spec":"48.3x3.6","wind":{"wk_kN_per_m2":0.10}}"#,
        );
        let rs = run_calc("M-4", &single).unwrap();
        assert_eq!(
            getv(getv(&rs, "detail"), "Aw_rule").as_str(),
            Some("单排_H≤24m")
        );
        let warnings = rs.get("warnings").unwrap().as_array().unwrap();
        assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("24m")));
        let no_height = pj(
            r#"{"category":"coupler_steel_pipe_scaffold","rows":"double","step_m":1.8,"long_spacing_m":1.5,"wall_tie":"two_step_three_span","tie_type":"steel_pipe_coupler","tie_length_m":1.35,"pipe_spec":"48.3x3.6","wind":{"wk_kN_per_m2":0.10}}"#,
        );
        let rnh = run_calc("M-4", &no_height).unwrap();
        let warn2 = rnh.get("warnings").unwrap().as_array().unwrap();
        assert!(warn2
            .iter()
            .any(|w| w.as_str().unwrap().contains("40.0 m²")));
    }

    #[test]
    fn calc_m5_foundation_and_recompute() {
        let r = run_calc("M-5", &base_m5()).unwrap();
        assert_eq!(
            check_of(&r, "foundation_bearing")
                .get("verdict")
                .unwrap()
                .as_str(),
            Some("pass")
        );
        let card = pj(
            r#"{"category":"coupler_steel_pipe_scaffold","pipe_spec":"48.3x3.6","build_height_m":12.0,"step_m":1.8,"long_spacing_m":1.5,"cross_spacing_m":1.05,"rows":"double","wall_tie":"two_step_three_span","loads":{"gk_struct_kN_per_m":0.1295,"board_kN_per_m2":0.3,"board_layers":2,"rail_kN_per_m":0.16,"safety_net_kN_per_m2":0.01,"live_kN_per_m2":2.0},"foundation":{"type":"回填土","fgk_kPa":180.0,"reduction":0.4,"pad_m":[0.4,0.2]}}"#,
        );
        let r2 = run_calc("M-5", &card).unwrap();
        assert!(detail_f(&r2, "Nk_kN") > 0.0);
        let nd = pj(
            r#"{"category":"coupler_steel_pipe_scaffold","pipe_spec":"48.3x3.6","foundation":{"fgk_kPa":180.0,"reduction":0.4,"pad_m":[0.4,0.2],"n_design_kN":5.0}}"#,
        );
        let e = run_calc("M-5", &nd).unwrap_err();
        assert_eq!(e.code, 2);
        assert!(e.message.contains("需要轴力标准值 foundation.nk_kN"));
    }

    #[test]
    fn calc_m6_step_warning_foundation_and_wind() {
        let r = run_calc("M-6", &base_m6()).unwrap();
        assert_eq!(detail_f(&r, "f"), 215.0);
        let r19 = run_calc(
            "M-6",
            &pj(r#"{"category":"formwork_support","slab_thickness_m":0.12,"story_height_m":3.9,"step_m":1.9,"pole_spacing_m":[1.0,1.0],"pipe_spec":"48.3x3.6","wind":"不组合","loads":{"g1k_kN_per_m2":0.75,"concrete_kN_per_m3":24.0,"rebar_kN_per_m3_slab":1.1,"q1k_kN_per_m2":1.0}}"#),
        )
        .unwrap();
        let warnings = r19.get("warnings").unwrap().as_array().unwrap();
        assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("1.8")));
        let f = pj(
            r#"{"category":"formwork_support","foundation":{"pad_m":[0.4,0.2],"n_design_kN":8.0,"mf":0.8,"fak_kPa":150.0}}"#,
        );
        let rf = run_calc("M-6", &f).unwrap();
        assert!((detail_f(&rf, "p_kPa") - 100.0).abs() < 1e-9);
        let wind = pj(
            r#"{"category":"formwork_support","slab_thickness_m":0.12,"story_height_m":3.9,"step_m":1.5,"pole_spacing_m":[1.0,1.0],"pipe_spec":"48.3x3.6","wind":{"wk_kN_per_m2":0.2},"loads":{"g1k_kN_per_m2":0.75,"concrete_kN_per_m3":24.0,"rebar_kN_per_m3_slab":1.1,"q1k_kN_per_m2":1.0}}"#,
        );
        let rw = run_calc("M-6", &wind).unwrap();
        assert!(detail_f(&rw, "Mw_kNm") > 0.0);
    }

    #[test]
    fn examples_cover_all_modules_and_match_expectations() {
        let dir = format!(
            "{}/../../samples/formwork-scaffold/examples",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut names: Vec<String> = fs::read_dir(&dir)
            .expect("examples dir")
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".json"))
            .collect();
        names.sort();
        assert_eq!(names.len(), 13);
        let mut modules: HashSet<String> = HashSet::new();
        let mut any_fail = false;
        for name in &names {
            let example = sample_json(&format!("examples/{}", name));
            let card = getv(&example, "input_card");
            let expected_module = getv(&example, "module").as_str().unwrap().to_string();
            let module = detect_module(card).unwrap();
            assert_eq!(module, expected_module, "{name}");
            modules.insert(module.clone());
            let result = run_calc(&module, card).unwrap();
            let checks = result.get("checks").unwrap().as_array().unwrap();
            for exp in getv(getv(&example, "expect"), "checks").as_array().unwrap() {
                let item = getv(exp, "item").as_str().unwrap();
                let got = check_of(&result, item);
                let ratio = got.get("ratio").unwrap().as_f64().unwrap();
                let exp_ratio = getv(exp, "ratio").as_f64().unwrap();
                let tol = getv(exp, "tolerance").as_f64().unwrap();
                assert!(
                    (ratio - exp_ratio).abs() <= tol,
                    "{name} {item}: {ratio} vs {exp_ratio}"
                );
                let verdict = got.get("verdict").unwrap().as_str().unwrap();
                assert_eq!(
                    verdict,
                    getv(exp, "verdict").as_str().unwrap(),
                    "{name} {item}"
                );
                if verdict == "fail" {
                    any_fail = true;
                }
            }
            if let Some(inter) = getv(getv(&example, "expect"), "intermediate").as_object() {
                for (k, v) in inter {
                    if let Some(expected) = v.as_f64() {
                        let got = detail_f(&result, k);
                        assert!(
                            (got - expected).abs() <= 0.02,
                            "{name} detail {k}: {got} vs {expected}"
                        );
                    }
                }
            }
            // evaluate() record shape for every module
            let recs = evaluate(&calc_subject(card.clone(), "auto"), &basis()).unwrap();
            assert_eq!(recs.len(), checks.len());
        }
        assert_eq!(modules.len(), 6);
        assert!(any_fail);
    }

    // ---- book_line (M-1 evidence) --------------------------------------

    fn book_params_ok() -> JsonValue {
        let meta = getv(getv(getv(data(), "modules"), "M-1"), "book");
        let mut pairs: Vec<(String, JsonValue)> = Vec::new();
        for spec in getv(meta, "params").as_array().unwrap() {
            let pid = getv(spec, "param_id").as_str().unwrap().to_string();
            pairs.push((
                pid,
                JsonValue::obj(vec![
                    ("unit", getv(spec, "unit").clone()),
                    ("dimension", getv(spec, "dimension").clone()),
                    ("source", jstr("case")),
                    ("value", jf(1.0)),
                ]),
            ));
        }
        JsonValue::Object(pairs)
    }

    #[test]
    fn m1_book_line_evidence_shape() {
        let subject = calc_subject_with_book(base_m1(), book_params_ok());
        let recs = evaluate(&subject, &basis()).unwrap();
        assert_eq!(recs.len(), 1);
        let rec = &recs[0];
        let keys: Vec<&str> = rec.evidence.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                "module",
                "check",
                "formula",
                "substituted",
                "ratio",
                "limit",
                "clause_refs",
                "detail",
                "warnings",
                "book_line"
            ]
        );
        let bl = rec.evidence_get("book_line").unwrap();
        let bl_keys: Vec<&str> = bl
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            bl_keys,
            vec![
                "section_id",
                "item_id",
                "title",
                "kind",
                "basis",
                "inputs",
                "formula",
                "intermediates",
                "result",
                "limit",
                "ratio",
                "verdict",
                "depends_on",
                "clause_refs",
                "clause_reviews",
                "warnings"
            ]
        );
        assert_eq!(getv(bl, "section_id").as_str(), Some("M-1"));
        assert_eq!(getv(bl, "item_id").as_str(), Some("lizhigan_stability"));
        assert_eq!(getv(bl, "kind").as_str(), Some("check"));
        assert_eq!(getv(bl, "verdict").as_str(), Some("ok"));
        let basis_payload = getv(bl, "basis");
        assert_eq!(getv(basis_payload, "code").as_str(), Some("JGJ 130-2011"));
        assert_eq!(getv(basis_payload, "clause").as_str(), Some("5.2.6"));
        assert_eq!(
            getv(basis_payload, "review_status").as_str(),
            Some("verified")
        );
        assert!(getv(basis_payload, "review_ref").as_str().is_some());
        assert_eq!(
            getv(basis_payload, "reviewed_on").as_str(),
            Some("2026-10-19")
        );
        assert_eq!(getv(bl, "inputs").as_array().unwrap().len(), 10);
        let input0 = &getv(bl, "inputs").as_array().unwrap()[0];
        let in0_keys: Vec<&str> = input0
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            in0_keys,
            vec!["param_id", "symbol", "value", "unit", "dimension", "source"]
        );
        assert_eq!(getv(input0, "param_id").as_str(), Some("build_height"));
        assert_eq!(getv(input0, "symbol").as_str(), Some("H"));
        assert_eq!(getv(input0, "unit").as_str(), Some("mm"));
        let formula = getv(bl, "formula");
        assert_eq!(
            getv(formula, "readable").as_str().unwrap(),
            "N/(φA) ≤ f；N=1.2(NG1k+NG2k)+1.4ΣNQk；l0=k·μ·h；λ=l0/i；φ=表A.0.6[ceil(λ)]"
        );
        assert_eq!(getv(getv(formula, "ir"), "kind").as_str(), Some("compare"));
        assert_eq!(getv(getv(formula, "ir"), "comparator").as_str(), Some("<="));
        let inters = getv(bl, "intermediates").as_array().unwrap();
        assert_eq!(inters.len(), 13);
        let inter_keys: Vec<&str> = inters[0]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            inter_keys,
            vec!["id", "symbol", "expr", "value", "unit", "dimension"]
        );
        assert_eq!(getv(&inters[0], "id").as_str(), Some("la_m"));
        assert_eq!(getv(&inters[3], "id").as_str(), Some("area_m2"));
        assert_eq!(getv(&inters[12], "id").as_str(), Some("sigma"));
        let result_val = getv(getv(bl, "result"), "value").as_f64().unwrap();
        assert!(
            (result_val - detail_f(&run_calc("M-1", &base_m1()).unwrap(), "sigma_N_per_mm2")).abs()
                < 1e-12
        );
        assert_eq!(getv(getv(bl, "limit"), "value").as_f64(), Some(205.0));
        let reviews = getv(bl, "clause_reviews").as_array().unwrap();
        assert_eq!(reviews.len(), 6);
        let rk: Vec<&str> = reviews[0]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            rk,
            vec![
                "code",
                "clause",
                "version",
                "review_status",
                "review_ref",
                "reviewed_on",
                "ref"
            ]
        );
        assert_eq!(getv(&reviews[0], "ref").as_str(), Some("JGJ130-5.2.6"));
        let warnings = getv(bl, "warnings").as_array().unwrap();
        assert_eq!(warnings.last().unwrap().as_str(), Some(CODE_TEXT_WARNING));
    }

    #[test]
    fn m1_book_line_errors() {
        let mut bp = book_params_ok();
        bp.set(
            "step",
            JsonValue::obj(vec![
                ("unit", jstr("cm")),
                ("dimension", jstr("length")),
                ("source", jstr("case")),
                ("value", jf(1.0)),
            ]),
        );
        let e = evaluate(&calc_subject_with_book(base_m1(), bp), &basis()).unwrap_err();
        assert_eq!(e.code, 2);
        assert_eq!(
            e.message,
            "参数 step 单位/量纲不符：case='cm'/'length'，器官='mm'/'length'"
        );
        let mut bp2 = book_params_ok();
        let step_pos = bp2
            .as_object()
            .unwrap()
            .iter()
            .position(|(k, _)| k == "step")
            .unwrap();
        bp2.as_object_mut().unwrap().remove(step_pos);
        let e = evaluate(&calc_subject_with_book(base_m1(), bp2), &basis()).unwrap_err();
        assert_eq!(e.code, 3);
        assert_eq!(e.message, "case 参数视图缺 step");
        let mut bp3 = book_params_ok();
        bp3.set(
            "step",
            JsonValue::obj(vec![
                ("unit", jstr("mm")),
                ("dimension", jstr("length")),
                ("source", jstr("guess")),
                ("value", jf(1.0)),
            ]),
        );
        let e = evaluate(&calc_subject_with_book(base_m1(), bp3), &basis()).unwrap_err();
        assert_eq!(e.code, 3);
        assert_eq!(e.message, "参数 step source 非法：'guess'");
        let e = evaluate(&calc_subject_with_book(base_m1(), pj("[1]")), &basis()).unwrap_err();
        assert_eq!(e.code, 3);
        assert_eq!(e.message, "book build 未提供 case 参数视图");
        // book_params on M-2 is rejected by _calc_records
        let mut calc = JsonValue::obj(vec![
            ("module", jstr("M-2")),
            ("card", base_m2()),
            ("book_params", book_params_ok()),
        ]);
        let _ = &mut calc;
        let subj = JsonValue::obj(vec![
            ("case_id", jstr("CASE-1")),
            ("mode", jstr("calc")),
            ("calc", calc),
        ]);
        let e = evaluate(&subj, &basis()).unwrap_err();
        assert_eq!(e.code, 3);
        assert_eq!(e.message, "本切片只为 M-1 提供 book_line，得到 M-2");
    }

    // ---- evaluate: calc / grade / review --------------------------------

    #[test]
    fn calc_record_shape_and_errors() {
        let recs = evaluate(&calc_subject(base_m1(), "auto"), &basis()).unwrap();
        assert_eq!(recs.len(), 1);
        let r = &recs[0];
        assert_eq!(r.verdict, "ok");
        assert_eq!(r.key, "M-1.lizhigan_stability");
        assert_eq!(r.id, "M-1.lizhigan_stability@JGJ 130-2011:5.2.6");
        let keys: Vec<&str> = r.evidence.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                "module",
                "check",
                "formula",
                "substituted",
                "ratio",
                "limit",
                "clause_refs",
                "detail",
                "warnings"
            ]
        );
        let basis_ref = r.basis_ref.as_ref().unwrap();
        assert_eq!(basis_ref[0].1.as_str(), Some("JGJ 130-2011"));
        assert_eq!(basis_ref[1].1.as_str(), Some("5.2.6"));
        assert_eq!(basis_ref[2].1.as_str(), Some("2011"));
        // missing basis -> ClauseMissing / exit 3
        let e = evaluate(&calc_subject(base_m1(), "auto"), &Basis::empty()).unwrap_err();
        assert_eq!(e.code, 3);
        assert_eq!(e.name, "ClauseMissing");
        // error paths
        let e = evaluate(&pj(r#"{"case_id":"x","mode":"audit"}"#), &basis()).unwrap_err();
        assert_eq!(
            e.message,
            "subject.mode 须为 ['calc', 'grade', 'review'] 之一，得到 'audit'"
        );
        let e = evaluate(&pj(r#"{"mode":"calc","calc":{"card":{}}}"#), &basis()).unwrap_err();
        assert_eq!(e.message, "subject 缺少必填字段：case_id");
        let e = evaluate(
            &pj(r#"{"case_id":"x","mode":"calc","calc":{"module":"M-1"}}"#),
            &basis(),
        )
        .unwrap_err();
        assert_eq!(e.message, "calc 缺少必填字段：card");
        let e = evaluate(&calc_subject(base_m1(), "M-9"), &basis()).unwrap_err();
        assert_eq!(
            e.message,
            "calc.module 须为 ['M-1', 'M-2', 'M-3', 'M-4', 'M-5', 'M-6'] 之一，得到 'M-9'"
        );
        let e = evaluate(&pj(r#"[1]"#), &basis()).unwrap_err();
        assert_eq!(e.message, "subject 必须是 JSON 对象");
    }

    #[test]
    fn calc_samples_pass_and_fail() {
        let ok = evaluate(&sample_json("calc-example.json"), &basis()).unwrap();
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].verdict, "ok");
        assert_eq!(ok[0].key, "M-1.lizhigan_stability");
        let fail = evaluate(&sample_json("calc-fail-example.json"), &basis()).unwrap();
        assert_eq!(fail.len(), 1);
        assert_eq!(fail[0].verdict, "rejected");
    }

    #[test]
    fn grade_mode_records_and_errors() {
        let recs = evaluate(&sample_json("grade-example.json"), &basis()).unwrap();
        assert_eq!(recs.len(), 1);
        let r = &recs[0];
        assert_eq!(r.verdict, "ok");
        assert_eq!(r.key, "grading.pan-luodi-gangguan-24");
        assert!(r.id.starts_with("grading.pan-luodi-gangguan-24@"));
        let br = r.basis_ref.as_ref().unwrap();
        assert_eq!(br[0].1.as_str(), Some("建办质〔2018〕31号"));
        assert_eq!(br[1].1.as_str(), Some("附件2 四（一）"));
        assert_eq!(br[2].1.as_str(), Some("2018"));
        let ev = &r.evidence;
        let keys: Vec<&str> = ev.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                "status",
                "item_id",
                "project_type",
                "level",
                "label",
                "duty",
                "cond",
                "rule_id",
                "param",
                "actual",
                "basis",
                "note"
            ]
        );
        assert_eq!(r.evidence_get("level").unwrap().as_str(), Some("chaoguimo"));
        assert!(r
            .evidence_get("duty")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("专家论证"));
        assert_eq!(
            r.evidence_get("rule_id").unwrap().as_str(),
            Some("G-pan-luodi-50")
        );
        // project_type path
        let subj = grade_subject(
            None,
            Some("混凝土模板支撑工程"),
            pj(
                r#"{"support_height":8.0,"support_span":0.1,"total_load_design":0.1,"linear_load_design":0.1,"independent_member":false}"#,
            ),
        );
        let recs = evaluate(&subj, &basis()).unwrap();
        assert_eq!(
            recs[0].evidence_get("level").unwrap().as_str(),
            Some("chaoguimo")
        );
        // errors
        let e = evaluate(
            &grade_subject(None, Some("基坑支护方案"), pj("{}")),
            &basis(),
        )
        .unwrap_err();
        assert_eq!(e.code, 2);
        assert!(e.message.contains("工程类型未识别"));
        let e = evaluate(
            &grade_subject(Some("pan-luodi-gangguan-24"), None, pj("{}")),
            &basis(),
        )
        .unwrap_err();
        assert_eq!(
            e.message,
            "危大分级参数不足：分级参数缺失，待人工确认：build_height（缺 build_height）"
        );
        let e = evaluate(&sample_json("grade-example.json"), &Basis::empty()).unwrap_err();
        assert_eq!(e.code, 3);
        assert_eq!(e.name, "ClauseMissing");
        // deterministic
        let a = evaluate(&sample_json("grade-example.json"), &basis()).unwrap();
        let b = evaluate(&sample_json("grade-example.json"), &basis()).unwrap();
        assert_eq!(a[0].as_json(), b[0].as_json());
    }

    fn review_subject(
        scheme_params: &str,
        extra_scheme: &str,
        calcbook_params: &str,
        project_type: &str,
    ) -> JsonValue {
        let scheme = format!(
            r#"{{"project_type":"{}","params":{}{}}}"#,
            project_type, scheme_params, extra_scheme
        );
        let review = format!(
            r#"{{"scheme":{},"calcbook":{{"params":{}}}}}"#,
            scheme, calcbook_params
        );
        pj(&format!(
            r#"{{"case_id":"REVIEW-1","mode":"review","review":{}}}"#,
            review
        ))
    }

    const DEFAULTS_JSON: &str = r#"{"build_height":12.0,"step":1.5,"long_spacing":1.5,"cross_spacing":1.05,"wall_tie":"two_step_three_span","wall_tie_v":3.0,"wall_tie_h":4.5,"rows":"double","scissor_brace":true,"expert_review":false,"special_plan":true}"#;

    #[test]
    fn review_sample_passes_twelve_records() {
        let recs = evaluate(&sample_json("review-example.json"), &basis()).unwrap();
        assert_eq!(recs.len(), 12);
        assert!(
            recs.iter().all(|r| r.verdict == "ok"),
            "{:?}",
            recs.iter()
                .map(|r| (&r.key, &r.verdict))
                .collect::<Vec<_>>()
        );
        let grading = recs.iter().find(|r| r.key.starts_with("grading.")).unwrap();
        assert_eq!(
            grading.evidence_get("level").unwrap().as_str(),
            Some("none")
        );
        let rule = recs.iter().find(|r| r.key == "rule.R-step-limit").unwrap();
        let br = rule.basis_ref.as_ref().unwrap();
        assert_eq!(br[0].1.as_str(), Some("JGJ 130-2011"));
        assert_eq!(br[1].1.as_str(), Some("6.1.1"));
    }

    #[test]
    fn review_violation_counts_eight_rejected() {
        let params = r#"{"build_height":56.0,"step":2.4,"long_spacing":1.5,"cross_spacing":1.05,"wall_tie":"two_step_three_span","wall_tie_v":6.0,"wall_tie_h":4.6,"rows":"double","scissor_brace":false,"expert_review":false,"special_plan":false}"#;
        let subj = review_subject(
            params,
            "",
            r#"{"step":1.8,"long_spacing":1.5,"cross_spacing":1.05}"#,
            "某工程 落地式扣件钢管脚手架专项施工方案",
        );
        let recs = evaluate(&subj, &basis()).unwrap();
        assert_eq!(recs.len(), 12);
        let rejected = recs.iter().filter(|r| r.verdict == "rejected").count();
        assert_eq!(rejected, 8);
        let grading = recs.iter().find(|r| r.key.starts_with("grading.")).unwrap();
        assert_eq!(
            grading.evidence_get("level").unwrap().as_str(),
            Some("chaoguimo")
        );
    }

    #[test]
    fn review_pending_grading_and_unknown_type() {
        let subj = pj(
            r#"{"case_id":"R","mode":"review","review":{"scheme":{"project_type":"某工程 落地式扣件钢管脚手架专项施工方案","params":{"build_height":null,"step":1.5,"long_spacing":1.5,"cross_spacing":1.05,"rows":"double"}},"calcbook":{"params":{"step":1.5,"long_spacing":1.5,"cross_spacing":1.05}}}}"#,
        );
        let _ = DEFAULTS_JSON;
        let recs = evaluate(&subj, &basis()).unwrap();
        let pending: Vec<_> = recs.iter().filter(|r| r.key == "grading.pending").collect();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].verdict, "ok");
        assert_eq!(
            pending[0].evidence_get("status").unwrap().as_str(),
            Some("pending")
        );
        let subj2 = review_subject(
            DEFAULTS_JSON,
            "",
            r#"{"step":1.5,"long_spacing":1.5,"cross_spacing":1.05}"#,
            "基坑支护及土方开挖专项施工方案",
        );
        let recs2 = evaluate(&subj2, &basis()).unwrap();
        let p2 = recs2.iter().find(|r| r.key == "grading.pending").unwrap();
        let br = p2.basis_ref.as_ref().unwrap();
        assert_eq!(br[1].1.as_str(), Some("第一条"));
    }

    #[test]
    fn review_unknown_category_rejected() {
        let subj = review_subject(
            DEFAULTS_JSON,
            r#","category":"no_such_category""#,
            r#"{"step":1.5}"#,
            "落地式扣件钢管脚手架",
        );
        let e = evaluate(&subj, &basis()).unwrap_err();
        assert_eq!(e.code, 2);
        assert!(e.message.contains("category"));
    }

    #[test]
    fn consistency_rules_direct() {
        let rule = pj(
            r#"{"rule_id":"R-consistency-step","name":"验算书步距取值与方案正文一致","check_type":"consistency","param":"step","level":"不合格","clause_refs":["37号令-第十六条"]}"#,
        );
        let card = |js: &str| scheme_card(&pj(js), "scheme").unwrap();
        let s18 = card(r#"{"params":{"step":1.8}}"#);
        let c18 = card(r#"{"params":{"step":1.8}}"#);
        let c1805 = card(r#"{"params":{"step":1.805}}"#);
        let c182 = card(r#"{"params":{"step":1.82}}"#);
        let s15 = card(r#"{"params":{"step":1.5}}"#);
        let c15 = card(r#"{"params":{"step":1.5}}"#);
        let empty = card(r#"{"params":{}}"#);
        let (isf, f) = check_consistency(&rule, &s18, &c18).unwrap();
        assert!(isf);
        assert_eq!(f.get("verdict").unwrap().as_str(), Some("pass"));
        assert!(f.get("level").unwrap().is_null());
        let (_, f) = check_consistency(&rule, &s18, &c1805).unwrap();
        assert_eq!(f.get("verdict").unwrap().as_str(), Some("pass"));
        let (_, f) = check_consistency(&rule, &s18, &c182).unwrap();
        assert_eq!(f.get("verdict").unwrap().as_str(), Some("violation"));
        let (_, f) = check_consistency(&rule, &s18, &c15).unwrap();
        assert_eq!(f.get("level").unwrap().as_str(), Some("不合格"));
        assert!(f
            .get("impact")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("实况未被验算覆盖"));
        assert_eq!(
            f.get("expr").unwrap().as_str().unwrap(),
            "方案=1.8 vs 验算书=1.5（|Δ|=0.300 > 容差 0.010）"
        );
        let (_, f) = check_consistency(&rule, &s15, &c18).unwrap();
        assert_eq!(f.get("level").unwrap().as_str(), Some("提示"));
        assert!(f
            .get("impact")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("偏保守"));
        let (isf, f) = check_consistency(&rule, &s18, &empty).unwrap();
        assert!(!isf);
        assert_eq!(
            f.get("reason").unwrap().as_str(),
            Some("验算书卡缺少字段 step，待人工确认")
        );
        let (isf, f) = check_consistency(&rule, &empty, &c18).unwrap();
        assert!(!isf);
        assert_eq!(
            f.get("reason").unwrap().as_str(),
            Some("方案卡缺少字段 step，待人工确认")
        );
        let rule_ws = pj(
            r#"{"rule_id":"R-consistency-step","name":"n","check_type":"consistency","param":"step","level":"不合格","clause_refs":["37号令-第十六条"],"worse_sign":-1}"#,
        );
        let (_, f) = check_consistency(&rule_ws, &s15, &c18).unwrap();
        assert_eq!(f.get("level").unwrap().as_str(), Some("不合格"));
        let (_, f) = check_consistency(&rule_ws, &s18, &c15).unwrap();
        assert_eq!(f.get("level").unwrap().as_str(), Some("提示"));
    }

    #[test]
    fn review_walltie_limits_and_confirmations() {
        // step 1.8, wall_tie_v 5.5 -> limit 5.4 violation; build_height 50 splits branch
        let subj = review_subject(
            r#"{"build_height":50.0,"step":1.8,"wall_tie_v":5.5,"wall_tie_h":4.5,"long_spacing":1.5,"cross_spacing":1.05,"rows":"double","scissor_brace":true,"expert_review":false,"special_plan":true}"#,
            "",
            r#"{"step":1.8,"long_spacing":1.5,"cross_spacing":1.05}"#,
            "某工程 落地式扣件钢管脚手架专项施工方案",
        );
        let recs = evaluate(&subj, &basis()).unwrap();
        let r = recs
            .iter()
            .find(|r| r.key == "rule.R-walltie-vspacing")
            .unwrap();
        assert_eq!(r.verdict, "rejected");
        assert_eq!(r.evidence_get("limit_value").unwrap().as_f64(), Some(5.4));
        // over 50 switches branch to 2h = 3.0
        let subj2 = review_subject(
            r#"{"build_height":50.1,"step":1.5,"wall_tie_v":3.2,"wall_tie_h":4.5,"long_spacing":1.5,"cross_spacing":1.05,"rows":"double","scissor_brace":true,"expert_review":false,"special_plan":true}"#,
            "",
            r#"{"step":1.5,"long_spacing":1.5,"cross_spacing":1.05}"#,
            "某工程 落地式扣件钢管脚手架专项施工方案",
        );
        let recs2 = evaluate(&subj2, &basis()).unwrap();
        let r2 = recs2
            .iter()
            .find(|r| r.key == "rule.R-walltie-vspacing")
            .unwrap();
        assert_eq!(r2.verdict, "rejected");
        assert_eq!(r2.evidence_get("limit_value").unwrap().as_f64(), Some(3.0));
        // unknown build_height -> walltie branch confirmation
        let subj3 = review_subject(
            r#"{"build_height":null,"step":1.5,"wall_tie_v":3.0,"wall_tie_h":4.5,"long_spacing":1.5,"cross_spacing":1.05,"rows":"double","scissor_brace":true,"expert_review":false,"special_plan":true}"#,
            "",
            r#"{"step":1.5,"long_spacing":1.5,"cross_spacing":1.05}"#,
            "某工程 落地式扣件钢管脚手架专项施工方案",
        );
        let recs3 = evaluate(&subj3, &basis()).unwrap();
        let c3 = recs3
            .iter()
            .find(|r| r.key == "rule.R-walltie-vspacing")
            .unwrap();
        assert_eq!(c3.verdict, "ok");
        assert!(c3
            .evidence_get("reason")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("分支"));
        // area product 9*4.5=40.5 > 40
        let subj4 = review_subject(
            r#"{"build_height":12.0,"step":1.5,"wall_tie_v":9.0,"wall_tie_h":4.5,"long_spacing":1.5,"cross_spacing":1.05,"rows":"double","scissor_brace":true,"expert_review":false,"special_plan":true}"#,
            "",
            r#"{"step":1.5,"long_spacing":1.5,"cross_spacing":1.05}"#,
            "某工程 落地式扣件钢管脚手架专项施工方案",
        );
        let recs4 = evaluate(&subj4, &basis()).unwrap();
        let r4 = recs4
            .iter()
            .find(|r| r.key == "rule.R-walltie-area")
            .unwrap();
        assert_eq!(r4.verdict, "rejected");
        assert_eq!(r4.evidence_get("actual").unwrap().as_f64(), Some(40.5));
        assert_eq!(r4.evidence_get("limit_value").unwrap().as_f64(), Some(40.0));
    }

    #[test]
    fn py_pow_matches_cpython_pow_not_x_times_x() {
        assert_eq!(py_pow(1274.4471628588847, 2.0), 1624215.5709190606);
        assert_eq!(py_pow(1.9, 2.0), 3.61);
        assert_eq!(py_pow(0.9, 2.0), 0.81);
        assert_eq!(py_pow(1050.0, 4.0), 1215506250000.0);
    }
}
