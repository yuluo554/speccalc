//! Tests for the member-strengthening organ (mirrors the legacy
//! tests/test_member_strengthening.py expectations: exact numbers, messages,
//! verdicts and error exits).

use organ_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::{parse, JsonValue};
use organ_core::ledger::Record;
use speccalc_core::organs::member_strengthening as organ;

const BASIS_JSON: &str = include_str!("../../../samples/member-strengthening/basis.json");
const ANCHOR_JSON: &str =
    include_str!("../../../samples/member-strengthening/post-rebar-case-pr-001.json");
const SCHEME_JSON: &str = include_str!("../../../samples/member-strengthening/scheme-example.json");
const CHECKLIST_JSON: &str =
    include_str!("../../../samples/member-strengthening/checklist-example.json");

fn basis() -> Basis {
    Basis::from_clauses_json(&parse(BASIS_JSON).unwrap()).unwrap()
}

fn eval(subject: &JsonValue) -> Result<Vec<Record>, OrganError> {
    organ::evaluate(subject, &basis())
}

fn ok_records(subject: &JsonValue) -> Vec<Record> {
    eval(subject).unwrap_or_else(|e| panic!("unexpected error: {}", e.message))
}

fn row<'a>(records: &'a [Record], item_id: &str) -> &'a Record {
    records
        .iter()
        .find(|r| r.key == item_id)
        .unwrap_or_else(|| panic!("missing record {item_id}"))
}

fn ev(record: &Record, key: &str) -> JsonValue {
    record
        .evidence_get(key)
        .cloned()
        .unwrap_or_else(|| panic!("missing evidence {key}"))
}

fn ev_f(record: &Record, key: &str) -> f64 {
    ev(record, key)
        .as_f64()
        .unwrap_or_else(|| panic!("evidence {key} not numeric"))
}

fn approx(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1.0)
}

fn calc_subject(
    module: &str,
    base: &[(&str, JsonValue)],
    overrides: &[(&str, JsonValue)],
) -> JsonValue {
    let mut params: Vec<(String, JsonValue)> = base
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    for (k, v) in overrides {
        if let Some(slot) = params.iter_mut().find(|(key, _)| key == k) {
            slot.1 = v.clone();
        } else {
            params.push((k.to_string(), v.clone()));
        }
    }
    JsonValue::obj(vec![
        ("mode", JsonValue::str("calc")),
        ("case_id", JsonValue::str("T")),
        (
            "calc",
            JsonValue::obj(vec![
                ("module", JsonValue::str(module)),
                ("params", JsonValue::Object(params)),
            ]),
        ),
    ])
}

fn cfrp_base() -> Vec<(&'static str, JsonValue)> {
    vec![
        ("b", JsonValue::Float(250.0)),
        ("h", JsonValue::Float(500.0)),
        ("fc", JsonValue::Float(14.3)),
        ("As", JsonValue::Float(1520.0)),
        ("fy", JsonValue::Float(360.0)),
        ("Afe", JsonValue::Float(101.0)),
        ("Ecf", JsonValue::Float(240000.0)),
        ("M0", JsonValue::Float(0.0)),
        ("M", JsonValue::Float(180.0)),
        ("ff", JsonValue::Float(2300.0)),
        ("ef", JsonValue::Float(0.01)),
        ("as", JsonValue::Float(35.0)),
        ("xi_b", JsonValue::Float(0.518)),
        ("Es", JsonValue::Float(200000.0)),
    ]
}

fn cfrp(overrides: &[(&str, JsonValue)]) -> JsonValue {
    calc_subject("cfrp_beam_flexure", &cfrp_base(), overrides)
}

fn plate_base() -> Vec<(&'static str, JsonValue)> {
    vec![
        ("b", JsonValue::Float(250.0)),
        ("h", JsonValue::Float(500.0)),
        ("fc", JsonValue::Float(14.3)),
        ("As", JsonValue::Float(1520.0)),
        ("fy", JsonValue::Float(360.0)),
        ("Ap", JsonValue::Float(600.0)),
        ("fp", JsonValue::Float(215.0)),
        ("M0", JsonValue::Float(0.0)),
        ("M", JsonValue::Float(190.0)),
        ("as", JsonValue::Float(35.0)),
        ("xi_b", JsonValue::Float(0.518)),
        ("Es", JsonValue::Float(200000.0)),
        ("Esp", JsonValue::Float(206000.0)),
    ]
}

fn plate(overrides: &[(&str, JsonValue)]) -> JsonValue {
    calc_subject("steel_plate_flexure", &plate_base(), overrides)
}

