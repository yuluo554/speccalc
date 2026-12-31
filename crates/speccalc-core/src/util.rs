//! Small shared helpers used by the speccalc organs and workflow modules.
//!
//! These mirror the tiny validation helpers every legacy engine defines for
//! itself (`_require`, `_text`, `_number`, ...) so messages stay byte-identical.

use organ_core::exit::OrganError;
use organ_core::json::{py_float_repr, py_repr_str, py_str, JsonValue};

/// `ValueError(...)` -> exit 2 with the legacy `输入不合法：` prefix.
pub fn ve(message: impl Into<String>) -> OrganError {
    OrganError::value_error(message)
}

/// `ContractError(...)` -> exit 3.
pub fn contract(message: impl Into<String>) -> OrganError {
    OrganError::contract_error(message)
}

pub fn is_mapping(value: &JsonValue) -> bool {
    matches!(value, JsonValue::Object(_))
}

/// `mapping.get(key, default)` for a possibly non-object value.
pub fn get<'a>(value: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    value.get(key)
}

/// `value.get(key)` where `None` and `Null` are the same thing.
pub fn get_opt<'a>(value: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    match value.get(key) {
        None | Some(JsonValue::Null) => None,
        Some(v) => Some(v),
    }
}

/// `mapping.get(key) or default_object`: non-empty object or empty object.
pub fn object_or_empty(value: Option<&JsonValue>) -> Vec<(String, JsonValue)> {
    match value {
        Some(JsonValue::Object(pairs)) => pairs.clone(),
        _ => Vec::new(),
    }
}

/// Python `r` (`repr`) for a `JsonValue`.
pub fn repr(value: &JsonValue) -> String {
    match value {
        JsonValue::Str(s) => py_repr_str(s),
        other => other.py_repr(),
    }
}

/// Python `str(value)`.
pub fn pystr(value: &JsonValue) -> String {
    py_str(value)
}

/// Python `"%s" % value` for errors that printed `value` directly (not repr).
pub fn float_text(value: f64) -> String {
    py_float_repr(value)
}

/// Python: `isinstance(v, bool) or not isinstance(v, (int, float))` -> message
/// with `%r` of the raw value.
pub fn number_or_repr_error(where_: &str, value: &JsonValue) -> OrganError {
    ve(format!("{} 必须是数值：{}", where_, repr(value)))
}

/// `_number` shared by engines with the message `%s 必须是数值：%r` and the
/// finite check `%s 必须是有限数值：%r` (with the *float* repr, like Python).
pub fn number(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    let n = match value {
        JsonValue::Int(i) => *i as f64,
        JsonValue::Float(f) => *f,
        other => return Err(number_or_repr_error(where_, other)),
    };
    if !n.is_finite() {
        return Err(ve(format!("{} 必须是有限数值：{}", where_, float_text(n))));
    }
    Ok(n)
}

/// `_text`: `value is None or not str(value).strip()` -> `%s 不能为空`.
pub fn text(value: &JsonValue, where_: &str) -> Result<String, OrganError> {
    if value.is_null() {
        return Err(ve(format!("{} 不能为空", where_)));
    }
    let s = pystr(value);
    if s.trim().is_empty() {
        return Err(ve(format!("{} 不能为空", where_)));
    }
    Ok(s)
}

/// `mapping.get(key) or ""` -> Python str.
pub fn str_or_empty(value: Option<&JsonValue>) -> String {
    match value {
        Some(v) if v.truthy() => pystr(v),
        _ => String::new(),
    }
}

/// Python truthiness of `dict.get(key)` (`None` when absent).
pub fn truthy(value: Option<&JsonValue>) -> bool {
    match value {
        Some(v) => v.truthy(),
        None => false,
    }
}

/// Python `%r` of a JSON list of strings: `['a', 'b']`.
pub fn repr_str_list(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| py_repr_str(s)).collect();
    format!("[{}]", parts.join(", "))
}

/// Python `%r` of a JSON list of numbers/values.
pub fn repr_value_list(items: &[JsonValue]) -> String {
    let parts: Vec<String> = items.iter().map(repr).collect();
    format!("[{}]", parts.join(", "))
}

/// Python `str.strip()` approximation used by the engines: Unicode whitespace
/// plus the ASCII control characters Python treats as whitespace.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

pub fn is_py_space(c: char) -> bool {
    c.is_whitespace() || (''..='').contains(&c)
}

/// Look up a required key: `mapping[key]` with the legacy `_require` messages.
pub fn require<'a>(
    mapping: &'a JsonValue,
    key: &str,
    where_: &str,
) -> Result<&'a JsonValue, OrganError> {
    if !is_mapping(mapping) {
        return Err(ve(format!("{} 必须是对象", where_)));
    }
    match mapping.get(key) {
        Some(v) if !v.is_null() => Ok(v),
        _ => Err(ve(format!("{} 缺少必填字段：{}", where_, key))),
    }
}

/// Variant used by excavation-monitor: only `key not in mapping` is missing.
pub fn require_present<'a>(
    mapping: &'a JsonValue,
    key: &str,
    where_: &str,
) -> Result<&'a JsonValue, OrganError> {
    if !is_mapping(mapping) {
        return Err(ve(format!("{} 必须是对象", where_)));
    }
    match mapping.get(key) {
        Some(v) => Ok(v),
        None => Err(ve(format!("{} 缺少必填字段：{}", where_, key))),
    }
}

/// Python `"%.<digits>f" % value` then `.rstrip("0").rstrip(".")`
/// (what speccalc's `_fmt` helpers do).
pub fn fmt_strip(value: f64, digits: usize) -> String {
    let s = organ_core::num::py_format_fixed(value, digits);
    let s = s.trim_end_matches('0');
    let s = s.trim_end_matches('.');
    s.to_string()
}
