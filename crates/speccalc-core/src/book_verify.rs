//! Calculation-book independent verification kernel.
//!
//! 1:1 port of `src/speccalc/core/book_verify.py`: pure kernel (case / book /
//! module data in -> verify document out). The evaluator never calls an organ
//! and never trusts numbers stored in the book except when comparing them
//! against the independent recompute.

use crate::book::{
    book_hash, case_content_hash, dimension_unit, line_hash, BOOK_SCHEMA_VERSION, DIMENSIONS,
};
use crate::util::py_strip;
use organ_core::exit::{EXIT_BLOCKED, EXIT_CONTRACT, EXIT_OK};
use organ_core::json::{format_float_python, py_repr_str, py_str, write_py_string, JsonValue};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub const VERIFY_SCHEMA_VERSION: &str = "speccalc.r2.verify/1";
pub const VERIFIER_VERSION: &str = "0.2.0";

const TOLERANCE_ABS: f64 = 1e-9;
const TOLERANCE_REL: f64 = 1e-9;

#[allow(dead_code)]
const SUPPORTED_SLUG: &str = "formwork-scaffold";

const NOT_CHECKS: [&str; 3] = [
    "structural_safety",
    "code_text_authenticity",
    "engineering_judgement",
];

const ZERO_HASH: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
const SAFE_LINE_KEY: &str = "invalid.invalid@invalid:invalid";
const SAFE_SECTION: &str = "X";

const LOOKUP_MODES: [&str; 4] = ["exact", "ceil", "floor", "linear"];
const OPS: [&str; 10] = [
    "+", "-", "*", "/", "pow", "max", "min", "abs", "ceil", "round",
];
const COMPARATORS: [&str; 5] = ["<=", "<", ">=", ">", "=="];
const STATUSES: [&str; 4] = ["computed", "verified", "failed", "refused"];
const VERDICTS: [&str; 3] = ["ok", "rejected", "blocked"];
const KINDS: [&str; 3] = ["numeric", "check", "narrative"];

const REASON_CODES: [&str; 16] = [
    "input_invalid",
    "contract_violation",
    "stale_case",
    "integrity_mismatch",
    "recompute_mismatch",
    "line_rejected",
    "line_blocked",
    "clause_missing",
    "clause_version_mismatch",
    "unverified_basis",
    "unit_dimension_mismatch",
    "section_missing",
    "line_orphan",
    "scenario_not_computed",
    "governing_mismatch",
    "not_run",
];

// ---------------------------------------------------------------------------
// Small Python-compatible helpers
// ---------------------------------------------------------------------------

static NULL_VALUE: JsonValue = JsonValue::Null;
static EMPTY_OBJECT: JsonValue = JsonValue::Object(Vec::new());

/// `mapping.get(key)` (None when absent or when the value is not an object).
fn get<'a>(value: &'a JsonValue, key: &str) -> &'a JsonValue {
    value.get(key).unwrap_or(&NULL_VALUE)
}

fn is_mapping(value: &JsonValue) -> bool {
    matches!(value, JsonValue::Object(_))
}

fn has_key(value: &JsonValue, key: &str) -> bool {
    value.get(key).is_some()
}

/// Python `repr(float)`.
fn frepr(value: f64) -> String {
    organ_core::json::py_float_repr(value)
}

fn jrepr(value: &JsonValue) -> String {
    value.py_repr()
}

/// `str(value or "")`.
fn or_empty(value: &JsonValue) -> String {
    if value.truthy() {
        py_str(value)
    } else {
        String::new()
    }
}

/// `(value or default)` rendered with `%s`.
fn or_default(value: &JsonValue, default: &str) -> String {
    if value.truthy() {
        py_str(value)
    } else {
        default.to_string()
    }
}

/// `str(value) or default`.
fn str_or(value: &str, default: &str) -> String {
    if value.is_empty() {
        default.to_string()
    } else {
        value.to_string()
    }
}

/// Python `for x in (value or [])` with Python's iteration semantics: lists
/// yield items, strings yield characters, objects yield keys, falsy yields none.
fn py_iter(value: &JsonValue) -> Vec<JsonValue> {
    if !value.truthy() {
        return Vec::new();
    }
    match value {
        JsonValue::Array(items) => items.clone(),
        JsonValue::Str(s) => s.chars().map(|c| JsonValue::Str(c.to_string())).collect(),
        JsonValue::Object(pairs) => pairs
            .iter()
            .map(|(k, _)| JsonValue::Str(k.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

/// Python `==` over JSON values (bool is an int; int/float compare numerically).
fn py_eq(a: &JsonValue, b: &JsonValue) -> bool {
    match (a, b) {
        (JsonValue::Null, JsonValue::Null) => true,
        (JsonValue::Bool(x), JsonValue::Bool(y)) => x == y,
        (JsonValue::Bool(x), JsonValue::Int(y)) => (*x as i64) == *y,
        (JsonValue::Int(y), JsonValue::Bool(x)) => (*x as i64) == *y,
        (JsonValue::Bool(x), JsonValue::Float(y)) => (if *x { 1.0 } else { 0.0 }) == *y,
        (JsonValue::Float(y), JsonValue::Bool(x)) => (if *x { 1.0 } else { 0.0 }) == *y,
        (JsonValue::Int(x), JsonValue::Int(y)) => x == y,
        (JsonValue::Int(x), JsonValue::Float(y)) => (*x as f64) == *y,
        (JsonValue::Float(y), JsonValue::Int(x)) => (*x as f64) == *y,
        (JsonValue::Float(x), JsonValue::Float(y)) => x == y,
        (JsonValue::Str(x), JsonValue::Str(y)) => x == y,
        (JsonValue::BigInt(x), JsonValue::BigInt(y)) => x == y,
        (JsonValue::BigInt(x), JsonValue::Int(y)) | (JsonValue::Int(y), JsonValue::BigInt(x)) => {
            x == &y.to_string()
        }
        (JsonValue::BigInt(x), JsonValue::Float(y))
        | (JsonValue::Float(y), JsonValue::BigInt(x)) => {
            x.parse::<f64>().map(|f| f == *y).unwrap_or(false)
        }
        (JsonValue::Array(x), JsonValue::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| py_eq(p, q))
        }
        (JsonValue::Object(x), JsonValue::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| match y.iter().find(|(k2, _)| k2 == k) {
                        Some((_, v2)) => py_eq(v, v2),
                        None => false,
                    })
        }
        _ => false,
    }
}

fn is_py_int(value: &JsonValue) -> bool {
    matches!(
        value,
        JsonValue::Int(_) | JsonValue::BigInt(_) | JsonValue::Bool(_)
    )
}

fn is_dimension(value: &JsonValue) -> bool {
    match value.as_str() {
        Some(s) => DIMENSIONS.contains(&s),
        None => false,
    }
}

/// `_is_number`: finite int/float, never bool.
fn is_number(value: &JsonValue) -> bool {
    match value {
        JsonValue::Int(_) | JsonValue::BigInt(_) | JsonValue::Float(_) => match value.as_f64() {
            Some(f) => f.is_finite(),
            None => false,
        },
        _ => false,
    }
}

/// `_as_float`: float when `_is_number` else None.
fn as_float(value: &JsonValue) -> Option<f64> {
    if is_number(value) {
        value.as_f64()
    } else {
        None
    }
}

/// Python `float(value)` (raises Python-style errors on bad input).
fn py_float_conv(value: &JsonValue) -> Result<f64, EvErr> {
    match value {
        JsonValue::Int(i) => Ok(*i as f64),
        JsonValue::BigInt(s) => s
            .parse::<f64>()
            .map_err(|_| EvErr::Py("int too large to convert to float".to_string())),
        JsonValue::Float(f) => Ok(*f),
        JsonValue::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        JsonValue::Str(s) => {
            let text = s.trim();
            text.parse::<f64>().map_err(|_| {
                EvErr::Py(format!(
                    "could not convert string to float: {}",
                    py_repr_str(s)
                ))
            })
        }
        other => Err(EvErr::Py(format!(
            "float() argument must be a string or a real number, not '{}'",
            other.type_name()
        ))),
    }
}

/// Python `int(value)` for base-10 integers.
fn py_int_conv(value: &JsonValue) -> Result<i64, EvErr> {
    match value {
        JsonValue::Int(i) => Ok(*i),
        JsonValue::BigInt(s) => s
            .parse::<i64>()
            .map_err(|_| EvErr::Py(format!("invalid literal for int() with base 10: {}", s))),
        JsonValue::Float(f) => Ok(f.trunc() as i64),
        JsonValue::Bool(b) => Ok(if *b { 1 } else { 0 }),
        JsonValue::Str(s) => {
            let text = s.trim();
            text.parse::<i64>().map_err(|_| {
                EvErr::Py(format!(
                    "invalid literal for int() with base 10: {}",
                    py_repr_str(s)
                ))
            })
        }
        other => Err(EvErr::Py(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            other.type_name()
        ))),
    }
}

// ---------------------------------------------------------------------------
// Regex equivalents (hand rolled; Python `$` also matches before a trailing LF)
// ---------------------------------------------------------------------------

fn is_re_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn fullmatch_lf(text: &str, pred: impl Fn(&str) -> bool) -> bool {
    if pred(text) {
        return true;
    }
    match text.strip_suffix('\n') {
        Some(stripped) => pred(stripped),
        None => false,
    }
}

/// `^sha256:[0-9a-f]{64}$`.
fn is_sha256_text(text: &str) -> bool {
    fn core(s: &str) -> bool {
        match s.strip_prefix("sha256:") {
            Some(rest) => {
                rest.len() == 64
                    && rest
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            }
            None => false,
        }
    }
    fullmatch_lf(text, core)
}

/// `^[A-Z][A-Z0-9-]{0,15}$`.
fn is_section_text(text: &str) -> bool {
    fn core(s: &str) -> bool {
        let b = s.as_bytes();
        if b.is_empty() || b.len() > 16 {
            return false;
        }
        b[0].is_ascii_uppercase()
            && b[1..]
                .iter()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'-')
    }
    fullmatch_lf(text, core)
}

/// `^[A-Za-z][A-Za-z0-9_]{0,63}$`.
fn is_intermediate_id_text(text: &str) -> bool {
    fn core(s: &str) -> bool {
        let b = s.as_bytes();
        if b.is_empty() || b.len() > 64 {
            return false;
        }
        b[0].is_ascii_alphabetic()
            && b[1..]
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || *c == b'_')
    }
    fullmatch_lf(text, core)
}

/// `^\\S(?:[^@]*\\S)?@\\S(?:[^@]*\\S)?:\\S(?:[^@]*\\S)?$`.
fn is_line_key_text(text: &str) -> bool {
    fn part(s: &str) -> bool {
        if s.is_empty() || s.contains('@') {
            return false;
        }
        let first = s.chars().next().unwrap();
        let last = s.chars().last().unwrap();
        !is_re_space(first) && !is_re_space(last)
    }
    fn core(s: &str) -> bool {
        let mut pieces = s.split('@');
        let p1 = pieces.next().unwrap_or("");
        let rest = match pieces.next() {
            Some(r) => r,
            None => return false,
        };
        if pieces.next().is_some() {
            return false;
        }
        if !part(p1) {
            return false;
        }
        for (idx, _) in rest.match_indices(':') {
            if part(&rest[..idx]) && part(&rest[idx + 1..]) {
                return true;
            }
        }
        false
    }
    fullmatch_lf(text, core)
}

/// `^book:(?!con|prn|aux|nul|com1-9|lpt1-9(?:$|[.@]))[A-Za-z0-9][A-Za-z0-9._-]{2,63}$`
/// (the legacy pattern is a sequence of case-insensitive negative lookaheads).
fn is_book_id_text(text: &str) -> bool {
    fn core(s: &str) -> bool {
        let rest = match s.strip_prefix("book:") {
            Some(r) => r,
            None => return false,
        };
        let lower = rest.to_ascii_lowercase();
        for prefix in ["con", "prn", "aux", "nul"] {
            if lower.starts_with(prefix) {
                let after = rest.as_bytes().get(3).copied();
                if after.is_none() || after == Some(b'.') || after == Some(b'@') {
                    return false;
                }
            }
        }
        for prefix in ["com", "lpt"] {
            if lower.starts_with(prefix) {
                let b = rest.as_bytes();
                if b.len() >= 4 && (b'1'..=b'9').contains(&b[3]) {
                    let after = b.get(4).copied();
                    if after.is_none() || after == Some(b'.') || after == Some(b'@') {
                        return false;
                    }
                }
            }
        }
        let b = rest.as_bytes();
        if b.len() < 3 || b.len() > 64 {
            return false;
        }
        if !b[0].is_ascii_alphanumeric() {
            return false;
        }
        b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    }
    fullmatch_lf(text, core)
}

/// Membership key with Python dict/set semantics (bool is an int, 1 == 1.0).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum PyKey {
    Null,
    Int(i64),
    Float(u64),
    Nan,
    Str(String),
    Big(String),
    Other(String),
}

fn num_key(f: f64) -> PyKey {
    if f.is_nan() {
        return PyKey::Nan;
    }
    if f.is_finite() && f.fract() == 0.0 && f.abs() <= 9.0e18 {
        return PyKey::Int(f as i64);
    }
    PyKey::Float(f.to_bits())
}

fn py_key(value: &JsonValue) -> PyKey {
    match value {
        JsonValue::Null => PyKey::Null,
        JsonValue::Bool(b) => PyKey::Int(if *b { 1 } else { 0 }),
        JsonValue::Int(i) => PyKey::Int(*i),
        JsonValue::BigInt(s) => match s.parse::<i64>() {
            Ok(i) => PyKey::Int(i),
            Err(_) => PyKey::Big(s.clone()),
        },
        JsonValue::Float(f) => num_key(*f),
        JsonValue::Str(s) => PyKey::Str(s.clone()),
        other => PyKey::Other(other.type_name().to_string()),
    }
}

// ---------------------------------------------------------------------------
// Eval errors and quantities
// ---------------------------------------------------------------------------

/// Internal evaluator error: contract (exit 3), domain (recompute mismatch) and
/// raw Python exceptions that the legacy code catches with
/// `except (KeyError, TypeError, ValueError, ZeroDivisionError)`.
#[derive(Debug, Clone)]
enum EvErr {
    Contract { where_: String, message: String },
    Domain(String),
    Py(String),
}

fn contract(where_: impl Into<String>, message: impl Into<String>) -> EvErr {
    EvErr::Contract {
        where_: where_.into(),
        message: message.into(),
    }
}

fn domain(message: impl Into<String>) -> EvErr {
    EvErr::Domain(message.into())
}

fn pyerr(message: impl Into<String>) -> EvErr {
    EvErr::Py(message.into())
}

#[derive(Debug, Clone)]
struct Q {
    value: f64,
    unit: String,
    dimension: String,
}

impl Q {
    fn new(value: f64, unit: impl Into<String>, dimension: impl Into<String>) -> Q {
        Q {
            value,
            unit: unit.into(),
            dimension: dimension.into(),
        }
    }
}

// ---------------------------------------------------------------------------
// Unit and dimension algebra
// ---------------------------------------------------------------------------

/// `_UNIT_FACTOR` in insertion order (unit, dimension, factor).
const UNIT_FACTOR_TABLE: [(&str, &str, f64); 20] = [
    ("mm", "length", 1.0),
    ("cm", "length", 10.0),
    ("m", "length", 1000.0),
    ("mm2", "area", 1.0),
    ("cm2", "area", 100.0),
    ("m2", "area", 1.0e6),
    ("N", "force", 0.001),
    ("kN", "force", 1.0),
    ("N/mm2", "stress", 1.0),
    ("MPa", "stress", 1.0),
    ("kN/m2", "stress", 0.001),
    ("kN/mm2", "stress", 1000.0),
    ("N.mm", "moment", 1.0e-6),
    ("kN.m", "moment", 1.0),
    ("N/mm", "line_load", 1.0),
    ("kN/m", "line_load", 1.0),
    ("kN/m2", "surface_load", 1.0),
    ("N/mm2", "surface_load", 0.001),
    ("-", "ratio", 1.0),
    ("-", "count", 1.0),
];

fn unit_factor(unit: &str, dimension: &str) -> Option<f64> {
    for (u, d, f) in UNIT_FACTOR_TABLE.iter() {
        if *u == unit && *d == dimension {
            return Some(*f);
        }
    }
    None
}

fn unit_dimensions(unit: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for (u, d, _) in UNIT_FACTOR_TABLE.iter() {
        if *u == unit && !out.contains(d) {
            out.push(*d);
        }
    }
    out
}

fn unit_matches(unit: &JsonValue, dimension: &JsonValue) -> bool {
    match (unit.as_str(), dimension.as_str()) {
        (Some(u), Some(d)) => unit_factor(u, d).is_some(),
        _ => false,
    }
}

fn dim_vector(dimension: &str) -> Result<(i64, i64), EvErr> {
    match dimension {
        "length" => Ok((1, 0)),
        "area" => Ok((2, 0)),
        "force" => Ok((0, 1)),
        "stress" => Ok((-2, 1)),
        "moment" => Ok((1, 1)),
        "line_load" => Ok((-1, 1)),
        "surface_load" => Ok((-2, 1)),
        "ratio" => Ok((0, 0)),
        "count" => Ok((0, 0)),
        _ => Err(contract(
            "dimension",
            format!("未知量纲：{}", py_repr_str(dimension)),
        )),
    }
}

fn vector_dimension(vector: (f64, f64)) -> Option<&'static str> {
    let table: [(f64, f64, &'static str); 6] = [
        (1.0, 0.0, "length"),
        (2.0, 0.0, "area"),
        (0.0, 1.0, "force"),
        (-2.0, 1.0, "stress"),
        (1.0, 1.0, "moment"),
        (-1.0, 1.0, "line_load"),
    ];
    for (a, b, name) in table.iter() {
        if *a == vector.0 && *b == vector.1 {
            return Some(name);
        }
    }
    None
}

fn canonical_unit(dimension: &str) -> String {
    dimension_unit(dimension).unwrap_or("-").to_string()
}

fn mul_dimension(lhs: &str, rhs: &str) -> Result<String, EvErr> {
    let l_special = lhs == "ratio" || lhs == "count";
    let r_special = rhs == "ratio" || rhs == "count";
    if l_special && r_special {
        return Ok(if lhs == "count" && rhs == "count" {
            "count"
        } else {
            "ratio"
        }
        .to_string());
    }
    if l_special {
        return Ok(rhs.to_string());
    }
    if r_special {
        return Ok(lhs.to_string());
    }
    let lv = dim_vector(lhs)?;
    let rv = dim_vector(rhs)?;
    let vector = ((lv.0 + rv.0) as f64, (lv.1 + rv.1) as f64);
    match vector_dimension(vector) {
        Some(name) => Ok(name.to_string()),
        None => Err(domain(format!("乘积量纲不在支持表内：{} × {}", lhs, rhs))),
    }
}

fn div_dimension(lhs: &str, rhs: &str) -> Result<String, EvErr> {
    if rhs == "ratio" || rhs == "count" {
        return Ok(lhs.to_string());
    }
    if lhs == "force" && rhs == "area" {
        return Ok("stress".to_string());
    }
    if lhs == "line_load" && rhs == "length" {
        return Ok("surface_load".to_string());
    }
    if lhs == "force" && rhs == "length" {
        return Ok("line_load".to_string());
    }
    if lhs == "moment" && rhs == "length" {
        return Ok("force".to_string());
    }
    if lhs == "area" && rhs == "length" {
        return Ok("length".to_string());
    }
    let lv = dim_vector(lhs)?;
    let rv = dim_vector(rhs)?;
    let vector = ((lv.0 - rv.0) as f64, (lv.1 - rv.1) as f64);
    if vector == (0.0, 0.0) {
        return Ok("ratio".to_string());
    }
    match vector_dimension(vector) {
        Some(name) => Ok(name.to_string()),
        None => Err(domain(format!("商的量纲不在支持表内：{} ÷ {}", lhs, rhs))),
    }
}

fn mul_unit(lhs: &str, lhs_dim: &str, rhs: &str, rhs_dim: &str, result_dim: &str) -> String {
    if lhs_dim == "ratio" || lhs_dim == "count" {
        return rhs.to_string();
    }
    if rhs_dim == "ratio" || rhs_dim == "count" {
        return lhs.to_string();
    }
    if lhs_dim == "length" && rhs_dim == "length" {
        if lhs == rhs && matches!(lhs, "mm" | "cm" | "m") {
            return format!("{}2", lhs);
        }
        return canonical_unit("area");
    }
    let pair_is =
        |a: &str, b: &str| (lhs_dim == a && rhs_dim == b) || (lhs_dim == b && rhs_dim == a);
    if pair_is("force", "length") {
        if (lhs, rhs) == ("kN", "m") || (lhs, rhs) == ("m", "kN") {
            return "kN.m".to_string();
        }
        if (lhs, rhs) == ("N", "mm") || (lhs, rhs) == ("mm", "N") {
            return "N.mm".to_string();
        }
        return canonical_unit("moment");
    }
    if pair_is("line_load", "length") {
        if (lhs, rhs) == ("kN/m", "m") || (lhs, rhs) == ("m", "kN/m") {
            return "kN".to_string();
        }
        if (lhs, rhs) == ("N/mm", "mm") || (lhs, rhs) == ("mm", "N/mm") {
            return "N".to_string();
        }
        return canonical_unit("force");
    }
    if pair_is("surface_load", "area") || pair_is("stress", "area") {
        if (lhs, rhs) == ("kN/m2", "m2")
            || (lhs, rhs) == ("m2", "kN/m2")
            || (lhs, rhs) == ("N/mm2", "mm2")
            || (lhs, rhs) == ("mm2", "N/mm2")
        {
            return if lhs.starts_with("kN") || rhs.starts_with("kN") {
                "kN"
            } else {
                "N"
            }
            .to_string();
        }
        return canonical_unit("force");
    }
    canonical_unit(result_dim)
}

