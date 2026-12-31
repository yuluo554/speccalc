//! Tests for `speccalc_core::book_verify` (port of `tests/test_r2_book_verify.py`).

use organ_core::json::{self, JsonValue};
use speccalc_core::book;
use speccalc_core::book_verify::{verify_case, VerifyOutcome};
use std::path::PathBuf;

const CASE_ID: &str = "EX-lizhigan-nw-001";
const BOOK_VALUE: f64 = 57.68200943516513;
const RATIO: f64 = 0.2813756557812933;
const LINE_KEY: &str = "M-1.lizhigan_stability@JGJ 130-2011:5.2.6";

// ---------------------------------------------------------------------------
// Fixture helpers
// ---------------------------------------------------------------------------

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn read_text(rel: &str) -> String {
    let path = repo_root().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e))
}

fn read_json(rel: &str) -> JsonValue {
    json::parse(&read_text(rel)).unwrap_or_else(|e| panic!("parse {}: {}", rel, e))
}

fn sample_case() -> JsonValue {
    read_json("samples/r2-book/EX-lizhigan-nw-001.case.json")
}

fn sample_book_published() -> JsonValue {
    read_json("samples/r2-book/EX-lizhigan-nw-001.book.json")
}

/// Staging book: the published sample with `status` back to `computed`
/// (`book_hash` ignores `status`, so the hash is unchanged).
fn staging_book() -> JsonValue {
    let mut book_value = sample_book_published();
    book_value.set("status", JsonValue::str("computed"));
    book_value
}

fn formwork_data() -> JsonValue {
    read_json("crates/speccalc-core/data/formwork-scaffold.json")
}

fn member_data() -> JsonValue {
    read_json("crates/speccalc-core/data/member-strengthening.json")
}

// ---------------------------------------------------------------------------
// Path helpers (Python `book["lines"][0]["result"]["value"] = ...`)
// ---------------------------------------------------------------------------

enum Seg {
    Key(&'static str),
    Idx(usize),
}

fn at<'a>(value: &'a mut JsonValue, segs: &[Seg]) -> &'a mut JsonValue {
    fn step<'b>(cur: &'b mut JsonValue, seg: &Seg) -> &'b mut JsonValue {
        match (seg, cur) {
            (Seg::Key(k), JsonValue::Object(pairs)) => {
                let pos = pairs
                    .iter()
                    .position(|(key, _)| key == k)
                    .unwrap_or_else(|| panic!("missing key {}", k));
                &mut pairs[pos].1
            }
            (Seg::Idx(i), JsonValue::Array(items)) => &mut items[*i],
            _ => panic!("bad path segment"),
        }
    }
    let mut cur = value;
    for seg in segs {
        cur = step(cur, seg);
    }
    cur
}

use Seg::{Idx, Key};

/// `_reseal`: recompute every line hash and the book hash.
fn reseal(book_value: &mut JsonValue) {
    let lines = book_value
        .get("lines")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    let hashes: Vec<JsonValue> = lines
        .iter()
        .map(|line| {
            JsonValue::obj(vec![
                (
                    "line_key",
                    line.get("line_key").cloned().unwrap_or(JsonValue::Null),
                ),
                ("sha256", JsonValue::Str(book::line_hash(line))),
            ])
        })
        .collect();
    *at(book_value, &[Key("integrity"), Key("line_hashes")]) = JsonValue::Array(hashes);
    let hash = book::book_hash(book_value);
    *at(book_value, &[Key("integrity"), Key("book_hash")]) = JsonValue::Str(hash);
}

// ---------------------------------------------------------------------------
// Run helpers
// ---------------------------------------------------------------------------

fn verify_formwork(case: &JsonValue, book_value: &JsonValue) -> VerifyOutcome {
    let data = formwork_data();
    verify_case(case, book_value, Some(&data), &[])
}

fn verify_case_ok(book_value: &JsonValue) -> VerifyOutcome {
    verify_formwork(&sample_case(), book_value)
}

fn first_recompute_reason(verify: &JsonValue) -> JsonValue {
    verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .and_then(|items| {
            items
                .iter()
                .find(|r| r.get("code").and_then(|c| c.as_str()) == Some("recompute_mismatch"))
                .cloned()
        })
        .unwrap_or_else(|| panic!("no recompute_mismatch in {:?}", verify.get("reasons")))
}