fn enlarge_base() -> Vec<(&'static str, JsonValue)> {
    vec![
        ("b", JsonValue::Float(250.0)),
        ("h", JsonValue::Float(500.0)),
        ("bf", JsonValue::Float(250.0)),
        ("hf", JsonValue::Float(100.0)),
        ("fc", JsonValue::Float(14.3)),
        ("fc2", JsonValue::Float(16.7)),
        ("As", JsonValue::Float(1520.0)),
        ("fy", JsonValue::Float(360.0)),
        ("As2", JsonValue::Float(628.0)),
        ("fy2", JsonValue::Float(360.0)),
        ("as", JsonValue::Float(35.0)),
        ("as2", JsonValue::Float(45.0)),
        ("M0", JsonValue::Float(0.0)),
        ("M", JsonValue::Float(220.0)),
        ("Es", JsonValue::Float(200000.0)),
    ]
}

fn enlarge(overrides: &[(&str, JsonValue)]) -> JsonValue {
    calc_subject("section_enlarge_flexure", &enlarge_base(), overrides)
}

fn anchor_base() -> Vec<(&'static str, JsonValue)> {
    vec![
        ("fc", JsonValue::Float(30.0)),
        ("fy", JsonValue::Float(300.0)),
        ("d", JsonValue::Float(12.0)),
        ("ld", JsonValue::Float(260.0)),
        ("alpha_spt", JsonValue::Float(0.8)),
        ("fbd", JsonValue::Float(2.5)),
        ("psi_br", JsonValue::Float(1.0)),
        ("psi_w", JsonValue::Float(1.1)),
        ("psi_T", JsonValue::Float(1.0)),
        ("psi_ae", JsonValue::Float(1.0)),
    ]
}

fn anchor(overrides: &[(&str, JsonValue)]) -> JsonValue {
    calc_subject("post_rebar_anchor", &anchor_base(), overrides)
}

fn nav<'a>(v: &'a mut JsonValue, path: &[&str]) -> &'a mut JsonValue {
    let mut cur = v;
    for key in path {
        cur = match cur {
            JsonValue::Object(pairs) => {
                let idx = pairs
                    .iter()
                    .position(|(k, _)| k == key)
                    .unwrap_or_else(|| panic!("missing key {key}"));
                &mut pairs[idx].1
            }
            JsonValue::Array(items) => {
                let idx: usize = key.parse().expect("array index");
                &mut items[idx]
            }
            _ => panic!("cannot navigate into scalar at {key}"),
        };
    }
    cur
}

fn scheme_subject() -> JsonValue {
    parse(SCHEME_JSON).unwrap()
}

// ---------------------------------------------------------------------------
// CFRP
// ---------------------------------------------------------------------------
#[test]
fn cfrp_sample_four_records_ok() {
    let records = ok_records(&cfrp(&[]));
    assert_eq!(records.len(), 4);
    let flexure = row(&records, "cfrp.flexure");
    assert_eq!(flexure.verdict, "ok");
    assert_eq!(flexure.id, "cfrp.flexure@GB 50367-2013:10.2.3");
    assert_eq!(flexure.basis_field_text(0), "GB 50367-2013");
    assert_eq!(flexure.basis_field_text(1), "10.2.3");
    assert_eq!(flexure.basis_field_text(2), "2013");
}

#[test]
fn cfrp_sample_matches_old_truth() {
    let records = ok_records(&cfrp(&[]));
    let flexure = row(&records, "cfrp.flexure");
    assert!(approx(ev_f(flexure, "Mu_kNm"), 244.02356775216916, 1e-9));
    assert!(approx(ev_f(flexure, "x_mm"), 179.42409144534952, 1e-9));
    assert!(approx(ev_f(flexure, "psi_f"), 0.4056871584895591, 1e-9));
    assert!(approx(
        ev_f(flexure, "ratio"),
        180.0 / 244.02356775216916,
        1e-9
    ));
    assert!(ev_f(flexure, "M_kNm") == 180.0);
    assert_eq!(ev(flexure, "infeasible"), JsonValue::Bool(false));
}

#[test]
fn cfrp_sample_message_is_exact() {
    let records = ok_records(&cfrp(&[]));
    let flexure = row(&records, "cfrp.flexure");
    assert_eq!(
        flexure.message,
        "M=180 kN·m / Mu=244.023568 kN·m = 0.737634（x=179.424091 mm，ψf=0.405687）"
    );
}

#[test]
fn cfrp_x_limit_record_uses_85_percent_xi_b() {
    let records = ok_records(&cfrp(&[]));
    let xi = row(&records, "cfrp.xi-limit");
    assert_eq!(xi.verdict, "ok");
    assert!(approx(ev_f(xi, "xi_bf"), 0.85 * 0.518, 1e-12));
    assert!(approx(ev_f(xi, "limit_mm"), 0.85 * 0.518 * 465.0, 1e-12));
    assert_eq!(ev(xi, "xi_b"), JsonValue::Float(0.518));
}