fn div_unit(lhs: &str, lhs_dim: &str, rhs: &str, rhs_dim: &str, result_dim: &str) -> String {
    if rhs_dim == "ratio" || rhs_dim == "count" {
        return lhs.to_string();
    }
    if result_dim == "ratio" {
        return "-".to_string();
    }
    if lhs_dim == "area"
        && rhs_dim == "length"
        && ((lhs, rhs) == ("m2", "m") || (lhs, rhs) == ("mm2", "mm") || (lhs, rhs) == ("cm2", "cm"))
    {
        return lhs[..lhs.len() - 1].to_string();
    }
    if lhs_dim == "force" && rhs_dim == "area" {
        if lhs == "kN" && rhs == "mm2" {
            return "kN/mm2".to_string();
        }
        if (lhs, rhs) == ("N", "mm2") || (lhs, rhs) == ("kN", "m2") {
            return format!("{}/{}", lhs, rhs);
        }
        return canonical_unit("stress");
    }
    if lhs_dim == "force" && rhs_dim == "length" {
        if (lhs, rhs) == ("kN", "m") || (lhs, rhs) == ("N", "mm") {
            return format!("{}/{}", lhs, rhs);
        }
        return canonical_unit("line_load");
    }
    if lhs_dim == "moment" && rhs_dim == "length" {
        if (lhs, rhs) == ("kN.m", "m") || (lhs, rhs) == ("N.mm", "mm") {
            return lhs.split('.').next().unwrap_or("").to_string();
        }
        return canonical_unit("force");
    }
    if lhs_dim == "line_load" && rhs_dim == "length" {
        if lhs == "kN/m" && rhs == "m" {
            return "kN/m2".to_string();
        }
        if lhs == "N/mm" && rhs == "mm" {
            return "N/mm2".to_string();
        }
        return canonical_unit("surface_load");
    }
    canonical_unit(result_dim)
}

fn within(value: Option<f64>, expected: Option<f64>, abs_tol: f64, rel_tol: f64) -> bool {
    let (value, expected) = match (value, expected) {
        (Some(v), Some(e)) => (v, e),
        _ => return false,
    };
    if !(value.is_finite() && expected.is_finite()) {
        return false;
    }
    let diff = (value - expected).abs();
    let mut scale = value.abs();
    if expected.abs() > scale {
        scale = expected.abs();
    }
    diff <= abs_tol + rel_tol * scale
}

/// Python `max(a, b)` (returns the first argument unless the second is larger).
fn py_max(a: f64, b: f64) -> f64 {
    if b > a {
        b
    } else {
        a
    }
}

/// Python `min(a, b)`.
fn py_min(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}

fn diff_pair(value: Option<f64>, expected: Option<f64>) -> (Option<f64>, Option<f64>) {
    let (value, expected) = match (value, expected) {
        (Some(v), Some(e)) => (v, e),
        _ => return (None, None),
    };
    let abs_diff = (value - expected).abs();
    let scale = py_max(value.abs(), expected.abs());
    let rel_diff = if scale == 0.0 { 0.0 } else { abs_diff / scale };
    (Some(abs_diff), Some(rel_diff))
}

// ---------------------------------------------------------------------------
// Independent IR evaluator
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct UnitIssue {
    node_path: String,
    expected_dimension: String,
    found_dimension: String,
    message: String,
}

#[derive(Debug, Clone)]
struct ConstMismatch {
    name: JsonValue,
    declared: f64,
    resolved: f64,
}

#[derive(Debug, Clone)]
struct Divergence {
    field: String,
    book: JsonValue,
    recomputed: JsonValue,
    message: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct LineEval {
    #[allow(dead_code)]
    line_key: String,
    root: Option<Q>,
    lhs: Option<Q>,
    rhs: Option<Q>,
    comparator: Option<String>,
    holds: Option<bool>,
    ratio: Option<f64>,
    expected_verdict: Option<String>,
    /// declaration order of first insertion (replaces in place like a dict)
    intermediates: Vec<(String, Q)>,
    unit_issues: Vec<UnitIssue>,
    const_mismatches: Vec<ConstMismatch>,
    divergences: Vec<Divergence>,
    contract_error: Option<String>,
    domain_error: Option<String>,
}

impl LineEval {
    fn new(line_key: String) -> LineEval {
        LineEval {
            line_key,
            ..Default::default()
        }
    }

    fn set_intermediate(&mut self, id: String, quantity: Q) {
        if let Some(slot) = self.intermediates.iter_mut().find(|(k, _)| *k == id) {
            slot.1 = quantity;
        } else {
            self.intermediates.push((id, quantity));
        }
    }
}

/// Ordered param-id -> param-object map (Python dict with str keys).
type ParamMap = Vec<(String, JsonValue)>;

fn map_get<'a>(map: &'a ParamMap, key: &str) -> Option<&'a JsonValue> {
    map.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn map_set(map: &mut ParamMap, key: &str, value: JsonValue) {
    if let Some(slot) = map.iter_mut().find(|(k, _)| k == key) {
        slot.1 = value;
    } else {
        map.push((key.to_string(), value));
    }
}

struct EvalContext<'a> {
    #[allow(dead_code)]
    case: &'a JsonValue,
    data: &'a JsonValue,
    line: &'a JsonValue,
    all_lines: &'a HashMap<String, &'a JsonValue>,
    eps: f64,
    params: ParamMap,
    intermediates: HashMap<String, &'a JsonValue>,
    cache: HashMap<String, Q>,
    stack: Vec<String>,
    unit_issues: Vec<UnitIssue>,
    const_mismatches: Vec<ConstMismatch>,
    line_stack: Vec<String>,
}

impl<'a> EvalContext<'a> {
    fn new(
        case: &'a JsonValue,
        data: &'a JsonValue,
        line: &'a JsonValue,
        all_lines: &'a HashMap<String, &'a JsonValue>,
        eps: f64,
        params: ParamMap,
    ) -> EvalContext<'a> {
        EvalContext {
            case,
            data,
            line,
            all_lines,
            eps,
            params,
            intermediates: HashMap::new(),
            cache: HashMap::new(),
            stack: Vec::new(),
            unit_issues: Vec::new(),
            const_mismatches: Vec::new(),
            line_stack: Vec::new(),
        }
    }

    fn add_unit_issue(
        &mut self,
        path: &str,
        expected: &str,
        found: &str,
        message: impl Into<String>,
    ) {
        self.unit_issues.push(UnitIssue {
            node_path: str_or(path, "unknown"),
            expected_dimension: str_or(expected, "?"),
            found_dimension: str_or(found, "?"),
            message: message.into(),
        });
    }

    fn require_unit(&mut self, node: &JsonValue, path: &str) -> Result<Q, EvErr> {
        let unit = get(node, "unit");
        let dimension = get(node, "dimension");
        let value = num_value(get(node, "value"), &format!("{}.value", path))?;
        if !is_dimension(dimension) {
            self.add_unit_issue(
                path,
                "enum",
                &py_str(dimension),
                format!("未知量纲：{}", jrepr(dimension)),
            );
        } else if !unit_matches(unit, dimension) {
            self.add_unit_issue(
                path,
                &py_str(dimension),
                &py_str(unit),
                format!("单位 {} 不属于量纲 {}", jrepr(unit), jrepr(dimension)),
            );
        }
        Ok(Q::new(value, py_str(unit), py_str(dimension)))
    }

    fn intermediate_value(&mut self, intermediate_id: &str, path: &str) -> Result<Q, EvErr> {
        if let Some(quantity) = self.cache.get(intermediate_id) {
            return Ok(quantity.clone());
        }
        let declaration = match self.intermediates.get(intermediate_id) {
            Some(d) => *d,
            None => {
                return Err(contract(
                    path,
                    format!("引用未声明的中间量：{}", intermediate_id),
                ))
            }
        };
        if self.stack.iter().any(|s| s == intermediate_id) {
            return Err(contract(
                path,
                format!("中间量循环引用：{}", intermediate_id),
            ));
        }
        self.stack.push(intermediate_id.to_string());
        let result = self.eval_node(
            get(declaration, "expr"),
            &format!("intermediates[{}].expr", intermediate_id),
        );
        self.stack.pop();
        let quantity = result?;
        self.cache
            .insert(intermediate_id.to_string(), quantity.clone());
        Ok(quantity)
    }

    fn line_value(&mut self, line_key: &str, path: &str) -> Result<Q, EvErr> {
        if get(self.line, "line_key").as_str() == Some(line_key) {
            return Err(contract(path, format!("行不能引用自身：{}", line_key)));
        }
        if self.line_stack.iter().any(|s| s == line_key) {
            return Err(contract(path, format!("行引用循环：{}", line_key)));
        }
        let target = match self.all_lines.get(line_key) {
            Some(t) => *t,
            None => return Err(contract(path, format!("引用不存在的行：{}", line_key))),
        };
        let mut child = EvalContext::new(
            self.case,
            self.data,
            target,
            self.all_lines,
            self.eps,
            self.params.clone(),
        );
        child.line_stack = self.line_stack.clone();
        if let Some(lk) = get(self.line, "line_key").as_str() {
            child.line_stack.push(lk.to_string());
        }
        if let Some(items) = get(target, "intermediates").as_array() {
            for item in items {
                if is_mapping(item) {
                    if let Some(id) = get(item, "id").as_str() {
                        child.intermediates.insert(id.to_string(), item);
                    }
                }
            }
        }
        let result = run_line_eval(&mut child);
        self.unit_issues.extend(child.unit_issues);
        self.const_mismatches.extend(child.const_mismatches);
        if let Some(error) = result.contract_error {
            return Err(contract(path, error));
        }
        if let Some(error) = result.domain_error {
            return Err(domain(error));
        }
        match result.root {
            Some(root) => Ok(root),
            None => Err(contract(path, format!("上游行无可重算结果：{}", line_key))),
        }
    }

    fn eval_node(&mut self, node: &JsonValue, path: &str) -> Result<Q, EvErr> {
        if !is_mapping(node) {
            return Err(contract(path, "IR 节点必须是对象"));
        }
        let kind = get(node, "kind");
        match kind.as_str() {
            Some("num") => self.require_unit(node, path),
            Some("param") => {
                let param_id = get(node, "param_id");
                let param = match param_id.as_str().and_then(|id| map_get(&self.params, id)) {
                    Some(p) => p.clone(),
                    None => {
                        return Err(contract(path, format!("引用未知参数：{}", jrepr(param_id))))
                    }
                };
                let param = &param;
                if get(param, "type").as_str() != Some("quantity") {
                    return Err(contract(
                        path,
                        format!("IR 只能引用 quantity 参数：{}", jrepr(param_id)),
                    ));
                }
                let id_text = param_id.as_str().unwrap_or("");
                let value = num_value(get(param, "value"), &format!("params[{}].value", id_text))?;
                let unit = get(param, "unit");
                let dimension = get(param, "dimension");
                if !is_dimension(dimension) {
                    self.add_unit_issue(
                        path,
                        "enum",
                        &py_str(dimension),
                        format!("参数量纲未知：{}", jrepr(dimension)),
                    );
                } else if !unit_matches(unit, dimension) {
                    self.add_unit_issue(
                        path,
                        &py_str(dimension),
                        &py_str(unit),
                        format!("参数单位 {} 不属于量纲 {}", jrepr(unit), jrepr(dimension)),
                    );
                }
                Ok(Q::new(value, py_str(unit), py_str(dimension)))
            }
            Some("intermediate") => {
                let intermediate_id = get(node, "id");
                match intermediate_id.as_str() {
                    Some(id) => self.intermediate_value(id, path),
                    None => Err(contract(path, "intermediate.id 非法")),
                }
            }
            Some("line") => {
                let line_key = get(node, "line_key");
                match line_key.as_str() {
                    Some(lk) if !py_strip(lk).is_empty() => self.line_value(lk, path),
                    _ => Err(contract(path, "line.line_key 非法")),
                }
            }
            Some("table") => self.eval_table(node, path),
            Some("const") => self.eval_const(node, path),
            Some("op") => self.eval_op(node, path),
            Some("convert") => self.eval_convert(node, path),
            Some("compare") => Err(contract(path, "compare 只能作为计算行根节点")),
            _ => Err(contract(path, format!("未知 IR kind：{}", jrepr(kind)))),
        }
    }

    fn eval_const(&mut self, node: &JsonValue, path: &str) -> Result<Q, EvErr> {
        let name = get(node, "name");
        let source_ref = get(node, "source_ref");
        let resolver = match (name.as_str(), source_ref.as_str()) {
            (Some(n), Some(s)) => const_resolver(n, s),
            _ => None,
        };
        let resolver = match resolver {
            Some(r) => r,
            None => {
                return Err(contract(
                    path,
                    format!(
                        "常量 {}（source_ref={}）无法由模块 data 独立解析",
                        jrepr(name),
                        jrepr(source_ref)
                    ),
                ))
            }
        };
        let (value, unit, dimension) = resolve_const(resolver, self.data)?;
        let declared_unit = get(node, "unit");
        let declared_dimension = get(node, "dimension");
        if declared_unit.as_str() != Some(unit) || declared_dimension.as_str() != Some(dimension) {
            self.add_unit_issue(
                path,
                &format!("{}/{}", unit, dimension),
                &format!("{}/{}", py_str(declared_unit), py_str(declared_dimension)),
                format!("const 单位/量纲与模块 data 不一致：{}", py_str(name)),
            );
        }
        let declared_value = num_value(get(node, "value"), &format!("{}.value", path))?;
        if !within(Some(declared_value), Some(value), 1e-12, 1e-12) {
            self.const_mismatches.push(ConstMismatch {
                name: name.clone(),
                declared: declared_value,
                resolved: value,
            });
        }
        Ok(Q::new(value, unit, dimension))
    }

    fn eval_convert(&mut self, node: &JsonValue, path: &str) -> Result<Q, EvErr> {
        let inner = self.eval_node(get(node, "value"), &format!("{}.value", path))?;
        let from_unit = get(node, "from_unit");
        let to_unit = get(node, "to_unit");
        let factor = num_value(get(node, "factor"), &format!("{}.factor", path))?;
        if factor <= 0.0 {
            return Err(contract(path, "convert.factor 必须为正"));
        }
        if from_unit.as_str() != Some(inner.unit.as_str()) {
            self.add_unit_issue(
                path,
                &format!("unit:{}", inner.unit),
                &format!("unit:{}", py_str(from_unit)),
                "convert.from_unit 与操作数单位不一致",
            );
        }
        let from_dims: Vec<&'static str> = match from_unit.as_str() {
            Some(u) => unit_dimensions(u),
            None => Vec::new(),
        };
        let to_dims: Vec<&'static str> = match to_unit.as_str() {
            Some(u) => unit_dimensions(u),
            None => Vec::new(),
        };
        let mut common: Vec<String> = Vec::new();
        for d in from_dims.iter() {
            if to_dims.contains(d) && !common.iter().any(|x| x == d) {
                common.push(d.to_string());
            }
        }
        if common.is_empty() {
            self.add_unit_issue(
                path,
                &inner.dimension,
                &py_str(to_unit),
                format!("convert 跨维度：{} → {}", jrepr(from_unit), jrepr(to_unit)),
            );
        } else if !common.contains(&inner.dimension) {
            let mut sorted_common = common.clone();
            sorted_common.sort();
            self.add_unit_issue(
                path,
                &inner.dimension,
                &sorted_common[0],
                "convert 操作数量纲不在换算单位内",
            );
            if let Some(tu) = to_unit.as_str() {
                if unit_factor(tu, &inner.dimension).is_some() {
                    common = vec![inner.dimension.clone()];
                }
            }
        }
        let dimension: String = if common.contains(&inner.dimension) {
            inner.dimension.clone()
        } else {
            let mut sorted_common = common.clone();
            sorted_common.sort();
            match sorted_common.first() {
                Some(first) => first.clone(),
                None => inner.dimension.clone(),
            }
        };
        let expected: Option<f64> = match (from_unit.as_str(), to_unit.as_str()) {
            (Some(fu), Some(tu)) => {
                match (unit_factor(fu, &dimension), unit_factor(tu, &dimension)) {
                    (Some(a), Some(b)) => Some(a / b),
                    _ => None,
                }
            }
            _ => None,
        };
        if expected.is_none() {
            self.add_unit_issue(
                path,
                &dimension,
                "unknown",
                format!(
                    "无法确定换算系数：{} → {}",
                    jrepr(from_unit),
                    jrepr(to_unit)
                ),
            );
        }
        if let Some(expected) = expected {
            if !within(Some(factor), Some(expected), 1e-12, 1e-12) {
                self.add_unit_issue(
                    path,
                    &format!("factor:{}", frepr(expected)),
                    &format!("factor:{}", frepr(factor)),
                    "convert.factor 与单位表不一致",
                );
            }
        }
        Ok(Q::new(inner.value * factor, py_str(to_unit), dimension))
    }

    fn eval_op(&mut self, node: &JsonValue, path: &str) -> Result<Q, EvErr> {
        let op = get(node, "op");
        let op_text = match op.as_str() {
            Some(s) if OPS.contains(&s) => s,
            _ => return Err(contract(path, format!("非白名单运算符：{}", jrepr(op)))),
        };
        let args = get(node, "args");
        let args_list = match args.as_array() {
            Some(items) if !items.is_empty() => items,
            _ => return Err(contract(path, "op.args 必须是非空数组")),
        };
        check_arity(op_text, args_list.len(), path)?;
        let mut quantities: Vec<Q> = Vec::with_capacity(args_list.len());
        for (index, arg) in args_list.iter().enumerate() {
            quantities.push(self.eval_node(arg, &format!("{}.args[{}]", path, index))?);
        }
        match op_text {
            "+" | "-" => Ok(self.op_add_sub(op_text, &quantities, path)),
            "*" => Ok(self.op_mul(&quantities, path)),
            "/" => self.op_div(&quantities[0], &quantities[1], path),
            "pow" => self.op_pow(&quantities[0], &quantities[1], path),
            "max" | "min" => Ok(self.op_max_min(op_text, &quantities, path)),
            _ => self.op_unary(op_text, &quantities[0], path),
        }
    }

    fn op_add_sub(&mut self, op: &str, quantities: &[Q], path: &str) -> Q {
        let first = &quantities[0];
        if op == "-" && quantities.len() == 1 {
            return Q::new(-first.value, first.unit.clone(), first.dimension.clone());
        }
        let mut value = first.value;
        for (index, quantity) in quantities.iter().enumerate().skip(1) {
            if quantity.dimension != first.dimension || quantity.unit != first.unit {
                self.add_unit_issue(
                    &format!("{}.args[{}]", path, index),
                    &first.dimension,
                    &quantity.dimension,
                    format!(
                        "+/- 两侧量纲/单位不一致：{}/{} vs {}/{}",
                        first.unit, first.dimension, quantity.unit, quantity.dimension
                    ),
                );
            }
            value = if op == "+" {
                value + quantity.value
            } else {
                value - quantity.value
            };
        }
        Q::new(value, first.unit.clone(), first.dimension.clone())
    }

    fn op_mul(&mut self, quantities: &[Q], path: &str) -> Q {
        let mut acc = quantities[0].clone();
        for (index, quantity) in quantities.iter().enumerate().skip(1) {
            let attempt: Result<(String, String), EvErr> = (|| {
                let dimension = mul_dimension(&acc.dimension, &quantity.dimension)?;
                let unit = mul_unit(
                    &acc.unit,
                    &acc.dimension,
                    &quantity.unit,
                    &quantity.dimension,
                    &dimension,
                );
                Ok((dimension, unit))
            })();
            let (dimension, unit) = match attempt {
                Ok(pair) => pair,
                Err(EvErr::Domain(message)) => {
                    self.add_unit_issue(
                        &format!("{}.args[{}]", path, index),
                        &acc.dimension,
                        &quantity.dimension,
                        message,
                    );
                    (acc.dimension.clone(), acc.unit.clone())
                }
                Err(_) => (acc.dimension.clone(), acc.unit.clone()),
            };
            acc = Q::new(acc.value * quantity.value, unit, dimension);
        }
        acc
    }

    fn op_div(&mut self, lhs: &Q, rhs: &Q, path: &str) -> Result<Q, EvErr> {
        if rhs.value == 0.0 {
            return Err(domain("除数为 0"));
        }
        let attempt: Result<(String, String), EvErr> = (|| {
            let dimension = div_dimension(&lhs.dimension, &rhs.dimension)?;
            let unit = div_unit(
                &lhs.unit,
                &lhs.dimension,
                &rhs.unit,
                &rhs.dimension,
                &dimension,
            );
            Ok((dimension, unit))
        })();
        let (dimension, unit) = match attempt {
            Ok(pair) => pair,
            Err(EvErr::Domain(message)) => {
                self.add_unit_issue(path, &lhs.dimension, &rhs.dimension, message);
                (lhs.dimension.clone(), lhs.unit.clone())
            }
            Err(_) => (lhs.dimension.clone(), lhs.unit.clone()),
        };
        Ok(Q::new(lhs.value / rhs.value, unit, dimension))
    }

    fn op_pow(&mut self, base: &Q, exponent: &Q, path: &str) -> Result<Q, EvErr> {
        if exponent.dimension != "ratio" && exponent.dimension != "count" {
            return Err(contract(path, "pow 指数必须无量纲"));
        }
        let power = exponent.value;
        if (power - 0.5).abs() <= 1e-9 {
            if base.value < 0.0 {
                return Err(domain("pow(x,0.5) 的底数不得为负"));
            }
            let bv = dim_vector(&base.dimension)?;
            let vector = (bv.0 as f64 * 0.5, bv.1 as f64 * 0.5);
            let (dimension, unit) = if vector != (0.0, 0.0) {
                if (vector.0 - organ_core::num::py_round(vector.0, 0)).abs() > 1e-9
                    || (vector.1 - organ_core::num::py_round(vector.1, 0)).abs() > 1e-9
                {
                    return Err(domain(format!(
                        "pow(x,0.5) 结果量纲不在支持表内：{}",
                        base.dimension
                    )));
                }
                match vector_dimension(vector) {
                    Some(name) => (name.to_string(), canonical_unit(name)),
                    None => {
                        return Err(domain(format!(
                            "pow(x,0.5) 结果量纲不在支持表内：{}",
                            base.dimension
                        )))
                    }
                }
            } else {
                ("ratio".to_string(), "-".to_string())
            };
            return Ok(Q::new(base.value.sqrt(), unit, dimension));
        }
        if (power - organ_core::num::py_round(power, 0)).abs() > 1e-9 {
            return Err(contract(
                path,
                format!("pow 指数必须为整数或 0.5：{}", frepr(power)),
            ));
        }
        let power_i = organ_core::num::py_round(power, 0) as i64;
        let bv = dim_vector(&base.dimension)?;
        let vector = (bv.0 as f64 * power_i as f64, bv.1 as f64 * power_i as f64);
        let (dimension, unit) = if vector == (0.0, 0.0) {
            ("ratio".to_string(), "-".to_string())
        } else {
            match vector_dimension(vector) {
                Some(name) => {
                    let unit = if power_i == 2 && matches!(base.unit.as_str(), "mm" | "cm" | "m") {
                        format!("{}2", base.unit)
                    } else {
                        canonical_unit(name)
                    };
                    (name.to_string(), unit)
                }
                None => {
                    return Err(domain(format!(
                        "pow 结果量纲不在支持表内：{}^{}",
                        base.dimension, power_i
                    )))
                }
            }
        };
        if base.value == 0.0 && power_i < 0 {
            return Err(pyerr("zero to a negative power"));
        }
        let value = base.value.powf(power_i as f64);
        if !value.is_finite() {
            return Err(domain("pow 结果非有限"));
        }
        Ok(Q::new(value, unit, dimension))
    }

    fn op_max_min(&mut self, op: &str, quantities: &[Q], path: &str) -> Q {
        let first = &quantities[0];
        for (index, quantity) in quantities.iter().enumerate().skip(1) {
            if quantity.dimension != first.dimension || quantity.unit != first.unit {
                self.add_unit_issue(
                    &format!("{}.args[{}]", path, index),
                    &first.dimension,
                    &quantity.dimension,
                    "max/min 两侧量纲/单位不一致",
                );
            }
        }
        let mut value = quantities[0].value;
        for quantity in quantities.iter().skip(1) {
            if op == "max" {
                value = py_max(value, quantity.value);
            } else {
                value = py_min(value, quantity.value);
            }
        }
        Q::new(value, first.unit.clone(), first.dimension.clone())
    }

    fn op_unary(&mut self, op: &str, quantity: &Q, _path: &str) -> Result<Q, EvErr> {
        let value = if op == "abs" {
            quantity.value.abs()
        } else if op == "ceil" {
            quantity.value.ceil()
        } else if quantity.value >= 0.0 {
            (quantity.value + 0.5).floor()
        } else {
            (quantity.value - 0.5).ceil()
        };
        if !value.is_finite() {
            return Err(domain("一元运算结果非有限"));
        }
        Ok(Q::new(
            value,
            quantity.unit.clone(),
            quantity.dimension.clone(),
        ))
    }

    fn eval_table(&mut self, node: &JsonValue, path: &str) -> Result<Q, EvErr> {
        let table_id = get(node, "table_id");
        let table_id_text = match table_id.as_str() {
            Some(s) if !s.is_empty() => s,
            _ => return Err(contract(path, "table.table_id 非法")),
        };
        let name = match table_id_text.rsplit_once('-') {
            Some((_, last)) => last,
            None => table_id_text,
        };
        let (unit, dimension) = match table_output(name) {
            Some(pair) => pair,
            None => return Err(contract(path, format!("未登记的表：{}", table_id_text))),
        };
        let row = get(node, "row");
        if !is_mapping(row) || row.as_object().map(|p| p.is_empty()).unwrap_or(true) {
            return Err(contract(path, "table.row 必须是非空对象"));
        }
        let column = get(node, "column");
        let mode = get(node, "lookup_mode");
        let mode_text = match mode.as_str() {
            Some(s) if LOOKUP_MODES.contains(&s) => s,
            _ => return Err(contract(path, format!("lookup_mode 非法：{}", jrepr(mode)))),
        };
        let coordinates = self.resolve_row(row, path)?;
        let value = table_lookup(self.data, name, &coordinates, column, mode_text, path)?;
        Ok(Q::new(value, unit, dimension))
    }

    fn resolve_row(&mut self, row: &JsonValue, path: &str) -> Result<ParamMap, EvErr> {
        let mut coordinates: ParamMap = Vec::new();
        for (key, value) in row.as_object().map(|p| p.to_vec()).unwrap_or_default() {
            match value.as_str() {
                Some(mode) if LOOKUP_MODES.contains(&mode) => {
                    if !self.intermediates.contains_key(&key) {
                        return Err(contract(
                            path,
                            format!(
                                "table.row[{}] 的 {} 模式引用不存在的中间量",
                                key,
                                py_repr_str(mode)
                            ),
                        ));
                    }
                    let quantity = self.intermediate_value(&key, path)?;
                    let ticked = apply_tick_mode(quantity.value, mode, path)?;
                    coordinates.push((key, JsonValue::Float(ticked)));
                }
                _ => coordinates.push((key, value)),
            }
        }
        Ok(coordinates)
    }
}