fn reason_codes(verify: &JsonValue) -> Vec<String> {
    verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|r| {
                    r.get("code")
                        .and_then(|c| c.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn assert_str(value: Option<&JsonValue>, expected: &str) {
    assert_eq!(value.and_then(|v| v.as_str()), Some(expected));
}

fn assert_f64(value: Option<&JsonValue>, expected: f64) {
    let got = value.and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
    assert_eq!(got, expected);
}

// ---------------------------------------------------------------------------
// Differential probe (ignored by default): PROBE_SPEC points to a JSON file
// written by the Python oracle driver.
// ---------------------------------------------------------------------------

#[test]
#[ignore]
fn probe_dump() {
    let spec_path = match std::env::var("PROBE_SPEC") {
        Ok(p) => p,
        Err(_) => return,
    };
    let spec =
        json::parse(&std::fs::read_to_string(&spec_path).expect("read spec")).expect("parse spec");
    let cases = spec.get("cases").and_then(|v| v.as_array()).expect("cases");
    for item in cases {
        let text_of = |key: &str| -> String {
            let path = item
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| panic!("missing {}", key));
            std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {}", path, e))
        };
        let case = json::parse(&text_of("case_file")).expect("case json");
        let mut book_value = json::parse(&text_of("book_file")).expect("book json");
        // Optional non-finite patches (JSON files cannot carry NaN/Infinity).
        if let Some(patches) = item.get("nan_patches").and_then(|v| v.as_array()) {
            for patch in patches {
                let path = patch.get("path").and_then(|v| v.as_array()).expect("path");
                let replacement = match patch.get("value").and_then(|v| v.as_str()) {
                    Some("nan") => JsonValue::Float(f64::NAN),
                    Some("inf") => JsonValue::Float(f64::INFINITY),
                    Some("-inf") => JsonValue::Float(f64::NEG_INFINITY),
                    _ => JsonValue::Null,
                };
                let mut cur = &mut book_value;
                for seg in path {
                    cur = match seg {
                        JsonValue::Int(i) => match cur {
                            JsonValue::Array(items) => &mut items[*i as usize],
                            _ => panic!("bad nan path"),
                        },
                        JsonValue::Str(k) => match cur {
                            JsonValue::Object(pairs) => {
                                &mut pairs
                                    .iter_mut()
                                    .find(|(key, _)| key == k)
                                    .expect("nan path key")
                                    .1
                            }
                            _ => panic!("bad nan path"),
                        },
                        _ => panic!("bad nan path"),
                    };
                }
                *cur = replacement;
            }
        }
        let data = item.get("data_file").and_then(|v| v.as_str()).map(|path| {
            json::parse(&std::fs::read_to_string(path).expect("read data")).expect("data json")
        });
        let load_errors: Vec<JsonValue> = item
            .get("load_errors")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec())
            .unwrap_or_default();
        let outcome = verify_case(&case, &book_value, data.as_ref(), &load_errors);
        let payload = JsonValue::obj(vec![
            ("exit_code", JsonValue::Int(outcome.exit_code as i64)),
            (
                "verify_text",
                JsonValue::Str(outcome.verify.to_python_line()),
            ),
            (
                "final_book_text",
                match &outcome.final_book {
                    Some(final_book) => JsonValue::Str(final_book.to_python_line()),
                    None => JsonValue::Null,
                },
            ),
            ("markdown", JsonValue::Str(outcome.markdown.clone())),
        ]);
        let out_file = item
            .get("out_file")
            .and_then(|v| v.as_str())
            .expect("out_file");
        std::fs::write(out_file, payload.to_python_line()).expect("write out");
    }
}

// ---------------------------------------------------------------------------
// Positive / publish / determinism
// ---------------------------------------------------------------------------

#[test]
fn verify_positive_publishes_verified_book() {
    let outcome = verify_case_ok(&staging_book());
    assert_eq!(outcome.exit_code, 0);
    let final_book = outcome.final_book.expect("final book published");
    assert_str(final_book.get("status"), "verified");
    assert_str(outcome.verify.get("verdict"), "passed");
}

#[test]
fn verify_positive_documents_match_samples() {
    let outcome = verify_case_ok(&staging_book());
    assert_eq!(outcome.exit_code, 0);
    let sample_verify = read_text("samples/r2-book/EX-lizhigan-nw-001.verify.json");
    assert_eq!(outcome.verify.to_python_line(), sample_verify);
    let sample_book = read_text("samples/r2-book/EX-lizhigan-nw-001.book.json");
    let final_book = outcome.final_book.clone().expect("final book");
    assert_eq!(final_book.to_python_line(), sample_book);
    let sample_md = read_text("samples/r2-book/EX-lizhigan-nw-001.book.md");
    assert_eq!(outcome.markdown, sample_md);
}

#[test]
fn verify_positive_hashes_are_self_consistent() {
    let outcome = verify_case_ok(&staging_book());
    let book_value = outcome.final_book.clone().expect("final book");
    let verify = outcome.verify.clone();
    let recomputed = book::book_hash(&book_value);
    let book_ref = verify.get("book_ref").cloned().unwrap_or(JsonValue::Null);
    let integrity = verify.get("integrity").cloned().unwrap_or(JsonValue::Null);
    assert_str(book_ref.get("book_hash"), &recomputed);
    assert_str(
        book_value.get("integrity").and_then(|i| i.get("book_hash")),
        &recomputed,
    );
    assert_str(integrity.get("book_hash_expected"), &recomputed);
    assert_str(integrity.get("book_hash_actual"), &recomputed);
    assert_str(integrity.get("scope"), "tamper_detection_only");
    assert_eq!(
        verify
            .get("verifier")
            .and_then(|v| v.get("trusted_book_numbers")),
        Some(&JsonValue::Bool(false))
    );
    assert_str(book_ref.get("status_at_verify"), "computed");
}

#[test]
fn verify_case_ref_hashes_are_equal_for_current_case() {
    let case = sample_case();
    let outcome = verify_formwork(&case, &staging_book());
    let verify = outcome.verify.clone();
    let current = book::case_content_hash(&case);
    let case_ref = verify.get("case_ref").cloned().unwrap_or(JsonValue::Null);
    assert_str(case_ref.get("case_id"), CASE_ID);
    assert_str(case_ref.get("case_content_hash"), &current);
    assert_str(case_ref.get("current_case_hash"), &current);
    let summary = verify.get("summary").cloned().unwrap_or(JsonValue::Null);
    assert_eq!(summary.get("lines_total").and_then(|v| v.as_i64()), Some(1));
    assert_eq!(summary.get("ok").and_then(|v| v.as_i64()), Some(1));
}

#[test]
fn verify_markdown_contains_required_sections() {
    let outcome = verify_case_ok(&staging_book());
    let text = outcome.markdown;
    for needle in [
        CASE_ID,
        "formwork-scaffold",
        "0.1.0",
        "M-1",
        "公式",
        "代入",
        "中间量",
        "结果",
        "限值",
        "复核状态",
        "越限比",
        "控制工况",
        "汇总",
        "验证结论",
        "未检查项",
        "structural_safety",
        "code_text_authenticity",
        "engineering_judgement",
        "passed",
        "trusted_book_numbers=false",
        "independent_evaluator",
    ] {
        assert!(text.contains(needle), "missing {}", needle);
    }
}

#[test]
fn verify_markdown_has_no_timestamp_or_absolute_path() {
    let outcome = verify_case_ok(&staging_book());
    let text = outcome.markdown;
    assert!(!text.contains("C:\\"));
    assert!(!text.contains("C:/"));
    // no HH:MM:SS or ISO timestamps
    assert!(!text.contains("T00:"));
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(8) {
        if bytes[i].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2] == b':'
            && bytes[i + 3].is_ascii_digit()
            && bytes[i + 4].is_ascii_digit()
            && bytes[i + 5] == b':'
            && bytes[i + 6].is_ascii_digit()
            && bytes[i + 7].is_ascii_digit()
        {
            panic!("timestamp-like text in markdown");
        }
    }
}