#[test]
fn cfrp_x_limit_rejected_when_over_reinforced() {
    let records = ok_records(&cfrp(&[("Afe", JsonValue::Float(400.0))]));
    assert_eq!(row(&records, "cfrp.xi-limit").verdict, "rejected");
}

#[test]
fn cfrp_optional_xi_b_can_be_absent() {
    let base: Vec<(&str, JsonValue)> = cfrp_base()
        .into_iter()
        .filter(|(k, _)| *k != "xi_b")
        .collect();
    let subject = calc_subject("cfrp_beam_flexure", &base, &[]);
    let records = ok_records(&subject);
    let xi = row(&records, "cfrp.xi-limit");
    assert_eq!(xi.verdict, "ok");
    assert_eq!(ev(xi, "checked"), JsonValue::Bool(false));
    assert_eq!(ev(xi, "xi_b"), JsonValue::Null);
}

#[test]
fn cfrp_capacity_increase_is_ok() {
    let records = ok_records(&cfrp(&[]));
    let rec = row(&records, "cfrp.capacity-increase");
    assert_eq!(rec.verdict, "ok");
    assert!((ev_f(rec, "increase") - 0.14796815).abs() < 1e-6);
    assert_eq!(ev(rec, "limit"), JsonValue::Float(0.4));
}

#[test]
fn cfrp_need_adjust_when_capacity_short() {
    let records = ok_records(&cfrp(&[
        ("M", JsonValue::Float(260.0)),
        ("Afe", JsonValue::Float(50.0)),
    ]));
    let flexure = row(&records, "cfrp.flexure");
    assert_eq!(flexure.verdict, "rejected");
    assert!(ev_f(flexure, "Afe_req_mm2") > 50.0);
}

#[test]
fn cfrp_infeasible_when_moment_too_large() {
    let records = ok_records(&cfrp(&[("M", JsonValue::Float(350.0))]));
    let flexure = row(&records, "cfrp.flexure");
    assert_eq!(flexure.verdict, "rejected");
    assert_eq!(ev(flexure, "infeasible"), JsonValue::Bool(true));
    assert!(flexure
        .message
        .ends_with("；需求受压区高度越限，粘贴纤维复合材加固不可行"));
}

#[test]
fn cfrp_secondary_strain_activates_with_m0() {
    let records = ok_records(&cfrp(&[("M0", JsonValue::Float(80.0))]));
    let rec = row(&records, "cfrp.secondary-strain");
    assert_eq!(ev(rec, "activated"), JsonValue::Bool(true));
    assert!((ev_f(rec, "alpha_f") - 1.1716).abs() < 1e-4);
    assert!(ev_f(rec, "epsilon_f0") > 0.0);
}

#[test]
fn cfrp_alpha_f_adjust_when_low_stress() {
    let records = ok_records(&cfrp(&[
        ("M0", JsonValue::Float(80.0)),
        ("sigma_s0", JsonValue::Float(140.0)),
        ("rho_te", JsonValue::Float(0.04)),
    ]));
    let warnings = ev(row(&records, "cfrp.flexure"), "warnings");
    let items = warnings.as_array().unwrap().to_vec();
    assert!(items
        .iter()
        .any(|w| w.as_str().unwrap_or("").contains("×0.9")));
}

#[test]
fn cfrp_km_multi_layer_record() {
    let records = ok_records(&cfrp(&[
        ("nf", JsonValue::Int(3)),
        ("tf", JsonValue::Float(0.167)),
    ]));
    assert_eq!(records.len(), 5);
    let rec = row(&records, "cfrp.km");
    assert!(approx(ev_f(rec, "km"), 0.7696103896103895, 1e-9));
    assert_eq!(rec.basis_field_text(1), "10.2.4");
    assert_eq!(ev(rec, "nf"), JsonValue::Int(3));
}

#[test]
fn cfrp_x_below_two_ap_clamped() {
    let records = ok_records(&cfrp(&[
        ("Asc", JsonValue::Float(402.0)),
        ("ap", JsonValue::Float(120.0)),
    ]));
    assert!(ev_f(row(&records, "cfrp.flexure"), "x_mm") >= 240.0);
}

// ---------------------------------------------------------------------------
// Validation / error messages
// ---------------------------------------------------------------------------
#[test]
fn missing_required_param_refused() {
    let subject = calc_subject("cfrp_beam_flexure", &[], &[]);
    let err = eval(&subject).unwrap_err();
    assert_eq!(err.code, 2);
    assert!(
        err.message
            .starts_with("参数卡校验失败: 缺少参数: b, h, fc"),
        "{}",
        err.message
    );
}

#[test]
fn negative_param_refused_with_value() {
    let err = eval(&cfrp(&[("b", JsonValue::Float(-1.0))])).unwrap_err();
    assert_eq!(err.code, 2);
    assert!(
        err.message
            .contains("b=-1.0 超出合法范围（下限 0（不含））"),
        "{}",
        err.message
    );
}

