//! Calculation-book domain layer: 1:1 port of \`src/speccalc/core/book.py\`.
//!
//! Pure domain logic: consumes/returns \`JsonValue\` only, never touches files and
//! never calls an organ. Hashing follows the legacy contract:
//! \`sha256(NFC(json.dumps(value, ensure_ascii=False, sort_keys=True,
//! separators=(",", ":"))))\`.

use crate::util::{contract, is_mapping, ve};
use organ_core::exit::{OrganError, EXIT_BLOCKED};
use organ_core::json::{format_float_python, py_repr_str, py_str, write_py_string, JsonValue};
use organ_core::ledger::Record;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

pub const CASE_SCHEMA_VERSION: &str = "speccalc.r2.case/1";
pub const BOOK_SCHEMA_VERSION: &str = "speccalc.r2.book/1";

pub const SUPPORTED_SLUG: &str = "formwork-scaffold";
pub const SUPPORTED_SLUGS: [&str; 2] = ["formwork-scaffold", "member-strengthening"];
pub const SUPPORTED_SECTION: &str = "M-1";
pub const SUPPORTED_SCENARIO: &str = "C1";
pub const SUPPORTED_MODULES: [&str; 1] = ["M-1"];

/// Ordered alias map: source card param id -> case param id.
pub const MEMBER_PARAM_ALIASES: [(&str, &str); 14] = [
    ("b", "b_width"),
    ("h", "h_depth"),
    ("fc", "fc_design"),
    ("As", "as_rebar"),
    ("fy", "fy_rebar"),
    ("Afe", "afe_cfrp"),
    ("Ecf", "ecf_cfrp"),
    ("M0", "m0_preload"),
    ("M", "m_design"),
    ("ff", "ff_cfrp"),
    ("ef", "ef_cfrp"),
    ("as", "as_cover"),
    ("xi_b", "xi_b"),
    ("Es", "es_rebar"),
];

pub fn member_required_params() -> Vec<&'static str> {
    MEMBER_PARAM_ALIASES.iter().map(|(_, v)| *v).collect()
}

pub const MEMBER_SECTIONS: [(&str, &str); 2] = [("CF-1", "check"), ("CF-2", "narrative")];
pub const MEMBER_MODULE: &str = "cfrp_beam_flexure";

pub const DIMENSIONS: [&str; 9] = [
    "length",
    "area",
    "force",
    "stress",
    "moment",
    "line_load",
    "surface_load",
    "ratio",
    "count",
];

pub fn dimension_unit(d: &str) -> Option<&'static str> {
    match d {
        "length" => Some("mm"),
        "area" => Some("mm2"),
        "force" => Some("kN"),
        "stress" => Some("N/mm2"),
        "moment" => Some("kN.m"),
        "line_load" => Some("kN/m"),
        "surface_load" => Some("kN/m2"),
        "ratio" => Some("-"),
        "count" => Some("-"),
        _ => None,
    }
}

pub fn dimension_units_json() -> JsonValue {
    JsonValue::obj(
        DIMENSIONS
            .iter()
            .map(|d| (*d, JsonValue::str(dimension_unit(d).unwrap())))
            .collect(),
    )
}

pub const MEMBER_SCENARIO_SECTION_SUFFIX: [(&str, &str); 2] = [("CF-1", "CF1"), ("CF-2", "CF2")];

pub const M1_REQUIRED_PARAMS: [&str; 13] = [
    "build_height",
    "step",
    "long_spacing",
    "cross_spacing",
    "rows",
    "wall_tie",
    "pipe_spec",
    "gk_struct",
    "board_load",
    "board_layers",
    "rail_load",
    "safety_net_load",
    "live_load",
];

/// \`BookDeliveryFailed\` (rc 1) — delivery refused, no half book written.
pub fn delivery_failed(message: impl Into<String>) -> OrganError {
    OrganError::new(EXIT_BLOCKED, "BookDeliveryFailed", message)
}

pub fn is_delivery_failed(err: &OrganError) -> bool {
    err.name == "BookDeliveryFailed"
}

// ---------------------------------------------------------------------------
// Deterministic JSON / hashing
// ---------------------------------------------------------------------------

fn write_canonical(out: &mut String, value: &JsonValue) {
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
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(out, item);
            }
            out.push(']');
        }
        JsonValue::Object(pairs) => {
            // sort_keys=True: Python sorts by str comparison (code point order)
            let mut sorted: Vec<&(String, JsonValue)> = pairs.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (i, (k, v)) in sorted.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_py_string(out, k);
                out.push(':');
                write_canonical(out, v);
            }
            out.push('}');
        }
    }
}

/// \`canonical_json\`: UTF-8, NFC, sorted keys, no whitespace.
pub fn canonical_json(data: &JsonValue) -> String {
    let mut out = String::new();
    write_canonical(&mut out, data);
    out.nfc().collect()
}

pub fn sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest.iter() {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

pub fn case_content_hash(case: &JsonValue) -> String {
    format!("sha256:{}", sha256_hex(&canonical_json(case)))
}

pub fn line_hash(line: &JsonValue) -> String {
    sha256_hex(&canonical_json(line))
}

/// Contract §3.3: \`lines\` (sorted by line_key) + \`sections\` + \`summary\` + \`scenarios\`.
pub fn book_hash(book: &JsonValue) -> String {
    let mut lines: Vec<JsonValue> = book
        .get("lines")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    lines.sort_by(|a, b| {
        py_str(a.get("line_key").unwrap_or(&JsonValue::Null))
            .cmp(&py_str(b.get("line_key").unwrap_or(&JsonValue::Null)))
    });
    let payload = JsonValue::obj(vec![
        ("lines", JsonValue::Array(lines)),
        (
            "sections",
            book.get("sections").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "summary",
            book.get("summary").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "scenarios",
            book.get("scenarios").cloned().unwrap_or(JsonValue::Null),
        ),
    ]);
    format!("sha256:{}", sha256_hex(&canonical_json(&payload)))
}

// ---------------------------------------------------------------------------
// Small Python-compatible helpers
// ---------------------------------------------------------------------------

fn fail<T>(message: impl Into<String>) -> Result<T, OrganError> {
    Err(ve(message))
}

/// Python \`re.match\` with a \`$\` anchor: like a full match that also accepts a
/// single trailing newline.
fn fullmatch(text: &str, pred: impl Fn(&str) -> bool) -> bool {
    if pred(text) {
        return true;
    }
    match text.strip_suffix('\n') {
        Some(stripped) => pred(stripped),
        None => false,
    }
}

pub fn is_case_id_re(name: &str) -> bool {
    fullmatch(name, |s| {
        let b = s.as_bytes();
        if b.len() < 3 || b.len() > 64 {
            return false;
        }
        if !(b[0].is_ascii_alphanumeric()) {
            return false;
        }
        b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    })
}

pub fn is_param_id_re(name: &str) -> bool {
    fullmatch(name, |s| {
        let b = s.as_bytes();
        if b.len() < 2 || b.len() > 64 {
            return false;
        }
        if !(b[0].is_ascii_lowercase()) {
            return false;
        }
        b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
    })
}

pub fn is_section_re(name: &str) -> bool {
    fullmatch(name, |s| {
        let b = s.as_bytes();
        if b.is_empty() || b.len() > 16 {
            return false;
        }
        if !b[0].is_ascii_uppercase() {
            return false;
        }
        b[1..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'-')
    })
}

pub fn is_semver_re(name: &str) -> bool {
    fullmatch(name, |s| {
        let parts: Vec<&str> = s.split('.').collect();
        parts.len() == 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.as_bytes().iter().all(|c| c.is_ascii_digit()))
    })
}

fn is_reserved_stem(name: &str) -> bool {
    let upper = name.to_uppercase();
    let stem = upper
        .split('@')
        .next()
        .unwrap_or("")
        .split('.')
        .next()
        .unwrap_or("");
    let reserved: Vec<String> = ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .map(|s| s.to_string())
        .chain((1..10).map(|i| format!("COM{}", i)))
        .chain((1..10).map(|i| format!("LPT{}", i)))
        .collect();
    reserved.iter().any(|r| r == stem)
}

fn validate_case_id(name: Option<&JsonValue>, where_: &str) -> Result<String, OrganError> {
    let value = match name {
        Some(JsonValue::Str(s)) => s.clone(),
        other => {
            return fail(format!(
                "{} 非法（要求 ^[A-Za-z0-9][A-Za-z0-9._-]{{2,63}}$）：{}",
                where_,
                other.cloned().unwrap_or(JsonValue::Null).py_repr()
            ));
        }
    };
    if !is_case_id_re(&value) {
        return fail(format!(
            "{} 非法（要求 ^[A-Za-z0-9][A-Za-z0-9._-]{{2,63}}$）：{}",
            where_,
            py_repr_str(&value)
        ));
    }
    if is_reserved_stem(&value) {
        return fail(format!(
            "{} 是 Windows 保留设备名：{}",
            where_,
            py_repr_str(&value)
        ));
    }
    Ok(value)
}

fn is_bool_or_non_number(value: &JsonValue) -> bool {
    !matches!(
        value,
        JsonValue::Int(_) | JsonValue::Float(_) | JsonValue::BigInt(_)
    )
}

fn finite_number(value: &JsonValue, where_: &str) -> Result<f64, OrganError> {
    if is_bool_or_non_number(value) {
        return fail(format!("{} 必须是数值：{}", where_, value.py_repr()));
    }
    let number = match value {
        JsonValue::Int(i) => *i as f64,
        JsonValue::BigInt(s) => s.parse::<f64>().unwrap_or(f64::NAN),
        JsonValue::Float(f) => *f,
        _ => unreachable!(),
    };
    if !number.is_finite() {
        return fail(format!("{} 必须是有限数值：{}", where_, value.py_repr()));
    }
    Ok(number)
}

fn require_mapping<'a>(
    value: Option<&'a JsonValue>,
    where_: &str,
) -> Result<&'a JsonValue, OrganError> {
    match value {
        Some(v) if is_mapping(v) => Ok(v),
        _ => fail(format!("{} 必须是对象", where_)),
    }
}

fn require_list<'a>(
    value: Option<&'a JsonValue>,
    where_: &str,
    minimum: usize,
) -> Result<&'a Vec<JsonValue>, OrganError> {
    match value {
        Some(JsonValue::Array(items)) if items.len() >= minimum => Ok(items),
        _ => fail(format!("{} 必须是至少 {} 项的数组", where_, minimum)),
    }
}

fn scenario_sections(scenario_id: &str) -> Vec<(&'static str, String)> {
    MEMBER_SCENARIO_SECTION_SUFFIX
        .iter()
        .map(|(base, suffix)| (*base, format!("{}-{}", scenario_id, suffix)))
        .collect()
}

fn is_legacy_member_layout(sections: &[JsonValue]) -> bool {
    let ids: Vec<&str> = sections
        .iter()
        .filter(|s| is_mapping(s))
        .map(|s| {
            s.get("section_id")
                .and_then(|v| v.as_str())
                .unwrap_or("__missing__")
        })
        .collect();
    ids == MEMBER_SECTIONS
        .iter()
        .map(|(k, _)| *k)
        .collect::<Vec<&str>>()
}