#[test]
fn verify_two_runs_are_byte_identical() {
    let first = verify_case_ok(&staging_book());
    let second = verify_case_ok(&staging_book());
    assert_eq!(first.exit_code, second.exit_code);
    assert_eq!(
        first.verify.to_python_line(),
        second.verify.to_python_line()
    );
    assert_eq!(first.markdown, second.markdown);
    assert_eq!(
        first.final_book.map(|b| b.to_python_line()),
        second.final_book.map(|b| b.to_python_line())
    );
}

#[test]
fn verify_member_strengthening_samples_are_reproduced() {
    for (case_rel, book_rel) in [
        (
            "samples/r2-member-strengthening/CF-001-P.case.json",
            "samples/r2-member-strengthening/CF-001-P.book.json",
        ),
        (
            "samples/r2-member-strengthening-2s/CF-001-P-2S.case.json",
            "samples/r2-member-strengthening-2s/CF-001-P-2S.book.json",
        ),
    ] {
        let case = read_json(case_rel);
        let mut book_value = read_json(book_rel);
        book_value.set("status", JsonValue::str("computed"));
        let data = member_data();
        let outcome = verify_case(&case, &book_value, Some(&data), &[]);
        assert_eq!(outcome.exit_code, 0, "{}", case_rel);
        let verify_rel = book_rel.replace(".book.json", ".verify.json");
        assert_eq!(
            outcome.verify.to_python_line(),
            read_text(&verify_rel),
            "{}",
            verify_rel
        );
        let md_rel = book_rel.replace(".book.json", ".book.md");
        assert_eq!(outcome.markdown, read_text(&md_rel));
        assert_eq!(
            outcome.final_book.expect("final book").to_python_line(),
            read_text(book_rel)
        );
    }
}

// ---------------------------------------------------------------------------
// Tamper matrix (resealed: recompute still catches it)
// ---------------------------------------------------------------------------

fn expect_recompute_mismatch(book_value: &mut JsonValue, field: &str) -> VerifyOutcome {
    reseal(book_value);
    let outcome = verify_case_ok(book_value);
    assert_eq!(outcome.exit_code, 1, "exit code");
    assert!(outcome.final_book.is_none(), "must not publish");
    assert_eq!(outcome.markdown, "");
    assert_str(
        outcome
            .verify
            .get("integrity")
            .and_then(|i| i.get("status")),
        "match",
    );
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "mismatch",
    );
    let reason = first_recompute_reason(&outcome.verify);
    let message = reason.get("message").and_then(|m| m.as_str()).unwrap_or("");
    assert!(
        message.contains(&format!("first_divergence={}", field)),
        "message: {}",
        message
    );
    outcome
}

fn intermediate_index(book_value: &JsonValue, id: &str) -> usize {
    book_value
        .get("lines")
        .and_then(|v| v.get_idx(0))
        .and_then(|v| v.get("intermediates"))
        .and_then(|v| v.as_array())
        .and_then(|items| {
            items
                .iter()
                .position(|item| item.get("id").and_then(|i| i.as_str()) == Some(id))
        })
        .unwrap_or_else(|| panic!("intermediate {} not found", id))
}

fn recompute_rows(verify: &JsonValue) -> Vec<JsonValue> {
    verify
        .get("recompute")
        .and_then(|r| r.get("rows"))
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default()
}

#[test]
fn verify_tampered_result_is_caught_after_resealing() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("result"), Key("value")],
    ) = JsonValue::Float(BOOK_VALUE + 1.0);
    let outcome = expect_recompute_mismatch(&mut book_value, "result.value");
    let rows = recompute_rows(&outcome.verify);
    let reason = first_recompute_reason(&outcome.verify);
    assert_eq!(
        reason.get("where").and_then(|v| v.as_str()),
        rows[0].get("line_key").and_then(|v| v.as_str())
    );
    assert_f64(rows[0].get("book_value"), BOOK_VALUE + 1.0);
    assert_f64(rows[0].get("recomputed_value"), BOOK_VALUE);
}