#[test]
fn zero_exclusive_param_refused() {
    let err = eval(&cfrp(&[("Afe", JsonValue::Float(0.0))])).unwrap_err();
    assert!(err.message.contains("超出合法范围"), "{}", err.message);
    assert!(
        err.message.contains("（下限 0（不含））"),
        "{}",
        err.message
    );
}

#[test]
fn negative_non_exclusive_param_refused() {
    let err = eval(&cfrp(&[("M0", JsonValue::Float(-5.0))])).unwrap_err();
    assert!(err.message.contains("M0=-5"), "{}", err.message);
}

#[test]
fn bool_param_refused() {
    let err = eval(&cfrp(&[("b", JsonValue::Bool(true))])).unwrap_err();
    assert!(
        err.message.contains("b: 期望数值，得到 bool"),
        "{}",
        err.message
    );
}

#[test]
fn string_param_refused_with_repr() {
    let err = eval(&cfrp(&[("b", JsonValue::str("250"))])).unwrap_err();
    assert!(
        err.message.contains("b: 期望数值，得到 str"),
        "{}",
        err.message
    );
}

#[test]
fn asc_without_ap_refused() {
    let err = eval(&cfrp(&[("Asc", JsonValue::Float(402.0))])).unwrap_err();
    assert_eq!(err.message, "提供 Asc 时必须同时提供 ap（a′）");
}

#[test]
fn h_le_as_refused() {
    let err = eval(&cfrp(&[("as", JsonValue::Float(600.0))])).unwrap_err();
    assert_eq!(err.message, "几何参数无效：h−as=-100.0 ≤ 0");
}

#[test]
fn params_must_be_mapping() {
    let subject = JsonValue::obj(vec![
        ("mode", JsonValue::str("calc")),
        ("case_id", JsonValue::str("T")),
        (
            "calc",
            JsonValue::obj(vec![
                ("module", JsonValue::str("cfrp_beam_flexure")),
                (
                    "params",
                    JsonValue::Array(vec![JsonValue::Int(1), JsonValue::Int(2)]),
                ),
            ]),
        ),
    ]);
    let err = eval(&subject).unwrap_err();
    assert_eq!(err.message, "params 必须是对象");
}

#[test]
fn unknown_module_refused() {
    let err = eval(&calc_subject("no-such-module", &[], &[])).unwrap_err();
    assert_eq!(
        err.message,
        "未知验算模块：'no-such-module'（可用 cfrp_beam_flexure, post_rebar_anchor, section_enlarge_flexure, steel_plate_flexure）"
    );
}

#[test]
fn unknown_mode_refused() {
    let subject = JsonValue::obj(vec![
        ("mode", JsonValue::str("bogus")),
        ("case_id", JsonValue::str("T")),
    ]);
    let err = eval(&subject).unwrap_err();
    assert_eq!(
        err.message,
        "subject.mode 非法：'bogus'（允许 calc/scheme/checklist）"
    );
}

// ---------------------------------------------------------------------------
// 粘贴钢板加固
// ---------------------------------------------------------------------------
#[test]
fn plate_sample_four_records_ok() {
    let records = ok_records(&plate(&[]));
    assert_eq!(records.len(), 4);
    let flexure = row(&records, "plate.flexure");
    assert_eq!(flexure.verdict, "ok");
    assert!(ev_f(flexure, "ratio") < 1.0);
    assert!(ev_f(flexure, "psi_sp") > 0.0);
    assert_eq!(row(&records, "plate.xi-limit").verdict, "ok");
}

#[test]
fn plate_short_plate_is_rejected() {
    let records = ok_records(&plate(&[("M", JsonValue::Float(400.0))]));
    assert_eq!(row(&records, "plate.flexure").verdict, "rejected");
}

#[test]
fn plate_xi_limit_rejected_when_over_reinforced() {
    let records = ok_records(&plate(&[("Ap", JsonValue::Float(2000.0))]));
    assert_eq!(row(&records, "plate.xi-limit").verdict, "rejected");
}

#[test]
fn plate_missing_xi_skips_limit_check() {
    let base: Vec<(&str, JsonValue)> = plate_base()
        .into_iter()
        .filter(|(k, _)| *k != "xi_b")
        .collect();
    let records = ok_records(&calc_subject("steel_plate_flexure", &base, &[]));
    assert_eq!(
        ev(row(&records, "plate.xi-limit"), "checked"),
        JsonValue::Bool(false)
    );
}

#[test]
fn plate_secondary_strain_activates_with_m0() {
    let records = ok_records(&plate(&[("M0", JsonValue::Float(80.0))]));
    let rec = row(&records, "plate.secondary-strain");
    assert_eq!(ev(rec, "activated"), JsonValue::Bool(true));
    assert!(ev_f(rec, "alpha_sp") > 0.0);
}