fn num_value(value: &JsonValue, where_: &str) -> Result<f64, EvErr> {
    if is_number(value) {
        Ok(value.as_f64().unwrap_or(f64::NAN))
    } else {
        Err(contract(
            where_,
            format!("必须是有限数值：{}", jrepr(value)),
        ))
    }
}

fn check_arity(op: &str, count: usize, path: &str) -> Result<(), EvErr> {
    if matches!(op, "+" | "*" | "max" | "min") && !(2..=4).contains(&count) {
        return Err(contract(
            path,
            format!("{} 需要 2–4 个参数，得到 {}", op, count),
        ));
    }
    if op == "-" && !(1..=2).contains(&count) {
        return Err(contract(path, format!("- 需要 1–2 个参数，得到 {}", count)));
    }
    if matches!(op, "/" | "pow") && count != 2 {
        return Err(contract(
            path,
            format!("{} 需要 2 个参数，得到 {}", op, count),
        ));
    }
    if matches!(op, "abs" | "ceil" | "round") && count != 1 {
        return Err(contract(
            path,
            format!("{} 需要 1 个参数，得到 {}", op, count),
        ));
    }
    Ok(())
}

fn apply_tick_mode(value: f64, mode: &str, path: &str) -> Result<f64, EvErr> {
    if mode == "ceil" {
        return Ok(value.ceil());
    }
    if mode == "floor" {
        return Ok(value.floor());
    }
    if mode == "exact" {
        return Ok(value);
    }
    Err(contract(path, "table.row 模式标记不能为 linear"))
}

// ---------------------------------------------------------------------------
// Const resolvers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum ConstResolver {
    K,
    SectionA,
    SectionI,
    PartialPermanent,
    PartialVariable,
    Steel,
    EpsCu,
    CapacityIncreaseMax,
}

fn const_resolver(name: &str, source_ref: &str) -> Option<ConstResolver> {
    match (name, source_ref) {
        ("k", "JGJ130-5.2.8") => Some(ConstResolver::K),
        ("A", "JGJ130-B.0.1") => Some(ConstResolver::SectionA),
        ("i", "JGJ130-B.0.1") => Some(ConstResolver::SectionI),
        ("γG", "JGJ130-5.1.2") => Some(ConstResolver::PartialPermanent),
        ("γQ", "JGJ130-5.1.2") => Some(ConstResolver::PartialVariable),
        ("f", "JGJ130-5.1.6") => Some(ConstResolver::Steel),
        ("eps_cu", "GB50367-10.2.3-eps_cu") => Some(ConstResolver::EpsCu),
        ("capacity_increase_max", "GB50367-10.2.10-limit") => {
            Some(ConstResolver::CapacityIncreaseMax)
        }
        _ => None,
    }
}

/// Python `obj[key]`.
fn dict_index<'a>(obj: &'a JsonValue, key: &str) -> Result<&'a JsonValue, EvErr> {
    if !is_mapping(obj) {
        return Err(pyerr(format!(
            "'{}' object is not subscriptable",
            obj.type_name()
        )));
    }
    match obj.get(key) {
        Some(v) => Ok(v),
        None => Err(pyerr(py_repr_str(key))),
    }
}

/// `(data.get("constants") or {})`.
fn constants_obj(data: &JsonValue) -> &JsonValue {
    let constants = get(data, "constants");
    if constants.truthy() {
        constants
    } else {
        &EMPTY_OBJECT
    }
}

/// `_threshold_value(data, threshold_id)`.
fn threshold_value(data: &JsonValue, threshold_id: &str) -> Result<JsonValue, EvErr> {
    let thresholds = get(data, "thresholds");
    let entry = if is_mapping(thresholds) {
        get(thresholds, threshold_id)
    } else {
        &NULL_VALUE
    };
    if !is_mapping(entry) || !has_key(entry, "value") {
        return Err(contract(
            "thresholds",
            format!("缺少阈值：{}", threshold_id),
        ));
    }
    Ok(get(entry, "value").clone())
}

fn resolve_const(
    resolver: ConstResolver,
    data: &JsonValue,
) -> Result<(f64, &'static str, &'static str), EvErr> {
    match resolver {
        ConstResolver::K => {
            let constants = constants_obj(data);
            let value = py_float_conv(dict_index(constants, "k_length_add")?)?;
            Ok((value, "-", "ratio"))
        }
        ConstResolver::SectionA => {
            let value = threshold_value(data, "T-JGJ130-section-props")?;
            Ok((py_float_conv(dict_index(&value, "A_mm2")?)?, "mm2", "area"))
        }
        ConstResolver::SectionI => {
            let value = threshold_value(data, "T-JGJ130-section-props")?;
            Ok((py_float_conv(dict_index(&value, "i_mm")?)?, "mm", "length"))
        }
        ConstResolver::PartialPermanent => {
            let value = threshold_value(data, "T-JGJ130-partial-factors")?;
            Ok((
                py_float_conv(dict_index(&value, "永久荷载")?)?,
                "-",
                "ratio",
            ))
        }
        ConstResolver::PartialVariable => {
            let value = threshold_value(data, "T-JGJ130-partial-factors")?;
            Ok((
                py_float_conv(dict_index(&value, "可变荷载")?)?,
                "-",
                "ratio",
            ))
        }
        ConstResolver::Steel => {
            let value = threshold_value(data, "T-JGJ130-steel-design")?;
            Ok((py_float_conv(&value)?, "N/mm2", "stress"))
        }
        ConstResolver::EpsCu => {
            let constants = constants_obj(data);
            let value = py_float_conv(dict_index(constants, "eps_cu")?)?;
            Ok((value, "-", "ratio"))
        }
        ConstResolver::CapacityIncreaseMax => {
            let constants = constants_obj(data);
            let value = py_float_conv(dict_index(constants, "capacity_increase_max")?)?;
            Ok((value, "-", "ratio"))
        }
    }
}

// ---------------------------------------------------------------------------
// Table lookup
// ---------------------------------------------------------------------------

fn table_output(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "phi" => Some(("-", "ratio")),
        "mu" => Some(("-", "ratio")),
        "gk" => Some(("kN/m", "line_load")),
        "wind_phi_a05" => Some(("-", "ratio")),
        _ => None,
    }
}

/// `_ticks(keys)` = `sorted(float(key) for key in keys)`.
fn ticks_from_values(value: &JsonValue) -> Result<Vec<f64>, EvErr> {
    let mut out: Vec<f64> = Vec::new();
    for item in py_iter(value) {
        out.push(py_float_conv(&item)?);
    }
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
}

fn float_list_text(items: &[f64]) -> String {
    let parts: Vec<String> = items.iter().map(|v| frepr(*v)).collect();
    format!("[{}]", parts.join(", "))
}

fn pick_tick(ticks: &[f64], value: f64, mode: &str, path: &str) -> Result<f64, EvErr> {
    if mode == "exact" {
        for tick in ticks {
            if (tick - value).abs() <= 1e-9 {
                return Ok(*tick);
            }
        }
        return Err(domain(format!(
            "{}：值 {} 不在离散档 {} 内",
            path,
            frepr(value),
            float_list_text(ticks)
        )));
    }
    if mode == "ceil" {
        for tick in ticks {
            if *tick >= value - 1e-12 {
                return Ok(*tick);
            }
        }
        return Err(domain(format!(
            "{}：值 {} 超出查表域上界",
            path,
            frepr(value)
        )));
    }
    if mode == "floor" {
        for tick in ticks.iter().rev() {
            if *tick <= value + 1e-12 {
                return Ok(*tick);
            }
        }
        return Err(domain(format!(
            "{}：值 {} 超出查表域下界",
            path,
            frepr(value)
        )));
    }
    Err(domain(format!("{}：linear 模式不适用于离散档选择", path)))
}

fn interp_1d(
    ticks: &[f64],
    values: &[f64],
    value: f64,
    mode: &str,
    path: &str,
) -> Result<f64, EvErr> {
    if mode != "linear" {
        let tick = pick_tick(ticks, value, mode, path)?;
        let index = ticks.iter().position(|t| *t == tick).unwrap_or(0);
        return Ok(values.get(index).copied().unwrap_or(f64::NAN));
    }
    if ticks.is_empty() {
        return Err(domain(format!("{}：值 {} 超出查表域", path, frepr(value))));
    }
    let last = ticks.len() - 1;
    if value < ticks[0] - 1e-9 || value > ticks[last] + 1e-9 {
        return Err(domain(format!(
            "{}：值 {} 超出查表域 [{}, {}]",
            path,
            frepr(value),
            frepr(ticks[0]),
            frepr(ticks[last])
        )));
    }
    for index in 0..last {
        let lower = ticks[index];
        let upper = ticks[index + 1];
        if lower - 1e-12 <= value && value <= upper + 1e-12 {
            if upper == lower {
                return Ok(values[index]);
            }
            let ratio = (value - lower) / (upper - lower);
            return Ok(values[index] + ratio * (values[index + 1] - values[index]));
        }
    }
    Ok(values[last])
}

fn table_lookup(
    data: &JsonValue,
    name: &str,
    row: &ParamMap,
    column: &JsonValue,
    mode: &str,
    path: &str,
) -> Result<f64, EvErr> {
    let tables = get(data, "tables");
    let table = if tables.truthy() && is_mapping(tables) {
        get(tables, name)
    } else {
        &NULL_VALUE
    };
    if !is_mapping(table) {
        return Err(contract(path, format!("模块 data 缺表：{}", name)));
    }
    match name {
        "phi" => lookup_phi(table, row, column, mode, path),
        "mu" => lookup_mu(table, row, column, mode, path),
        "gk" => lookup_gk(table, row, column, mode, path),
        "wind_phi_a05" => lookup_grid_exact(table, row, mode, path),
        _ => Err(contract(path, format!("未实现的表：{}", name))),
    }
}

fn lookup_phi(
    table: &JsonValue,
    row: &ParamMap,
    column: &JsonValue,
    mode: &str,
    path: &str,
) -> Result<f64, EvErr> {
    if column.as_str() != Some("Q235") {
        return Err(contract(
            path,
            format!("phi 表未登记的列：{}", jrepr(column)),
        ));
    }
    if !row.iter().any(|(k, _)| k == "lambda") {
        return Err(contract(path, "phi 表 row 缺 lambda"));
    }
    let lam = num_value(
        map_get(row, "lambda").unwrap(),
        &format!("{}.row.lambda", path),
    )?;
    if lam <= 0.0 {
        return Err(domain(format!("长细比 λ 必须为正：{}", frepr(lam))));
    }
    let max_lambda = py_float_conv(get(table, "max_lambda"))?;
    if lam > max_lambda {
        let numerator = py_float_conv(dict_index(table, "over_250_numerator")?)?;
        return Ok(numerator / (lam * lam));
    }
    let mut flat: BTreeMap<i64, f64> = BTreeMap::new();
    for (base_text, values) in get(table, "rows")
        .as_object()
        .map(|p| p.to_vec())
        .unwrap_or_default()
    {
        let base = py_int_conv(&JsonValue::Str(base_text))?;
        if let Some(items) = values.as_array() {
            for (offset, value) in items.iter().enumerate() {
                flat.insert(base + offset as i64, py_float_conv(value)?);
            }
        }
    }
    let ticks: Vec<f64> = flat.keys().map(|k| *k as f64).collect();
    let values: Vec<f64> = flat.values().cloned().collect();
    interp_1d(&ticks, &values, lam, mode, path)
}

fn lookup_mu(
    table: &JsonValue,
    row: &ParamMap,
    column: &JsonValue,
    mode: &str,
    path: &str,
) -> Result<f64, EvErr> {
    let rows = map_get(row, "rows").unwrap_or(&NULL_VALUE);
    let rows_text = match rows.as_str() {
        Some(s) if is_mapping(table) && table.get(s).is_some() => s,
        _ => return Err(contract(path, format!("mu 表排数非法：{}", jrepr(rows)))),
    };
    let coordinate = if row.iter().any(|(k, _)| k == "lb_mm") {
        num_value(
            map_get(row, "lb_mm").unwrap(),
            &format!("{}.row.lb_mm", path),
        )? / 1000.0
    } else if row.iter().any(|(k, _)| k == "lb_m") {
        num_value(map_get(row, "lb_m").unwrap(), &format!("{}.row.lb_m", path))?
    } else {
        return Err(contract(path, "mu 表 row 缺 lb_mm"));
    };
    let entry = get(table, rows_text);
    if !is_mapping(entry) || entry.as_object().map(|p| p.is_empty()).unwrap_or(true) {
        return Err(contract(
            path,
            format!("mu 表 {} 无双排/单排数据", rows_text),
        ));
    }
    let keys = ticks_from_values(entry)?;
    let key = if rows_text == "single" && keys.len() == 1 {
        keys[0]
    } else {
        pick_tick(&keys, coordinate, mode, path)?
    };
    let key_text = frepr(key);
    let entry_row = dict_index(entry, &key_text)?;
    let column_text = py_str(column);
    if !is_mapping(entry_row) {
        return Err(pyerr(format!(
            "argument of type '{}' is not iterable",
            entry_row.type_name()
        )));
    }
    if entry_row.get(&column_text).is_none() {
        return Err(contract(
            path,
            format!("mu 表未登记的列：{}", jrepr(column)),
        ));
    }
    py_float_conv(entry_row.get(&column_text).unwrap())
}

fn axis_coordinates(row: &ParamMap, axis: &str, path: &str) -> Result<f64, EvErr> {
    for suffix in ["_mm", "_m"] {
        let key = format!("{}{}", axis, suffix);
        if row.iter().any(|(k, _)| *k == key) {
            let value = num_value(
                map_get(row, &key).unwrap(),
                &format!("{}.row.{}", path, key),
            )?;
            return Ok(if suffix == "_mm" {
                value / 1000.0
            } else {
                value
            });
        }
    }
    Err(contract(path, format!("表 row 缺 {}_mm", axis)))
}

fn lookup_gk(
    table: &JsonValue,
    row: &ParamMap,
    _column: &JsonValue,
    mode: &str,
    path: &str,
) -> Result<f64, EvErr> {
    let rows = map_get(row, "rows").unwrap_or(&NULL_VALUE);
    let rows_text = match rows.as_str() {
        Some(s) if s == "single" || s == "double" => s,
        _ => return Err(contract(path, format!("gk 表排数非法：{}", jrepr(rows)))),
    };
    let h = axis_coordinates(row, "h", path)?;
    let la = axis_coordinates(row, "la", path)?;
    let h_rows = ticks_from_values(get(table, "h_rows"))?;
    let la_cols = ticks_from_values(get(table, "la_cols"))?;
    let matrix = get(table, rows_text);
    if !is_mapping(matrix) {
        return Err(contract(path, format!("gk 表缺 {} 矩阵", rows_text)));
    }
    if mode == "linear" {
        let mut columns: Vec<f64> = Vec::new();
        for la_key in la_cols.iter() {
            let mut values: Vec<f64> = Vec::new();
            for hh in h_rows.iter() {
                let row_map = dict_index(matrix, &frepr(*hh))?;
                values.push(py_float_conv(dict_index(row_map, &frepr(*la_key))?)?);
            }
            columns.push(interp_1d(&h_rows, &values, h, "linear", path)?);
        }
        return interp_1d(&la_cols, &columns, la, "linear", path);
    }
    let h_key = pick_tick(&h_rows, h, mode, path)?;
    let la_key = pick_tick(&la_cols, la, mode, path)?;
    let row_map = dict_index(matrix, &frepr(h_key))?;
    py_float_conv(dict_index(row_map, &frepr(la_key))?)
}