fn validate_member_scenarios(
    scenarios: &[JsonValue],
    param_by_id: &JsonValue,
) -> Result<(), OrganError> {
    let mut seen: Vec<String> = Vec::new();
    let mut active = 0usize;
    for (index, scenario) in scenarios.iter().enumerate() {
        let idx_where = format!("scenarios[{}]", index);
        require_mapping(Some(scenario), &idx_where)?;
        let scenario_id = scenario.get("scenario_id");
        let sid = match scenario_id {
            Some(JsonValue::Str(s)) if is_section_re(s) => s.clone(),
            other => {
                return fail(format!(
                    "scenarios[{}].scenario_id 非法：{}",
                    index,
                    other.cloned().unwrap_or(JsonValue::Null).py_repr()
                ))
            }
        };
        if seen.contains(&sid) {
            return fail(format!("scenarios.scenario_id 重复：{}", sid));
        }
        seen.push(sid.clone());
        for (_, derived) in scenario_sections(&sid) {
            if !is_section_re(&derived) {
                return fail(format!(
                    "scenarios[{}].scenario_id 过长，派生章节 ID 非法：{}",
                    sid,
                    py_repr_str(&derived)
                ));
            }
        }
        match scenario.get("label") {
            Some(JsonValue::Str(label)) if !label.trim().is_empty() => {}
            _ => return fail(format!("scenarios[{}].label 不得为空", sid)),
        }
        match scenario.get("active") {
            Some(JsonValue::Bool(_)) => {}
            _ => return fail(format!("scenarios[{}].active 必须是布尔值", sid)),
        }
        if let Some(overrides) = scenario.get("overrides") {
            if !overrides.is_null() {
                require_mapping(Some(overrides), &format!("scenarios[{}].overrides", sid))?;
                let pairs = overrides.as_object().unwrap();
                if pairs.is_empty() {
                    return fail(format!("scenarios[{}].overrides 不得为空", sid));
                }
                for (param_id, value) in pairs {
                    let param = param_by_id.get(param_id);
                    let param = match param {
                        Some(p) => p,
                        None => {
                            return fail(format!(
                                "scenarios[{}].overrides 覆盖未声明参数：{}",
                                sid,
                                py_repr_str(param_id)
                            ))
                        }
                    };
                    if param.get("type").and_then(|v| v.as_str()) == Some("quantity") {
                        finite_number(
                            value,
                            &format!("scenarios[{}].overrides[{}]", sid, param_id),
                        )?;
                    } else {
                        let allowed = param
                            .get("allowed_values")
                            .and_then(|v| v.as_array())
                            .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<&str>>())
                            .unwrap_or_default();
                        match value {
                            JsonValue::Str(s) if allowed.contains(&s.as_str()) => {}
                            _ => {
                                return fail(format!(
                                    "scenarios[{}].overrides[{}] 必须是 allowed_values 中的字符串",
                                    sid, param_id
                                ))
                            }
                        }
                    }
                }
            }
        }
        if scenario.get("active") == Some(&JsonValue::Bool(true)) {
            active += 1;
        }
    }
    if active == 0 {
        return fail("case.scenarios 至少要有 1 个 active 工况");
    }
    Ok(())
}

fn validate_member_section_entry(
    section: &JsonValue,
    index: usize,
    expected_kind: &str,
    expected_id: &str,
) -> Result<(), OrganError> {
    require_mapping(Some(section), &format!("sections[{}]", index))?;
    let section_id = section.get("section_id");
    let sid = match section_id {
        Some(JsonValue::Str(s)) if is_section_re(s) => s.clone(),
        other => {
            return fail(format!(
                "sections[{}].section_id 非法：{}",
                index,
                other.cloned().unwrap_or(JsonValue::Null).py_repr()
            ))
        }
    };
    if sid != expected_id {
        return fail(format!(
            "sections[{}].section_id 必须为 {}，得到 {}",
            index,
            expected_id,
            py_repr_str(&sid)
        ));
    }
    if section.get("kind").and_then(|v| v.as_str()) != Some(expected_kind) {
        return fail(format!(
            "章节 {} kind 必须为 {}",
            expected_id, expected_kind
        ));
    }
    match section.get("title") {
        Some(JsonValue::Str(t)) if !t.trim().is_empty() => {}
        _ => return fail(format!("sections[{}].title 不得为空", index)),
    }
    Ok(())
}

fn validate_legacy_member_sections(
    sections: &[JsonValue],
    scenarios: &[JsonValue],
) -> Result<(), OrganError> {
    if scenarios.len() != 1 {
        return fail(format!(
            "单工况 CF 章节必须恰有 1 个工况（C1），得到 {} 个",
            scenarios.len()
        ));
    }
    let scenario = require_mapping(Some(&scenarios[0]), "scenarios[0]")?;
    if scenario.get("scenario_id").and_then(|v| v.as_str()) != Some(SUPPORTED_SCENARIO) {
        return fail(format!(
            "本切片只支持工况 {}，得到 {}",
            SUPPORTED_SCENARIO,
            scenario
                .get("scenario_id")
                .cloned()
                .unwrap_or(JsonValue::Null)
                .py_repr()
        ));
    }
    if scenario.get("active") != Some(&JsonValue::Bool(true)) {
        return fail(format!("工况 {} 必须 active=true", SUPPORTED_SCENARIO));
    }
    if scenario
        .get("overrides")
        .map(|v| v.truthy())
        .unwrap_or(false)
    {
        return fail("单工况 CF 章节不支持工况 overrides");
    }
    if sections.len() != MEMBER_SECTIONS.len() {
        return fail(format!(
            "member-strengthening 必须恰有 {} 个章节（CF-1/CF-2），得到 {} 个",
            MEMBER_SECTIONS.len(),
            sections.len()
        ));
    }
    let mut seen: Vec<String> = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        require_mapping(Some(section), &format!("sections[{}]", index))?;
        let section_id = section.get("section_id");
        let sid = match section_id {
            Some(JsonValue::Str(s)) if MEMBER_SECTIONS.iter().any(|(k, _)| k == s) => s.clone(),
            other => {
                return fail(format!(
                    "本切片只支持章节 CF-1/CF-2，得到 {}",
                    other.cloned().unwrap_or(JsonValue::Null).py_repr()
                ))
            }
        };
        if seen.contains(&sid) {
            return fail(format!("sections.section_id 重复：{}", sid));
        }
        seen.push(sid.clone());
        let expected_kind = MEMBER_SECTIONS.iter().find(|(k, _)| *k == sid).unwrap().1;
        validate_member_section_entry(section, index, expected_kind, &sid)?;
    }
    let mut sorted_seen = seen.clone();
    sorted_seen.sort();
    let mut expected: Vec<String> = MEMBER_SECTIONS.iter().map(|(k, _)| k.to_string()).collect();
    expected.sort();
    if sorted_seen != expected {
        return fail("member-strengthening 章节必须为 CF-1 与 CF-2");
    }
    Ok(())
}