#[test]
fn plate_asc_without_ap_refused() {
    let err = eval(&plate(&[("Asc", JsonValue::Float(402.0))])).unwrap_err();
    assert_eq!(err.message, "提供 Asc 或 Apc 时必须同时提供 ap（a′）");
}

#[test]
fn plate_capacity_increase_record() {
    let records = ok_records(&plate(&[]));
    let rec = row(&records, "plate.capacity-increase");
    assert_eq!(rec.verdict, "ok");
    let inc = ev_f(rec, "increase");
    assert!((0.0..=0.4).contains(&inc));
}

// ---------------------------------------------------------------------------
// 增大截面加固
// ---------------------------------------------------------------------------
#[test]
fn enlarge_sample_three_records_ok() {
    let records = ok_records(&enlarge(&[]));
    assert_eq!(records.len(), 3);
    assert_eq!(row(&records, "enlarge.flexure").verdict, "ok");
    assert!(ev_f(row(&records, "enlarge.flexure"), "Mu_kNm") > 0.0);
    assert_eq!(row(&records, "enlarge.xi-limit").verdict, "ok");
    let sec = row(&records, "enlarge.secondary-strain");
    assert_eq!(ev(sec, "activated"), JsonValue::Bool(false));
}

#[test]
fn enlarge_short_reinforcement_is_rejected() {
    let records = ok_records(&enlarge(&[("M", JsonValue::Float(600.0))]));
    assert_eq!(row(&records, "enlarge.flexure").verdict, "rejected");
}

#[test]
fn enlarge_sigma_s0_path_activates() {
    let records = ok_records(&enlarge(&[
        ("M0", JsonValue::Float(100.0)),
        ("As2", JsonValue::Float(804.0)),
        ("xi_b0", JsonValue::Float(0.40)),
    ]));
    let rec = row(&records, "enlarge.sigma-s0");
    assert_eq!(ev(rec, "sigma_s0_MPa"), JsonValue::Float(360.0));
    assert_eq!(ev(rec, "capped"), JsonValue::Bool(true));
}

#[test]
fn enlarge_secondary_strain_records_eps() {
    let records = ok_records(&enlarge(&[("M0", JsonValue::Float(100.0))]));
    let rec = row(&records, "enlarge.secondary-strain");
    assert_eq!(ev(rec, "activated"), JsonValue::Bool(true));
    assert!(ev_f(rec, "epsilon_s0") > 0.0);
    assert!(ev_f(rec, "xi_b") < 0.8);
}

#[test]
fn enlarge_bad_geometry_refused() {
    let err = eval(&enlarge(&[("hf", JsonValue::Float(0.0))])).unwrap_err();
    assert!(err.message.contains("合法范围"), "{}", err.message);
}

#[test]
fn enlarge_asc_without_ap_refused() {
    let err = eval(&enlarge(&[("Asc", JsonValue::Float(402.0))])).unwrap_err();
    assert_eq!(err.message, "提供 Asc 时必须同时提供 ap（a′）");
}

// ---------------------------------------------------------------------------
// 植筋锚固深度
// ---------------------------------------------------------------------------
fn anchor_sample() -> JsonValue {
    let mut subject: JsonValue = parse(ANCHOR_JSON).unwrap();
    nav(&mut subject, &["calc"]).set("module", JsonValue::str("post_rebar_anchor"));
    subject
}

#[test]
fn anchor_sample_four_records_ok() {
    let records = ok_records(&anchor_sample());
    assert_eq!(records.len(), 4);
    let depth = row(&records, "anchor.depth");
    assert_eq!(depth.verdict, "ok");
    assert!(approx(ev_f(depth, "ls_mm"), 230.4, 1e-12));
    assert!(approx(ev_f(depth, "psi_N"), 1.1, 1e-12));
    assert!(approx(ev_f(depth, "ld_required_mm"), 253.44, 1e-12));
    assert!(approx(ev_f(depth, "ratio"), 253.44 / 260.0, 1e-9));
    assert!(ev_f(depth, "ratio") < 1.0);
}

#[test]
fn anchor_short_depth_is_rejected() {
    let records = ok_records(&anchor(&[("ld", JsonValue::Float(250.0))]));
    assert_eq!(row(&records, "anchor.depth").verdict, "rejected");
}