fn lookup_grid_exact(
    table: &JsonValue,
    row: &ParamMap,
    mode: &str,
    path: &str,
) -> Result<f64, EvErr> {
    let h = axis_coordinates(row, "h", path)?;
    let la = axis_coordinates(row, "la", path)?;
    let h_rows = ticks_from_values(get(table, "h_rows"))?;
    let la_cols = ticks_from_values(get(table, "la_cols"))?;
    let matrix = get(table, "matrix");
    let matrix_arr = match matrix.as_array() {
        Some(items) if !items.is_empty() => items,
        _ => return Err(contract(path, "wind_phi_a05 表缺 matrix")),
    };
    if mode == "linear" {
        let mut rows_values: Vec<f64> = Vec::new();
        for index in 0..h_rows.len() {
            let row_arr = match matrix_arr.get(index) {
                Some(v) => v,
                None => return Err(pyerr("list index out of range")),
            };
            let mut values: Vec<f64> = Vec::new();
            for value in py_iter(row_arr) {
                values.push(py_float_conv(&value)?);
            }
            rows_values.push(interp_1d(&la_cols, &values, la, "linear", path)?);
        }
        return interp_1d(&h_rows, &rows_values, h, "linear", path);
    }
    let h_key = pick_tick(&h_rows, h, mode, path)?;
    let la_key = pick_tick(&la_cols, la, mode, path)?;
    let hi = h_rows.iter().position(|t| *t == h_key).unwrap_or(0);
    let li = la_cols.iter().position(|t| *t == la_key).unwrap_or(0);
    let row_arr = match matrix_arr.get(hi).and_then(|v| v.as_array()) {
        Some(a) => a,
        None => return Err(pyerr("list index out of range")),
    };
    match row_arr.get(li) {
        Some(cell) => py_float_conv(cell),
        None => Err(pyerr("list index out of range")),
    }
}

// ---------------------------------------------------------------------------
// Line evaluation
// ---------------------------------------------------------------------------

fn run_line_eval(ctx: &mut EvalContext) -> LineEval {
    let line = ctx.line;
    let line_key = or_default(get(line, "line_key"), "");
    let mut result = LineEval::new(line_key);
    let formula = get(line, "formula");
    let root = if is_mapping(formula) {
        formula.get("ir")
    } else {
        None
    };
    let eval_result: Result<(), EvErr> = (|| {
        let root = match root {
            Some(r) if is_mapping(r) => r,
            _ => return Err(contract("formula.ir", "numeric/check 行必须有 IR")),
        };
        if get(root, "kind").as_str() == Some("compare") {
            let comparator = get(root, "comparator");
            let comparator_text = match comparator.as_str() {
                Some(c) if COMPARATORS.contains(&c) => c,
                _ => {
                    return Err(contract(
                        "formula.ir",
                        format!("comparator 非法：{}", jrepr(comparator)),
                    ))
                }
            };
            let lhs = ctx.eval_node(get(root, "lhs"), "formula.ir.lhs")?;
            let rhs = ctx.eval_node(get(root, "rhs"), "formula.ir.rhs")?;
            result.lhs = Some(lhs.clone());
            result.rhs = Some(rhs.clone());
            result.comparator = Some(comparator_text.to_string());
            result.root = Some(lhs.clone());
            if lhs.dimension != rhs.dimension || lhs.unit != rhs.unit {
                ctx.add_unit_issue(
                    "formula.ir",
                    &lhs.dimension,
                    &rhs.dimension,
                    "compare 两侧量纲/单位不一致",
                );
            }
            let holds = compare_values(comparator_text, lhs.value, rhs.value, ctx.eps);
            result.holds = Some(holds);
            result.expected_verdict = Some(if holds { "ok" } else { "rejected" }.to_string());
            let ratio = normalize_ratio(comparator_text, lhs.value, rhs.value, holds)?;
            result.ratio = Some(ratio);
        } else {
            if get(line, "kind").as_str() == Some("check") {
                return Err(contract("formula.ir", "check 行根节点必须是 compare"));
            }
            let quantity = ctx.eval_node(root, "formula.ir")?;
            result.root = Some(quantity);
            result.expected_verdict = None;
            result.ratio = None;
        }
        Ok(())
    })();
    match eval_result {
        Ok(()) => {}
        Err(EvErr::Contract { where_, message }) => {
            result.contract_error = Some(format!("{}: {}", where_, message))
        }
        Err(EvErr::Domain(message)) => result.domain_error = Some(message),
        Err(EvErr::Py(message)) => result.domain_error = Some(format!("求值失败：{}", message)),
    }

    // Recompute every declared intermediate (even the ones the root does not
    // reference) and compare the declared values.
    for intermediate in py_iter(get(line, "intermediates")) {
        if !is_mapping(&intermediate) {
            continue;
        }
        let intermediate_id = match get(&intermediate, "id").as_str() {
            Some(s) => s.to_string(),
            None => continue,
        };
        let path = format!("intermediates[{}]", intermediate_id);
        match ctx.intermediate_value(&intermediate_id, &path) {
            Ok(quantity) => {
                result.set_intermediate(intermediate_id.clone(), quantity.clone());
                if !within(
                    as_float(get(&intermediate, "value")),
                    Some(quantity.value),
                    TOLERANCE_ABS,
                    TOLERANCE_REL,
                ) {
                    result.divergences.push(Divergence {
                        field: format!("intermediates.{}.value", intermediate_id),
                        book: get(&intermediate, "value").clone(),
                        recomputed: JsonValue::Float(quantity.value),
                        message: None,
                    });
                }
                if get(&intermediate, "dimension").as_str() != Some(quantity.dimension.as_str()) {
                    ctx.add_unit_issue(
                        &format!("intermediates[{}]", intermediate_id),
                        &quantity.dimension,
                        &py_str(get(&intermediate, "dimension")),
                        format!("中间量量纲与重算不一致：{}", intermediate_id),
                    );
                } else if get(&intermediate, "unit").as_str() != Some(quantity.unit.as_str()) {
                    ctx.add_unit_issue(
                        &format!("intermediates[{}].unit", intermediate_id),
                        &format!("unit:{}", quantity.unit),
                        &format!("unit:{}", py_str(get(&intermediate, "unit"))),
                        format!("中间量单位与重算不一致：{}", intermediate_id),
                    );
                }
            }
            Err(EvErr::Contract { where_, message }) => {
                if result.contract_error.is_none() {
                    result.contract_error = Some(format!("{}: {}", where_, message));
                }
            }
            Err(EvErr::Domain(message)) => {
                if result.domain_error.is_none() {
                    result.domain_error = Some(message);
                }
            }
            Err(EvErr::Py(message)) => {
                if result.domain_error.is_none() {
                    result.domain_error = Some(format!("中间量求值失败：{}", message));
                }
            }
        }
    }
    result.unit_issues.extend(ctx.unit_issues.clone());
    result.const_mismatches.extend(ctx.const_mismatches.clone());
    result
}

fn compare_values(comparator: &str, lhs: f64, rhs: f64, eps: f64) -> bool {
    match comparator {
        "<" => lhs < rhs,
        "<=" => lhs <= rhs,
        ">" => lhs > rhs,
        ">=" => lhs >= rhs,
        _ => {
            let mut scale = 1.0f64;
            if lhs.abs() > scale {
                scale = lhs.abs();
            }
            if rhs.abs() > scale {
                scale = rhs.abs();
            }
            (lhs - rhs).abs() <= eps * scale
        }
    }
}

fn normalize_ratio(comparator: &str, lhs: f64, rhs: f64, holds: bool) -> Result<f64, EvErr> {
    if comparator == "<=" || comparator == "<" || comparator == "==" {
        if rhs == 0.0 {
            if holds {
                return Ok(0.0);
            }
            return Err(domain("限值为 0，无法计算越限比"));
        }
        return Ok(lhs / rhs);
    }
    if lhs == 0.0 {
        if holds {
            return Ok(0.0);
        }
        return Err(domain("计算值为 0，无法计算越限比"));
    }
    Ok(rhs / lhs)
}

// ---------------------------------------------------------------------------
// Book structure, hashes, four gates
// ---------------------------------------------------------------------------

fn reason(code: &str, where_: &str, message: &str) -> JsonValue {
    debug_assert!(
        REASON_CODES.contains(&code),
        "unknown reason code: {}",
        code
    );
    let where_text = str_or(where_, "unknown");
    let message_text = str_or(message, code);
    JsonValue::obj(vec![
        ("code", JsonValue::str(code)),
        ("where", JsonValue::str(where_text)),
        ("message", JsonValue::str(message_text)),
    ])
}

fn reason_v(code: &str, where_: &JsonValue, message: &str) -> JsonValue {
    reason(code, &py_str(where_), message)
}

fn safe_line_key_str(text: &str) -> String {
    if is_line_key_text(text) {
        text.to_string()
    } else {
        SAFE_LINE_KEY.to_string()
    }
}

fn safe_line_key(value: &JsonValue) -> String {
    safe_line_key_str(&or_empty(value))
}

fn safe_section(value: &JsonValue) -> String {
    let text = or_empty(value);
    if is_section_text(&text) {
        text
    } else {
        SAFE_SECTION.to_string()
    }
}

fn safe_hash_str(text: &str) -> String {
    if is_sha256_text(text) {
        text.to_string()
    } else {
        ZERO_HASH.to_string()
    }
}

fn safe_hash_value(value: &JsonValue) -> String {
    safe_hash_str(&or_empty(value))
}

#[derive(Debug, Clone, Default)]
struct Derived {
    lines_total: usize,
    numeric: usize,
    check: usize,
    narrative: usize,
    ok: usize,
    rejected: usize,
    blocked: usize,
}

impl Derived {
    fn pairs(&self) -> Vec<(&'static str, usize)> {
        vec![
            ("lines_total", self.lines_total),
            ("numeric", self.numeric),
            ("check", self.check),
            ("narrative", self.narrative),
            ("ok", self.ok),
            ("rejected", self.rejected),
            ("blocked", self.blocked),
        ]
    }
}

fn count_lines(lines: &[&JsonValue]) -> Derived {
    let mut counts = Derived {
        lines_total: lines.len(),
        ..Default::default()
    };
    for line in lines {
        match get(line, "kind").as_str() {
            Some("numeric") => counts.numeric += 1,
            Some("check") => counts.check += 1,
            Some("narrative") => counts.narrative += 1,
            _ => {}
        }
        match get(line, "verdict").as_str() {
            Some("ok") => counts.ok += 1,
            Some("rejected") => counts.rejected += 1,
            Some("blocked") => counts.blocked += 1,
            _ => {}
        }
    }
    counts
}

fn find_non_finite(node: &JsonValue, path: &str, output: &mut Vec<String>) {
    match node {
        JsonValue::Object(pairs) => {
            for (key, value) in pairs {
                find_non_finite(value, &format!("{}.{}", path, key), output);
            }
        }
        JsonValue::Array(items) => {
            for (index, value) in items.iter().enumerate() {
                find_non_finite(value, &format!("{}[{}]", path, index), output);
            }
        }
        JsonValue::Float(f) if !f.is_finite() => output.push(path.to_string()),
        _ => {}
    }
}

fn shape_error(errors: &mut Vec<JsonValue>, message: impl Into<String>) {
    errors.push(JsonValue::obj(vec![
        ("where", JsonValue::str("book")),
        ("message", JsonValue::str(message.into())),
    ]));
}

fn check_book_shape(book: &JsonValue, case: &JsonValue, lines: &[&JsonValue]) -> Vec<JsonValue> {
    let mut errors: Vec<JsonValue> = Vec::new();
    let derived = count_lines(lines);

    let mut non_finite: Vec<String> = Vec::new();
    find_non_finite(book, "book", &mut non_finite);
    for path in non_finite.iter().take(5) {
        shape_error(
            &mut errors,
            format!("书内含非有限数值（JSON 不可发布）：{}", path),
        );
    }

    if get(book, "schema_version").as_str() != Some(BOOK_SCHEMA_VERSION) {
        shape_error(
            &mut errors,
            format!("book.schema_version 必须为 {}", BOOK_SCHEMA_VERSION),
        );
    }
    if get(book, "book_id").as_str().is_none() {
        shape_error(&mut errors, "book.book_id 必须是字符串");
    }
    let case_ref = get(book, "case_ref");
    if !is_mapping(case_ref) {
        shape_error(&mut errors, "book.case_ref 必须是对象");
    } else {
        if get(case_ref, "case_id").as_str().is_none() {
            shape_error(&mut errors, "book.case_ref.case_id 必须是字符串");
        }
        if !is_sha256_text(&or_empty(get(case_ref, "case_content_hash"))) {
            shape_error(&mut errors, "book.case_ref.case_content_hash 必须是 sha256");
        }
    }
    let module = get(book, "module");
    if !is_mapping(module) {
        shape_error(&mut errors, "book.module 必须是对象");
    } else {
        let case_module = get(case, "module");
        if !py_eq(get(module, "slug"), get(case_module, "slug")) {
            shape_error(&mut errors, "book.module.slug 与 case 不一致");
        }
        if !py_eq(get(module, "version"), get(case_module, "version")) {
            shape_error(&mut errors, "book.module.version 与 case 钉死版本不一致");
        }
    }
    let status = get(book, "status");
    if !matches!(status.as_str(), Some(s) if STATUSES.contains(&s)) {
        shape_error(&mut errors, format!("book.status 非法：{}", jrepr(status)));
    }
    let sections = get(book, "sections");
    if sections.as_array().map(|a| a.is_empty()).unwrap_or(true) {
        shape_error(&mut errors, "book.sections 必须是非空数组");
    }
    if get(book, "scenarios").as_array().is_none() {
        shape_error(&mut errors, "book.scenarios 必须是数组");
    }
    if get(book, "refusals").as_array().is_none() {
        shape_error(&mut errors, "book.refusals 必须是数组");
    }
    let summary = get(book, "summary");
    if !is_mapping(summary) {
        shape_error(&mut errors, "book.summary 必须是对象");
    } else {
        for (name, value) in derived.pairs() {
            let found = get(summary, name);
            if !py_eq(found, &JsonValue::Int(value as i64)) {
                shape_error(
                    &mut errors,
                    format!(
                        "book.summary.{}={} 与行统计 {} 不一致",
                        name,
                        jrepr(found),
                        value
                    ),
                );
            }
        }
    }
    let integrity = get(book, "integrity");
    if !is_mapping(integrity) {
        shape_error(&mut errors, "book.integrity 必须是对象");
    } else if get(integrity, "line_hashes").as_array().is_none() {
        shape_error(&mut errors, "book.integrity.line_hashes 必须是数组");
    }

    let status_text = status.as_str().unwrap_or("");
    if (status_text == "computed" || status_text == "verified")
        && (derived.rejected > 0 || derived.blocked > 0)
    {
        shape_error(
            &mut errors,
            format!("status={} 但 summary.rejected/blocked 非零", status_text),
        );
    }
    if status_text == "failed" && derived.rejected == 0 && derived.blocked == 0 {
        shape_error(&mut errors, "status=failed 但没有任何 rejected/blocked 行");
    }
    if status_text == "refused" && !get(book, "refusals").truthy() {
        shape_error(&mut errors, "status=refused 但 refusals 为空");
    }

    let mut seen_keys: HashSet<String> = HashSet::new();
    for (index, line) in lines.iter().enumerate() {
        let where_ = format!("lines[{}]", index);
        let line_key = get(line, "line_key");
        match line_key.as_str() {
            Some(k) if !k.is_empty() => {
                if seen_keys.contains(k) {
                    shape_error(&mut errors, format!("line_key 重复：{}", k));
                } else {
                    seen_keys.insert(k.to_string());
                }
            }
            _ => shape_error(&mut errors, format!("{}.line_key 非法", where_)),
        }
        let kind = get(line, "kind");
        if !matches!(kind.as_str(), Some(k) if KINDS.contains(&k)) {
            shape_error(
                &mut errors,
                format!("{}.kind 非法：{}", where_, jrepr(kind)),
            );
        }
        let verdict = get(line, "verdict");
        if !matches!(verdict.as_str(), Some(v) if VERDICTS.contains(&v)) {
            shape_error(
                &mut errors,
                format!("{}.verdict 非法：{}", where_, jrepr(verdict)),
            );
        }
        if get(line, "section_id").as_str().is_none() {
            shape_error(&mut errors, format!("{}.section_id 必须是字符串", where_));
        }
        if get(line, "item_id").as_str().is_none() {
            shape_error(&mut errors, format!("{}.item_id 必须是字符串", where_));
        }
        let basis = get(line, "basis");
        if !basis.is_null() && !is_mapping(basis) {
            shape_error(&mut errors, format!("{}.basis 必须是对象", where_));
        }
        if get(line, "inputs").as_array().is_none() {
            shape_error(&mut errors, format!("{}.inputs 必须是数组", where_));
        }
        let formula = get(line, "formula");
        if !is_mapping(formula) {
            shape_error(&mut errors, format!("{}.formula 必须是对象", where_));
        } else if matches!(kind.as_str(), Some("numeric") | Some("check"))
            && get(formula, "ir").as_object().is_none()
        {
            shape_error(
                &mut errors,
                format!("{}.formula.ir 必须是对象（numeric/check）", where_),
            );
        }
        if get(line, "depends_on").as_array().is_none() {
            shape_error(&mut errors, format!("{}.depends_on 必须是数组", where_));
        }
        if !is_mapping(get(line, "governing")) {
            shape_error(&mut errors, format!("{}.governing 必须是对象", where_));
        }
        let mut intermediates: Vec<JsonValue> = py_iter(get(line, "intermediates"));
        if get(line, "intermediates").truthy() && get(line, "intermediates").as_array().is_none() {
            shape_error(&mut errors, format!("{}.intermediates 必须是数组", where_));
            intermediates = Vec::new();
        }
        let mut seen_ids: HashSet<String> = HashSet::new();
        for item in intermediates.iter() {
            let id = match get(item, "id").as_str() {
                Some(id) if is_mapping(item) => id,
                _ => {
                    shape_error(
                        &mut errors,
                        format!("{}.intermediates[] 必须是带 id 的对象", where_),
                    );
                    continue;
                }
            };
            if seen_ids.contains(id) {
                shape_error(&mut errors, format!("{} 中间量 id 重复：{}", where_, id));
            }
            seen_ids.insert(id.to_string());
        }
        if kind.as_str() == Some("narrative") {
            for field_name in ["result", "limit", "ratio"] {
                if has_key(line, field_name) {
                    shape_error(
                        &mut errors,
                        format!("{} narrative 行不得带 {}", where_, field_name),
                    );
                }
            }
        } else {
            let result = get(line, "result");
            if !is_mapping(result) {
                shape_error(
                    &mut errors,
                    format!("{}.result 必须是对象（{}）", where_, py_str(kind)),
                );
            } else {
                if !is_number(get(result, "value")) {
                    shape_error(
                        &mut errors,
                        format!("{}.result.value 必须是有限数值", where_),
                    );
                }
                if get(result, "unit").as_str().is_none() {
                    shape_error(&mut errors, format!("{}.result.unit 必须是字符串", where_));
                }
                if !is_dimension(get(result, "dimension")) {
                    shape_error(&mut errors, format!("{}.result.dimension 非法", where_));
                }
                if !is_py_int(get(result, "decimals")) {
                    shape_error(
                        &mut errors,
                        format!("{}.result.decimals 必须是整数", where_),
                    );
                }
            }
        }
        if kind.as_str() == Some("check") {
            let limit = get(line, "limit");
            if !is_mapping(limit) {
                shape_error(&mut errors, format!("{}.limit 必须是对象（check）", where_));
            } else if !matches!(get(limit, "comparator").as_str(), Some(c) if COMPARATORS.contains(&c))
            {
                shape_error(&mut errors, format!("{}.limit.comparator 非法", where_));
            }
            if !is_number(get(line, "ratio")) {
                shape_error(
                    &mut errors,
                    format!("{}.ratio 必须是有限数值（check）", where_),
                );
            }
        }
        if verdict.as_str() == Some("blocked") && has_key(line, "result") {
            shape_error(&mut errors, format!("{} blocked 行不得带 result", where_));
        }
    }
    errors
}

struct IntegrityCheck {
    status: String,
    book_hash_expected: String,
    book_hash_actual: String,
    lines_checked: usize,
    mismatched_line_keys: Vec<String>,
    mismatched_raw: Vec<String>,
    #[allow(dead_code)]
    expected_missing: bool,
}

/// Python `book_hash(book)` with its failure modes: `book["lines"]` /
/// `book["sections"]` / `book["summary"]` / `book["scenarios"]` are required
/// keys and `lines` must be a list of objects carrying `line_key`. Returns
/// `None` wherever the legacy code would raise (the caller maps that to the
/// zero hash, exactly like `except Exception` in `_integrity_check`).
fn py_compare(a: &JsonValue, b: &JsonValue) -> Option<std::cmp::Ordering> {
    fn num_cmp(x: f64, y: f64) -> Option<std::cmp::Ordering> {
        // NaN comparisons are always False in Python -> treat as equal-ish
        Some(x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal))
    }
    match (a, b) {
        (JsonValue::Str(x), JsonValue::Str(y)) => Some(x.cmp(y)),
        (JsonValue::Int(x), JsonValue::Int(y)) => Some(x.cmp(y)),
        (JsonValue::Float(x), JsonValue::Float(y)) => num_cmp(*x, *y),
        (JsonValue::Int(x), JsonValue::Float(y)) => num_cmp(*x as f64, *y),
        (JsonValue::Float(x), JsonValue::Int(y)) => num_cmp(*x, *y as f64),
        (JsonValue::Bool(x), JsonValue::Bool(y)) => Some((*x as i64).cmp(&(*y as i64))),
        (JsonValue::Bool(x), JsonValue::Int(y)) => Some((*x as i64).cmp(y)),
        (JsonValue::Int(x), JsonValue::Bool(y)) => Some(x.cmp(&(*y as i64))),
        (JsonValue::Bool(x), JsonValue::Float(y)) => num_cmp(if *x { 1.0 } else { 0.0 }, *y),
        (JsonValue::Float(x), JsonValue::Bool(y)) => num_cmp(*x, if *y { 1.0 } else { 0.0 }),
        (JsonValue::BigInt(x), JsonValue::BigInt(y)) => Some(x.cmp(y)),
        (JsonValue::Array(x), JsonValue::Array(y)) => {
            for (p, q) in x.iter().zip(y.iter()) {
                match py_compare(p, q)? {
                    std::cmp::Ordering::Equal => continue,
                    other => return Some(other),
                }
            }
            Some(x.len().cmp(&y.len()))
        }
        _ => None,
    }
}