#[test]
fn verify_tampered_intermediate_is_caught_after_resealing() {
    let mut book_value = staging_book();
    let idx = intermediate_index(&book_value, "phi");
    *at(
        &mut book_value,
        &[
            Key("lines"),
            Idx(0),
            Key("intermediates"),
            Idx(idx),
            Key("value"),
        ],
    ) = JsonValue::Float(0.2);
    let outcome = expect_recompute_mismatch(&mut book_value, "intermediates.phi.value");
    let rows = recompute_rows(&outcome.verify);
    assert_eq!(
        rows[0].get("recomputed_value").and_then(|v| v.as_f64()),
        Some(BOOK_VALUE)
    );
    assert_eq!(
        rows[0].get("within_tolerance"),
        Some(&JsonValue::Bool(false))
    );
}

#[test]
fn verify_tampered_formula_is_caught_after_resealing() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[
            Key("lines"),
            Idx(0),
            Key("formula"),
            Key("ir"),
            Key("comparator"),
        ],
    ) = JsonValue::str(">=");
    expect_recompute_mismatch(&mut book_value, "limit.comparator");
}

#[test]
fn verify_tampered_const_is_caught_after_resealing() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[
            Key("lines"),
            Idx(0),
            Key("formula"),
            Key("ir"),
            Key("rhs"),
            Key("value"),
        ],
    ) = JsonValue::Float(210.0);
    expect_recompute_mismatch(&mut book_value, "formula.ir.const.f");
}

#[test]
fn verify_tampered_limit_is_caught_after_resealing() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("limit"), Key("value")],
    ) = JsonValue::Float(210.0);
    expect_recompute_mismatch(&mut book_value, "limit.value");
}

#[test]
fn verify_tampered_verdict_is_caught_after_resealing() {
    let mut book_value = staging_book();
    *at(&mut book_value, &[Key("lines"), Idx(0), Key("verdict")]) = JsonValue::str("rejected");
    *at(&mut book_value, &[Key("summary"), Key("ok")]) = JsonValue::Int(0);
    *at(&mut book_value, &[Key("summary"), Key("rejected")]) = JsonValue::Int(1);
    *at(&mut book_value, &[Key("status")]) = JsonValue::str("failed");
    let outcome = expect_recompute_mismatch(&mut book_value, "verdict");
    let codes = reason_codes(&outcome.verify);
    assert!(
        codes.contains(&"line_rejected".to_string()),
        "codes: {:?}",
        codes
    );
    assert_str(outcome.verify.get("verdict"), "failed");
}

#[test]
fn verify_tampered_input_is_caught_after_resealing() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("inputs"), Idx(0), Key("value")],
    ) = JsonValue::Int(99999);
    expect_recompute_mismatch(&mut book_value, "inputs.build_height.value");
}

#[test]
fn verify_integrity_and_recompute_mismatches_are_reported_separately() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("result"), Key("value")],
    ) = JsonValue::Float(1.0);
    // no reseal
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome
            .verify
            .get("integrity")
            .and_then(|i| i.get("status")),
        "mismatch",
    );
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "mismatch",
    );
    let codes = reason_codes(&outcome.verify);
    assert!(codes.iter().filter(|c| *c == "integrity_mismatch").count() >= 1);
    assert!(codes.contains(&"recompute_mismatch".to_string()));
    assert_str(
        outcome.verify.get("integrity").and_then(|i| i.get("scope")),
        "tamper_detection_only",
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_declared_book_hash_tamper_is_integrity_only() {
    let mut book_value = staging_book();
    reseal(&mut book_value);
    let bogus = format!("sha256:{}", "1".repeat(64));
    *at(&mut book_value, &[Key("integrity"), Key("book_hash")]) = JsonValue::Str(bogus);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome
            .verify
            .get("integrity")
            .and_then(|i| i.get("status")),
        "mismatch",
    );
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "match",
    );
    assert_eq!(
        reason_codes(&outcome.verify),
        vec!["integrity_mismatch".to_string()]
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_line_hash_omission_is_integrity_mismatch() {
    let mut book_value = staging_book();
    reseal(&mut book_value);
    *at(&mut book_value, &[Key("integrity"), Key("line_hashes")]) = JsonValue::Array(Vec::new());
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome
            .verify
            .get("integrity")
            .and_then(|i| i.get("status")),
        "mismatch",
    );
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "match",
    );
    let mismatched = outcome
        .verify
        .get("integrity")
        .and_then(|i| i.get("mismatched_line_keys"))
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    assert_eq!(mismatched, vec![JsonValue::str(LINE_KEY)]);
    assert!(outcome.final_book.is_none());
}

// ---------------------------------------------------------------------------
// stale case and four-gate negative controls
// ---------------------------------------------------------------------------