fn validate_member_scenario_sections(
    sections: &[JsonValue],
    scenarios: &[JsonValue],
) -> Result<(), OrganError> {
    let mut expected: Vec<(String, &'static str)> = Vec::new();
    for scenario in scenarios {
        let scenario_id = scenario
            .get("scenario_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        for (base, kind) in MEMBER_SECTIONS {
            expected.push((
                format!(
                    "{}-{}",
                    scenario_id,
                    MEMBER_SCENARIO_SECTION_SUFFIX
                        .iter()
                        .find(|(b, _)| *b == base)
                        .unwrap()
                        .1
                ),
                kind,
            ));
        }
    }
    if sections.len() != expected.len() {
        return fail(format!(
            "多工况 case 必须恰有 {} 个章节（每工况 CF1+CF2），得到 {} 个",
            expected.len(),
            sections.len()
        ));
    }
    for (index, (section, (expected_id, expected_kind))) in
        sections.iter().zip(expected.iter()).enumerate()
    {
        validate_member_section_entry(section, index, expected_kind, expected_id)?;
    }
    Ok(())
}

/// R2.1a minimal input gate (full JSON Schema is validated by tests separately).
pub fn validate_case(case: &JsonValue) -> Result<(), OrganError> {
    require_mapping(Some(case), "calculation-case")?;
    if case.get("schema_version").and_then(|v| v.as_str()) != Some(CASE_SCHEMA_VERSION) {
        return fail(format!(
            "case.schema_version 必须为 {}",
            CASE_SCHEMA_VERSION
        ));
    }
    validate_case_id(case.get("case_id"), "case.case_id")?;

    let discipline = match case.get("discipline").and_then(|v| v.as_str()) {
        Some(d) if SUPPORTED_SLUGS.contains(&d) => d.to_string(),
        _ => {
            return fail(format!(
                "本切片只支持 discipline={}，得到 {}",
                SUPPORTED_SLUGS.join("/"),
                case.get("discipline")
                    .cloned()
                    .unwrap_or(JsonValue::Null)
                    .py_repr()
            ))
        }
    };
    let module = require_mapping(case.get("module"), "case.module")?;
    if module.get("slug").and_then(|v| v.as_str()) != Some(discipline.as_str()) {
        return fail("case.module.slug 必须等于 discipline");
    }
    let version = module.get("version");
    match version {
        Some(JsonValue::Str(v)) if is_semver_re(v) => {}
        other => {
            return fail(format!(
                "case.module.version 必须是 semver：{}",
                other.cloned().unwrap_or(JsonValue::Null).py_repr()
            ))
        }
    }

    let standards = require_list(case.get("standard_versions"), "case.standard_versions", 1)?;
    let mut seen_standard: Vec<(String, String)> = Vec::new();
    for (index, entry) in standards.iter().enumerate() {
        require_mapping(Some(entry), &format!("standard_versions[{}]", index))?;
        let code = entry.get("code");
        let version_text = entry.get("version");
        match code {
            Some(JsonValue::Str(s)) if !s.trim().is_empty() => {}
            _ => return fail(format!("standard_versions[{}].code 为空", index)),
        }
        match version_text {
            Some(JsonValue::Str(s)) if !s.trim().is_empty() => {}
            _ => return fail(format!("standard_versions[{}].version 为空", index)),
        }
        let key = (
            code.and_then(|v| v.as_str()).unwrap().to_string(),
            version_text.and_then(|v| v.as_str()).unwrap().to_string(),
        );
        if seen_standard.contains(&key) {
            return fail(format!("standard_versions 重复：{} {}", key.0, key.1));
        }
        seen_standard.push(key);
    }

    let units = require_mapping(case.get("units"), "case.units")?;
    if units.get("system").and_then(|v| v.as_str()) != Some("SI-mm-kN") {
        return fail("case.units.system 必须为 SI-mm-kN");
    }
    let dimension_units =
        require_mapping(units.get("dimension_units"), "case.units.dimension_units")?;
    for dimension in DIMENSIONS {
        let expected = dimension_unit(dimension).unwrap();
        if dimension_units.get(dimension).and_then(|v| v.as_str()) != Some(expected) {
            return fail(format!(
                "case.units.dimension_units[{}] 必须为 {}",
                dimension, expected
            ));
        }
    }
    let epsilon = finite_number(
        units.get("compare_epsilon").unwrap_or(&JsonValue::Null),
        "case.units.compare_epsilon",
    )?;
    if !(epsilon > 0.0 && epsilon <= 1e-3) {
        return fail("case.units.compare_epsilon 必须在 (0, 1e-3]");
    }

    let precision = require_mapping(case.get("precision"), "case.precision")?;
    if precision.get("rounding").and_then(|v| v.as_str()) != Some("half_up") {
        return fail("case.precision.rounding 必须为 half_up");
    }
    if precision.get("display_only") != Some(&JsonValue::Bool(true)) {
        return fail("case.precision.display_only 必须为 true");
    }
    let decimals = require_mapping(
        precision.get("dimension_decimals"),
        "case.precision.dimension_decimals",
    )?;
    let dec_pairs = decimals.as_object().unwrap();
    if dec_pairs.is_empty() {
        return fail("case.precision.dimension_decimals 不得为空");
    }
    for (dimension, places) in dec_pairs {
        if !DIMENSIONS.contains(&dimension.as_str()) {
            return fail(format!(
                "dimension_decimals 未知维度：{}",
                py_repr_str(dimension)
            ));
        }
        match places {
            JsonValue::Int(p) if (0..=8).contains(p) => {}
            _ => return fail(format!("dimension_decimals[{}] 必须是 0–8 整数", dimension)),
        }
    }

    let params = require_list(case.get("params"), "case.params", 1)?;
    let mut seen_params: Vec<String> = Vec::new();
    let mut param_by_id = JsonValue::Object(Vec::new());
    for (index, param) in params.iter().enumerate() {
        require_mapping(Some(param), &format!("params[{}]", index))?;
        let param_id = param.get("id");
        let pid = match param_id {
            Some(JsonValue::Str(s)) if is_param_id_re(s) => s.clone(),
            other => {
                return fail(format!(
                    "params[{}].id 非法：{}",
                    index,
                    other.cloned().unwrap_or(JsonValue::Null).py_repr()
                ))
            }
        };
        if seen_params.contains(&pid) {
            return fail(format!("params.id 重复：{}", pid));
        }
        seen_params.push(pid.clone());
        let param_type = param.get("type").and_then(|v| v.as_str());
        if param_type != Some("quantity") && param_type != Some("selector") {
            return fail(format!(
                "params[{}].type 非法：{}",
                pid,
                param
                    .get("type")
                    .cloned()
                    .unwrap_or(JsonValue::Null)
                    .py_repr()
            ));
        }
        let symbol_ok = matches!(param.get("symbol"), Some(JsonValue::Str(s)) if { let n = s.chars().count(); (1..=24).contains(&n) });
        if !symbol_ok {
            return fail(format!("params[{}].symbol 非法", pid));
        }
        let source = require_mapping(param.get("source"), &format!("params[{}].source", pid))?;
        let kind = source.get("kind").and_then(|v| v.as_str());
        if !matches!(
            kind,
            Some("input") | Some("derived") | Some("table") | Some("code_default")
        ) {
            return fail(format!(
                "params[{}].source.kind 非法：{}",
                pid,
                source
                    .get("kind")
                    .cloned()
                    .unwrap_or(JsonValue::Null)
                    .py_repr()
            ));
        }
        if kind == Some("table") && !source.get("ref").map(|v| v.truthy()).unwrap_or(false) {
            return fail(format!("params[{}].source.kind=table 必须给 ref", pid));
        }
        if param_type == Some("quantity") {
            let dimension = param.get("dimension").and_then(|v| v.as_str());
            let dim = match dimension {
                Some(d) if DIMENSIONS.contains(&d) => d,
                _ => {
                    return fail(format!(
                        "params[{}].dimension 非法：{}",
                        pid,
                        param
                            .get("dimension")
                            .cloned()
                            .unwrap_or(JsonValue::Null)
                            .py_repr()
                    ))
                }
            };
            let expected_unit = dimension_unit(dim).unwrap();
            if param.get("unit").and_then(|v| v.as_str()) != Some(expected_unit) {
                return fail(format!("params[{}].unit 必须为 {}", pid, expected_unit));
            }
            finite_number(
                param.get("value").unwrap_or(&JsonValue::Null),
                &format!("params[{}].value", pid),
            )?;
        } else {
            let allowed = require_list(
                param.get("allowed_values"),
                &format!("params[{}].allowed_values", pid),
                1,
            )?;
            if allowed
                .iter()
                .any(|item| !matches!(item, JsonValue::Str(s) if !s.is_empty()))
            {
                return fail(format!("params[{}].allowed_values 必须是字符串数组", pid));
            }
            let allowed_strs: Vec<&str> = allowed.iter().filter_map(|x| x.as_str()).collect();
            match param.get("value") {
                Some(JsonValue::Str(v)) if allowed_strs.contains(&v.as_str()) => {}
                other => {
                    return fail(format!(
                        "params[{}].value 不在 allowed_values：{}",
                        pid,
                        other.cloned().unwrap_or(JsonValue::Null).py_repr()
                    ))
                }
            }
        }
        param_by_id.set(&pid, param.clone());
    }

    let required: Vec<&str> = if discipline == "formwork-scaffold" {
        M1_REQUIRED_PARAMS.to_vec()
    } else {
        member_required_params()
    };
    let missing: Vec<&str> = required
        .iter()
        .filter(|name| !param_by_id.contains_key(name))
        .copied()
        .collect();
    if !missing.is_empty() {
        return fail(format!(
            "{} 缺少参数：{}",
            if discipline == "formwork-scaffold" {
                "M-1"
            } else {
                discipline.as_str()
            },
            missing.join(", ")
        ));
    }

    let scenarios = require_list(case.get("scenarios"), "case.scenarios", 1)?;
    if discipline == "formwork-scaffold" {
        if scenarios.len() != 1 {
            return fail(format!(
                "本切片只支持 1 个工况（C1），得到 {} 个",
                scenarios.len()
            ));
        }
        let scenario = require_mapping(Some(&scenarios[0]), "scenarios[0]")?;
        if scenario.get("scenario_id").and_then(|v| v.as_str()) != Some(SUPPORTED_SCENARIO) {
            return fail(format!(
                "本切片只支持工况 {}，得到 {}",
                SUPPORTED_SCENARIO,
                scenario
                    .get("scenario_id")
                    .cloned()
                    .unwrap_or(JsonValue::Null)
                    .py_repr()
            ));
        }
        if scenario.get("active") != Some(&JsonValue::Bool(true)) {
            return fail(format!("工况 {} 必须 active=true", SUPPORTED_SCENARIO));
        }
        if scenario
            .get("overrides")
            .map(|v| v.truthy())
            .unwrap_or(false)
        {
            return fail("本切片不支持工况 overrides");
        }
    }

    let sections = require_list(case.get("sections"), "case.sections", 1)?;
    if discipline == "formwork-scaffold" {
        if sections.len() != 1 {
            return fail(format!(
                "本切片只支持 1 个章节（M-1），得到 {} 个",
                sections.len()
            ));
        }
        let section = require_mapping(Some(&sections[0]), "sections[0]")?;
        let section_id = section.get("section_id");
        let sid = match section_id {
            Some(JsonValue::Str(s)) if is_section_re(s) => s.clone(),
            other => {
                return fail(format!(
                    "sections[0].section_id 非法：{}",
                    other.cloned().unwrap_or(JsonValue::Null).py_repr()
                ))
            }
        };
        if sid != SUPPORTED_SECTION {
            return fail(format!(
                "本切片只支持章节 {}，得到 {}",
                SUPPORTED_SECTION,
                py_repr_str(&sid)
            ));
        }
        if section.get("kind").and_then(|v| v.as_str()) != Some("check") {
            return fail("M-1 章节 kind 必须为 check");
        }
        match section.get("title") {
            Some(JsonValue::Str(t)) if !t.trim().is_empty() => {}
            _ => return fail("sections[0].title 不得为空"),
        }
    } else {
        validate_member_scenarios(scenarios, &param_by_id)?;
        if is_legacy_member_layout(sections) {
            validate_legacy_member_sections(sections, scenarios)?;
        } else {
            validate_member_scenario_sections(sections, scenarios)?;
        }
    }
    Ok(())
}

/// Case files only carry relative/file-name provenance, never absolute paths.
pub fn clean_source_label(source: &str) -> String {
    let text = source.to_string();
    if is_absolute_path(&text) {
        return path_name(&text);
    }
    text.replace('\\', "/")
}

pub fn is_absolute_path(text: &str) -> bool {
    if text.starts_with('/') || text.starts_with('\\') {
        return true;
    }
    let b = text.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
}

/// Python \`Path(text).name\` for the simple cases we see.
pub fn path_name(text: &str) -> String {
    let trimmed = text.trim_end_matches(['/', '\\']);
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    base.to_string()
}

fn mm_value(value: &JsonValue, where_: &str) -> Result<JsonValue, OrganError> {
    let mm = finite_number(value, where_)? * 1000.0;
    let rounded = mm.round();
    // Python round(x) returns int for one-arg round; abs(mm - round(mm)) < 1e-9
    if (mm - rounded).abs() < 1e-9 {
        Ok(JsonValue::Int(rounded as i64))
    } else {
        Ok(JsonValue::Float(mm))
    }
}

fn json_num_eq(a: &JsonValue, b: &JsonValue) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

fn num_str(value: &JsonValue) -> String {
    py_str(value)
}

fn param_source(label: &str, path: &str, original: &JsonValue, converted: &JsonValue) -> JsonValue {
    let reference = if json_num_eq(converted, original) {
        format!("{}#{}", label, path)
    } else {
        format!(
            "{}#{}={} → ×1000 → {} mm",
            label,
            path,
            num_str(original),
            num_str(converted)
        )
    };
    JsonValue::obj(vec![
        ("kind", JsonValue::str("input")),
        ("ref", JsonValue::str(reference)),
    ])
}

fn selector(label: &str, param_id: &str, value: &JsonValue, allowed: &[&str]) -> JsonValue {
    JsonValue::obj(vec![
        ("id", JsonValue::str(param_id)),
        ("type", JsonValue::str("selector")),
        ("symbol", JsonValue::str(param_id)),
        ("value", value.clone()),
        (
            "allowed_values",
            JsonValue::Array(allowed.iter().map(|s| JsonValue::str(*s)).collect()),
        ),
        (
            "source",
            JsonValue::obj(vec![
                ("kind", JsonValue::str("input")),
                (
                    "ref",
                    JsonValue::str(format!("{}#calc.card.{}", label, param_id)),
                ),
            ]),
        ),
    ])
}

fn standard_versions_m1() -> JsonValue {
    JsonValue::Array(vec![JsonValue::obj(vec![
        ("code", JsonValue::str("JGJ 130-2011")),
        ("version", JsonValue::str("2011")),
        ("edition_date", JsonValue::str("2011")),
        (
            "source_ref",
            JsonValue::str("jgj130_clauses.json#JGJ130-5.2.6（fetched=2026-10-06）"),
        ),
    ])])
}

fn standard_versions_member() -> JsonValue {
    JsonValue::Array(vec![JsonValue::obj(vec![
        ("code", JsonValue::str("GB 50367-2013")),
        ("version", JsonValue::str("2013")),
        ("edition_date", JsonValue::str("2013")),
        (
            "source_ref",
            JsonValue::str("gb50367-2013.json#GB50367-2013-10.2.3（checked_date=2026-10-05）"),
        ),
    ])])
}

fn units_json() -> JsonValue {
    JsonValue::obj(vec![
        ("system", JsonValue::str("SI-mm-kN")),
        ("dimension_units", dimension_units_json()),
        ("compare_epsilon", JsonValue::Float(1e-9)),
    ])
}

fn precision_json() -> JsonValue {
    JsonValue::obj(vec![
        ("rounding", JsonValue::str("half_up")),
        (
            "dimension_decimals",
            JsonValue::obj(vec![
                ("length", JsonValue::Int(1)),
                ("area", JsonValue::Int(1)),
                ("force", JsonValue::Int(4)),
                ("stress", JsonValue::Int(3)),
                ("moment", JsonValue::Int(2)),
                ("line_load", JsonValue::Int(4)),
                ("surface_load", JsonValue::Int(4)),
                ("ratio", JsonValue::Int(4)),
                ("count", JsonValue::Int(0)),
            ]),
        ),
        ("display_only", JsonValue::Bool(true)),
    ])
}

/// Card payload -> SI-mm-kN calculation-case (M-1 / CFRP profiles).
pub fn case_from_card(
    card_payload: &JsonValue,
    case_id: Option<&str>,
    module: &str,
    module_version: Option<&str>,
    source_label: &str,
) -> Result<JsonValue, OrganError> {
    if module == "member-strengthening" {
        return case_from_card_member(card_payload, case_id, module_version, source_label);
    }
    if module != SUPPORTED_SLUG {
        return fail(format!(
            "本切片只支持 module={}，得到 {}",
            SUPPORTED_SLUGS.join("/"),
            py_repr_str(module)
        ));
    }
    let payload = require_mapping(Some(card_payload), "输入参数卡")?;
    if payload.get("mode").and_then(|v| v.as_str()) != Some("calc") {
        return fail(format!(
            "本切片只支持 mode=calc，得到 {}",
            payload
                .get("mode")
                .cloned()
                .unwrap_or(JsonValue::Null)
                .py_repr()
        ));
    }
    let calc = require_mapping(payload.get("calc"), "输入参数卡.calc")?;
    let explicit = match calc.get("module") {
        Some(v) if v.truthy() => v.clone(),
        _ => JsonValue::str("auto"),
    };
    let explicit_str = explicit.as_str().unwrap_or("");
    if explicit_str != "auto" && !SUPPORTED_MODULES.contains(&explicit_str) {
        return fail(format!(
            "本切片只支持 calc.module={}，得到 {}",
            SUPPORTED_MODULES.join("/"),
            match &explicit {
                JsonValue::Str(s) => py_repr_str(s),
                other => other.py_repr(),
            }
        ));
    }
    let card = require_mapping(calc.get("card"), "输入参数卡.calc.card")?;
    if card.get("category").and_then(|v| v.as_str()) != Some("coupler_steel_pipe_scaffold") {
        return fail("M-1 参数卡 category 必须为 coupler_steel_pipe_scaffold");
    }
    if card.get("wind").and_then(|v| v.as_str()) != Some("不组合") {
        return fail("M-1 参数卡 wind 必须为 不组合");
    }
    for unsupported in ["foundation", "member", "tie_length_m", "tie_type"] {
        if card.get(unsupported).map(|v| !v.is_null()).unwrap_or(false) {
            return fail(format!("本切片只做 M-1，参数卡不得含 {}", unsupported));
        }
    }
    let mv = module_version.unwrap_or("None");
    if !is_semver_re(mv) {
        return fail(format!("module_version 必须是 semver：{}", py_repr_str(mv)));
    }
    let case_id_value = match case_id {
        Some(id) => Some(JsonValue::str(id)),
        None => payload.get("case_id").cloned(),
    };
    let case_id = validate_case_id(case_id_value.as_ref(), "case.case_id")?;
    let label = clean_source_label(source_label);

    let value = |path: &str| -> Result<JsonValue, OrganError> {
        let mut current = card.clone();
        for part in path.split('.') {
            if !is_mapping(&current) {
                return fail(format!("参数卡缺少 {}", path));
            }
            match current.get(part) {
                Some(v) => current = v.clone(),
                None => return fail(format!("参数卡缺少 {}", path)),
            }
        }
        Ok(current)
    };
    let quantity = |param_id: &str,
                    path: &str,
                    dimension: &str,
                    symbol: &str,
                    convert_mm: bool|
     -> Result<JsonValue, OrganError> {
        let original = value(path)?;
        let number = finite_number(&original, &format!("calc.card.{}", path))?;
        let _ = number;
        let converted = if convert_mm {
            mm_value(&original, path)?
        } else {
            original.clone()
        };
        Ok(JsonValue::obj(vec![
            ("id", JsonValue::str(param_id)),
            ("type", JsonValue::str("quantity")),
            ("symbol", JsonValue::str(symbol)),
            ("value", converted.clone()),
            ("unit", JsonValue::str(dimension_unit(dimension).unwrap())),
            ("dimension", JsonValue::str(dimension)),
            (
                "source",
                param_source(
                    &label,
                    &format!("calc.card.{}", path),
                    &original,
                    &converted,
                ),
            ),
        ]))
    };

    value("loads")?;
    let params = vec![
        quantity("build_height", "build_height_m", "length", "H", true)?,
        quantity("step", "step_m", "length", "h", true)?,
        quantity("long_spacing", "long_spacing_m", "length", "la", true)?,
        quantity("cross_spacing", "cross_spacing_m", "length", "lb", true)?,
        selector(&label, "rows", &value("rows")?, &["single", "double"]),
        selector(
            &label,
            "wall_tie",
            &value("wall_tie")?,
            &["two_step_three_span", "three_step_three_span"],
        ),
        selector(&label, "pipe_spec", &value("pipe_spec")?, &["48.3x3.6"]),
        quantity(
            "gk_struct",
            "loads.gk_struct_kN_per_m",
            "line_load",
            "gk",
            false,
        )?,
        quantity(
            "board_load",
            "loads.board_kN_per_m2",
            "surface_load",
            "g2k1",
            false,
        )?,
        quantity(
            "board_layers",
            "loads.board_layers",
            "count",
            "n_board",
            false,
        )?,
        quantity(
            "rail_load",
            "loads.rail_kN_per_m",
            "line_load",
            "g2k2",
            false,
        )?,
        quantity(
            "safety_net_load",
            "loads.safety_net_kN_per_m2",
            "surface_load",
            "g2k3",
            false,
        )?,
        quantity(
            "live_load",
            "loads.live_kN_per_m2",
            "surface_load",
            "qk",
            false,
        )?,
    ];
    let loads_value = value("loads")?;
    let loads = require_mapping(Some(&loads_value), "calc.card.loads")?;
    if !loads.contains_key("board_layers") {
        return fail("参数卡缺少 loads.board_layers");
    }

    Ok(JsonValue::obj(vec![
        ("schema_version", JsonValue::str(CASE_SCHEMA_VERSION)),
        ("case_id", JsonValue::str(case_id.clone())),
        ("title", JsonValue::str(format!("M-1 立杆稳定性（不组合风）· {}", case_id))),
        (
            "provenance",
            JsonValue::obj(vec![
                ("synthetic", JsonValue::Bool(true)),
                (
                    "notice",
                    JsonValue::str(
                        "由仓内规范条文算例派生的合成算例，不是真实工程文件；不得作为真实工程交付或送审依据。",
                    ),
                ),
                ("derived_from", JsonValue::str(label)),
            ]),
        ),
        ("discipline", JsonValue::str(SUPPORTED_SLUG)),
        (
            "module",
            JsonValue::obj(vec![
                ("slug", JsonValue::str(SUPPORTED_SLUG)),
                ("version", JsonValue::str(mv)),
            ]),
        ),
        ("standard_versions", standard_versions_m1()),
        ("units", units_json()),
        ("precision", precision_json()),
        ("params", JsonValue::Array(params)),
        (
            "sections",
            JsonValue::Array(vec![JsonValue::obj(vec![
                ("section_id", JsonValue::str(SUPPORTED_SECTION)),
                ("title", JsonValue::str("立杆稳定性（不组合风）")),
                ("kind", JsonValue::str("check")),
            ])]),
        ),
        (
            "scenarios",
            JsonValue::Array(vec![JsonValue::obj(vec![
                ("scenario_id", JsonValue::str(SUPPORTED_SCENARIO)),
                ("label", JsonValue::str("不组合风：永久荷载 + 施工活荷载")),
                ("active", JsonValue::Bool(true)),
            ])]),
        ),
    ]))
}

fn case_from_card_member(
    card_payload: &JsonValue,
    case_id: Option<&str>,
    module_version: Option<&str>,
    source_label: &str,
) -> Result<JsonValue, OrganError> {
    let payload = require_mapping(Some(card_payload), "输入参数卡")?;
    if payload.get("mode").and_then(|v| v.as_str()) != Some("calc") {
        return fail(format!(
            "member-strengthening 只支持 mode=calc，得到 {}",
            payload
                .get("mode")
                .cloned()
                .unwrap_or(JsonValue::Null)
                .py_repr()
        ));
    }
    let calc = require_mapping(payload.get("calc"), "输入参数卡.calc")?;
    let module_id = match calc.get("module") {
        Some(v) if v.truthy() => v.clone(),
        _ => JsonValue::str("auto"),
    };
    let module_id_str = module_id.as_str().unwrap_or("");
    if module_id_str != "auto" && module_id_str != MEMBER_MODULE {
        return fail(format!(
            "本切片只支持 calc.module={}，得到 {}",
            MEMBER_MODULE,
            match &module_id {
                JsonValue::Str(s) => py_repr_str(s),
                other => other.py_repr(),
            }
        ));
    }
    let raw_params = require_mapping(calc.get("params"), "输入参数卡.calc.params")?;
    let raw_pairs = raw_params.as_object().unwrap();
    let alias_keys: Vec<&str> = MEMBER_PARAM_ALIASES.iter().map(|(k, _)| *k).collect();
    let mut extra: Vec<String> = raw_pairs
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !alias_keys.contains(&k.as_str()))
        .collect();
    extra.sort();
    if !extra.is_empty() {
        return fail(format!(
            "member-strengthening 参数卡含本切片未支持字段：{}",
            extra.join(", ")
        ));
    }
    let missing: Vec<&str> = alias_keys
        .iter()
        .filter(|name| !raw_params.contains_key(name))
        .copied()
        .collect();
    if !missing.is_empty() {
        return fail(format!(
            "member-strengthening 参数卡缺少：{}",
            missing.join(", ")
        ));
    }
    let mv = module_version.unwrap_or("None");
    if !is_semver_re(mv) {
        return fail(format!("module_version 必须是 semver：{}", py_repr_str(mv)));
    }
    let case_id_value = match case_id {
        Some(id) => Some(JsonValue::str(id)),
        None => payload.get("case_id").cloned(),
    };
    let case_id = validate_case_id(case_id_value.as_ref(), "case.case_id")?;
    let label = clean_source_label(source_label);

    let spec_for = |source_id: &str| -> (&'static str, &'static str, &'static str) {
        match source_id {
            "b" => ("b", "length", "mm"),
            "h" => ("h", "length", "mm"),
            "fc" => ("fc0", "stress", "N/mm2"),
            "As" => ("As0", "area", "mm2"),
            "fy" => ("fy0", "stress", "N/mm2"),
            "Afe" => ("Afe", "area", "mm2"),
            "Ecf" => ("Ecf", "stress", "N/mm2"),
            "M0" => ("M0k", "moment", "kN.m"),
            "M" => ("M", "moment", "kN.m"),
            "ff" => ("ff", "stress", "N/mm2"),
            "ef" => ("εf", "ratio", "-"),
            "as" => ("as", "length", "mm"),
            "xi_b" => ("ξb", "ratio", "-"),
            "Es" => ("Es", "stress", "N/mm2"),
            _ => unreachable!(),
        }
    };
    let mut params: Vec<JsonValue> = Vec::new();
    for (source_id, case_param_id) in MEMBER_PARAM_ALIASES {
        let (symbol, dimension, unit) = spec_for(source_id);
        let raw_value = raw_params.get(source_id).unwrap();
        let number = finite_number(raw_value, &format!("calc.params.{}", source_id))?;
        let number_value = JsonValue::Float(number);
        let note = if dimension == "length" {
            format!(
                "{}#calc.params.{}={} mm（样本按 SI-mm-kN 提供；长度单位 mm，m→mm 无需换算）",
                label,
                source_id,
                num_str(&number_value)
            )
        } else {
            format!(
                "{}#calc.params.{}={} {}（样本按 SI-mm-kN 提供）",
                label,
                source_id,
                num_str(&number_value),
                unit
            )
        };
        params.push(JsonValue::obj(vec![
            ("id", JsonValue::str(case_param_id)),
            ("type", JsonValue::str("quantity")),
            ("symbol", JsonValue::str(symbol)),
            ("value", number_value),
            ("unit", JsonValue::str(unit)),
            ("dimension", JsonValue::str(dimension)),
            (
                "source",
                JsonValue::obj(vec![
                    ("kind", JsonValue::str("input")),
                    ("ref", JsonValue::str(note)),
                ]),
            ),
        ]));
    }

    let (sections, scenarios) = match calc.get("scenarios") {
        None | Some(JsonValue::Null) => (
            JsonValue::Array(vec![
                JsonValue::obj(vec![
                    ("section_id", JsonValue::str("CF-1")),
                    ("title", JsonValue::str("CFRP 受弯承载力判定")),
                    ("kind", JsonValue::str("check")),
                ]),
                JsonValue::obj(vec![
                    ("section_id", JsonValue::str("CF-2")),
                    ("title", JsonValue::str("二次受力滞后应变说明")),
                    ("kind", JsonValue::str("narrative")),
                ]),
            ]),
            JsonValue::Array(vec![JsonValue::obj(vec![
                ("scenario_id", JsonValue::str(SUPPORTED_SCENARIO)),
                ("label", JsonValue::str("一次受力（M0=0）正向工况")),
                ("active", JsonValue::Bool(true)),
            ])]),
        ),
        Some(declared) => member_scenarios_from_card(declared)?,
    };

    Ok(JsonValue::obj(vec![
        ("schema_version", JsonValue::str(CASE_SCHEMA_VERSION)),
        ("case_id", JsonValue::str(case_id.clone())),
        (
            "title",
            JsonValue::str(format!("CFRP 受弯加固（{}）· {}", MEMBER_MODULE, case_id)),
        ),
        (
            "provenance",
            JsonValue::obj(vec![
                ("synthetic", JsonValue::Bool(true)),
                (
                    "notice",
                    JsonValue::str("自编算例/手工计算书，非真实工程，仅作 R2.2 契约示例"),
                ),
                ("derived_from", JsonValue::str(label)),
            ]),
        ),
        ("discipline", JsonValue::str("member-strengthening")),
        (
            "module",
            JsonValue::obj(vec![
                ("slug", JsonValue::str("member-strengthening")),
                ("version", JsonValue::str(mv)),
            ]),
        ),
        ("standard_versions", standard_versions_member()),
        ("units", units_json()),
        ("precision", precision_json()),
        ("params", JsonValue::Array(params)),
        ("sections", sections),
        ("scenarios", scenarios),
    ]))
}