fn python_book_hash(book: &JsonValue) -> Option<String> {
    if !is_mapping(book) {
        return None;
    }
    let lines = book.get("lines")?;
    let sections = book.get("sections")?;
    let summary = book.get("summary")?;
    let scenarios = book.get("scenarios")?;
    // sorted(book["lines"], key=lambda item: item["line_key"]): any empty iterable
    // yields [], anything else must be a list of objects carrying "line_key".
    let items: Vec<&JsonValue> = match lines {
        JsonValue::Array(items) => items.iter().collect(),
        JsonValue::Str(s) if s.is_empty() => Vec::new(),
        JsonValue::Object(pairs) if pairs.is_empty() => Vec::new(),
        _ => return None,
    };
    let mut sortable: Vec<(&JsonValue, &JsonValue)> = Vec::new();
    for item in items {
        if !is_mapping(item) {
            return None;
        }
        let key = item.get("line_key")?;
        sortable.push((key, item));
    }
    // stable insertion sort (only comparisons actually made are checked)
    for i in 1..sortable.len() {
        let mut j = i;
        while j > 0 {
            let ord = py_compare(sortable[j - 1].0, sortable[j].0)?;
            if ord == std::cmp::Ordering::Greater {
                sortable.swap(j - 1, j);
                j -= 1;
            } else {
                break;
            }
        }
    }
    let sorted_lines: Vec<JsonValue> = sortable.into_iter().map(|(_, line)| line.clone()).collect();
    let payload = JsonValue::obj(vec![
        ("lines", JsonValue::Array(sorted_lines)),
        ("sections", sections.clone()),
        ("summary", summary.clone()),
        ("scenarios", scenarios.clone()),
    ]);
    Some(format!(
        "sha256:{}",
        crate::book::sha256_hex(&crate::book::canonical_json(&payload))
    ))
}

fn integrity_check(book: &JsonValue, lines: &[&JsonValue]) -> IntegrityCheck {
    let integrity = get(book, "integrity");
    let declared = if is_mapping(integrity) {
        integrity
    } else {
        &NULL_VALUE
    };
    let expected_text = get(declared, "book_hash");
    let expected = safe_hash_value(expected_text);
    let actual_text = python_book_hash(book);
    let actual = safe_hash_value(&JsonValue::Str(actual_text.clone().unwrap_or_default()));
    let mut declared_lines: Vec<(String, String)> = Vec::new();
    for entry in py_iter(get(declared, "line_hashes")) {
        if is_mapping(&entry) {
            if let (Some(k), Some(h)) = (
                get(&entry, "line_key").as_str(),
                get(&entry, "sha256").as_str(),
            ) {
                // dict assignment semantics (later duplicates overwrite)
                if let Some(slot) = declared_lines.iter_mut().find(|(k2, _)| k2 == k) {
                    slot.1 = h.to_string();
                } else {
                    declared_lines.push((k.to_string(), h.to_string()));
                }
            }
        }
    }
    let mut mismatched: Vec<String> = Vec::new();
    let mut actual_keys: HashSet<String> = HashSet::new();
    for line in lines {
        let line_key = match get(line, "line_key").as_str() {
            Some(k) => k,
            None => continue,
        };
        actual_keys.insert(line_key.to_string());
        let digest = line_hash(line);
        let declared_digest = declared_lines
            .iter()
            .find(|(k, _)| k == line_key)
            .map(|(_, h)| h.as_str());
        if declared_digest != Some(digest.as_str()) {
            mismatched.push(line_key.to_string());
        }
    }
    let mut missing_keys: Vec<String> = declared_lines
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !actual_keys.contains(k))
        .collect();
    missing_keys.sort();
    for key in missing_keys {
        mismatched.push(key);
    }
    let unique: HashSet<String> = mismatched.iter().cloned().collect();
    let mut sorted_mismatched: Vec<String> = unique.into_iter().collect();
    sorted_mismatched.sort();
    let declared_keys: HashSet<String> = declared_lines.iter().map(|(k, _)| k.clone()).collect();
    let actual_value = match &actual_text {
        Some(text) => JsonValue::Str(text.clone()),
        None => JsonValue::Null,
    };
    let match_ok = py_eq(expected_text, &actual_value)
        && safe_hash_value(expected_text) == safe_hash_str(actual_text.as_deref().unwrap_or(""))
        && sorted_mismatched.is_empty()
        && declared_keys == actual_keys;
    IntegrityCheck {
        status: if match_ok { "match" } else { "mismatch" }.to_string(),
        book_hash_expected: expected,
        book_hash_actual: actual,
        lines_checked: lines.len(),
        mismatched_line_keys: sorted_mismatched
            .iter()
            .map(|k| safe_line_key_str(k))
            .collect(),
        mismatched_raw: sorted_mismatched,
        expected_missing: expected_text.as_str().is_none(),
    }
}

// ---------------------------------------------------------------------------
// Clause gate
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct ClauseMissing {
    line_key: String,
    code: String,
    clause: String,
}

#[derive(Debug, Clone)]
struct ClauseVersionMismatch {
    line_key: String,
    code: String,
    clause: String,
    declared_version: String,
    found_version: String,
}

#[derive(Debug, Clone)]
struct ClausesGate {
    status: String,
    lines_checked: usize,
    missing: Vec<ClauseMissing>,
    version_mismatch: Vec<ClauseVersionMismatch>,
    unverified_numeric_ok: Vec<String>,
    reasons: Vec<JsonValue>,
}

impl ClausesGate {
    fn not_run() -> ClausesGate {
        ClausesGate {
            status: "not_run".to_string(),
            lines_checked: 0,
            missing: Vec::new(),
            version_mismatch: Vec::new(),
            unverified_numeric_ok: Vec::new(),
            reasons: Vec::new(),
        }
    }
}

fn clause_entries(data: &JsonValue) -> Vec<&JsonValue> {
    match get(data, "clauses").as_object() {
        Some(pairs) => pairs
            .iter()
            .filter(|(_, v)| is_mapping(v))
            .map(|(_, v)| v)
            .collect(),
        None => Vec::new(),
    }
}