#[test]
fn verify_stale_case_is_exit_one_without_publish() {
    let mut case = sample_case();
    for param in case.get("params").and_then(|v| v.as_array()).unwrap() {
        if param.get("id").and_then(|v| v.as_str()) == Some("step") {
            let mut updated = param.clone();
            updated.set("value", JsonValue::Int(1900));
            // replace via rebuild of params array
            let mut params: Vec<JsonValue> =
                case.get("params").unwrap().as_array().unwrap().to_vec();
            let pos = params
                .iter()
                .position(|p| p.get("id").and_then(|v| v.as_str()) == Some("step"))
                .unwrap();
            params[pos] = updated.clone();
            case.set("params", JsonValue::Array(params));
            let _ = updated;
            break;
        }
    }
    let outcome = verify_formwork(&case, &staging_book());
    assert_eq!(outcome.exit_code, 1);
    let reasons = outcome
        .verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .unwrap();
    assert_str(reasons[0].get("code"), "stale_case");
    let case_ref = outcome.verify.get("case_ref").unwrap();
    assert_ne!(
        case_ref.get("case_content_hash").and_then(|v| v.as_str()),
        case_ref.get("current_case_hash").and_then(|v| v.as_str())
    );
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "not_run",
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_clause_missing_fails() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("basis"), Key("clause")],
    ) = JsonValue::str("9.9.9");
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome.verify.get("clauses").and_then(|c| c.get("status")),
        "fail",
    );
    assert_str(
        outcome
            .verify
            .get("clauses")
            .and_then(|c| c.get("missing"))
            .and_then(|m| m.get_idx(0))
            .and_then(|m| m.get("clause")),
        "9.9.9",
    );
    assert!(reason_codes(&outcome.verify).contains(&"clause_missing".to_string()));
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "match",
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_clause_version_mismatch_fails() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("basis"), Key("version")],
    ) = JsonValue::str("2020");
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome.verify.get("clauses").and_then(|c| c.get("status")),
        "fail",
    );
    assert_str(
        outcome
            .verify
            .get("clauses")
            .and_then(|c| c.get("version_mismatch"))
            .and_then(|m| m.get_idx(0))
            .and_then(|m| m.get("declared_version")),
        "2020",
    );
    assert!(reason_codes(&outcome.verify).contains(&"clause_version_mismatch".to_string()));
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_review_ref_gate_fails() {
    let mut book_value = staging_book();
    if let JsonValue::Object(pairs) = at(&mut book_value, &[Key("lines"), Idx(0), Key("basis")]) {
        pairs.retain(|(key, _)| key != "review_ref");
    }
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    let clauses = outcome
        .verify
        .get("clauses")
        .cloned()
        .unwrap_or(JsonValue::Null);
    assert_str(clauses.get("status"), "fail");
    assert_eq!(
        clauses
            .get("unverified_numeric_ok")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec()),
        Some(vec![JsonValue::str(LINE_KEY)])
    );
    assert!(reason_codes(&outcome.verify).contains(&"unverified_basis".to_string()));
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_unverified_basis_status_fails() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("basis"), Key("review_status")],
    ) = JsonValue::str("unverified");
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    let clauses = outcome
        .verify
        .get("clauses")
        .cloned()
        .unwrap_or(JsonValue::Null);
    assert_str(clauses.get("status"), "fail");
    assert!(clauses
        .get("unverified_numeric_ok")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false));
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_units_cross_dimension_add_fails() {
    let mut book_value = staging_book();
    let idx = intermediate_index(&book_value, "area_m2");
    *at(
        &mut book_value,
        &[
            Key("lines"),
            Idx(0),
            Key("intermediates"),
            Idx(idx),
            Key("expr"),
            Key("op"),
        ],
    ) = JsonValue::str("+");
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    let units = outcome
        .verify
        .get("units")
        .cloned()
        .unwrap_or(JsonValue::Null);
    assert_str(units.get("status"), "fail");
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "not_run",
    );
    assert!(units
        .get("violations")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false));
    assert!(reason_codes(&outcome.verify).contains(&"unit_dimension_mismatch".to_string()));
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_units_convert_factor_fails() {
    let mut book_value = staging_book();
    let idx = intermediate_index(&book_value, "la_m");
    *at(
        &mut book_value,
        &[
            Key("lines"),
            Idx(0),
            Key("intermediates"),
            Idx(idx),
            Key("expr"),
            Key("factor"),
        ],
    ) = JsonValue::Float(999.0);
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome.verify.get("units").and_then(|u| u.get("status")),
        "fail",
    );
    let reasons = outcome
        .verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .unwrap()
        .to_vec();
    assert!(
        reasons.iter().any(|r| r
            .get("message")
            .and_then(|m| m.as_str())
            .map(|m| m.contains("convert.factor"))
            .unwrap_or(false)),
        "no convert.factor reason"
    );
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "not_run",
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_units_input_unit_mismatch_fails() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("inputs"), Idx(0), Key("unit")],
    ) = JsonValue::str("kN");
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    let units = outcome
        .verify
        .get("units")
        .cloned()
        .unwrap_or(JsonValue::Null);
    assert_str(units.get("status"), "fail");
    assert_str(
        units
            .get("violations")
            .and_then(|v| v.get_idx(0))
            .and_then(|v| v.get("node_path")),
        "inputs[0]",
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_coverage_missing_section_fails() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("sections"), Idx(0), Key("line_keys")],
    ) = JsonValue::Array(Vec::new());
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    let coverage = outcome
        .verify
        .get("coverage")
        .cloned()
        .unwrap_or(JsonValue::Null);
    assert_str(coverage.get("status"), "fail");
    assert_eq!(
        coverage
            .get("missing_sections")
            .and_then(|v| v.as_array())
            .map(|a| a.to_vec()),
        Some(vec![JsonValue::str("M-1")])
    );
    assert!(reason_codes(&outcome.verify).contains(&"section_missing".to_string()));
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_coverage_orphan_line_fails() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("sections"), Idx(0), Key("line_keys")],
    ) = JsonValue::Array(vec![JsonValue::str("M-1.orphan@JGJ 130-2011:5.2.6")]);
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome.verify.get("coverage").and_then(|c| c.get("status")),
        "fail",
    );
    assert!(reason_codes(&outcome.verify).contains(&"line_orphan".to_string()));
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_scenario_missing_fails() {
    let mut book_value = staging_book();
    *at(&mut book_value, &[Key("scenarios")]) = JsonValue::Array(Vec::new());
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome
            .verify
            .get("scenarios")
            .and_then(|s| s.get("status")),
        "fail",
    );
    assert!(reason_codes(&outcome.verify).contains(&"scenario_not_computed".to_string()));
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_scenario_governing_mismatch_fails() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("scenarios"), Idx(0), Key("max_ratio")],
    ) = JsonValue::Float(RATIO + 0.1);
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    let scenarios = outcome
        .verify
        .get("scenarios")
        .cloned()
        .unwrap_or(JsonValue::Null);
    assert_str(scenarios.get("status"), "fail");
    assert!(scenarios
        .get("mismatches")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false));
    assert!(reason_codes(&outcome.verify).contains(&"governing_mismatch".to_string()));
    assert!(outcome.final_book.is_none());
}