fn member_scenarios_from_card(declared: &JsonValue) -> Result<(JsonValue, JsonValue), OrganError> {
    let entries = require_list(Some(declared), "输入参数卡.calc.scenarios", 1)?;
    let case_param_ids: Vec<&str> = MEMBER_PARAM_ALIASES.iter().map(|(_, v)| *v).collect();
    let mut sections: Vec<JsonValue> = Vec::new();
    let mut scenarios: Vec<JsonValue> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut active = 0usize;
    for (index, entry) in entries.iter().enumerate() {
        let where_ = format!("输入参数卡.calc.scenarios[{}]", index);
        require_mapping(Some(entry), &where_)?;
        let scenario_id = entry.get("scenario_id");
        let sid = match scenario_id {
            Some(JsonValue::Str(s)) if is_section_re(s) => s.clone(),
            other => {
                return fail(format!(
                    "{}.scenario_id 非法：{}",
                    where_,
                    other.cloned().unwrap_or(JsonValue::Null).py_repr()
                ))
            }
        };
        if seen.contains(&sid) {
            return fail(format!(
                "输入参数卡.calc.scenarios.scenario_id 重复：{}",
                sid
            ));
        }
        seen.push(sid.clone());
        match entry.get("label") {
            Some(JsonValue::Str(label)) if !label.trim().is_empty() => {}
            _ => return fail(format!("{}.label 不得为空", where_)),
        }
        let active_flag = match entry.get("active") {
            Some(JsonValue::Bool(b)) => *b,
            _ => return fail(format!("{}.active 必须是布尔值", where_)),
        };
        let mut clean_overrides: Option<Vec<(String, JsonValue)>> = None;
        if let Some(overrides) = entry.get("overrides") {
            if !overrides.is_null() {
                require_mapping(Some(overrides), &format!("{}.overrides", where_))?;
                let pairs = overrides.as_object().unwrap();
                if pairs.is_empty() {
                    return fail(format!("{}.overrides 不得为空", where_));
                }
                let mut cleaned = Vec::new();
                for (param_id, value) in pairs {
                    if !case_param_ids.contains(&param_id.as_str()) {
                        return fail(format!(
                            "{}.overrides 覆盖未声明参数：{}",
                            where_,
                            py_repr_str(param_id)
                        ));
                    }
                    let number =
                        finite_number(value, &format!("{}.overrides[{}]", where_, param_id))?;
                    cleaned.push((param_id.clone(), JsonValue::Float(number)));
                }
                clean_overrides = Some(cleaned);
            }
        }
        let section_map = scenario_sections(&sid);
        for (base, section_id) in &section_map {
            if !is_section_re(section_id) {
                return fail(format!(
                    "{}.scenario_id 过长，派生章节 ID 非法：{}",
                    where_,
                    py_repr_str(section_id)
                ));
            }
            let title = if *base == "CF-1" {
                format!("CFRP 受弯承载力判定（{}）", sid)
            } else {
                format!("二次受力滞后应变说明（{}）", sid)
            };
            let kind = MEMBER_SECTIONS.iter().find(|(b, _)| b == base).unwrap().1;
            sections.push(JsonValue::obj(vec![
                ("section_id", JsonValue::str(section_id.clone())),
                ("title", JsonValue::str(title)),
                ("kind", JsonValue::str(kind)),
            ]));
        }
        let mut scenario_pairs = vec![
            ("scenario_id".to_string(), JsonValue::str(sid.clone())),
            ("label".to_string(), entry.get("label").cloned().unwrap()),
            ("active".to_string(), JsonValue::Bool(active_flag)),
        ];
        if let Some(overrides) = clean_overrides {
            scenario_pairs.push(("overrides".to_string(), JsonValue::Object(overrides)));
        }
        scenarios.push(JsonValue::Object(scenario_pairs));
        if active_flag {
            active += 1;
        }
    }
    if active == 0 {
        return fail("输入参数卡.calc.scenarios 至少要有 1 个 active 工况");
    }
    Ok((JsonValue::Array(sections), JsonValue::Array(scenarios)))
}