fn data_clause_index<'a>(data: &'a JsonValue) -> Vec<((PyKey, PyKey), Vec<&'a JsonValue>)> {
    let mut index: Vec<((PyKey, PyKey), Vec<&'a JsonValue>)> = Vec::new();
    for entry in clause_entries(data) {
        let key = (py_key(get(entry, "code")), py_key(get(entry, "clause")));
        match index.iter_mut().find(|(k, _)| *k == key) {
            Some((_, list)) => list.push(entry),
            None => index.push((key, vec![entry])),
        }
    }
    index
}

fn data_clause_ids(data: &JsonValue) -> HashSet<PyKey> {
    let mut ids: HashSet<PyKey> = HashSet::new();
    for entry in clause_entries(data) {
        let source = get(entry, "review_source");
        if is_mapping(source) && get(source, "clause_id").truthy() {
            ids.insert(py_key(get(source, "clause_id")));
        }
        if let (Some(code), Some(clause)) =
            (get(entry, "code").as_str(), get(entry, "clause").as_str())
        {
            ids.insert(PyKey::Str(format!("{}-{}", code.replace(' ', ""), clause)));
            ids.insert(PyKey::Str(format!("{} {}", code, clause)));
            ids.insert(PyKey::Str(clause.to_string()));
        }
    }
    ids
}

fn clause_gate(case: &JsonValue, data: Option<&JsonValue>, lines: &[&JsonValue]) -> ClausesGate {
    let data = match data {
        Some(d) => d,
        None => return ClausesGate::not_run(),
    };
    let index = data_clause_index(data);
    let clause_ids = data_clause_ids(data);
    let mut declared: HashSet<(PyKey, PyKey)> = HashSet::new();
    for entry in py_iter(get(case, "standard_versions")) {
        if is_mapping(&entry) {
            declared.insert((py_key(get(&entry, "code")), py_key(get(&entry, "version"))));
        }
    }
    let mut missing: Vec<ClauseMissing> = Vec::new();
    let mut version_mismatch: Vec<ClauseVersionMismatch> = Vec::new();
    let mut unverified_ok: Vec<String> = Vec::new();
    let mut reasons: Vec<JsonValue> = Vec::new();
    for line in lines {
        let line_key = safe_line_key(get(line, "line_key"));
        let basis_value = get(line, "basis");
        let basis = if is_mapping(basis_value) {
            basis_value
        } else {
            &EMPTY_OBJECT
        };
        let code = get(basis, "code");
        let clause = get(basis, "clause");
        let version = get(basis, "version");
        let filled = |v: &JsonValue| matches!(v.as_str(), Some(s) if !py_strip(s).is_empty());
        if !(filled(code) && filled(clause) && filled(version)) {
            missing.push(ClauseMissing {
                line_key: line_key.clone(),
                code: str_or(&or_empty(code), "?"),
                clause: str_or(&or_empty(clause), "?"),
            });
            reasons.push(reason(
                "clause_missing",
                &line_key,
                &format!("依据缺 code/clause/version：{}", jrepr(basis)),
            ));
            continue;
        }
        let code_text = code.as_str().unwrap().to_string();
        let clause_text = clause.as_str().unwrap().to_string();
        let version_text = version.as_str().unwrap().to_string();
        let key = (py_key(code), py_key(clause));
        let candidates: Vec<&JsonValue> = match index.iter().find(|(k, _)| *k == key) {
            Some((_, list)) => list.clone(),
            None => Vec::new(),
        };
        if candidates.is_empty() {
            missing.push(ClauseMissing {
                line_key: line_key.clone(),
                code: code_text.clone(),
                clause: clause_text.clone(),
            });
            reasons.push(reason(
                "clause_missing",
                &line_key,
                &format!("模块 data 无此条款：{} {}", code_text, clause_text),
            ));
            continue;
        }
        let matched: Vec<&&JsonValue> = candidates
            .iter()
            .filter(|e| py_eq(get(e, "version"), version))
            .collect();
        if matched.is_empty() {
            let mut found_set: BTreeSet<String> = BTreeSet::new();
            for entry in candidates.iter() {
                found_set.insert(py_str(get(entry, "version")));
            }
            let found: String = found_set.into_iter().collect::<Vec<String>>().join(", ");
            let found_text = str_or(&found, "?");
            version_mismatch.push(ClauseVersionMismatch {
                line_key: line_key.clone(),
                code: code_text.clone(),
                clause: clause_text.clone(),
                declared_version: version_text.clone(),
                found_version: found_text.clone(),
            });
            reasons.push(reason(
                "clause_version_mismatch",
                &line_key,
                &format!(
                    "声明的规范版本 {} 不在模块 data（找到 {}）",
                    version_text, found_text
                ),
            ));
            continue;
        }
        if !declared.contains(&(py_key(code), py_key(version))) {
            version_mismatch.push(ClauseVersionMismatch {
                line_key: line_key.clone(),
                code: code_text.clone(),
                clause: clause_text.clone(),
                declared_version: version_text.clone(),
                found_version: "<case.standard_versions 未声明>".to_string(),
            });
            reasons.push(reason(
                "clause_version_mismatch",
                &line_key,
                &format!(
                    "条款 {} {} 不在 case.standard_versions",
                    code_text, version_text
                ),
            ));
        }
        let entry = matched[0];
        let data_verified = get(entry, "review_status").as_str() == Some("verified")
            && get(entry, "review_ref").truthy();
        let book_verified = get(basis, "review_status").as_str() == Some("verified")
            && get(basis, "review_ref").truthy();
        if !data_verified || !book_verified {
            let kind = get(line, "kind").as_str();
            if (kind == Some("numeric") || kind == Some("check"))
                && get(line, "verdict").as_str() == Some("ok")
            {
                unverified_ok.push(line_key.clone());
            }
            reasons.push(reason(
                "unverified_basis",
                &line_key,
                &format!(
                    "依据未核对或缺 review_ref（data={} book={}）",
                    jrepr(get(entry, "review_status")),
                    jrepr(get(basis, "review_status"))
                ),
            ));
        }
        for ref_item in py_iter(get(line, "clause_refs")) {
            let ref_text = match ref_item.as_str() {
                Some(s) => s,
                None => continue,
            };
            if !clause_ids.contains(&PyKey::Str(ref_text.to_string())) {
                missing.push(ClauseMissing {
                    line_key: line_key.clone(),
                    code: code_text.clone(),
                    clause: ref_text.to_string(),
                });
                reasons.push(reason(
                    "clause_missing",
                    &line_key,
                    &format!("clause_refs 无法解析：{}", ref_text),
                ));
            }
        }
    }
    let unverified = reasons
        .iter()
        .any(|item| get(item, "code").as_str() == Some("unverified_basis"));
    let status = if missing.is_empty() && version_mismatch.is_empty() && !unverified {
        "pass"
    } else {
        "fail"
    };
    ClausesGate {
        status: status.to_string(),
        lines_checked: lines.len(),
        missing,
        version_mismatch,
        unverified_numeric_ok: unverified_ok,
        reasons,
    }
}

// ---------------------------------------------------------------------------
// Coverage gate
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CoverageGate {
    status: String,
    requested_sections: Vec<String>,
    produced_sections: Vec<String>,
    missing_sections: Vec<String>,
    reasons: Vec<JsonValue>,
}

fn coverage_gate(case: &JsonValue, book: &JsonValue, lines: &[&JsonValue]) -> CoverageGate {
    let mut requested_set: BTreeSet<String> = BTreeSet::new();
    for entry in py_iter(get(case, "sections")) {
        if !is_mapping(&entry) {
            continue;
        }
        let text = or_empty(get(&entry, "section_id"));
        if is_section_text(&text) {
            requested_set.insert(text);
        }
    }
    let requested: Vec<String> = requested_set.into_iter().collect();
    let book_sections: Vec<JsonValue> = get(book, "sections")
        .as_array()
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let mut line_keys: HashSet<PyKey> = HashSet::new();
    for line in lines {
        line_keys.insert(py_key(get(line, "line_key")));
    }
    let mut section_lines: Vec<(String, Vec<String>)> = Vec::new();
    let mut invalid_sections: Vec<JsonValue> = Vec::new();
    for section in book_sections.iter() {
        if !is_mapping(section) {
            continue;
        }
        let section_id = get(section, "section_id");
        let text = or_empty(section_id);
        if !is_section_text(&text) {
            invalid_sections.push(section_id.clone());
            continue;
        }
        let keys: Vec<String> = match get(section, "line_keys").as_array() {
            Some(items) => items
                .iter()
                .filter_map(|k| k.as_str().map(|s| s.to_string()))
                .collect(),
            None => Vec::new(),
        };
        match section_lines.iter_mut().find(|(k, _)| *k == text) {
            Some((_, list)) => list.extend(keys),
            None => section_lines.push((text, keys)),
        }
    }
    let mut produced: Vec<String> = section_lines
        .iter()
        .filter(|(_, keys)| !keys.is_empty())
        .map(|(sid, _)| sid.clone())
        .collect();
    produced.sort();
    let mut missing: Vec<String> = requested
        .iter()
        .filter(|sid| !produced.contains(sid))
        .cloned()
        .collect();
    missing.sort();
    let extras: Vec<String> = produced
        .iter()
        .filter(|sid| !requested.contains(sid))
        .cloned()
        .collect();
    let mut orphans: BTreeSet<String> = BTreeSet::new();
    for (_, keys) in section_lines.iter() {
        for key in keys {
            if !line_keys.contains(&PyKey::Str(key.clone())) {
                orphans.insert(key.clone());
            }
        }
    }
    let mut members: HashSet<String> = HashSet::new();
    for (_, keys) in section_lines.iter() {
        for key in keys {
            if !members.insert(key.clone()) {
                orphans.insert(key.clone());
            }
        }
    }
    for line in lines {
        if let Some(key) = get(line, "line_key").as_str() {
            if !members.contains(key) {
                orphans.insert(key.to_string());
            }
        }
    }
    let mut reasons: Vec<JsonValue> = Vec::new();
    for section_id in missing.iter() {
        reasons.push(reason(
            "section_missing",
            section_id,
            &format!("case 声明章节 {} 未被产出", section_id),
        ));
    }
    for section_id in extras.iter() {
        reasons.push(reason(
            "section_missing",
            section_id,
            &format!("书产出 case 未声明的章节 {}", section_id),
        ));
    }
    for section_id in invalid_sections.iter() {
        reasons.push(reason(
            "section_missing",
            SAFE_SECTION,
            &format!("书章节 id 非法：{}", jrepr(section_id)),
        ));
    }
    for key in orphans.iter() {
        reasons.push(reason(
            "line_orphan",
            &safe_line_key_str(key),
            &format!("行未归入唯一章节或章节行号不存在：{}", key),
        ));
    }
    let status = if missing.is_empty()
        && extras.is_empty()
        && invalid_sections.is_empty()
        && orphans.is_empty()
    {
        "pass"
    } else {
        "fail"
    };
    CoverageGate {
        status: status.to_string(),
        requested_sections: requested,
        produced_sections: produced,
        missing_sections: missing,
        reasons,
    }
}

// ---------------------------------------------------------------------------
// Recompute comparison and per-line evaluation
// ---------------------------------------------------------------------------

fn compare_line_book(evaluation: &mut LineEval, line: &JsonValue) {
    let result_value = get(line, "result");
    let result = if is_mapping(result_value) {
        result_value
    } else {
        &NULL_VALUE
    };
    if let Some(root) = evaluation.root.clone() {
        let result_unit = get(result, "unit");
        let result_dimension = get(result, "dimension");
        if result_unit.as_str().is_none() || !is_dimension(result_dimension) {
            evaluation.unit_issues.push(UnitIssue {
                node_path: "result".to_string(),
                expected_dimension: root.dimension.clone(),
                found_dimension: py_str(result_dimension),
                message: "result 单位/量纲声明非法".to_string(),
            });
        } else if result_dimension.as_str() != Some(root.dimension.as_str()) {
            evaluation.unit_issues.push(UnitIssue {
                node_path: "result".to_string(),
                expected_dimension: root.dimension.clone(),
                found_dimension: result_dimension.as_str().unwrap_or("").to_string(),
                message: "result.dimension 与重算不一致".to_string(),
            });
        } else if result_unit.as_str() != Some(root.unit.as_str()) {
            evaluation.unit_issues.push(UnitIssue {
                node_path: "result.unit".to_string(),
                expected_dimension: format!("unit:{}", root.unit),
                found_dimension: format!("unit:{}", result_unit.as_str().unwrap_or("")),
                message: "result.unit 与重算不一致".to_string(),
            });
        }
        if !within(
            as_float(get(result, "value")),
            Some(root.value),
            TOLERANCE_ABS,
            TOLERANCE_REL,
        ) {
            evaluation.divergences.push(Divergence {
                field: "result.value".to_string(),
                book: get(result, "value").clone(),
                recomputed: JsonValue::Float(root.value),
                message: None,
            });
        }
    }
    if get(line, "kind").as_str() == Some("check") {
        let limit_value = get(line, "limit");
        let limit = if is_mapping(limit_value) {
            limit_value
        } else {
            &NULL_VALUE
        };
        if let Some(rhs) = evaluation.rhs.clone() {
            if get(limit, "dimension").as_str() != Some(rhs.dimension.as_str()) {
                evaluation.unit_issues.push(UnitIssue {
                    node_path: "limit".to_string(),
                    expected_dimension: rhs.dimension.clone(),
                    found_dimension: py_str(get(limit, "dimension")),
                    message: "limit.dimension 与重算不一致".to_string(),
                });
            } else if get(limit, "unit").as_str() != Some(rhs.unit.as_str()) {
                evaluation.unit_issues.push(UnitIssue {
                    node_path: "limit.unit".to_string(),
                    expected_dimension: format!("unit:{}", rhs.unit),
                    found_dimension: format!("unit:{}", py_str(get(limit, "unit"))),
                    message: "limit.unit 与重算不一致".to_string(),
                });
            }
            if !within(
                as_float(get(limit, "value")),
                Some(rhs.value),
                TOLERANCE_ABS,
                TOLERANCE_REL,
            ) {
                evaluation.divergences.push(Divergence {
                    field: "limit.value".to_string(),
                    book: get(limit, "value").clone(),
                    recomputed: JsonValue::Float(rhs.value),
                    message: None,
                });
            }
        }
        if get(limit, "comparator").as_str() != evaluation.comparator.as_deref() {
            evaluation.divergences.push(Divergence {
                field: "limit.comparator".to_string(),
                book: get(limit, "comparator").clone(),
                recomputed: match &evaluation.comparator {
                    Some(c) => JsonValue::Str(c.clone()),
                    None => JsonValue::Null,
                },
                message: None,
            });
        }
        if !within(
            as_float(get(line, "ratio")),
            evaluation.ratio,
            TOLERANCE_ABS,
            TOLERANCE_REL,
        ) {
            evaluation.divergences.push(Divergence {
                field: "ratio".to_string(),
                book: get(line, "ratio").clone(),
                recomputed: match evaluation.ratio {
                    Some(r) => JsonValue::Float(r),
                    None => JsonValue::Null,
                },
                message: None,
            });
        }
        if get(line, "verdict").as_str() != evaluation.expected_verdict.as_deref() {
            evaluation.divergences.push(Divergence {
                field: "verdict".to_string(),
                book: get(line, "verdict").clone(),
                recomputed: match &evaluation.expected_verdict {
                    Some(v) => JsonValue::Str(v.clone()),
                    None => JsonValue::Null,
                },
                message: None,
            });
        }
    }
}

fn scenario_param_views(case: &JsonValue) -> Vec<(String, ParamMap)> {
    let mut base: ParamMap = Vec::new();
    for param in py_iter(get(case, "params")) {
        if !is_mapping(&param) {
            continue;
        }
        if let Some(id) = get(&param, "id").as_str() {
            map_set(&mut base, id, param.clone());
        }
    }
    let mut views: Vec<(String, ParamMap)> = Vec::new();
    for scenario in py_iter(get(case, "scenarios")) {
        if !is_mapping(&scenario) {
            continue;
        }
        let scenario_id = match get(&scenario, "scenario_id").as_str() {
            Some(s) => s.to_string(),
            None => continue,
        };
        let overrides = get(&scenario, "overrides");
        let has_overrides = is_mapping(overrides)
            && overrides
                .as_object()
                .map(|p| !p.is_empty())
                .unwrap_or(false);
        if !has_overrides {
            set_view(&mut views, &scenario_id, base.clone());
            continue;
        }
        let mut effective: ParamMap = Vec::new();
        for (param_id, param) in base.iter() {
            if overrides.contains_key(param_id) {
                let mut view = param.clone();
                view.set("value", get(overrides, param_id).clone());
                map_set(&mut effective, param_id, view);
            } else {
                map_set(&mut effective, param_id, param.clone());
            }
        }
        set_view(&mut views, &scenario_id, effective);
    }
    views
}

fn set_view(views: &mut Vec<(String, ParamMap)>, scenario_id: &str, params: ParamMap) {
    if let Some(slot) = views.iter_mut().find(|(k, _)| k == scenario_id) {
        slot.1 = params;
    } else {
        views.push((scenario_id.to_string(), params));
    }
}

fn collect_line_refs(node: &JsonValue, output: &mut BTreeSet<String>) {
    match node {
        JsonValue::Object(pairs) => {
            if get(node, "kind").as_str() == Some("line") {
                if let Some(line_key) = get(node, "line_key").as_str() {
                    output.insert(line_key.to_string());
                }
            }
            for (_, value) in pairs {
                collect_line_refs(value, output);
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                collect_line_refs(item, output);
            }
        }
        _ => {}
    }
}

fn line_node_refs(line: &JsonValue) -> BTreeSet<String> {
    let mut refs: BTreeSet<String> = BTreeSet::new();
    let formula = get(line, "formula");
    if is_mapping(formula) {
        collect_line_refs(get(formula, "ir"), &mut refs);
    }
    for intermediate in py_iter(get(line, "intermediates")) {
        if is_mapping(&intermediate) {
            collect_line_refs(get(&intermediate, "expr"), &mut refs);
        }
    }
    refs
}

fn contract_error_obj(where_: &str, message: &str) -> JsonValue {
    JsonValue::obj(vec![
        ("where", JsonValue::str(where_)),
        ("message", JsonValue::str(message)),
    ])
}

fn compare_epsilon(case: &JsonValue) -> f64 {
    let units = get(case, "units");
    if !is_mapping(units) {
        return 1e-9;
    }
    match units.get("compare_epsilon") {
        Some(v) => py_float_conv(v).unwrap_or(1e-9),
        None => 1e-9,
    }
}

struct EvaluateOutcome {
    evaluations: BTreeMap<String, LineEval>,
    contract_errors: Vec<JsonValue>,
}

fn evaluate_lines(case: &JsonValue, data: &JsonValue, lines: &[&JsonValue]) -> EvaluateOutcome {
    let mut all_lines: HashMap<String, &JsonValue> = HashMap::new();
    for line in lines {
        if let Some(line_key) = get(line, "line_key").as_str() {
            all_lines.insert(line_key.to_string(), *line);
        }
    }
    let params_by_scenario = scenario_param_views(case);
    let eps = compare_epsilon(case);
    let mut evaluations: BTreeMap<String, LineEval> = BTreeMap::new();
    let mut contract_errors: Vec<JsonValue> = Vec::new();
    for line in lines {
        let kind = get(line, "kind").as_str();
        if kind != Some("numeric") && kind != Some("check") {
            continue;
        }
        let line_key = match get(line, "line_key").as_str() {
            Some(s) => s,
            None => continue,
        };
        let governing_value = get(line, "governing");
        let governing = if is_mapping(governing_value) {
            governing_value
        } else {
            &NULL_VALUE
        };
        let scenario_id = get(governing, "scenario_id");
        let params = scenario_id
            .as_str()
            .and_then(|sid| params_by_scenario.iter().find(|(k, _)| k == sid))
            .map(|(_, params)| params.clone());
        let params = match params {
            Some(p) => p,
            None => {
                contract_errors.push(contract_error_obj(
                    line_key,
                    &format!("行所属工况未在 case.scenarios 声明：{}", jrepr(scenario_id)),
                ));
                continue;
            }
        };
        for ref_key in line_node_refs(line) {
            let target = match all_lines.get(&ref_key) {
                Some(t) => *t,
                None => continue,
            };
            let target_governing_value = get(target, "governing");
            let target_governing = if is_mapping(target_governing_value) {
                target_governing_value
            } else {
                &NULL_VALUE
            };
            if !py_eq(get(target_governing, "scenario_id"), scenario_id) {
                contract_errors.push(contract_error_obj(
                    line_key,
                    &format!(
                        "跨工况 line 引用：{} → {}（行属 {}，上游属 {}）",
                        line_key,
                        ref_key,
                        jrepr(scenario_id),
                        jrepr(get(target_governing, "scenario_id"))
                    ),
                ));
                break;
            }
        }
        let mut ctx = EvalContext::new(case, data, line, &all_lines, eps, params.clone());
        if let Some(items) = get(line, "intermediates").as_array() {
            for item in items {
                if is_mapping(item) {
                    if let Some(id) = get(item, "id").as_str() {
                        ctx.intermediates.insert(id.to_string(), item);
                    }
                }
            }
        }
        let mut evaluation = run_line_eval(&mut ctx);
        if let Some(error) = evaluation.contract_error.clone() {
            contract_errors.push(contract_error_obj(line_key, &error));
        }
        for (index, entry) in py_iter(get(line, "inputs")).iter().enumerate() {
            if !is_mapping(entry) {
                contract_errors.push(contract_error_obj(
                    line_key,
                    &format!("inputs[{}] 必须是对象", index),
                ));
                continue;
            }
            let param_id = get(entry, "param_id");
            let param = param_id
                .as_str()
                .and_then(|pid| map_get(&params, pid))
                .cloned();
            let param = match param {
                Some(p) => p,
                None => {
                    contract_errors.push(contract_error_obj(
                        line_key,
                        &format!("inputs[{}] 引用未知参数：{}", index, jrepr(param_id)),
                    ));
                    continue;
                }
            };
            if !py_eq(get(entry, "unit"), get(&param, "unit"))
                || !py_eq(get(entry, "dimension"), get(&param, "dimension"))
            {
                evaluation.unit_issues.push(UnitIssue {
                    node_path: format!("inputs[{}]", index),
                    expected_dimension: py_str(get(&param, "dimension")),
                    found_dimension: format!(
                        "{}/{}",
                        py_str(get(entry, "unit")),
                        py_str(get(entry, "dimension"))
                    ),
                    message: format!(
                        "输入单位/量纲与 case 不一致：{}",
                        param_id.as_str().unwrap_or("")
                    ),
                });
            }
            if !within(
                as_float(get(entry, "value")),
                as_float(get(&param, "value")),
                1e-12,
                1e-12,
            ) {
                evaluation.divergences.push(Divergence {
                    field: format!("inputs.{}.value", param_id.as_str().unwrap_or("")),
                    book: get(entry, "value").clone(),
                    recomputed: get(&param, "value").clone(),
                    message: None,
                });
            }
        }
        let const_mismatches = evaluation.const_mismatches.clone();
        for mismatch in const_mismatches.iter() {
            evaluation.divergences.push(Divergence {
                field: format!("formula.ir.const.{}", py_str(&mismatch.name)),
                book: JsonValue::Float(mismatch.declared),
                recomputed: JsonValue::Float(mismatch.resolved),
                message: None,
            });
        }
        compare_line_book(&mut evaluation, line);
        evaluations.insert(line_key.to_string(), evaluation);
    }
    EvaluateOutcome {
        evaluations,
        contract_errors,
    }
}

// ---------------------------------------------------------------------------
// Units / recompute / scenario gates
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct UnitViolation {
    line_key: String,
    node_path: String,
    expected_dimension: String,
    found_dimension: String,
}

#[derive(Debug, Clone)]
struct UnitsGate {
    status: String,
    lines_checked: usize,
    violations: Vec<UnitViolation>,
    reasons: Vec<JsonValue>,
}

fn units_gate(evaluations: &BTreeMap<String, LineEval>) -> UnitsGate {
    let mut violations: Vec<UnitViolation> = Vec::new();
    let mut reasons: Vec<JsonValue> = Vec::new();
    for (line_key, evaluation) in evaluations.iter() {
        for issue in evaluation.unit_issues.iter() {
            violations.push(UnitViolation {
                line_key: safe_line_key_str(line_key),
                node_path: str_or(&issue.node_path, "unknown"),
                expected_dimension: str_or(&issue.expected_dimension, "?"),
                found_dimension: str_or(&issue.found_dimension, "?"),
            });
        }
        if let Some(first) = evaluation.unit_issues.first() {
            reasons.push(reason(
                "unit_dimension_mismatch",
                line_key,
                &format!(
                    "单位/量纲不符（{} 处）：{}；expected={} found={}",
                    evaluation.unit_issues.len(),
                    first.message,
                    first.expected_dimension,
                    first.found_dimension
                ),
            ));
        }
    }
    let status = if violations.is_empty() {
        "pass"
    } else {
        "fail"
    };
    UnitsGate {
        status: status.to_string(),
        lines_checked: evaluations.len(),
        violations,
        reasons,
    }
}

#[derive(Debug, Clone)]
struct RecomputeRow {
    line_key: String,
    book_value: Option<f64>,
    recomputed_value: Option<f64>,
    abs_diff: Option<f64>,
    rel_diff: Option<f64>,
    within_tolerance: bool,
    intermediates_checked: Vec<String>,
}

#[derive(Debug, Clone)]
struct RecomputeGate {
    status: String,
    lines_checked: usize,
    rows: Vec<RecomputeRow>,
    mismatched_line_keys: Vec<String>,
    reasons: Vec<JsonValue>,
}

fn not_run_recompute() -> RecomputeGate {
    RecomputeGate {
        status: "not_run".to_string(),
        lines_checked: 0,
        rows: Vec::new(),
        mismatched_line_keys: Vec::new(),
        reasons: Vec::new(),
    }
}

fn recompute_gate(evaluations: &BTreeMap<String, LineEval>, lines: &[&JsonValue]) -> RecomputeGate {
    let mut rows: Vec<RecomputeRow> = Vec::new();
    let mut mismatched: Vec<String> = Vec::new();
    let mut reasons: Vec<JsonValue> = Vec::new();
    let mut sorted_lines: Vec<&JsonValue> = lines.to_vec();
    sorted_lines.sort_by_key(|a| py_str(get(a, "line_key")));
    for line in sorted_lines {
        let kind = get(line, "kind").as_str();
        if kind != Some("numeric") && kind != Some("check") {
            continue;
        }
        let line_key = match get(line, "line_key").as_str() {
            Some(s) => s,
            None => continue,
        };
        let evaluation = match evaluations.get(line_key) {
            Some(e) => e,
            None => continue,
        };
        let result_value = get(line, "result");
        let result = if is_mapping(result_value) {
            result_value
        } else {
            &NULL_VALUE
        };
        let book_value = as_float(get(result, "value"));
        let recomputed_value = evaluation.root.as_ref().map(|root| root.value);
        let (abs_diff, rel_diff) = diff_pair(book_value, recomputed_value);
        let mut divergences = evaluation.divergences.clone();
        if let Some(error) = &evaluation.domain_error {
            divergences.insert(
                0,
                Divergence {
                    field: "evaluation".to_string(),
                    book: JsonValue::Null,
                    recomputed: JsonValue::Null,
                    message: Some(error.clone()),
                },
            );
        }
        let within_ok = divergences.is_empty() && evaluation.domain_error.is_none();
        if !within_ok {
            mismatched.push(line_key.to_string());
            let first = match divergences.first() {
                Some(f) => f.clone(),
                None => Divergence {
                    field: "result.value".to_string(),
                    book: book_value.map(JsonValue::Float).unwrap_or(JsonValue::Null),
                    recomputed: recomputed_value
                        .map(JsonValue::Float)
                        .unwrap_or(JsonValue::Null),
                    message: None,
                },
            };
            let detail = first.message.clone().unwrap_or_default();
            let detail_text = if detail.is_empty() {
                String::new()
            } else {
                format!("；{}", detail)
            };
            reasons.push(reason(
                "recompute_mismatch",
                line_key,
                &format!(
                    "first_divergence={}: book={}, recomputed={}{}",
                    first.field,
                    jrepr(&first.book),
                    jrepr(&first.recomputed),
                    detail_text
                ),
            ));
        }
        let mut checked: Vec<String> = evaluation
            .intermediates
            .iter()
            .map(|(id, _)| id.clone())
            .filter(|id| is_intermediate_id_text(id))
            .collect();
        checked.sort();
        rows.push(RecomputeRow {
            line_key: safe_line_key_str(line_key),
            book_value,
            recomputed_value,
            abs_diff,
            rel_diff,
            within_tolerance: within_ok,
            intermediates_checked: checked,
        });
    }
    let status = if mismatched.is_empty() {
        "match"
    } else {
        "mismatch"
    };
    RecomputeGate {
        status: status.to_string(),
        lines_checked: rows.len(),
        rows,
        mismatched_line_keys: mismatched.iter().map(|k| safe_line_key_str(k)).collect(),
        reasons,
    }
}

#[derive(Debug, Clone)]
struct ScenarioMismatch {
    scenario_id: String,
    expected: String,
    observed: String,
}

#[derive(Debug, Clone)]
struct ScenariosGate {
    status: String,
    governing_expected: Vec<String>,
    governing_observed: Vec<String>,
    mismatches: Vec<ScenarioMismatch>,
    reasons: Vec<JsonValue>,
}

fn py_list_text(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|item| py_repr_str(item)).collect();
    format!("[{}]", parts.join(", "))
}