// ---------------------------------------------------------------------------
// Contract violations (exit 3)
// ---------------------------------------------------------------------------

#[test]
fn verify_contract_module_version_mismatch_is_exit_three() {
    let mut book_value = staging_book();
    *at(&mut book_value, &[Key("module"), Key("version")]) = JsonValue::str("9.9.9");
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 3);
    assert_str(outcome.verify.get("verdict"), "refused");
    assert!(reason_codes(&outcome.verify).contains(&"contract_violation".to_string()));
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "not_run",
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_contract_duplicate_line_key_is_exit_three() {
    let mut book_value = staging_book();
    let first_line = book_value
        .get("lines")
        .and_then(|v| v.get_idx(0))
        .cloned()
        .unwrap();
    if let Some(lines) = book_value
        .get("lines")
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
    {
        let mut updated = lines.clone();
        updated.push(first_line);
        book_value.set("lines", JsonValue::Array(updated));
    }
    *at(&mut book_value, &[Key("summary"), Key("lines_total")]) = JsonValue::Int(2);
    *at(&mut book_value, &[Key("summary"), Key("check")]) = JsonValue::Int(2);
    *at(&mut book_value, &[Key("summary"), Key("ok")]) = JsonValue::Int(2);
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 3);
    let messages: Vec<String> = outcome
        .verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|r| {
                    r.get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    assert!(
        messages.iter().any(|m| m.contains("line_key 重复")),
        "messages: {:?}",
        messages
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_contract_summary_inconsistency_is_exit_three() {
    let mut book_value = staging_book();
    *at(&mut book_value, &[Key("summary"), Key("ok")]) = JsonValue::Int(0);
    *at(&mut book_value, &[Key("summary"), Key("rejected")]) = JsonValue::Int(1);
    *at(&mut book_value, &[Key("status")]) = JsonValue::str("failed");
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 3);
    let messages: Vec<String> = outcome
        .verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|r| {
                    r.get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("summary.ok=0") || m.contains("summary.rejected=1")),
        "messages: {:?}",
        messages
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_failed_book_is_not_published() {
    let mut book_value = staging_book();
    let line = at(&mut book_value, &[Key("lines"), Idx(0)]);
    line.set("verdict", JsonValue::str("rejected"));
    *at(&mut book_value, &[Key("summary"), Key("ok")]) = JsonValue::Int(0);
    *at(&mut book_value, &[Key("summary"), Key("rejected")]) = JsonValue::Int(1);
    *at(&mut book_value, &[Key("status")]) = JsonValue::str("failed");
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert!(outcome.final_book.is_none());
    assert_eq!(outcome.markdown, "");
    assert_str(outcome.verify.get("verdict"), "failed");
    assert_str(
        outcome
            .verify
            .get("book_ref")
            .and_then(|r| r.get("status_at_verify")),
        "failed",
    );
    assert!(reason_codes(&outcome.verify).contains(&"line_rejected".to_string()));
}

#[test]
fn verify_status_refused_reports_line_blocked() {
    let mut book_value = staging_book();
    *at(&mut book_value, &[Key("status")]) = JsonValue::str("refused");
    *at(&mut book_value, &[Key("refusals")]) =
        JsonValue::Array(vec![JsonValue::str("因为没有依据")]);
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome
            .verify
            .get("book_ref")
            .and_then(|r| r.get("status_at_verify")),
        "refused",
    );
    let reasons = outcome
        .verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .unwrap()
        .to_vec();
    assert!(reasons.iter().any(|r| {
        r.get("code").and_then(|c| c.as_str()) == Some("line_blocked")
            && r.get("where").and_then(|w| w.as_str()) == Some("book.status")
    }));
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_recomputes_from_case_not_book_numbers() {
    let mut book_value = staging_book();
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("result"), Key("value")],
    ) = JsonValue::Float(1.0);
    let idx = intermediate_index(&book_value, "phi");
    *at(
        &mut book_value,
        &[
            Key("lines"),
            Idx(0),
            Key("intermediates"),
            Idx(idx),
            Key("value"),
        ],
    ) = JsonValue::Float(999.0);
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 1);
    let rows = recompute_rows(&outcome.verify);
    assert_eq!(
        rows[0].get("book_value").and_then(|v| v.as_f64()),
        Some(1.0)
    );
    assert_eq!(
        rows[0].get("recomputed_value").and_then(|v| v.as_f64()),
        Some(BOOK_VALUE)
    );
    assert_ne!(
        rows[0].get("recomputed_value").and_then(|v| v.as_f64()),
        Some(999.0)
    );
    assert!(reason_codes(&outcome.verify).contains(&"recompute_mismatch".to_string()));
}

#[test]
fn verify_invalid_book_id_falls_back() {
    let mut book_value = staging_book();
    *at(&mut book_value, &[Key("book_id")]) = JsonValue::str("book:CON");
    reseal(&mut book_value);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 0);
    assert_str(
        outcome
            .verify
            .get("book_ref")
            .and_then(|r| r.get("book_id")),
        "book:EX-lizhigan-nw-001",
    );
}