// ---------------------------------------------------------------------------
// book build: pure assembly (io layer reads case / calls organs / writes)
// ---------------------------------------------------------------------------

fn param_by_id(case: &JsonValue) -> Vec<(String, JsonValue)> {
    let mut out: Vec<(String, JsonValue)> = Vec::new();
    if let Some(params) = case.get("params").and_then(|v| v.as_array()) {
        for param in params {
            let id = py_str(param.get("id").unwrap_or(&JsonValue::Null));
            // dict: later duplicates would overwrite earlier in place
            if let Some(slot) = out.iter_mut().find(|(k, _)| *k == id) {
                slot.1 = param.clone();
            } else {
                out.push((id, param.clone()));
            }
        }
    }
    out
}

fn source_map(kind: &str) -> Option<&'static str> {
    match kind {
        "input" => Some("case"),
        "derived" => Some("derived"),
        "table" => Some("table"),
        "code_default" => Some("code_default"),
        _ => None,
    }
}

fn book_params_from(case_params: &[(String, JsonValue)]) -> JsonValue {
    let mut pairs: Vec<(String, JsonValue)> = Vec::new();
    for (id, param) in case_params {
        if param.get("type").and_then(|v| v.as_str()) != Some("quantity") {
            continue;
        }
        let kind = param
            .get("source")
            .and_then(|s| s.get("kind"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let mapped = source_map(kind).unwrap_or(kind);
        pairs.push((
            id.clone(),
            JsonValue::obj(vec![
                (
                    "value",
                    param.get("value").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "unit",
                    param.get("unit").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "dimension",
                    param.get("dimension").cloned().unwrap_or(JsonValue::Null),
                ),
                ("source", JsonValue::str(mapped)),
            ]),
        ));
    }
    JsonValue::Object(pairs)
}

fn effective_params(
    case_params: &[(String, JsonValue)],
    overrides: Option<&JsonValue>,
) -> Vec<(String, JsonValue)> {
    let ov_pairs = match overrides {
        Some(JsonValue::Object(pairs)) if !pairs.is_empty() => pairs,
        _ => return case_params.to_vec(),
    };
    let mut out: Vec<(String, JsonValue)> = Vec::new();
    for (id, param) in case_params {
        if let Some((_, value)) = ov_pairs.iter().find(|(k, _)| k == id) {
            let mut view = param.clone();
            view.set("value", value.clone());
            out.push((id.clone(), view));
        } else {
            out.push((id.clone(), param.clone()));
        }
    }
    out
}

fn mm_to_m(param: &JsonValue) -> Result<f64, OrganError> {
    let pid = py_str(param.get("id").unwrap_or(&JsonValue::Null));
    if param.get("dimension").and_then(|v| v.as_str()) != Some("length")
        || param.get("unit").and_then(|v| v.as_str()) != Some("mm")
    {
        return fail(format!("参数 {} 不是 mm 长度", pid));
    }
    let value = finite_number(param.get("value").unwrap_or(&JsonValue::Null), &pid)?;
    Ok(value / 1000.0)
}

fn count_int(param: &JsonValue) -> Result<i64, OrganError> {
    let pid = py_str(param.get("id").unwrap_or(&JsonValue::Null));
    let value = finite_number(param.get("value").unwrap_or(&JsonValue::Null), &pid)?;
    if (value - value.round()).abs() > 1e-9 || value < 0.0 {
        return fail(format!("参数 {} 必须是非负整数", pid));
    }
    Ok(value.round() as i64)
}

fn card_from_case(case: &JsonValue) -> Result<JsonValue, OrganError> {
    let params = param_by_id(case);
    let get_param = |name: &str| -> Result<&JsonValue, OrganError> {
        params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
            .ok_or_else(|| ve(format!("KeyError: {}", name)))
    };
    for name in ["rows", "wall_tie", "pipe_spec"] {
        let param = get_param(name)?;
        if param.get("type").and_then(|v| v.as_str()) != Some("selector") {
            return fail(format!("参数 {} 必须是 selector", name));
        }
        let value = param.get("value").and_then(|v| v.as_str()).unwrap_or("");
        let allowed = param
            .get("allowed_values")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<&str>>())
            .unwrap_or_default();
        if !allowed.contains(&value) {
            return fail(format!("参数 {} 取值不在 allowed_values", name));
        }
    }
    let selector_value = |name: &str| -> JsonValue {
        get_param(name)
            .ok()
            .and_then(|p| p.get("value"))
            .cloned()
            .unwrap_or(JsonValue::Null)
    };
    let loads = JsonValue::obj(vec![
        (
            "gk_struct_kN_per_m",
            JsonValue::Float(finite_number(
                get_param("gk_struct")?
                    .get("value")
                    .unwrap_or(&JsonValue::Null),
                "gk_struct",
            )?),
        ),
        (
            "board_kN_per_m2",
            JsonValue::Float(finite_number(
                get_param("board_load")?
                    .get("value")
                    .unwrap_or(&JsonValue::Null),
                "board_load",
            )?),
        ),
        (
            "board_layers",
            JsonValue::Int(count_int(get_param("board_layers")?)?),
        ),
        (
            "rail_kN_per_m",
            JsonValue::Float(finite_number(
                get_param("rail_load")?
                    .get("value")
                    .unwrap_or(&JsonValue::Null),
                "rail_load",
            )?),
        ),
        (
            "safety_net_kN_per_m2",
            JsonValue::Float(finite_number(
                get_param("safety_net_load")?
                    .get("value")
                    .unwrap_or(&JsonValue::Null),
                "safety_net_load",
            )?),
        ),
        (
            "live_kN_per_m2",
            JsonValue::Float(finite_number(
                get_param("live_load")?
                    .get("value")
                    .unwrap_or(&JsonValue::Null),
                "live_load",
            )?),
        ),
    ]);
    Ok(JsonValue::obj(vec![
        ("category", JsonValue::str("coupler_steel_pipe_scaffold")),
        ("rows", selector_value("rows")),
        (
            "build_height_m",
            JsonValue::Float(mm_to_m(get_param("build_height")?)?),
        ),
        ("step_m", JsonValue::Float(mm_to_m(get_param("step")?)?)),
        (
            "long_spacing_m",
            JsonValue::Float(mm_to_m(get_param("long_spacing")?)?),
        ),
        (
            "cross_spacing_m",
            JsonValue::Float(mm_to_m(get_param("cross_spacing")?)?),
        ),
        ("wall_tie", selector_value("wall_tie")),
        ("pipe_spec", selector_value("pipe_spec")),
        ("wind", JsonValue::str("不组合")),
        ("loads", loads),
    ]))
}

fn collect_param_ids(node: &JsonValue, output: &mut Vec<String>) {
    match node {
        JsonValue::Object(pairs) => {
            if node.get("kind").and_then(|v| v.as_str()) == Some("param") {
                if let Some(JsonValue::Str(id)) = node.get("param_id") {
                    if !output.contains(id) {
                        output.push(id.clone());
                    }
                }
            }
            for (_, value) in pairs {
                collect_param_ids(value, output);
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                collect_param_ids(item, output);
            }
        }
        _ => {}
    }
}

fn collect_line_keys(node: &JsonValue, output: &mut Vec<String>) {
    match node {
        JsonValue::Object(pairs) => {
            if node.get("kind").and_then(|v| v.as_str()) == Some("line") {
                if let Some(JsonValue::Str(key)) = node.get("line_key") {
                    if !output.contains(key) {
                        output.push(key.clone());
                    }
                }
            }
            for (_, value) in pairs {
                collect_line_keys(value, output);
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                collect_line_keys(item, output);
            }
        }
        _ => {}
    }
}

fn line_refs(line: &JsonValue) -> Vec<String> {
    let mut refs: Vec<String> = Vec::new();
    if let Some(ir) = line.get("formula").and_then(|f| f.get("ir")) {
        collect_line_keys(ir, &mut refs);
    }
    if let Some(items) = line.get("intermediates").and_then(|v| v.as_array()) {
        for intermediate in items {
            if is_mapping(intermediate) {
                if let Some(expr) = intermediate.get("expr") {
                    collect_line_keys(expr, &mut refs);
                }
            }
        }
    }
    refs
}

fn copy_object(value: &JsonValue, where_: &str) -> Result<JsonValue, OrganError> {
    match value {
        JsonValue::Object(pairs) => Ok(JsonValue::Object(pairs.clone())),
        _ => fail(format!("{} 必须是对象", where_)),
    }
}

fn json_eq_py(a: &JsonValue, b: &JsonValue) -> bool {
    match (a, b) {
        (
            JsonValue::Int(_) | JsonValue::Float(_) | JsonValue::BigInt(_),
            JsonValue::Int(_) | JsonValue::Float(_) | JsonValue::BigInt(_),
        ) => a.as_f64() == b.as_f64(),
        (JsonValue::Array(x), JsonValue::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| json_eq_py(p, q))
        }
        (JsonValue::Object(x), JsonValue::Object(y)) => {
            x.len() == y.len()
                && x.iter().all(|(k, v)| {
                    y.iter()
                        .find(|(kk, _)| kk == k)
                        .map(|(_, v2)| json_eq_py(v, v2))
                        .unwrap_or(false)
                })
        }
        _ => a == b,
    }
}