fn scenario_gate(
    case: &JsonValue,
    book: &JsonValue,
    lines: &[&JsonValue],
    evaluations: &BTreeMap<String, LineEval>,
    recompute_ran: bool,
) -> ScenariosGate {
    let mut active: Vec<String> = Vec::new();
    for entry in py_iter(get(case, "scenarios")) {
        if is_mapping(&entry) && matches!(get(&entry, "active"), JsonValue::Bool(true)) {
            active.push(py_str(get(&entry, "scenario_id")));
        }
    }
    active.sort();
    let book_rows: Vec<JsonValue> = get(book, "scenarios")
        .as_array()
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let mut by_id: Vec<(String, JsonValue)> = Vec::new();
    let mut invalid: Vec<JsonValue> = Vec::new();
    for row in book_rows.iter() {
        if !is_mapping(row) {
            continue;
        }
        let scenario_id = get(row, "scenario_id");
        let text = or_empty(scenario_id);
        if !is_section_text(&text) {
            invalid.push(scenario_id.clone());
            continue;
        }
        if let Some(slot) = by_id.iter_mut().find(|(k, _)| *k == text) {
            slot.1 = row.clone();
        } else {
            by_id.push((text, row.clone()));
        }
    }
    let mut line_keys: HashSet<PyKey> = HashSet::new();
    for line in lines {
        line_keys.insert(py_key(get(line, "line_key")));
    }
    let mut mismatches: Vec<ScenarioMismatch> = Vec::new();
    let mut reasons: Vec<JsonValue> = Vec::new();
    let mut structural_fail = false;
    for scenario_id in active.iter() {
        let row = match by_id.iter().find(|(k, _)| k == scenario_id) {
            Some((_, row)) => row.clone(),
            None => {
                structural_fail = true;
                mismatches.push(ScenarioMismatch {
                    scenario_id: scenario_id.clone(),
                    expected: "computed".to_string(),
                    observed: "missing".to_string(),
                });
                reasons.push(reason(
                    "scenario_not_computed",
                    scenario_id,
                    &format!("active 工况 {} 未被计算", scenario_id),
                ));
                continue;
            }
        };
        if !matches!(get(&row, "active"), JsonValue::Bool(true)) {
            structural_fail = true;
            mismatches.push(ScenarioMismatch {
                scenario_id: scenario_id.clone(),
                expected: "active".to_string(),
                observed: "inactive".to_string(),
            });
            reasons.push(reason(
                "governing_mismatch",
                scenario_id,
                &format!("active 工况 {} 在书内标为 inactive", scenario_id),
            ));
        }
        let controlling = get(&row, "controlling_line_key");
        let controlling_ok = controlling
            .as_str()
            .map(|s| line_keys.contains(&PyKey::Str(s.to_string())))
            .unwrap_or(false);
        if !controlling_ok {
            structural_fail = true;
            mismatches.push(ScenarioMismatch {
                scenario_id: scenario_id.clone(),
                expected: "existing_controlling_line".to_string(),
                observed: py_str(controlling),
            });
            reasons.push(reason(
                "governing_mismatch",
                scenario_id,
                &format!("控制行不存在：{}", jrepr(controlling)),
            ));
        }
    }
    for scenario_id in invalid.iter() {
        structural_fail = true;
        mismatches.push(ScenarioMismatch {
            scenario_id: SAFE_SECTION.to_string(),
            expected: "valid_scenario_id".to_string(),
            observed: py_str(scenario_id),
        });
        reasons.push(reason(
            "governing_mismatch",
            SAFE_SECTION,
            &format!("书内工况 id 非法：{}", jrepr(scenario_id)),
        ));
    }
    let mut extras: Vec<String> = by_id
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !active.contains(k))
        .collect();
    extras.sort();
    for scenario_id in extras.iter() {
        structural_fail = true;
        mismatches.push(ScenarioMismatch {
            scenario_id: scenario_id.clone(),
            expected: "not_declared".to_string(),
            observed: "present".to_string(),
        });
        reasons.push(reason(
            "governing_mismatch",
            scenario_id,
            "书内出现 case 未声明/未激活的工况",
        ));
    }

    if !recompute_ran {
        let mut observed: Vec<String> = by_id
            .iter()
            .filter(|(_, row)| matches!(get(row, "governing"), JsonValue::Bool(true)))
            .map(|(sid, _)| sid.clone())
            .collect();
        observed.sort();
        return ScenariosGate {
            status: if structural_fail { "fail" } else { "not_run" }.to_string(),
            governing_expected: Vec::new(),
            governing_observed: observed,
            mismatches,
            reasons,
        };
    }

    let mut scenario_lines: Vec<(String, Vec<&JsonValue>)> = Vec::new();
    for line in lines {
        let governing_value = get(line, "governing");
        let governing = if is_mapping(governing_value) {
            governing_value
        } else {
            &NULL_VALUE
        };
        let scenario_id = get(governing, "scenario_id");
        let in_active = match scenario_id.as_str() {
            Some(s) => active.iter().any(|a| a == s),
            None => false,
        };
        if !in_active {
            structural_fail = true;
            mismatches.push(ScenarioMismatch {
                scenario_id: safe_section(scenario_id),
                expected: "declared_active_scenario".to_string(),
                observed: py_str(scenario_id),
            });
            reasons.push(reason(
                "governing_mismatch",
                &safe_line_key(get(line, "line_key")),
                &format!(
                    "行 governing.scenario_id 不是 case 的 active 工况：{}",
                    jrepr(scenario_id)
                ),
            ));
            continue;
        }
        let sid = scenario_id.as_str().unwrap_or("").to_string();
        match scenario_lines.iter_mut().find(|(k, _)| *k == sid) {
            Some((_, list)) => list.push(*line),
            None => scenario_lines.push((sid, vec![*line])),
        }
    }

    let mut max_by_scenario: Vec<(String, f64, String)> = Vec::new();
    for scenario_id in active.iter() {
        let row = match by_id.iter().find(|(k, _)| k == scenario_id) {
            Some((_, row)) => row.clone(),
            None => continue,
        };
        let candidates: Vec<&JsonValue> =
            match scenario_lines.iter().find(|(k, _)| k == scenario_id) {
                Some((_, list)) => list.clone(),
                None => Vec::new(),
            };
        if candidates.is_empty() {
            structural_fail = true;
            mismatches.push(ScenarioMismatch {
                scenario_id: scenario_id.clone(),
                expected: "computed".to_string(),
                observed: "no_lines".to_string(),
            });
            reasons.push(reason(
                "scenario_not_computed",
                scenario_id,
                &format!("active 工况 {} 没有任何行", scenario_id),
            ));
            continue;
        }
        let mut ratios: Vec<(f64, String)> = Vec::new();
        for line in candidates.iter() {
            let line_key = get(line, "line_key");
            let evaluation = match line_key.as_str().and_then(|s| evaluations.get(s)) {
                Some(e) => e,
                None => continue,
            };
            if let Some(ratio) = evaluation.ratio {
                ratios.push((ratio, py_str(line_key)));
            }
        }
        if ratios.is_empty() {
            structural_fail = true;
            mismatches.push(ScenarioMismatch {
                scenario_id: scenario_id.clone(),
                expected: "computed".to_string(),
                observed: "no_ratio".to_string(),
            });
            reasons.push(reason(
                "scenario_not_computed",
                scenario_id,
                &format!("active 工况 {} 无可比越限比", scenario_id),
            ));
            continue;
        }
        let mut sorted_ratios = ratios.clone();
        sorted_ratios.sort_by(|a, b| {
            let ka = -a.0;
            let kb = -b.0;
            ka.partial_cmp(&kb)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        let best = sorted_ratios[0].clone();
        let (best_ratio, best_line) = (best.0, best.1.clone());
        max_by_scenario.push((scenario_id.clone(), best_ratio, best_line.clone()));
        for line in candidates.iter() {
            let governing_value = get(line, "governing");
            let governing = if is_mapping(governing_value) {
                governing_value
            } else {
                &NULL_VALUE
            };
            let line_key = py_str(get(line, "line_key"));
            let should_govern = line_key == best_line;
            let is_governing = get(governing, "is_governing");
            if is_governing.truthy() != should_govern {
                structural_fail = true;
                mismatches.push(ScenarioMismatch {
                    scenario_id: scenario_id.clone(),
                    expected: format!(
                        "is_governing={}",
                        if should_govern { "True" } else { "False" }
                    ),
                    observed: format!(
                        "is_governing={}",
                        if is_governing.truthy() {
                            "True"
                        } else {
                            "False"
                        }
                    ),
                });
                reasons.push(reason(
                    "governing_mismatch",
                    &safe_line_key_str(&line_key),
                    &format!(
                        "行 governing.is_governing 与控制行不一致（控制行 {}）",
                        best_line
                    ),
                ));
            }
        }
        let current_row = if is_mapping(&row) { &row } else { &NULL_VALUE };
        if !within(
            as_float(get(current_row, "max_ratio")),
            Some(best_ratio),
            TOLERANCE_ABS,
            TOLERANCE_REL,
        ) {
            let observed_text = match as_float(get(current_row, "max_ratio")) {
                Some(value) => fmt_number(&JsonValue::Float(value)),
                None => "—".to_string(),
            };
            mismatches.push(ScenarioMismatch {
                scenario_id: scenario_id.clone(),
                expected: fmt_number(&JsonValue::Float(best_ratio)),
                observed: observed_text,
            });
            reasons.push(reason(
                "governing_mismatch",
                scenario_id,
                &format!(
                    "控制工况最大越限比不一致：重算 {} vs 书 {}",
                    frepr(best_ratio),
                    jrepr(get(current_row, "max_ratio"))
                ),
            ));
        }
        if !py_eq(
            get(current_row, "controlling_line_key"),
            &JsonValue::Str(best_line.clone()),
        ) {
            mismatches.push(ScenarioMismatch {
                scenario_id: scenario_id.clone(),
                expected: best_line.clone(),
                observed: py_str(get(current_row, "controlling_line_key")),
            });
            reasons.push(reason(
                "governing_mismatch",
                scenario_id,
                &format!(
                    "控制行不一致：重算 {} vs 书 {}",
                    best_line,
                    py_str(get(current_row, "controlling_line_key"))
                ),
            ));
        }
        let expected_verdict = if best_ratio <= 1.0 { "ok" } else { "rejected" };
        if get(current_row, "verdict").as_str() != Some(expected_verdict) {
            mismatches.push(ScenarioMismatch {
                scenario_id: scenario_id.clone(),
                expected: expected_verdict.to_string(),
                observed: py_str(get(current_row, "verdict")),
            });
            reasons.push(reason(
                "governing_mismatch",
                scenario_id,
                &format!(
                    "工况结论不一致：重算 {} vs 书 {}",
                    expected_verdict,
                    py_str(get(current_row, "verdict"))
                ),
            ));
        }
    }

    let expected_governing: Vec<String> = if max_by_scenario.is_empty() {
        Vec::new()
    } else {
        let mut sorted = max_by_scenario.clone();
        sorted.sort_by(|a, b| {
            let ka = -a.1;
            let kb = -b.1;
            ka.partial_cmp(&kb)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        vec![sorted[0].0.clone()]
    };
    let mut observed_governing: Vec<String> = by_id
        .iter()
        .filter(|(_, row)| matches!(get(row, "governing"), JsonValue::Bool(true)))
        .map(|(sid, _)| sid.clone())
        .collect();
    observed_governing.sort();
    if expected_governing != observed_governing {
        let scenario_id = expected_governing
            .first()
            .cloned()
            .unwrap_or_else(|| SAFE_SECTION.to_string());
        let expected_text = if expected_governing.is_empty() {
            "none".to_string()
        } else {
            expected_governing.join(",")
        };
        let observed_text = if observed_governing.is_empty() {
            "none".to_string()
        } else {
            observed_governing.join(",")
        };
        mismatches.push(ScenarioMismatch {
            scenario_id: scenario_id.clone(),
            expected: expected_text,
            observed: observed_text,
        });
        reasons.push(reason(
            "governing_mismatch",
            &scenario_id,
            &format!(
                "控制工况标记不一致：重算 {} vs 书 {}",
                py_list_text(&expected_governing),
                py_list_text(&observed_governing)
            ),
        ));
    }
    let status = if structural_fail || !mismatches.is_empty() {
        "fail"
    } else {
        "pass"
    };
    ScenariosGate {
        status: status.to_string(),
        governing_expected: expected_governing,
        governing_observed: observed_governing,
        mismatches,
        reasons,
    }
}

// ---------------------------------------------------------------------------
// Markdown rendering (same source as the JSON, deterministic, no timestamps)
// ---------------------------------------------------------------------------

/// `str(value)` for the `%d` slots (default when the key is absent).
fn fmt_count(value: &JsonValue, default: i64) -> String {
    match value {
        JsonValue::Null => default.to_string(),
        JsonValue::Int(i) => i.to_string(),
        JsonValue::BigInt(s) => s.clone(),
        JsonValue::Bool(b) => (if *b { 1 } else { 0 }).to_string(),
        JsonValue::Float(f) => format!("{}", f.trunc() as i64),
        other => py_str(other),
    }
}

/// `json.dumps(value, ensure_ascii=False, sort_keys=True)` with default
/// separators (`", "` / `": "`).
fn json_dumps_sorted(value: &JsonValue) -> String {
    let mut out = String::new();
    write_sorted_default(&mut out, value);
    out
}

fn write_sorted_default(out: &mut String, value: &JsonValue) {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(true) => out.push_str("true"),
        JsonValue::Bool(false) => out.push_str("false"),
        JsonValue::Int(i) => out.push_str(&i.to_string()),
        JsonValue::BigInt(s) => out.push_str(s),
        JsonValue::Float(f) => out.push_str(&format_float_python(*f)),
        JsonValue::Str(s) => write_py_string(out, s),
        JsonValue::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_sorted_default(out, item);
            }
            out.push(']');
        }
        JsonValue::Object(pairs) => {
            let mut sorted: Vec<&(String, JsonValue)> = pairs.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (index, (key, item)) in sorted.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_py_string(out, key);
                out.push_str(": ");
                write_sorted_default(out, item);
            }
            out.push('}');
        }
    }
}

fn fmt_number(value: &JsonValue) -> String {
    match value {
        JsonValue::Null => "—".to_string(),
        JsonValue::Bool(true) => "true".to_string(),
        JsonValue::Bool(false) => "false".to_string(),
        JsonValue::Int(i) => i.to_string(),
        JsonValue::BigInt(s) => s.clone(),
        JsonValue::Float(f) => {
            if !f.is_finite() {
                frepr(*f)
            } else {
                format_float_python(*f)
            }
        }
        JsonValue::Str(s) => s.clone(),
        other => json_dumps_sorted(other),
    }
}

fn md_cell(value: &JsonValue) -> String {
    fmt_number(value)
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('\n', " ")
}

fn md_table(headers: &[&str], rows: &[Vec<&JsonValue>]) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("| {} |", headers.join(" | ")));
    let separators: Vec<&str> = headers.iter().map(|_| "---").collect();
    lines.push(format!("|{}|", separators.join("|")));
    for row in rows {
        let cells: Vec<String> = row.iter().map(|cell| md_cell(cell)).collect();
        lines.push(format!("| {} |", cells.join(" | ")));
    }
    lines
}

fn render_markdown(case: &JsonValue, book: &JsonValue, verify: &JsonValue) -> String {
    let mut out: Vec<String> = Vec::new();
    let case_id = py_str(get(case, "case_id"));
    out.push(format!("# 计算书 {}", case_id));
    out.push(String::new());
    out.push(format!(
        "- 标题: {}",
        or_default(get(case, "title"), &case_id)
    ));
    out.push(format!("- 算例: `{}`", case_id));
    let module_value = get(book, "module");
    let module = if module_value.truthy() {
        module_value
    } else {
        &NULL_VALUE
    };
    out.push(format!(
        "- 专业模块: `{}` {}",
        py_str(get(module, "slug")),
        py_str(get(module, "version"))
    ));
    out.push(format!("- 册状态: `{}`", py_str(get(book, "status"))));
    let mut versions: Vec<String> = Vec::new();
    for entry in py_iter(get(book, "standard_versions")) {
        if is_mapping(&entry) {
            versions.push(format!(
                "{} {}（{}/{} 条核对）",
                py_str(get(&entry, "code")),
                py_str(get(&entry, "version")),
                fmt_count(get(&entry, "verified_clause_count"), 0),
                fmt_count(get(&entry, "clause_count"), 0)
            ));
        }
    }
    let versions_text = if versions.is_empty() {
        "—".to_string()
    } else {
        versions.join("；")
    };
    out.push(format!("- 规范版本: {}", versions_text));
    let provenance_value = get(case, "provenance");
    let provenance = if is_mapping(provenance_value) {
        provenance_value
    } else {
        &NULL_VALUE
    };
    if get(provenance, "notice").truthy() {
        out.push(format!("- 算例声明: {}", py_str(get(provenance, "notice"))));
    }
    if get(provenance, "derived_from").truthy() {
        out.push(format!(
            "- 来源: `{}`",
            py_str(get(provenance, "derived_from"))
        ));
    }
    out.push(format!(
        "- 说明: 本 Markdown 与 `{}.book.json` 同源；由 `book verify` 发布；不含运行时间戳或绝对路径。",
        case_id
    ));
    out.push(String::new());

    out.push("## 1. 章节与逐行计算".to_string());
    out.push(String::new());
    let mut lines_by_key: Vec<(String, &JsonValue)> = Vec::new();
    if let Some(items) = get(book, "lines").as_array() {
        for line in items {
            if !is_mapping(line) {
                continue;
            }
            if let Some(line_key) = get(line, "line_key").as_str() {
                if let Some(slot) = lines_by_key.iter_mut().find(|(k, _)| k == line_key) {
                    slot.1 = line;
                } else {
                    lines_by_key.push((line_key.to_string(), line));
                }
            }
        }
    }
    let mut line_index = 0usize;
    for section in py_iter(get(book, "sections")) {
        if !is_mapping(&section) {
            continue;
        }
        out.push(format!(
            "### {} {}（`{}`）",
            py_str(get(&section, "section_id")),
            py_str(get(&section, "title")),
            py_str(get(&section, "kind"))
        ));
        out.push(String::new());
        let keys: Vec<String> = py_iter(get(&section, "line_keys"))
            .iter()
            .filter_map(|k| k.as_str().map(|s| s.to_string()))
            .collect();
        if keys.is_empty() {
            out.push("（本章节没有计算行）".to_string());
            out.push(String::new());
            continue;
        }
        for key in keys.iter() {
            let line = match lines_by_key.iter().find(|(k, _)| k == key) {
                Some((_, line)) => *line,
                None => {
                    out.push(format!("- 缺失行：`{}`", key));
                    out.push(String::new());
                    continue;
                }
            };
            line_index += 1;
            out.push(format!(
                "#### 行 {} · {}",
                line_index,
                or_default(get(line, "title"), key)
            ));
            out.push(String::new());
            out.push(format!("- 行号: `{}`", key));
            out.push(format!(
                "- 类型/结论: `{}` / `{}`",
                py_str(get(line, "kind")),
                py_str(get(line, "verdict"))
            ));
            let basis_value = get(line, "basis");
            let basis = if is_mapping(basis_value) {
                basis_value
            } else {
                &NULL_VALUE
            };
            out.push(format!(
                "- 依据: `{} {}`（{}）",
                py_str(get(basis, "code")),
                py_str(get(basis, "clause")),
                py_str(get(basis, "version"))
            ));
            out.push(format!(
                "- 依据摘要: {}",
                or_default(get(basis, "text"), "—")
            ));
            out.push(format!(
                "- 复核状态: `{}`；复核来源: {}；复核日期: {}",
                py_str(get(basis, "review_status")),
                or_default(get(basis, "review_ref"), "—"),
                or_default(get(basis, "reviewed_on"), "—")
            ));
            let formula_value = get(line, "formula");
            let formula = if is_mapping(formula_value) {
                formula_value
            } else {
                &NULL_VALUE
            };
            out.push(format!(
                "- 公式: {}",
                or_default(get(formula, "readable"), "—")
            ));
            let inputs_owned = py_iter(get(line, "inputs"));
            let inputs: Vec<&JsonValue> = inputs_owned
                .iter()
                .filter(|entry| is_mapping(entry))
                .collect();
            if !inputs.is_empty() {
                out.push(String::new());
                let rows: Vec<Vec<&JsonValue>> = inputs
                    .iter()
                    .map(|entry| {
                        vec![
                            get(entry, "param_id"),
                            get(entry, "symbol"),
                            get(entry, "value"),
                            get(entry, "unit"),
                            get(entry, "dimension"),
                            get(entry, "source"),
                        ]
                    })
                    .collect();
                out.extend(md_table(
                    &["参数", "符号", "值", "单位", "量纲", "来源"],
                    &rows,
                ));
                let substitution = inputs
                    .iter()
                    .map(|entry| {
                        format!(
                            "{} = {} {}",
                            py_str(get(entry, "symbol")),
                            fmt_number(get(entry, "value")),
                            py_str(get(entry, "unit"))
                        )
                    })
                    .collect::<Vec<String>>()
                    .join("；");
                out.push(String::new());
                out.push(format!("- 代入: {}", substitution));
            }
            let intermediates_owned = py_iter(get(line, "intermediates"));
            let intermediates: Vec<&JsonValue> = intermediates_owned
                .iter()
                .filter(|entry| is_mapping(entry))
                .collect();
            if !intermediates.is_empty() {
                out.push(String::new());
                let rows: Vec<Vec<&JsonValue>> = intermediates
                    .iter()
                    .map(|entry| {
                        vec![
                            get(entry, "id"),
                            get(entry, "symbol"),
                            get(entry, "value"),
                            get(entry, "unit"),
                            get(entry, "dimension"),
                        ]
                    })
                    .collect();
                out.extend(md_table(
                    &["中间量 id", "符号", "值", "单位", "量纲"],
                    &rows,
                ));
            }
            let result_value = get(line, "result");
            if is_mapping(result_value) {
                out.push(String::new());
                out.push(format!(
                    "- 结果: {} {}（{}；显示小数位 {}）",
                    fmt_number(get(result_value, "value")),
                    py_str(get(result_value, "unit")),
                    py_str(get(result_value, "dimension")),
                    py_str(get(result_value, "decimals"))
                ));
            }
            let limit_value = get(line, "limit");
            if is_mapping(limit_value) {
                let source_value = get(limit_value, "source");
                let source = if is_mapping(source_value) {
                    source_value
                } else {
                    &NULL_VALUE
                };
                out.push(format!(
                    "- 限值: `{}` {} {}（{}；来源 {}:{}）",
                    py_str(get(limit_value, "comparator")),
                    fmt_number(get(limit_value, "value")),
                    py_str(get(limit_value, "unit")),
                    py_str(get(limit_value, "dimension")),
                    py_str(get(source, "kind")),
                    py_str(get(source, "ref"))
                ));
            }
            if has_key(line, "ratio") {
                out.push(format!(
                    "- 越限比: {}（≤1 通过）",
                    fmt_number(get(line, "ratio"))
                ));
            }
            if get(line, "depends_on").truthy() {
                let parts: Vec<String> = py_iter(get(line, "depends_on"))
                    .iter()
                    .map(|item| format!("`{}`", py_str(item)))
                    .collect();
                out.push(format!("- 依赖: {}", parts.join("、")));
            }
            let warnings: Vec<String> = py_iter(get(line, "warnings")).iter().map(py_str).collect();
            if !warnings.is_empty() {
                out.push("- 警告:".to_string());
                for warning in warnings.iter() {
                    out.push(format!("  - {}", warning));
                }
            }
            out.push(String::new());
        }
    }

    out.push("## 2. 控制工况".to_string());
    out.push(String::new());
    let scenario_owned = py_iter(get(book, "scenarios"));
    let scenario_rows: Vec<Vec<&JsonValue>> = scenario_owned
        .iter()
        .filter(|row| is_mapping(row))
        .map(|row| {
            vec![
                get(row, "scenario_id"),
                get(row, "label"),
                get(row, "active"),
                get(row, "governing"),
                get(row, "controlling_line_key"),
                get(row, "max_ratio"),
                get(row, "verdict"),
            ]
        })
        .collect();
    out.extend(md_table(
        &[
            "工况",
            "标签",
            "active",
            "governing",
            "控制行",
            "最大越限比",
            "结论",
        ],
        &scenario_rows,
    ));
    out.push(String::new());

    out.push("## 3. 汇总".to_string());
    out.push(String::new());
    let summary_value = get(book, "summary");
    let summary = if is_mapping(summary_value) {
        summary_value
    } else {
        &NULL_VALUE
    };
    let summary_rows = vec![vec![
        get(summary, "lines_total"),
        get(summary, "numeric"),
        get(summary, "check"),
        get(summary, "narrative"),
        get(summary, "ok"),
        get(summary, "rejected"),
        get(summary, "blocked"),
    ]];
    out.extend(md_table(
        &[
            "行总数",
            "数值行",
            "检查行",
            "说明行",
            "ok",
            "rejected",
            "blocked",
        ],
        &summary_rows,
    ));
    out.push(String::new());

    out.push("## 4. 验证结论".to_string());
    out.push(String::new());
    let verifier_value = get(verify, "verifier");
    let verifier = if is_mapping(verifier_value) {
        verifier_value
    } else {
        &NULL_VALUE
    };
    let integrity_value = get(verify, "integrity");
    let integrity = if is_mapping(integrity_value) {
        integrity_value
    } else {
        &NULL_VALUE
    };
    let recompute_value = get(verify, "recompute");
    let recompute = if is_mapping(recompute_value) {
        recompute_value
    } else {
        &NULL_VALUE
    };
    out.push(format!(
        "- 结论: `{}`（exit_code={}）",
        py_str(get(verify, "verdict")),
        py_str(get(verify, "exit_code"))
    ));
    let tolerance_value = get(verifier, "tolerance");
    let tolerance = if tolerance_value.truthy() && is_mapping(tolerance_value) {
        tolerance_value
    } else {
        &NULL_VALUE
    };
    out.push(format!(
        "- 方法: `{}`；版本 {}；容差 abs={} rel={}；trusted_book_numbers={}",
        py_str(get(verifier, "method")),
        py_str(get(verifier, "version")),
        fmt_number(get(tolerance, "abs")),
        fmt_number(get(tolerance, "rel")),
        fmt_number(get(verifier, "trusted_book_numbers"))
    ));
    out.push(format!(
        "- integrity: `{}`；book_hash={}；核对 {} 行",
        py_str(get(integrity, "status")),
        py_str(get(integrity, "book_hash_actual")),
        py_str(get(integrity, "lines_checked"))
    ));
    out.push(format!(
        "- recompute: `{}`；核对 {} 行",
        py_str(get(recompute, "status")),
        py_str(get(recompute, "lines_checked"))
    ));
    let mut gates: Vec<String> = Vec::new();
    for name in ["clauses", "units", "coverage", "scenarios"] {
        let gate_value = get(verify, name);
        let gate = if is_mapping(gate_value) {
            gate_value
        } else {
            &NULL_VALUE
        };
        gates.push(format!("{}={}", name, py_str(get(gate, "status"))));
    }
    out.push(format!("- 四门: {}", gates.join(" / ")));
    let reasons_owned = py_iter(get(verify, "reasons"));
    if !reasons_owned.is_empty() {
        out.push("- 原因:".to_string());
        for reason_item in reasons_owned.iter() {
            out.push(format!(
                "  - `{}` {}：{}",
                py_str(get(reason_item, "code")),
                py_str(get(reason_item, "where")),
                py_str(get(reason_item, "message"))
            ));
        }
    } else {
        out.push("- 原因: （无）".to_string());
    }
    out.push(String::new());

    out.push("## 5. 未检查项".to_string());
    out.push(String::new());
    for item in py_iter(get(verify, "not_checks")) {
        out.push(format!("- `{}`", py_str(&item)));
    }
    out.push(String::new());
    out.push(
        "> 完整性哈希只证明字节未被改动（`tamper_detection_only`），不证明算得对；数值正确性由 `recompute` 的独立求值路径证明。结构安全、规范原文真伪与工程判断不在本册证明范围。"
            .to_string(),
    );
    out.push(String::new());
    out.join("\n")
}