#[test]
fn verify_missing_module_data_refuses_with_load_error() {
    let book_value = staging_book();
    let load_errors = vec![JsonValue::obj(vec![
        ("where", JsonValue::str("module")),
        (
            "message",
            JsonValue::str("缺少模块 data：formwork-scaffold.json"),
        ),
    ])];
    let outcome = verify_case(&sample_case(), &book_value, None, &load_errors);
    assert_eq!(outcome.exit_code, 3);
    assert_str(outcome.verify.get("verdict"), "refused");
    let codes = reason_codes(&outcome.verify);
    assert!(codes.contains(&"contract_violation".to_string()));
    assert_str(
        outcome.verify.get("clauses").and_then(|c| c.get("status")),
        "not_run",
    );
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "not_run",
    );
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_non_finite_result_value_is_contract_violation() {
    let mut book_value = staging_book();
    reseal(&mut book_value);
    *at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("result"), Key("value")],
    ) = JsonValue::Float(f64::NAN);
    let outcome = verify_case_ok(&book_value);
    assert_eq!(outcome.exit_code, 3);
    assert_str(outcome.verify.get("verdict"), "refused");
    let messages: Vec<String> = outcome
        .verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|r| {
                    r.get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        messages[0],
        "书内含非有限数值（JSON 不可发布）：book.lines[0].result.value"
    );
    assert_eq!(messages[1], "lines[0].result.value 必须是有限数值");
    assert!(outcome.final_book.is_none());
}

// ---------------------------------------------------------------------------
// Independent evaluator: table lookup modes (synthetic single-line books)
// ---------------------------------------------------------------------------

fn phi_flat() -> std::collections::BTreeMap<i64, f64> {
    let data = formwork_data();
    let mut flat = std::collections::BTreeMap::new();
    let rows = data
        .get("tables")
        .and_then(|t| t.get("phi"))
        .and_then(|p| p.get("rows"))
        .and_then(|r| r.as_object())
        .map(|p| p.to_vec())
        .unwrap_or_default();
    for (base_text, values) in rows {
        let base: i64 = base_text.parse().expect("int base");
        for (offset, value) in values.as_array().expect("rows list").iter().enumerate() {
            flat.insert(base + offset as i64, value.as_f64().expect("float"));
        }
    }
    flat
}

/// Build a staging book whose only line evaluates `phi(lambda)` via the table
/// node with the given lookup mode.
fn phi_probe_book(lam: f64, mode: &str) -> JsonValue {
    let mut book_value = staging_book();
    let lambda_expr = JsonValue::obj(vec![
        ("kind", JsonValue::str("num")),
        ("value", JsonValue::Float(lam)),
        ("unit", JsonValue::str("-")),
        ("dimension", JsonValue::str("ratio")),
    ]);
    let phi_expr = JsonValue::obj(vec![
        ("kind", JsonValue::str("table")),
        ("table_id", JsonValue::str("JGJ130-A.0.6-phi")),
        (
            "row",
            JsonValue::obj(vec![("lambda", JsonValue::Float(lam))]),
        ),
        ("column", JsonValue::str("Q235")),
        ("lookup_mode", JsonValue::str(mode)),
    ]);
    let intermediates = JsonValue::Array(vec![
        JsonValue::obj(vec![
            ("id", JsonValue::str("lambda")),
            ("symbol", JsonValue::str("λ")),
            ("expr", lambda_expr),
            ("value", JsonValue::Float(lam)),
            ("unit", JsonValue::str("-")),
            ("dimension", JsonValue::str("ratio")),
        ]),
        JsonValue::obj(vec![
            ("id", JsonValue::str("phi")),
            ("symbol", JsonValue::str("φ")),
            ("expr", phi_expr),
            ("value", JsonValue::Float(0.0)),
            ("unit", JsonValue::str("-")),
            ("dimension", JsonValue::str("ratio")),
        ]),
    ]);
    let line = at(&mut book_value, &[Key("lines"), Idx(0)]);
    line.set("kind", JsonValue::str("numeric"));
    line.set(
        "formula",
        JsonValue::obj(vec![
            ("readable", JsonValue::str("phi table probe")),
            (
                "ir",
                JsonValue::obj(vec![
                    ("kind", JsonValue::str("intermediate")),
                    ("id", JsonValue::str("phi")),
                ]),
            ),
        ]),
    );
    line.set("intermediates", intermediates);
    line.set(
        "result",
        JsonValue::obj(vec![
            ("value", JsonValue::Float(0.0)),
            ("unit", JsonValue::str("-")),
            ("dimension", JsonValue::str("ratio")),
            ("decimals", JsonValue::Int(3)),
        ]),
    );
    line.set("verdict", JsonValue::str("ok"));
    line.set("inputs", JsonValue::Array(Vec::new()));
    if let JsonValue::Object(pairs) = line {
        pairs.retain(|(key, _)| key != "limit" && key != "ratio");
    }
    *at(&mut book_value, &[Key("summary"), Key("numeric")]) = JsonValue::Int(1);
    *at(&mut book_value, &[Key("summary"), Key("check")]) = JsonValue::Int(0);
    reseal(&mut book_value);
    book_value
}