fn required_basis_str<'a>(basis: &'a JsonValue, field: &str) -> Result<&'a str, OrganError> {
    match basis.get(field) {
        Some(JsonValue::Str(s)) if !s.trim().is_empty() => Ok(s.as_str()),
        _ => fail(format!("book_line.basis.{} 不得为空", field)),
    }
}

struct LineContext<'a> {
    allowed_sections: &'a [String],
    scenario_id: &'a str,
    is_governing: bool,
    params_view: Option<&'a [(String, JsonValue)]>,
}

fn line_from_book_line(
    book_line: &JsonValue,
    case: &JsonValue,
    ctx: &LineContext,
) -> Result<JsonValue, OrganError> {
    let basis_payload = copy_object(
        book_line.get("basis").unwrap_or(&JsonValue::Null),
        "book_line.basis",
    )?;
    let code = required_basis_str(&basis_payload, "code")?.to_string();
    let clause = required_basis_str(&basis_payload, "clause")?.to_string();
    required_basis_str(&basis_payload, "version")?;
    required_basis_str(&basis_payload, "text")?;
    let review_status = basis_payload
        .get("review_status")
        .cloned()
        .unwrap_or(JsonValue::Null);
    let review_ok =
        matches!(&review_status, JsonValue::Str(s) if s == "verified" || s == "unverified");
    if !review_ok {
        return Err(contract(format!(
            "book_line.basis.review_status 非法：{}",
            review_status.py_repr()
        )));
    }
    if review_status.as_str() == Some("verified")
        && !basis_payload
            .get("review_ref")
            .map(|v| v.truthy())
            .unwrap_or(false)
    {
        return Err(contract(
            "book_line.basis review_status=verified 但缺 review_ref",
        ));
    }

    let section_id = book_line
        .get("section_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    match &section_id {
        Some(sid) if ctx.allowed_sections.iter().any(|a| a == sid) => {}
        other => {
            return Err(contract(format!(
                "book_line.section_id 非本切片支持：{}",
                match other {
                    Some(s) => py_repr_str(s),
                    None => "None".to_string(),
                }
            )))
        }
    }
    let section_id = section_id.unwrap();
    let item_id = match book_line.get("item_id") {
        Some(JsonValue::Str(s)) if is_param_id_re(s) => s.clone(),
        other => {
            return Err(contract(format!(
                "book_line.item_id 非法：{}",
                other.cloned().unwrap_or(JsonValue::Null).py_repr()
            )))
        }
    };
    let line_key = format!("{}.{}@{}:{}", section_id, item_id, code, clause);
    if line_key.trim().is_empty() {
        return Err(contract("line_key 为空"));
    }
    let kind = match book_line.get("kind") {
        Some(JsonValue::Str(s)) if s == "numeric" || s == "check" || s == "narrative" => s.clone(),
        other => {
            return Err(contract(format!(
                "book_line.kind 非法：{}",
                other.cloned().unwrap_or(JsonValue::Null).py_repr()
            )))
        }
    };

    let owned_params;
    let param_map: &[(String, JsonValue)] = match ctx.params_view {
        Some(view) => view,
        None => {
            owned_params = param_by_id(case);
            &owned_params
        }
    };
    let inputs = match book_line.get("inputs") {
        Some(JsonValue::Array(items)) if !items.is_empty() || kind == "narrative" => items,
        _ => return Err(contract("book_line.inputs 为空")),
    };
    for input_entry in inputs {
        if !is_mapping(input_entry) {
            return fail("book_line.inputs[] 必须是对象");
        }
        let pid_value = input_entry
            .get("param_id")
            .cloned()
            .unwrap_or(JsonValue::Null);
        let pid_text = if pid_value.is_null() {
            None
        } else {
            pid_value.as_str().map(|s| s.to_string())
        };
        let param = pid_text
            .as_deref()
            .and_then(|p| param_map.iter().find(|(k, _)| k == p).map(|(_, v)| v));
        let param = match param {
            Some(p) => p,
            None => {
                return Err(contract(format!(
                    "book_line.inputs 引用未知参数：{}",
                    pid_value.py_repr()
                )))
            }
        };
        let value_eq = match (param.get("value"), input_entry.get("value")) {
            (Some(a), Some(b)) => json_eq_py(a, b),
            _ => false,
        };
        let unit_eq = param.get("unit") == input_entry.get("unit");
        let dim_eq = param.get("dimension") == input_entry.get("dimension");
        if !(value_eq && unit_eq && dim_eq) {
            return Err(contract(format!(
                "book_line.inputs 与 case 参数不一致：{}",
                py_str(param.get("id").unwrap_or(&JsonValue::Null))
            )));
        }
    }

    let formula = copy_object(
        book_line.get("formula").unwrap_or(&JsonValue::Null),
        "book_line.formula",
    )?;
    if (kind == "numeric" || kind == "check") && !formula.contains_key("ir") {
        return Err(contract("book_line.formula 缺 ir"));
    }
    let mut referenced: Vec<String> = Vec::new();
    if let Some(ir) = formula.get("ir") {
        collect_param_ids(ir, &mut referenced);
    }
    if let Some(items) = book_line.get("intermediates").and_then(|v| v.as_array()) {
        for intermediate in items {
            if is_mapping(intermediate) {
                if let Some(expr) = intermediate.get("expr") {
                    collect_param_ids(expr, &mut referenced);
                }
            }
        }
    }
    if let Some(depends) = book_line.get("depends_on").and_then(|v| v.as_array()) {
        for param_id in depends {
            let text = py_str(param_id);
            if is_param_id_re(&text) && !referenced.contains(&text) {
                referenced.push(text);
            }
        }
    }
    let mut unknown: Vec<String> = referenced
        .iter()
        .filter(|p| !param_map.iter().any(|(k, _)| k == *p))
        .cloned()
        .collect();
    unknown.sort();
    if !unknown.is_empty() {
        return Err(contract(format!(
            "book_line 引用未知参数：{}",
            unknown.join(", ")
        )));
    }

    let title = match book_line.get("title") {
        Some(v) if v.truthy() => v.clone(),
        _ => JsonValue::str(item_id.clone()),
    };
    let mut line_pairs: Vec<(String, JsonValue)> = vec![
        ("line_key".to_string(), JsonValue::str(line_key.clone())),
        ("section_id".to_string(), JsonValue::str(section_id.clone())),
        ("item_id".to_string(), JsonValue::str(item_id.clone())),
        ("title".to_string(), title),
        ("kind".to_string(), JsonValue::str(kind.clone())),
        ("basis".to_string(), basis_payload),
        (
            "inputs".to_string(),
            JsonValue::Array(
                inputs
                    .iter()
                    .map(|i| JsonValue::Object(i.as_object().unwrap().to_vec()))
                    .collect(),
            ),
        ),
        ("formula".to_string(), formula.clone()),
        (
            "intermediates".to_string(),
            JsonValue::Array(
                book_line
                    .get("intermediates")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .map(|i| match i {
                                JsonValue::Object(p) => JsonValue::Object(p.clone()),
                                other => other.clone(),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
        ),
    ];
    if kind == "numeric" || kind == "check" {
        let result = copy_object(
            book_line.get("result").unwrap_or(&JsonValue::Null),
            "book_line.result",
        )?;
        let dim = result.get("dimension").cloned().unwrap_or(JsonValue::Null);
        let decimals = case
            .get("precision")
            .and_then(|p| p.get("dimension_decimals"))
            .and_then(|d| match &dim {
                JsonValue::Str(s) => d.get(s),
                _ => None,
            })
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        line_pairs.push((
            "result".to_string(),
            JsonValue::obj(vec![
                (
                    "value",
                    result.get("value").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "unit",
                    result.get("unit").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "dimension",
                    result.get("dimension").cloned().unwrap_or(JsonValue::Null),
                ),
                ("decimals", JsonValue::Int(decimals)),
            ]),
        ));
    }
    if kind == "check" {
        let limit = copy_object(
            book_line.get("limit").unwrap_or(&JsonValue::Null),
            "book_line.limit",
        )?;
        line_pairs.push(("limit".to_string(), limit));
        let ratio = finite_number(
            book_line.get("ratio").unwrap_or(&JsonValue::Null),
            "book_line.ratio",
        )?;
        line_pairs.push(("ratio".to_string(), JsonValue::Float(ratio)));
    }
    if kind == "narrative" {
        for field in ["result", "limit", "ratio"] {
            if book_line.contains_key(field) {
                return Err(contract(format!("book_line narrative 行不得带 {}", field)));
            }
        }
    }
    let verdict = book_line.get("verdict").cloned().unwrap_or(JsonValue::Null);
    line_pairs.push(("verdict".to_string(), verdict.clone()));
    line_pairs.push((
        "depends_on".to_string(),
        match book_line.get("depends_on") {
            Some(JsonValue::Array(a)) => JsonValue::Array(a.clone()),
            _ => JsonValue::Array(Vec::new()),
        },
    ));
    line_pairs.push((
        "governing".to_string(),
        JsonValue::obj(vec![
            ("scenario_id", JsonValue::str(ctx.scenario_id)),
            ("is_governing", JsonValue::Bool(ctx.is_governing)),
        ]),
    ));
    line_pairs.push((
        "clause_refs".to_string(),
        match book_line.get("clause_refs") {
            Some(JsonValue::Array(a)) => JsonValue::Array(a.clone()),
            _ => JsonValue::Array(Vec::new()),
        },
    ));
    if let Some(warnings) = book_line.get("warnings") {
        if warnings.truthy() {
            if let JsonValue::Array(a) = warnings {
                line_pairs.push(("warnings".to_string(), JsonValue::Array(a.clone())));
            }
        }
    }
    let verdict_str = verdict.as_str().unwrap_or("");
    if !matches!(verdict_str, "ok" | "rejected" | "blocked") {
        return Err(contract(format!(
            "book_line.verdict 非法：{}",
            verdict.py_repr()
        )));
    }
    Ok(JsonValue::Object(line_pairs))
}

fn standard_versions(
    case: &JsonValue,
    clause_reviews: &[JsonValue],
) -> Result<JsonValue, OrganError> {
    let mut declared: Vec<(String, String)> = Vec::new();
    if let Some(entries) = case.get("standard_versions").and_then(|v| v.as_array()) {
        for entry in entries {
            declared.push((
                py_str(entry.get("code").unwrap_or(&JsonValue::Null)),
                py_str(entry.get("version").unwrap_or(&JsonValue::Null)),
            ));
        }
    }
    // group order = first appearance; output sorted by (code, version)
    let mut groups: Vec<(String, String, i64, i64)> = Vec::new();
    let mut seen_clauses: Vec<(String, String, String)> = Vec::new();
    for review in clause_reviews {
        if !is_mapping(review) {
            return fail("clause_reviews[] 必须是对象");
        }
        let code = py_str(review.get("code").unwrap_or(&JsonValue::Null));
        let version = py_str(review.get("version").unwrap_or(&JsonValue::Null));
        if !declared.contains(&(code.clone(), version.clone())) {
            return Err(contract(format!(
                "条款 {} {} 不在 case.standard_versions 集合内",
                code, version
            )));
        }
        if review.get("review_status").and_then(|v| v.as_str()) != Some("verified") {
            return Err(delivery_failed(format!(
                "条款 {} {} 未核对，不得出数值合格结论",
                code,
                py_str(review.get("clause").unwrap_or(&JsonValue::Null))
            )));
        }
        if !review
            .get("review_ref")
            .map(|v| v.truthy())
            .unwrap_or(false)
        {
            return Err(contract(format!(
                "条款 {} {} review_status=verified 但缺 review_ref",
                code,
                py_str(review.get("clause").unwrap_or(&JsonValue::Null))
            )));
        }
        let idx = match groups
            .iter()
            .position(|(c, v, _, _)| *c == code && *v == version)
        {
            Some(i) => i,
            None => {
                groups.push((code.clone(), version.clone(), 0, 0));
                groups.len() - 1
            }
        };
        let clause = py_str(review.get("clause").unwrap_or(&JsonValue::Null));
        let clause_key = (code.clone(), clause, version.clone());
        if seen_clauses.contains(&clause_key) {
            continue;
        }
        seen_clauses.push(clause_key);
        groups[idx].2 += 1;
        groups[idx].3 += 1;
    }
    groups.sort_by_key(|a| (a.0.clone(), a.1.clone()));
    Ok(JsonValue::Array(
        groups
            .iter()
            .map(|(code, version, count, verified)| {
                JsonValue::obj(vec![
                    ("code", JsonValue::str(code.clone())),
                    ("version", JsonValue::str(version.clone())),
                    ("clause_count", JsonValue::Int(*count)),
                    ("verified_clause_count", JsonValue::Int(*verified)),
                ])
            })
            .collect(),
    ))
}

fn integrity_json(lines: &[JsonValue]) -> JsonValue {
    let line_hashes: Vec<JsonValue> = lines
        .iter()
        .map(|line| {
            JsonValue::obj(vec![
                (
                    "line_key",
                    JsonValue::str(py_str(line.get("line_key").unwrap_or(&JsonValue::Null))),
                ),
                ("sha256", JsonValue::str(line_hash(line))),
            ])
        })
        .collect();
    JsonValue::obj(vec![
        ("algorithm", JsonValue::str("sha256")),
        (
            "canonicalization",
            JsonValue::str("utf8-json-sorted-keys-no-whitespace"),
        ),
        ("book_hash", JsonValue::str("")),
        ("line_hashes", JsonValue::Array(line_hashes)),
        ("scope", JsonValue::str("tamper_detection_only")),
    ])
}

fn build_book_value(
    case: &JsonValue,
    mut lines: Vec<JsonValue>,
    clause_reviews: &[JsonValue],
    single: Option<&JsonValue>,
) -> Result<JsonValue, OrganError> {
    let mut summary_counts: Vec<(&str, i64)> = vec![
        ("lines_total", 0),
        ("numeric", 0),
        ("check", 0),
        ("narrative", 0),
        ("ok", 0),
        ("rejected", 0),
        ("blocked", 0),
    ];
    summary_counts[0].1 = lines.len() as i64;
    for line in &lines {
        let kind = line.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(slot) = summary_counts.iter_mut().find(|(k, _)| *k == kind) {
            slot.1 += 1;
        }
        let verdict = line.get("verdict").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(slot) = summary_counts.iter_mut().find(|(k, _)| *k == verdict) {
            slot.1 += 1;
        }
    }
    let summary = JsonValue::Object(
        summary_counts
            .iter()
            .map(|(k, v)| (k.to_string(), JsonValue::Int(*v)))
            .collect(),
    );

    let mut line = lines[0].clone();
    let mut scenarios = Vec::new();
    let sections;
    if let Some(single_line) = single {
        let _ = single_line;
        // Single-line M-1 book: line is lines[0]
        let _ = &mut line;
        let scenario = case
            .get("scenarios")
            .and_then(|v| v.get_idx(0))
            .cloned()
            .unwrap_or(JsonValue::Null);
        scenarios.push(JsonValue::obj(vec![
            (
                "scenario_id",
                scenario
                    .get("scenario_id")
                    .cloned()
                    .unwrap_or(JsonValue::Null),
            ),
            (
                "label",
                scenario.get("label").cloned().unwrap_or(JsonValue::Null),
            ),
            ("active", JsonValue::Bool(true)),
            ("governing", JsonValue::Bool(true)),
            (
                "controlling_line_key",
                line.get("line_key").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "max_ratio",
                line.get("ratio").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "verdict",
                line.get("verdict").cloned().unwrap_or(JsonValue::Null),
            ),
        ]));
        let section = case
            .get("sections")
            .and_then(|v| v.get_idx(0))
            .cloned()
            .unwrap_or(JsonValue::Null);
        sections = JsonValue::Array(vec![JsonValue::obj(vec![
            (
                "section_id",
                section
                    .get("section_id")
                    .cloned()
                    .unwrap_or(JsonValue::Null),
            ),
            (
                "title",
                section.get("title").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "kind",
                section.get("kind").cloned().unwrap_or(JsonValue::Null),
            ),
            (
                "line_keys",
                JsonValue::Array(vec![line
                    .get("line_key")
                    .cloned()
                    .unwrap_or(JsonValue::Null)]),
            ),
        ])]);
    } else {
        scenarios = build_scenario_rows(case, &mut lines)?;
        sections = build_sections(case, &lines)?;
    }

    let rejected = summary_counts
        .iter()
        .find(|(k, _)| *k == "rejected")
        .unwrap()
        .1;
    let blocked = summary_counts
        .iter()
        .find(|(k, _)| *k == "blocked")
        .unwrap()
        .1;
    let status = if rejected > 0 || blocked > 0 {
        "failed"
    } else {
        "computed"
    };
    let case_id = py_str(case.get("case_id").unwrap_or(&JsonValue::Null));
    let precision = case.get("precision").cloned().unwrap_or(JsonValue::Null);
    let units = case.get("units").cloned().unwrap_or(JsonValue::Null);
    let mut book = JsonValue::obj(vec![
        ("schema_version", JsonValue::str(BOOK_SCHEMA_VERSION)),
        ("book_id", JsonValue::str(format!("book:{}", case_id))),
        (
            "case_ref",
            JsonValue::obj(vec![
                ("case_id", JsonValue::str(case_id)),
                ("case_content_hash", JsonValue::str(case_content_hash(case))),
            ]),
        ),
        (
            "module",
            JsonValue::Object(
                case.get("module")
                    .and_then(|m| m.as_object())
                    .map(|p| p.to_vec())
                    .unwrap_or_default(),
            ),
        ),
        (
            "standard_versions",
            standard_versions(case, clause_reviews)?,
        ),
        (
            "precision",
            JsonValue::obj(vec![
                (
                    "rounding",
                    precision
                        .get("rounding")
                        .cloned()
                        .unwrap_or(JsonValue::Null),
                ),
                (
                    "dimension_decimals",
                    precision
                        .get("dimension_decimals")
                        .cloned()
                        .unwrap_or(JsonValue::Null),
                ),
                (
                    "compare_epsilon",
                    units
                        .get("compare_epsilon")
                        .cloned()
                        .unwrap_or(JsonValue::Null),
                ),
                ("display_only", JsonValue::Bool(true)),
            ]),
        ),
        ("sections", sections),
        ("lines", JsonValue::Array(lines.clone())),
        ("scenarios", JsonValue::Array(scenarios)),
        ("summary", summary),
        ("integrity", integrity_json(&lines)),
        ("status", JsonValue::str(status)),
        ("refusals", JsonValue::Array(Vec::new())),
    ]);
    let hash = book_hash(&book);
    set_integrity_book_hash(&mut book, hash);
    Ok(book)
}

fn build_scenario_rows(
    case: &JsonValue,
    lines: &mut [JsonValue],
) -> Result<Vec<JsonValue>, OrganError> {
    let mut rows: Vec<JsonValue> = Vec::new();
    let scenarios = case
        .get("scenarios")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    for scenario in &scenarios {
        if scenario.get("active") != Some(&JsonValue::Bool(true)) {
            continue;
        }
        let scenario_id = py_str(scenario.get("scenario_id").unwrap_or(&JsonValue::Null));
        let candidates: Vec<&JsonValue> = lines
            .iter()
            .filter(|line| {
                line.get("governing")
                    .and_then(|g| g.get("scenario_id"))
                    .and_then(|v| v.as_str())
                    == Some(scenario_id.as_str())
            })
            .collect();
        if candidates.is_empty() {
            return Err(contract(format!("工况 {} 没有任何计算行", scenario_id)));
        }
        let mut ratio_lines: Vec<&JsonValue> = candidates
            .iter()
            .copied()
            .filter(|line| line.contains_key("ratio"))
            .collect();
        if ratio_lines.is_empty() {
            return Err(contract(format!("工况 {} 无可比越限比", scenario_id)));
        }
        ratio_lines.sort_by(|a, b| {
            let ra = a.get("ratio").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let rb = b.get("ratio").and_then(|v| v.as_f64()).unwrap_or(0.0);
            rb.partial_cmp(&ra)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    py_str(a.get("line_key").unwrap_or(&JsonValue::Null))
                        .cmp(&py_str(b.get("line_key").unwrap_or(&JsonValue::Null)))
                })
        });
        let controlling_key = py_str(ratio_lines[0].get("line_key").unwrap_or(&JsonValue::Null));
        let max_ratio = ratio_lines[0]
            .get("ratio")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        for line in lines.iter_mut() {
            let is_same_scenario = line
                .get("governing")
                .and_then(|g| g.get("scenario_id"))
                .and_then(|v| v.as_str())
                == Some(scenario_id.as_str());
            if is_same_scenario {
                let key = py_str(line.get("line_key").unwrap_or(&JsonValue::Null));
                let is_gov = key == controlling_key;
                set_governing(line, is_gov);
            }
        }
        rows.push(JsonValue::obj(vec![
            ("scenario_id", JsonValue::str(scenario_id.clone())),
            (
                "label",
                scenario.get("label").cloned().unwrap_or(JsonValue::Null),
            ),
            ("active", JsonValue::Bool(true)),
            ("governing", JsonValue::Bool(false)),
            (
                "controlling_line_key",
                JsonValue::str(controlling_key.clone()),
            ),
            ("max_ratio", JsonValue::Float(max_ratio)),
            (
                "verdict",
                JsonValue::str(if max_ratio <= 1.0 { "ok" } else { "rejected" }),
            ),
        ]));
    }
    if !rows.is_empty() {
        let mut idx = 0usize;
        let mut best = f64::NEG_INFINITY;
        for (i, row) in rows.iter().enumerate() {
            let m = row.get("max_ratio").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let better = if i == 0 {
                true
            } else {
                let prev_ratio = rows[idx]
                    .get("max_ratio")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let prev_id = py_str(rows[idx].get("scenario_id").unwrap_or(&JsonValue::Null));
                let cur_id = py_str(row.get("scenario_id").unwrap_or(&JsonValue::Null));
                m > prev_ratio || (m == prev_ratio && cur_id < prev_id)
            };
            if better {
                idx = i;
                best = m;
            }
        }
        let _ = best;
        let sid = py_str(rows[idx].get("scenario_id").unwrap_or(&JsonValue::Null));
        // top governing row
        let mut pairs = rows[idx].as_object().unwrap().to_vec();
        for (k, v) in pairs.iter_mut() {
            if k == "governing" {
                *v = JsonValue::Bool(true);
            }
        }
        let _ = sid;
        rows[idx] = JsonValue::Object(pairs);
    }
    Ok(rows)
}

fn build_sections(case: &JsonValue, lines: &[JsonValue]) -> Result<JsonValue, OrganError> {
    let mut line_by_section: Vec<(String, Vec<String>)> = Vec::new();
    for line in lines {
        let sid = py_str(line.get("section_id").unwrap_or(&JsonValue::Null));
        let key = py_str(line.get("line_key").unwrap_or(&JsonValue::Null));
        match line_by_section.iter_mut().find(|(k, _)| *k == sid) {
            Some((_, keys)) => keys.push(key),
            None => line_by_section.push((sid, vec![key])),
        }
    }
    let mut sections: Vec<JsonValue> = Vec::new();
    let mut declared: Vec<String> = Vec::new();
    if let Some(items) = case.get("sections").and_then(|v| v.as_array()) {
        for section in items {
            let sid = py_str(section.get("section_id").unwrap_or(&JsonValue::Null));
            declared.push(sid.clone());
            let keys: Vec<JsonValue> = line_by_section
                .iter()
                .find(|(k, _)| *k == sid)
                .map(|(_, keys)| keys.iter().map(|k| JsonValue::str(k.clone())).collect())
                .unwrap_or_default();
            sections.push(JsonValue::obj(vec![
                ("section_id", JsonValue::str(sid)),
                (
                    "title",
                    section.get("title").cloned().unwrap_or(JsonValue::Null),
                ),
                (
                    "kind",
                    section.get("kind").cloned().unwrap_or(JsonValue::Null),
                ),
                ("line_keys", JsonValue::Array(keys)),
            ]));
        }
    }
    let mut orphans: Vec<String> = line_by_section
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !declared.contains(k))
        .collect();
    orphans.sort();
    if !orphans.is_empty() {
        return Err(contract(format!(
            "行章节不在 case.sections：{}",
            orphans.join(", ")
        )));
    }
    Ok(JsonValue::Array(sections))
}