#[test]
fn anchor_table_path_verdict() {
    let subject = calc_subject(
        "post_rebar_anchor",
        &[
            ("fc", JsonValue::Float(14.3)),
            ("fy", JsonValue::Float(360.0)),
            ("d", JsonValue::Float(25.0)),
            ("ld", JsonValue::Float(520.0)),
            ("cover", JsonValue::Float(30.0)),
            ("stirrup_dia", JsonValue::Float(8.0)),
            ("adhesive_grade", JsonValue::Int(1)),
            ("s1", JsonValue::Float(160.0)),
            ("s2", JsonValue::Float(80.0)),
            ("fc_grade", JsonValue::Int(30)),
            ("psi_br", JsonValue::Float(1.0)),
            ("psi_w", JsonValue::Float(1.1)),
            ("psi_T", JsonValue::Float(1.0)),
            ("psi_ae", JsonValue::Float(1.0)),
        ],
        &[],
    );
    let records = ok_records(&subject);
    let depth = row(&records, "anchor.depth");
    assert_eq!(depth.verdict, "ok");
    assert!(approx(ev_f(depth, "ls_mm"), 450.0, 1e-9));
    assert_eq!(ev(depth, "fbd_used_MPa"), JsonValue::Float(4.0));
}

#[test]
fn anchor_direct_and_table_paths_are_exclusive() {
    let err = eval(&anchor(&[
        ("cover", JsonValue::Float(30.0)),
        ("stirrup_dia", JsonValue::Float(8.0)),
    ]))
    .unwrap_err();
    assert!(err.message.contains("互斥"), "{}", err.message);
    let err = eval(&anchor(&[
        ("adhesive_grade", JsonValue::Int(1)),
        ("s1", JsonValue::Float(100.0)),
    ]))
    .unwrap_err();
    assert!(err.message.contains("互斥"), "{}", err.message);
}

#[test]
fn anchor_missing_alpha_spt_and_fbd_refused() {
    let base: Vec<(&str, JsonValue)> = anchor_base()
        .into_iter()
        .filter(|(k, _)| *k != "alpha_spt")
        .collect();
    let err = eval(&calc_subject("post_rebar_anchor", &base, &[])).unwrap_err();
    assert!(err.message.starts_with("缺少 alpha_spt"), "{}", err.message);
    let base: Vec<(&str, JsonValue)> = anchor_base()
        .into_iter()
        .filter(|(k, _)| *k != "fbd")
        .collect();
    let err = eval(&calc_subject("post_rebar_anchor", &base, &[])).unwrap_err();
    assert!(err.message.starts_with("缺少 fbd"), "{}", err.message);
}

#[test]
fn anchor_fast_cure_reduces_fbd() {
    let subject = anchor(&[
        ("fc", JsonValue::Float(30.0)),
        ("fc_grade", JsonValue::Int(40)),
        ("fast_cure", JsonValue::Int(1)),
    ]);
    let records = ok_records(&subject);
    let fbd = row(&records, "anchor.fbd");
    assert_eq!(ev(fbd, "adjusted"), JsonValue::Bool(true));
    assert!(approx(ev_f(fbd, "fbd_used_MPa"), 2.0, 1e-9));
    assert_eq!(ev(fbd, "fast_cure"), JsonValue::Bool(true));
    assert!(fbd.message.contains("已执行"), "{}", fbd.message);
    let depth = row(&records, "anchor.depth");
    assert_eq!(ev(depth, "fbd_used_MPa"), JsonValue::Float(2.0));
}

#[test]
fn anchor_invalid_grades_refused() {
    let base: Vec<(&str, JsonValue)> = anchor_base()
        .into_iter()
        .filter(|(k, _)| *k != "fbd")
        .collect();
    let subject = calc_subject(
        "post_rebar_anchor",
        &base,
        &[("adhesive_grade", JsonValue::Int(3))],
    );
    let err = eval(&subject).unwrap_err();
    assert!(err.message.contains("adhesive_grade"), "{}", err.message);
    let subject = calc_subject(
        "post_rebar_anchor",
        &base,
        &[
            ("adhesive_grade", JsonValue::Int(1)),
            ("s1", JsonValue::Float(160.0)),
            ("s2", JsonValue::Float(80.0)),
            ("fc_grade", JsonValue::Int(35)),
        ],
    );
    let err = eval(&subject).unwrap_err();
    assert!(err.message.contains("fc_grade"), "{}", err.message);
}

// ---------------------------------------------------------------------------
// 方案规则层
// ---------------------------------------------------------------------------
#[test]
fn scheme_sample_has_four_rule_records_all_ok() {
    let records = ok_records(&scheme_subject());
    assert_eq!(records.len(), 4);
    assert!(records.iter().all(|r| r.verdict == "ok"));
    let adh = row(&records, "scheme.R-ADH-001");
    assert_eq!(adh.id, "scheme.R-ADH-001@GB 55021-2021:B.0.2");
    assert_eq!(
        ev(adh, "formula"),
        JsonValue::str("规则 R-ADH-001（param_range）")
    );
    assert_eq!(ev(adh, "plan_label"), JsonValue::str("通过"));
    assert_eq!(ev(adh, "degraded"), JsonValue::Bool(false));
}