// ---------------------------------------------------------------------------
// Verify document builder and public entry point
// ---------------------------------------------------------------------------

fn tolerance_json() -> JsonValue {
    JsonValue::obj(vec![
        ("abs", JsonValue::Float(TOLERANCE_ABS)),
        ("rel", JsonValue::Float(TOLERANCE_REL)),
    ])
}

fn finite_or_none(value: Option<f64>) -> JsonValue {
    match value {
        Some(f) if f.is_finite() => JsonValue::Float(f),
        _ => JsonValue::Null,
    }
}

fn verify_id(case_id: &str, digest: &str) -> String {
    let hexpart: String = if is_sha256_text(digest) {
        digest.chars().skip(7).take(12).collect()
    } else {
        "0".repeat(12)
    };
    format!("verify:{}@sha256:{}", case_id, hexpart)
}

struct VerifyDocumentInputs<'a> {
    case: &'a JsonValue,
    book: &'a JsonValue,
    derived: &'a Derived,
    contract_errors: &'a [JsonValue],
    stale: bool,
    integrity: &'a IntegrityCheck,
    units: &'a UnitsGate,
    recompute: &'a RecomputeGate,
    clauses: &'a ClausesGate,
    coverage: &'a CoverageGate,
    scenarios: &'a ScenariosGate,
    status_reasons: &'a [JsonValue],
    exit_code: i32,
}

fn build_verify_document(inp: &VerifyDocumentInputs) -> JsonValue {
    let case_id = py_str(get(inp.case, "case_id"));
    let current_hash = case_content_hash(inp.case);
    let case_ref_value = get(inp.book, "case_ref");
    let case_ref = if is_mapping(case_ref_value) {
        case_ref_value
    } else {
        &NULL_VALUE
    };
    let book_case_hash_raw = get(case_ref, "case_content_hash");
    let book_case_hash: String = {
        let text = or_empty(book_case_hash_raw);
        if is_sha256_text(&text) {
            text
        } else {
            current_hash.clone()
        }
    };
    let book_id = match get(inp.book, "book_id").as_str() {
        Some(s) if is_book_id_text(s) => s.to_string(),
        _ => format!("book:{}", case_id),
    };
    let status = get(inp.book, "status");
    let status_at_verify = match status.as_str() {
        Some(s) if STATUSES.contains(&s) => s.to_string(),
        _ => "refused".to_string(),
    };
    let digest = if !inp.integrity.book_hash_actual.is_empty() {
        inp.integrity.book_hash_actual.clone()
    } else {
        ZERO_HASH.to_string()
    };

    let mut reasons: Vec<JsonValue> = Vec::new();
    for error in inp.contract_errors.iter() {
        reasons.push(reason(
            "contract_violation",
            &py_str(get(error, "where")),
            &py_str(get(error, "message")),
        ));
    }
    if inp.stale {
        reasons.push(reason(
            "stale_case",
            "case_ref.case_content_hash",
            &format!(
                "书绑定 case_content_hash={}，当前 case={}；stale，不得复用旧输出",
                py_str(get(case_ref, "case_content_hash")),
                current_hash
            ),
        ));
    }
    if inp.integrity.status != "match" {
        if inp.integrity.book_hash_expected != inp.integrity.book_hash_actual {
            reasons.push(reason(
                "integrity_mismatch",
                "integrity.book_hash",
                &format!(
                    "book_hash 期望 {}，实算 {}",
                    inp.integrity.book_hash_expected, inp.integrity.book_hash_actual
                ),
            ));
        }
        for key in inp.integrity.mismatched_raw.iter() {
            reasons.push(reason(
                "integrity_mismatch",
                &safe_line_key_str(key),
                &format!("line_hash 与字节重算不一致：{}", key),
            ));
        }
    }
    reasons.extend(inp.units.reasons.iter().cloned());
    reasons.extend(inp.recompute.reasons.iter().cloned());
    reasons.extend(inp.clauses.reasons.iter().cloned());
    reasons.extend(inp.coverage.reasons.iter().cloned());
    reasons.extend(inp.scenarios.reasons.iter().cloned());
    reasons.extend(inp.status_reasons.iter().cloned());

    let verdict = if inp.exit_code == 0 {
        "passed"
    } else if inp.exit_code == 1 {
        "failed"
    } else {
        "refused"
    };

    let integrity_status = if inp.integrity.status == "match" || inp.integrity.status == "mismatch"
    {
        inp.integrity.status.clone()
    } else {
        "mismatch".to_string()
    };
    let gate_status = |status: &str| -> String {
        if matches!(status, "pass" | "fail" | "not_run") {
            status.to_string()
        } else {
            "not_run".to_string()
        }
    };
    let recompute_status = if matches!(
        inp.recompute.status.as_str(),
        "match" | "mismatch" | "not_run"
    ) {
        inp.recompute.status.clone()
    } else {
        "not_run".to_string()
    };

    let recompute_rows: Vec<JsonValue> = inp
        .recompute
        .rows
        .iter()
        .map(|row| {
            let intermediates: Vec<JsonValue> = row
                .intermediates_checked
                .iter()
                .filter(|id| is_intermediate_id_text(id))
                .map(|id| JsonValue::str(id.clone()))
                .collect();
            JsonValue::obj(vec![
                ("line_key", JsonValue::str(safe_line_key_str(&row.line_key))),
                ("book_value", finite_or_none(row.book_value)),
                ("recomputed_value", finite_or_none(row.recomputed_value)),
                ("abs_diff", finite_or_none(row.abs_diff)),
                ("rel_diff", finite_or_none(row.rel_diff)),
                ("within_tolerance", JsonValue::Bool(row.within_tolerance)),
                ("intermediates_checked", JsonValue::Array(intermediates)),
            ])
        })
        .collect();
    let recompute_mismatched: Vec<JsonValue> = inp
        .recompute
        .mismatched_line_keys
        .iter()
        .map(|key| JsonValue::str(safe_line_key_str(key)))
        .collect();
    let clause_missing: Vec<JsonValue> = inp
        .clauses
        .missing
        .iter()
        .map(|item| {
            JsonValue::obj(vec![
                (
                    "line_key",
                    JsonValue::str(safe_line_key_str(&item.line_key)),
                ),
                ("code", JsonValue::str(str_or(&item.code, "?"))),
                ("clause", JsonValue::str(str_or(&item.clause, "?"))),
            ])
        })
        .collect();
    let clause_version_mismatch: Vec<JsonValue> = inp
        .clauses
        .version_mismatch
        .iter()
        .map(|item| {
            JsonValue::obj(vec![
                (
                    "line_key",
                    JsonValue::str(safe_line_key_str(&item.line_key)),
                ),
                ("code", JsonValue::str(str_or(&item.code, "?"))),
                ("clause", JsonValue::str(str_or(&item.clause, "?"))),
                (
                    "declared_version",
                    JsonValue::str(str_or(&item.declared_version, "?")),
                ),
                (
                    "found_version",
                    JsonValue::str(str_or(&item.found_version, "?")),
                ),
            ])
        })
        .collect();
    let unverified_numeric_ok: Vec<JsonValue> = inp
        .clauses
        .unverified_numeric_ok
        .iter()
        .map(|key| JsonValue::str(safe_line_key_str(key)))
        .collect();
    let unit_violations: Vec<JsonValue> = inp
        .units
        .violations
        .iter()
        .map(|item| {
            JsonValue::obj(vec![
                (
                    "line_key",
                    JsonValue::str(safe_line_key_str(&item.line_key)),
                ),
                (
                    "node_path",
                    JsonValue::str(str_or(&item.node_path, "unknown")),
                ),
                (
                    "expected_dimension",
                    JsonValue::str(str_or(&item.expected_dimension, "?")),
                ),
                (
                    "found_dimension",
                    JsonValue::str(str_or(&item.found_dimension, "?")),
                ),
            ])
        })
        .collect();
    let safe_section_list = |items: &[String]| -> JsonValue {
        JsonValue::Array(
            items
                .iter()
                .map(|item| JsonValue::str(safe_section(&JsonValue::Str(item.clone()))))
                .collect(),
        )
    };
    let scenario_mismatches: Vec<JsonValue> = inp
        .scenarios
        .mismatches
        .iter()
        .map(|item| {
            JsonValue::obj(vec![
                (
                    "scenario_id",
                    JsonValue::str(safe_section(&JsonValue::Str(item.scenario_id.clone()))),
                ),
                ("expected", JsonValue::str(str_or(&item.expected, "?"))),
                ("observed", JsonValue::str(str_or(&item.observed, "?"))),
            ])
        })
        .collect();

    let summary_pairs: Vec<(String, JsonValue)> = inp
        .derived
        .pairs()
        .into_iter()
        .map(|(name, value)| (name.to_string(), JsonValue::Int(value as i64)))
        .collect();
    let not_checks: Vec<JsonValue> = NOT_CHECKS
        .iter()
        .map(|item| JsonValue::str(*item))
        .collect();

    JsonValue::obj(vec![
        ("schema_version", JsonValue::str(VERIFY_SCHEMA_VERSION)),
        ("verify_id", JsonValue::str(verify_id(&case_id, &digest))),
        (
            "book_ref",
            JsonValue::obj(vec![
                ("book_id", JsonValue::str(book_id)),
                ("book_hash", JsonValue::str(safe_hash_str(&digest))),
                ("status_at_verify", JsonValue::str(status_at_verify)),
            ]),
        ),
        (
            "case_ref",
            JsonValue::obj(vec![
                ("case_id", get(inp.case, "case_id").clone()),
                (
                    "case_content_hash",
                    JsonValue::str(safe_hash_str(&book_case_hash)),
                ),
                (
                    "current_case_hash",
                    JsonValue::str(safe_hash_str(&current_hash)),
                ),
            ]),
        ),
        (
            "verifier",
            JsonValue::obj(vec![
                ("version", JsonValue::str(VERIFIER_VERSION)),
                ("method", JsonValue::str("independent_evaluator")),
                ("tolerance", tolerance_json()),
                ("trusted_book_numbers", JsonValue::Bool(false)),
            ]),
        ),
        (
            "integrity",
            JsonValue::obj(vec![
                ("status", JsonValue::str(integrity_status)),
                (
                    "book_hash_expected",
                    JsonValue::str(safe_hash_str(&inp.integrity.book_hash_expected)),
                ),
                (
                    "book_hash_actual",
                    JsonValue::str(safe_hash_str(&inp.integrity.book_hash_actual)),
                ),
                (
                    "lines_checked",
                    JsonValue::Int(inp.integrity.lines_checked as i64),
                ),
                (
                    "mismatched_line_keys",
                    JsonValue::Array(
                        inp.integrity
                            .mismatched_line_keys
                            .iter()
                            .map(|key| JsonValue::str(safe_line_key_str(key)))
                            .collect(),
                    ),
                ),
                ("scope", JsonValue::str("tamper_detection_only")),
            ]),
        ),
        (
            "recompute",
            JsonValue::obj(vec![
                ("status", JsonValue::str(recompute_status)),
                (
                    "lines_checked",
                    JsonValue::Int(inp.recompute.lines_checked as i64),
                ),
                ("tolerance", tolerance_json()),
                ("rows", JsonValue::Array(recompute_rows)),
                (
                    "mismatched_line_keys",
                    JsonValue::Array(recompute_mismatched),
                ),
            ]),
        ),
        (
            "clauses",
            JsonValue::obj(vec![
                ("status", JsonValue::str(gate_status(&inp.clauses.status))),
                (
                    "lines_checked",
                    JsonValue::Int(inp.clauses.lines_checked as i64),
                ),
                ("missing", JsonValue::Array(clause_missing)),
                (
                    "version_mismatch",
                    JsonValue::Array(clause_version_mismatch),
                ),
                (
                    "unverified_numeric_ok",
                    JsonValue::Array(unverified_numeric_ok),
                ),
            ]),
        ),
        (
            "units",
            JsonValue::obj(vec![
                ("status", JsonValue::str(gate_status(&inp.units.status))),
                (
                    "lines_checked",
                    JsonValue::Int(inp.units.lines_checked as i64),
                ),
                ("violations", JsonValue::Array(unit_violations)),
            ]),
        ),
        (
            "coverage",
            JsonValue::obj(vec![
                ("status", JsonValue::str(gate_status(&inp.coverage.status))),
                (
                    "requested_sections",
                    safe_section_list(&inp.coverage.requested_sections),
                ),
                (
                    "produced_sections",
                    safe_section_list(&inp.coverage.produced_sections),
                ),
                (
                    "missing_sections",
                    safe_section_list(&inp.coverage.missing_sections),
                ),
            ]),
        ),
        (
            "scenarios",
            JsonValue::obj(vec![
                ("status", JsonValue::str(gate_status(&inp.scenarios.status))),
                (
                    "governing_expected",
                    safe_section_list(&inp.scenarios.governing_expected),
                ),
                (
                    "governing_observed",
                    safe_section_list(&inp.scenarios.governing_observed),
                ),
                ("mismatches", JsonValue::Array(scenario_mismatches)),
            ]),
        ),
        ("summary", JsonValue::Object(summary_pairs)),
        ("verdict", JsonValue::str(verdict)),
        ("exit_code", JsonValue::Int(inp.exit_code as i64)),
        ("reasons", JsonValue::Array(reasons)),
        ("not_checks", JsonValue::Array(not_checks)),
    ])
}

/// Outcome of one independent re-verification.
#[derive(Debug, Clone)]
pub struct VerifyOutcome {
    pub exit_code: i32,
    pub verify: JsonValue,
    pub final_book: Option<JsonValue>,
    /// Published markdown (`""` when nothing is published).
    pub markdown: String,
}

/// Legacy `verify_case(case, book, data, load_errors=())`.
pub fn verify_case(
    case: &JsonValue,
    book: &JsonValue,
    data: Option<&JsonValue>,
    load_errors: &[JsonValue],
) -> VerifyOutcome {
    let case_id_value = get(case, "case_id");
    let case_id = py_str(case_id_value);
    let mut contract_errors: Vec<JsonValue> = load_errors.to_vec();
    if let Some(data) = data {
        let data_version = get(data, "version");
        let module_version = get(get(case, "module"), "version");
        if !py_eq(data_version, module_version) {
            contract_errors.push(JsonValue::obj(vec![
                ("where", JsonValue::str("module.version")),
                (
                    "message",
                    JsonValue::str(format!(
                        "case 钉死器官版本 {}，data 版本 {}；不得静默换算法",
                        py_str(module_version),
                        py_str(data_version)
                    )),
                ),
            ]));
        }
    }

    let lines: Vec<&JsonValue> = match get(book, "lines").as_array() {
        Some(items) => items.iter().filter(|line| is_mapping(line)).collect(),
        None => Vec::new(),
    };
    contract_errors.extend(check_book_shape(book, case, &lines));

    let case_ref_value = get(book, "case_ref");
    let case_ref = if is_mapping(case_ref_value) {
        case_ref_value
    } else {
        &NULL_VALUE
    };
    if !py_eq(get(case_ref, "case_id"), case_id_value) {
        contract_errors.push(JsonValue::obj(vec![
            ("where", JsonValue::str("book.case_ref.case_id")),
            (
                "message",
                JsonValue::str(format!(
                    "书绑定算例 {}，不是当前算例 {}",
                    jrepr(get(case_ref, "case_id")),
                    jrepr(case_id_value)
                )),
            ),
        ]));
    }
    let current_hash = case_content_hash(case);
    let book_case_hash = get(case_ref, "case_content_hash");
    if !is_sha256_text(&or_empty(book_case_hash)) {
        contract_errors.push(JsonValue::obj(vec![
            ("where", JsonValue::str("book.case_ref.case_content_hash")),
            (
                "message",
                JsonValue::str("case_content_hash 缺失或不是 sha256"),
            ),
        ]));
    }
    let stale = !py_eq(book_case_hash, &JsonValue::Str(current_hash.clone()));

    let integrity = integrity_check(book, &lines);
    let derived = count_lines(&lines);

    let mut clauses = clause_gate(case, data, &lines);
    let coverage = coverage_gate(case, book, &lines);

    let mut evaluations: BTreeMap<String, LineEval> = BTreeMap::new();
    let mut units = UnitsGate {
        status: "not_run".to_string(),
        lines_checked: 0,
        violations: Vec::new(),
        reasons: Vec::new(),
    };
    let mut recompute = not_run_recompute();
    if let Some(data) = data {
        if contract_errors.is_empty() && !stale {
            let outcome = evaluate_lines(case, data, &lines);
            evaluations = outcome.evaluations;
            if !outcome.contract_errors.is_empty() {
                contract_errors.extend(outcome.contract_errors);
            }
            units = units_gate(&evaluations);
            if units.status == "pass" && contract_errors.is_empty() {
                recompute = recompute_gate(&evaluations, &lines);
            } else {
                recompute = not_run_recompute();
            }
        }
    } else {
        clauses = ClausesGate::not_run();
    }
    let recompute_ran = recompute.status == "match" || recompute.status == "mismatch";
    let scenarios = scenario_gate(case, book, &lines, &evaluations, recompute_ran);

    let status_value = get(book, "status");
    let mut status_reasons: Vec<JsonValue> = Vec::new();
    let rejected_lines: Vec<&JsonValue> = lines
        .iter()
        .copied()
        .filter(|line| get(line, "verdict").as_str() == Some("rejected"))
        .collect();
    let blocked_lines: Vec<&JsonValue> = lines
        .iter()
        .copied()
        .filter(|line| get(line, "verdict").as_str() == Some("blocked"))
        .collect();
    match status_value.as_str() {
        Some("failed") => {
            if let Some(first) = rejected_lines.first() {
                status_reasons.push(reason_v(
                    "line_rejected",
                    get(first, "line_key"),
                    "book.status=failed；存在 rejected 计算行",
                ));
            }
            if let Some(first) = blocked_lines.first() {
                status_reasons.push(reason_v(
                    "line_blocked",
                    get(first, "line_key"),
                    "book.status=failed；存在 blocked 计算行",
                ));
            }
        }
        Some("refused") => {
            status_reasons.push(reason("line_blocked", "book.status", "book.status=refused"));
        }
        _ => {}
    }
    let gate_failed = stale
        || integrity.status != "match"
        || units.status == "fail"
        || recompute.status == "mismatch"
        || clauses.status == "fail"
        || coverage.status == "fail"
        || scenarios.status == "fail"
        || !status_reasons.is_empty();
    let exit_code = if !contract_errors.is_empty() {
        EXIT_CONTRACT
    } else if gate_failed {
        EXIT_BLOCKED
    } else {
        EXIT_OK
    };

    let mut verify = build_verify_document(&VerifyDocumentInputs {
        case,
        book,
        derived: &derived,
        contract_errors: &contract_errors,
        stale,
        integrity: &integrity,
        units: &units,
        recompute: &recompute,
        clauses: &clauses,
        coverage: &coverage,
        scenarios: &scenarios,
        status_reasons: &status_reasons,
        exit_code,
    });

    let all_gates_pass = [
        clauses.status.as_str(),
        units.status.as_str(),
        coverage.status.as_str(),
        scenarios.status.as_str(),
    ]
    .iter()
    .all(|status| *status == "pass");
    let can_publish = exit_code == EXIT_OK
        && matches!(status_value.as_str(), Some("computed") | Some("verified"))
        && derived.rejected == 0
        && derived.blocked == 0
        && integrity.status == "match"
        && recompute.status == "match"
        && all_gates_pass
        && contract_errors.is_empty()
        && !stale;
    if can_publish {
        let mut final_book = book.clone();
        final_book.set("status", JsonValue::str("verified"));
        let final_hash = python_book_hash(&final_book).unwrap_or_else(|| book_hash(&final_book));
        if let JsonValue::Object(pairs) = &mut final_book {
            if let Some((_, JsonValue::Object(integrity_pairs))) =
                pairs.iter_mut().find(|(key, _)| key == "integrity")
            {
                if let Some(slot) = integrity_pairs
                    .iter_mut()
                    .find(|(key, _)| key == "book_hash")
                {
                    slot.1 = JsonValue::str(final_hash.clone());
                } else {
                    integrity_pairs
                        .push(("book_hash".to_string(), JsonValue::str(final_hash.clone())));
                }
            }
        }
        if let JsonValue::Object(pairs) = &mut verify {
            if let Some((_, JsonValue::Object(ref_pairs))) =
                pairs.iter_mut().find(|(key, _)| key == "book_ref")
            {
                if let Some(slot) = ref_pairs.iter_mut().find(|(key, _)| key == "book_hash") {
                    slot.1 = JsonValue::str(final_hash.clone());
                }
                if let Some(slot) = ref_pairs
                    .iter_mut()
                    .find(|(key, _)| key == "status_at_verify")
                {
                    slot.1 = status_value.clone();
                }
            }
            if let Some(slot) = pairs.iter_mut().find(|(key, _)| key == "verify_id") {
                slot.1 = JsonValue::str(verify_id(&case_id, &final_hash));
            }
        }
        let markdown = render_markdown(case, &final_book, &verify);
        return VerifyOutcome {
            exit_code: EXIT_OK,
            verify,
            final_book: Some(final_book),
            markdown,
        };
    }

    VerifyOutcome {
        exit_code,
        verify,
        final_book: None,
        markdown: String::new(),
    }
}