fn line_blocked(verdict: Option<&str>) -> Result<(), OrganError> {
    if verdict == Some("blocked") {
        return Err(delivery_failed("计算行 blocked，本切片不写半本"));
    }
    Ok(())
}

fn line_from_record(
    record: &Record,
    case: &JsonValue,
    ctx: &LineContext,
) -> Result<(JsonValue, Vec<JsonValue>), OrganError> {
    let book_line = record.evidence_get("book_line");
    let book_line = match book_line {
        Some(v) if is_mapping(v) => v,
        _ => {
            return Err(contract(format!(
                "器官未提供 book_line（module={}）",
                py_str(
                    case.get("module")
                        .and_then(|m| m.get("slug"))
                        .unwrap_or(&JsonValue::Null)
                )
            )))
        }
    };
    let expected_verdict = if record.verdict == "ok" {
        "ok"
    } else {
        "rejected"
    };
    if book_line.get("verdict").and_then(|v| v.as_str()) != Some(expected_verdict) {
        return Err(contract(format!(
            "book_line.verdict 与器官记录不一致：{}",
            record.key
        )));
    }
    line_blocked(book_line.get("verdict").and_then(|v| v.as_str()))?;
    let discovered = match book_line.get("clause_reviews") {
        Some(JsonValue::Array(items)) if !items.is_empty() => items.clone(),
        _ => {
            return Err(contract(format!(
                "book_line.clause_reviews 为空：{}",
                record.key
            )))
        }
    };
    let line = line_from_book_line(book_line, case, ctx)?;
    Ok((line, discovered))
}