#[test]
fn scheme_anchor_lower_bound() {
    let records = ok_records(&scheme_subject());
    let anch = row(&records, "scheme.R-ANCH-001");
    let lower = ev_f(anch, "ld_required_lower_mm");
    assert!((lower - 190.08).abs() < 0.05, "{lower}");
}

#[test]
fn scheme_adhesive_suspicious_between_limits() {
    let mut subject = scheme_subject();
    {
        let item = nav(&mut subject, &["scheme", "adhesive_indices", "0"]);
        item.set("value", JsonValue::Float(14.5));
        item.set("quote", JsonValue::str("钢对钢拉伸抗剪强度标准值 14.5MPa"));
    }
    {
        let s = nav(&mut subject, &["scheme"]);
        let text = s
            .get("source_text")
            .and_then(|v| v.as_str())
            .unwrap()
            .replace("15.8MPa", "14.5MPa");
        s.set("source_text", JsonValue::str(text));
    }
    let records = ok_records(&subject);
    let rec = row(&records, "scheme.R-ADH-001");
    assert_eq!(rec.verdict, "rejected");
    assert_eq!(ev(rec, "plan_verdict"), JsonValue::str("suspicious"));
    assert_eq!(ev(rec, "plan_label"), JsonValue::str("疑似"));
    assert_eq!(ev(rec, "limit_min"), JsonValue::Float(14.0));
    assert_eq!(ev(rec, "limit_max"), JsonValue::Float(15.0));
}

#[test]
fn scheme_adhesive_unlabeled_is_needs_confirm() {
    let mut subject = scheme_subject();
    nav(&mut subject, &["scheme", "adhesive_indices", "0"]).set("label", JsonValue::str(""));
    let records = ok_records(&subject);
    let rec = row(&records, "scheme.R-ADH-001");
    assert_eq!(rec.verdict, "ok");
    assert_eq!(ev(rec, "plan_verdict"), JsonValue::str("needs_confirm"));
}

#[test]
fn scheme_degraded_downgrades_every_active_rule() {
    let subject = JsonValue::obj(vec![
        ("mode", JsonValue::str("scheme")),
        ("case_id", JsonValue::str("S")),
        (
            "scheme",
            JsonValue::obj(vec![
                ("source_text", JsonValue::str("")),
                (
                    "methods",
                    JsonValue::Array(vec![
                        JsonValue::obj(vec![("kind", JsonValue::str("加固方案"))]),
                        JsonValue::obj(vec![("kind", JsonValue::str("结构胶"))]),
                        JsonValue::obj(vec![("kind", JsonValue::str("锚固深度"))]),
                        JsonValue::obj(vec![("kind", JsonValue::str("碳纤维"))]),
                    ]),
                ),
            ]),
        ),
    ]);
    let records = ok_records(&subject);
    assert_eq!(records.len(), 4);
    assert!(records.iter().all(|r| r.verdict == "ok"));
    assert!(records
        .iter()
        .all(|r| ev(r, "plan_verdict") == JsonValue::str("needs_confirm")));
}

#[test]
fn scheme_evidence_issue_downgrades_rules() {
    let mut subject = scheme_subject();
    nav(&mut subject, &["scheme", "adhesive_indices", "0"])
        .set("quote", JsonValue::str("这段话不在原文中"));
    let records = ok_records(&subject);
    assert!(records
        .iter()
        .all(|r| ev(r, "plan_verdict") == JsonValue::str("needs_confirm")));
    assert!(records
        .iter()
        .any(|r| ev(r, "evidence_issues").as_array().is_some()));
    let adh = row(&records, "scheme.R-ADH-001");
    assert_eq!(
        adh.message,
        "[待人工确认] 抽取证据子串校验未通过，规则整体降级待人工确认"
    );
}

#[test]
fn scheme_gate_scopes_rules() {
    let subject = JsonValue::obj(vec![
        ("mode", JsonValue::str("scheme")),
        ("case_id", JsonValue::str("S")),
        (
            "scheme",
            JsonValue::obj(vec![(
                "source_text",
                JsonValue::str("仅描述普通混凝土浇筑，未涉及加固。"),
            )]),
        ),
    ]);
    assert!(ok_records(&subject).is_empty());
}

#[test]
fn scheme_source_text_must_be_string() {
    let subject = JsonValue::obj(vec![
        ("mode", JsonValue::str("scheme")),
        ("case_id", JsonValue::str("S")),
        (
            "scheme",
            JsonValue::obj(vec![("source_text", JsonValue::Int(123))]),
        ),
    ]);
    let err = eval(&subject).unwrap_err();
    assert_eq!(
        err.message,
        "scheme.source_text 必须是字符串（可为空=降级）"
    );
}