#[test]
fn verify_evaluator_table_lookup_modes() {
    let flat = phi_flat();
    let recomputed = |lam: f64, mode: &str| -> Option<f64> {
        let outcome = verify_case_ok(&phi_probe_book(lam, mode));
        let rows = recompute_rows(&outcome.verify);
        if rows.is_empty() {
            return None;
        }
        rows[0].get("recomputed_value").and_then(|v| v.as_f64())
    };
    assert_eq!(recomputed(196.0, "exact"), Some(flat[&196]));
    assert_eq!(recomputed(196.4, "floor"), Some(flat[&196]));
    assert_eq!(recomputed(196.4, "ceil"), Some(flat[&197]));
    let linear = recomputed(196.5, "linear").expect("linear value");
    assert!((linear - (flat[&196] + flat[&197]) / 2.0).abs() <= 1e-15 * linear.abs().max(1.0));
    // exact misses a non-tick value -> domain error -> recompute mismatch
    let outcome = verify_case_ok(&phi_probe_book(196.4, "exact"));
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome
            .verify
            .get("recompute")
            .and_then(|r| r.get("status")),
        "mismatch",
    );
}

// ---------------------------------------------------------------------------
// Member-strengthening: multi-scenario gates
// ---------------------------------------------------------------------------

fn member_case(rel: &str) -> JsonValue {
    read_json(rel)
}

#[test]
fn verify_member_two_scenarios_governing_gate() {
    let case = member_case("samples/r2-member-strengthening-2s/CF-001-P-2S.case.json");
    let mut book_value = read_json("samples/r2-member-strengthening-2s/CF-001-P-2S.book.json");
    book_value.set("status", JsonValue::str("computed"));
    let data = member_data();
    let outcome = verify_case(&case, &book_value, Some(&data), &[]);
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(
        outcome
            .verify
            .get("scenarios")
            .and_then(|s| s.get("governing_expected"))
            .and_then(|v| v.as_array()),
        Some(&[JsonValue::str("C2")][..])
    );

    // tamper the scenario max_ratio -> governing mismatch
    let slot = at(
        &mut book_value,
        &[Key("scenarios"), Idx(0), Key("max_ratio")],
    );
    let ratio = slot.as_f64().expect("max_ratio float");
    *slot = JsonValue::Float(ratio + 0.1);
    reseal(&mut book_value);
    let outcome = verify_case(&case, &book_value, Some(&data), &[]);
    assert_eq!(outcome.exit_code, 1);
    assert_str(
        outcome
            .verify
            .get("scenarios")
            .and_then(|s| s.get("status")),
        "fail",
    );
    assert!(reason_codes(&outcome.verify).contains(&"governing_mismatch".to_string()));
    assert!(outcome.final_book.is_none());
}

#[test]
fn verify_member_scenario_flip_is_governing_mismatch() {
    let case = member_case("samples/r2-member-strengthening-2s/CF-001-P-2S.case.json");
    let mut book_value = read_json("samples/r2-member-strengthening-2s/CF-001-P-2S.book.json");
    book_value.set("status", JsonValue::str("computed"));
    *at(
        &mut book_value,
        &[Key("scenarios"), Idx(1), Key("governing")],
    ) = JsonValue::Bool(false);
    reseal(&mut book_value);
    let data = member_data();
    let outcome = verify_case(&case, &book_value, Some(&data), &[]);
    assert_eq!(outcome.exit_code, 1);
    let mismatches = outcome
        .verify
        .get("scenarios")
        .and_then(|s| s.get("mismatches"))
        .and_then(|v| v.as_array())
        .map(|a| a.to_vec())
        .unwrap_or_default();
    assert!(
        mismatches.iter().any(|m| {
            m.get("expected").and_then(|v| v.as_str()) == Some("C2")
                && m.get("observed").and_then(|v| v.as_str()) == Some("none")
        }),
        "mismatches: {:?}",
        mismatches
    );
}

#[test]
fn verify_member_line_ref_resolution_contract_error() {
    // A line referencing an undeclared line is a contract violation (exit 3).
    let case = member_case("samples/r2-member-strengthening-2s/CF-001-P-2S.case.json");
    let mut book_value = read_json("samples/r2-member-strengthening-2s/CF-001-P-2S.book.json");
    book_value.set("status", JsonValue::str("computed"));
    let ir = at(
        &mut book_value,
        &[Key("lines"), Idx(0), Key("formula"), Key("ir")],
    );
    *ir = JsonValue::obj(vec![
        ("kind", JsonValue::str("compare")),
        ("comparator", JsonValue::str("<=")),
        (
            "lhs",
            JsonValue::obj(vec![
                ("kind", JsonValue::str("op")),
                ("op", JsonValue::str("+")),
                (
                    "args",
                    JsonValue::Array(vec![
                        JsonValue::obj(vec![
                            ("kind", JsonValue::str("line")),
                            (
                                "line_key",
                                JsonValue::str("C1-CF1.missing@GB 50367-2013:10.2.2"),
                            ),
                        ]),
                        JsonValue::obj(vec![
                            ("kind", JsonValue::str("num")),
                            ("value", JsonValue::Float(1.0)),
                            ("unit", JsonValue::str("-")),
                            ("dimension", JsonValue::str("ratio")),
                        ]),
                    ]),
                ),
            ]),
        ),
        (
            "rhs",
            JsonValue::obj(vec![
                ("kind", JsonValue::str("num")),
                ("value", JsonValue::Float(2.0)),
                ("unit", JsonValue::str("-")),
                ("dimension", JsonValue::str("ratio")),
            ]),
        ),
    ]);
    reseal(&mut book_value);
    let data = member_data();
    let outcome = verify_case(&case, &book_value, Some(&data), &[]);
    assert_eq!(outcome.exit_code, 3);
    let messages: Vec<String> = outcome
        .verify
        .get("reasons")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|r| {
                    r.get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    assert!(
        messages.iter().any(|m| m.contains("引用不存在的行")),
        "messages: {:?}",
        messages
    );
}