/// case -> formwork-scaffold calc subject (params already in SI-mm-kN).
pub fn formwork_subject(case: &JsonValue) -> Result<JsonValue, OrganError> {
    let case_id = case.get("case_id").cloned().unwrap_or(JsonValue::Null);
    let params = param_by_id(case);
    Ok(JsonValue::obj(vec![
        ("mode", JsonValue::str("calc")),
        ("case_id", case_id),
        (
            "calc",
            JsonValue::obj(vec![
                ("module", JsonValue::str(SUPPORTED_SECTION)),
                ("card", card_from_case(case)?),
                ("book_params", book_params_from(&params)),
            ]),
        ),
    ]))
}

/// One active scenario's CFRP subject + allowed sections + effective params.
#[derive(Debug, Clone)]
pub struct MemberScenario {
    pub scenario_id: String,
    pub subject: JsonValue,
    pub allowed_sections: Vec<String>,
    pub params_view: Vec<(String, JsonValue)>,
}

/// case -> one member-strengthening calc subject per active scenario.
pub fn member_scenarios(case: &JsonValue) -> Result<Vec<MemberScenario>, OrganError> {
    let case_params = param_by_id(case);
    let section_items: Vec<JsonValue> = case
        .get("sections")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let legacy = is_legacy_member_layout(&section_items);
    let declared_sections: Vec<String> = section_items
        .iter()
        .map(|s| py_str(s.get("section_id").unwrap_or(&JsonValue::Null)))
        .collect();
    let scenarios: Vec<JsonValue> = case
        .get("scenarios")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let active: Vec<&JsonValue> = scenarios
        .iter()
        .filter(|s| s.get("active") == Some(&JsonValue::Bool(true)))
        .collect();
    if active.is_empty() {
        return Err(contract("case 没有 active 工况，无法出书"));
    }
    let case_id = case.get("case_id").cloned().unwrap_or(JsonValue::Null);
    let mut result: Vec<MemberScenario> = Vec::new();
    for scenario in active {
        let scenario_id = py_str(scenario.get("scenario_id").unwrap_or(&JsonValue::Null));
        let overrides = scenario.get("overrides");
        let effective = effective_params(&case_params, overrides);
        let mut param_pairs: Vec<(String, JsonValue)> = Vec::new();
        for (source_id, case_param_id) in MEMBER_PARAM_ALIASES {
            let value = effective
                .iter()
                .find(|(k, _)| k == case_param_id)
                .and_then(|(_, p)| p.get("value"))
                .cloned()
                .unwrap_or(JsonValue::Null);
            param_pairs.push((source_id.to_string(), value));
        }
        let mut calc_pairs: Vec<(String, JsonValue)> = vec![
            ("module".to_string(), JsonValue::str(MEMBER_MODULE)),
            ("params".to_string(), JsonValue::Object(param_pairs)),
            ("book_params".to_string(), book_params_from(&effective)),
        ];
        let allowed_sections: Vec<String> = if legacy {
            MEMBER_SECTIONS.iter().map(|(k, _)| k.to_string()).collect()
        } else {
            let section_map = scenario_sections(&scenario_id);
            let mut missing: Vec<String> = section_map
                .iter()
                .map(|(_, v)| v.clone())
                .filter(|v| !declared_sections.contains(v))
                .collect();
            missing.sort();
            if !missing.is_empty() {
                return Err(contract(format!(
                    "case.sections 缺工况 {} 的章节：{}",
                    scenario_id,
                    missing.join(", ")
                )));
            }
            let mut sections_obj: Vec<(String, JsonValue)> = Vec::new();
            let mut allowed: Vec<String> = Vec::new();
            for (base, kind) in MEMBER_SECTIONS {
                let _ = kind;
                let derived = section_map
                    .iter()
                    .find(|(b, _)| *b == base)
                    .map(|(_, v)| v.clone())
                    .unwrap();
                sections_obj.push((base.to_string(), JsonValue::str(derived.clone())));
                allowed.push(derived);
            }
            calc_pairs.push((
                "book_scenario".to_string(),
                JsonValue::obj(vec![
                    ("scenario_id", JsonValue::str(scenario_id.clone())),
                    ("sections", JsonValue::Object(sections_obj)),
                ]),
            ));
            allowed
        };
        let subject = JsonValue::obj(vec![
            ("mode", JsonValue::str("calc")),
            ("case_id", case_id.clone()),
            ("calc", JsonValue::Object(calc_pairs)),
        ]);
        result.push(MemberScenario {
            scenario_id,
            subject,
            allowed_sections,
            params_view: effective,
        });
    }
    Ok(result)
}

fn validate_same_scenario_refs(lines: &[JsonValue]) -> Result<(), OrganError> {
    let keys: Vec<String> = lines
        .iter()
        .map(|l| py_str(l.get("line_key").unwrap_or(&JsonValue::Null)))
        .collect();
    for line in lines {
        let mut stray: Vec<String> = line_refs(line)
            .into_iter()
            .filter(|r| !keys.contains(r))
            .collect();
        stray.sort();
        stray.dedup();
        if !stray.is_empty() {
            return Err(contract(format!(
                "行 {} 引用了跨工况行：{}",
                py_str(line.get("line_key").unwrap_or(&JsonValue::Null)),
                stray.join(", ")
            )));
        }
    }
    Ok(())
}

/// M-1: one record -> staging book (pure value, not written).
pub fn assemble_formwork(case: &JsonValue, records: &[Record]) -> Result<JsonValue, OrganError> {
    if records.len() != 1 {
        return Err(contract(format!(
            "book build 期望 1 条 M-1 记录，得到 {} 条",
            records.len()
        )));
    }
    let ctx = LineContext {
        allowed_sections: &[SUPPORTED_SECTION.to_string()],
        scenario_id: SUPPORTED_SCENARIO,
        is_governing: true,
        params_view: None,
    };
    let (line, discovered) = line_from_record(&records[0], case, &ctx)?;
    let lines = vec![line.clone()];
    build_book_value(case, lines, &discovered, Some(&line))
}

/// Multi-scenario CFRP records -> staging book.
pub fn assemble_member(
    case: &JsonValue,
    rows: &[(MemberScenario, Vec<Record>)],
) -> Result<JsonValue, OrganError> {
    let mut lines: Vec<JsonValue> = Vec::new();
    let mut reviews: Vec<JsonValue> = Vec::new();
    for (scenario, records) in rows {
        if records.len() != 4 {
            return Err(contract(format!(
                "book build 期望 4 条 CFRP 记录，得到 {} 条",
                records.len()
            )));
        }
        let mut scenario_lines: Vec<JsonValue> = Vec::new();
        for record in records {
            let ctx = LineContext {
                allowed_sections: &scenario.allowed_sections,
                scenario_id: &scenario.scenario_id,
                is_governing: false,
                params_view: Some(&scenario.params_view),
            };
            let (line, discovered) = line_from_record(record, case, &ctx)?;
            scenario_lines.push(line);
            reviews.extend(discovered);
        }
        validate_same_scenario_refs(&scenario_lines)?;
        lines.extend(scenario_lines);
    }
    build_book_value(case, lines, &reviews, None)
}

fn set_integrity_book_hash(book: &mut JsonValue, hash: String) {
    if let Some(pairs) = book.as_object_mut() {
        for (k, v) in pairs.iter_mut() {
            if k == "integrity" {
                v.set("book_hash", JsonValue::str(hash));
                return;
            }
        }
    }
}

fn set_governing(line: &mut JsonValue, is_governing: bool) {
    if let Some(pairs) = line.as_object_mut() {
        for (k, v) in pairs.iter_mut() {
            if k == "governing" {
                v.set("is_governing", JsonValue::Bool(is_governing));
            }
        }
    }
}