#[test]
fn scheme_missing_clause_is_contract_error() {
    let empty =
        Basis::from_clauses_json(&JsonValue::obj(vec![("version", JsonValue::str("thin"))]))
            .unwrap();
    let err = organ::evaluate(&scheme_subject(), &empty).unwrap_err();
    assert_eq!(err.code, 3);
    assert_eq!(err.name, "ClauseMissing");
    assert!(
        err.message.starts_with("条文库 thin 无此条款："),
        "{}",
        err.message
    );
}

// ---------------------------------------------------------------------------
// GB 55021 检查单
// ---------------------------------------------------------------------------
fn checklist(answers: Vec<(&str, &str)>) -> JsonValue {
    JsonValue::obj(vec![
        ("mode", JsonValue::str("checklist")),
        ("case_id", JsonValue::str("CKL-1")),
        (
            "checklist",
            JsonValue::Object(
                answers
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), JsonValue::str(v)))
                    .collect(),
            ),
        ),
    ])
}

#[test]
fn checklist_sample_eleven_ok_records() {
    let records = ok_records(&parse(CHECKLIST_JSON).unwrap());
    assert_eq!(records.len(), 11);
    assert!(records.iter().all(|r| r.verdict == "ok"));
    assert!(records
        .iter()
        .all(|r| r.basis_field_text(0) == "GB 55021-2021"));
}

#[test]
fn checklist_not_compliant_is_rejected() {
    let records = ok_records(&checklist(vec![("GB55021-1.0.3", "不符合")]));
    let rec = row(&records, "checklist.GB55021-1.0.3");
    assert_eq!(rec.verdict, "rejected");
    assert_eq!(ev(rec, "option"), JsonValue::str("不符合"));
    assert_eq!(ev(rec, "formula"), JsonValue::str("GB 55021-2021 检查单"));
    assert_eq!(ev(rec, "ratio"), JsonValue::Null);
}

#[test]
fn checklist_missing_items_default_to_pending() {
    let records = ok_records(&checklist(vec![]));
    assert_eq!(records.len(), 11);
    let rec = row(&records, "checklist.GB55021-6.1.5");
    assert_eq!(ev(rec, "option"), JsonValue::str("待确认"));
    assert_eq!(rec.verdict, "ok");
    assert!(rec.message.starts_with("GB55021-6.1.5：待确认（"));
}

#[test]
fn checklist_unknown_item_refused() {
    let err = eval(&checklist(vec![("NO-SUCH", "符合")])).unwrap_err();
    assert_eq!(err.message, "检查单无此条目：NO-SUCH");
}

#[test]
fn checklist_invalid_option_refused() {
    let err = eval(&checklist(vec![("GB55021-1.0.3", "也许")])).unwrap_err();
    assert_eq!(
        err.message,
        "检查项 GB55021-1.0.3 的判定非法：'也许'（允许 符合/不符合/不适用/待确认）"
    );
}

// ---------------------------------------------------------------------------
// 注册、默认依据包与记录形态
// ---------------------------------------------------------------------------
#[test]
fn organ_metadata_constants() {
    assert_eq!(organ::SLUG, "member-strengthening");
    assert_eq!(organ::VERSION, "0.1.0");
    assert_eq!(
        organ::SUMMARY,
        "既有混凝土构件加固：CFRP/粘钢/增大截面/植筋验算 + 方案规则核查 + GB55021 检查单"
    );
    assert_eq!(organ::INPUT_FIELDS, &["mode", "case_id"]);
}

#[test]
fn default_basis_covers_every_clause() {
    let basis = organ::default_basis().unwrap();
    assert_eq!(basis.version(), "member-strengthening-0.1.0");
    assert_eq!(basis.len(), 40);
    let text = basis.clause("GB 50367-2013", "10.2.3").unwrap();
    assert_eq!(text.version, "2013");
    assert!(text.text.starts_with("正截面受弯承载力"));
    // 默认依据包也能跑通示例（text 用 topic）
    let records = organ::evaluate(&cfrp(&[]), &basis).unwrap();
    assert_eq!(records.len(), 4);
}

#[test]
fn subject_must_be_object() {
    let err = eval(&JsonValue::Array(vec![])).unwrap_err();
    assert_eq!(err.message, "subject 必须是 JSON 对象");
}

#[test]
fn calc_requires_module_and_params() {
    let subject = JsonValue::obj(vec![
        ("mode", JsonValue::str("calc")),
        ("case_id", JsonValue::str("T")),
        ("calc", JsonValue::obj(vec![])),
    ]);
    let err = eval(&subject).unwrap_err();
    assert_eq!(err.message, "calc 缺少必填字段：module");
}

#[test]
fn clause_missing_is_exit_three() {
    let empty =
        Basis::from_clauses_json(&JsonValue::obj(vec![("version", JsonValue::str("thin"))]))
            .unwrap();
    let err = organ::evaluate(&cfrp(&[]), &empty).unwrap_err();
    assert_eq!(err.code, 3);
    assert_eq!(err.name, "ClauseMissing");
}
