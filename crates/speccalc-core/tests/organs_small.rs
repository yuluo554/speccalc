//! Representative ports of the legacy pytest oracles for the three organs
//! ported in this wave: pavement-mqi, hazard-scheme-check, excavation-monitor.
//!
//! Every expected string / number below was captured from the legacy Python
//! engines (and the full 606-case differential corpus was compared byte-exact
//! through the CLI; these are the regression anchors kept in-tree).

use organ_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::{self, JsonValue};
use organ_core::ledger::Record;
use speccalc_core::organs::{excavation_monitor, hazard_scheme_check, pavement_mqi};

fn parse(text: &str) -> JsonValue {
    json::parse(text).expect("valid JSON literal")
}

fn samples_basis() -> Basis {
    Basis::from_clauses_json(&parse(include_str!("../../../samples/basis.json")))
        .expect("samples/basis.json is a valid clause pack")
}

fn hazard_basis() -> Basis {
    Basis::from_clauses_json(&parse(include_str!(
        "../../../samples/hazard-scheme-check/basis.json"
    )))
    .expect("hazard basis is a valid clause pack")
}

fn empty_basis(version: &str) -> Basis {
    Basis::from_clauses_json(&parse(&format!(
        r#"{{"version":"{version}","clauses":[]}}"#
    )))
    .expect("empty basis")
}

fn find<'a>(records: &'a [Record], item_id: &str) -> &'a Record {
    records
        .iter()
        .find(|r| r.key == item_id)
        .unwrap_or_else(|| panic!("missing record {item_id}"))
}

fn count_verdict(records: &[Record], verdict: &str) -> usize {
    records.iter().filter(|r| r.verdict == verdict).count()
}

fn ev_str<'a>(record: &'a Record, key: &str) -> &'a str {
    record
        .evidence_get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("<missing>")
}

fn ev_f64(record: &Record, key: &str) -> f64 {
    record
        .evidence_get(key)
        .and_then(|v| v.as_f64())
        .unwrap_or(f64::NAN)
}

// ===========================================================================
// pavement-mqi
// ===========================================================================
/// Kit fixture mirroring tests/pavement_mqi_kit.py (asphalt, target PCI via
/// the single distress quantity). QTY is replaced by the quantity literal.
const PAVE_KIT: &str = r#"{
  "project": "P",
  "minimum_grade": "中",
  "segments": [
    {
      "segment_id": "S-1",
      "route_id": "R1",
      "surface_type": "asphalt",
      "length_m": 1000.0,
      "lane_count": 2,
      "width_m": 7.5,
      "panel_count": 500,
      "measured": {},
      "distresses": [{"type": "横向裂缝", "severity": "轻", "quantity": "QTY", "unit": "m"}]
    }
  ],
  "coefficients": [
    {"key": "deduct_ratio.asphalt_distress", "status": "verified", "evidence": "FIXTURE:kit",
     "value": {"ratios": {"横向裂缝": {"轻": 0.4, "中": 0.8, "重": 1.2},
                           "纵向裂缝": {"轻": 0.3, "中": 0.6, "重": 0.9},
                           "车辙": {"轻": 0.5, "中": 1.0, "重": 1.5},
                           "坑槽": {"轻": 0.8, "中": 1.6, "重": 2.4}},
               "denominator": {"m": "length_m", "m2": "length_m", "处": "panel_count"}}},
    {"key": "pci_component.ride_quality", "status": "verified", "evidence": "FIXTURE:kit",
     "value": {"ideal_value": 10.0, "zero_value": 0.0}},
    {"key": "pci_component.rutting", "status": "verified", "evidence": "FIXTURE:kit",
     "value": {"ideal_mm": 0.0, "zero_mm": 20.0}},
    {"key": "pci_component.skid_resistance", "status": "verified", "evidence": "FIXTURE:kit",
     "value": {"ideal_value": 60.0, "zero_value": 0.0}},
    {"key": "pci_weight.asphalt", "status": "verified", "evidence": "FIXTURE:kit",
     "value": {"weights": {"distress": 1.0, "ride_quality": 0.0, "rutting": 0.0, "skid_resistance": 0.0}}},
    {"key": "grade_threshold.pci", "status": "verified", "evidence": "FIXTURE:kit",
     "value": {"boundary": "lower_inclusive", "bands": [
        {"grade": "优", "min": 90}, {"grade": "良", "min": 80}, {"grade": "中", "min": 70},
        {"grade": "次", "min": 60}, {"grade": "差", "min": 0}]}},
    {"key": "grade_threshold.mqi", "status": "verified", "evidence": "FIXTURE:kit",
     "value": {"boundary": "lower_inclusive", "bands": [
        {"grade": "优", "min": 90}, {"grade": "良", "min": 80}, {"grade": "中", "min": 70},
        {"grade": "次", "min": 60}, {"grade": "差", "min": 0}]}},
    {"key": "mqi_weight.pavement", "status": "verified", "evidence": "FIXTURE:kit",
     "value": {"weights": {"pavement": 1.0}}},
    {"key": "action_rule.maintenance_trigger", "status": "verified", "evidence": "FIXTURE:kit",
     "value": {"rules": [
        {"rule_id": "AR-60", "metric": "pci", "op": "lt", "threshold": 60, "action_class": "大修", "scale_band": "全幅"},
        {"rule_id": "AR-70", "metric": "pci", "op": "lt", "threshold": 70, "action_class": "中修", "scale_band": "分段"},
        {"rule_id": "AR-80", "metric": "pci", "op": "lt", "threshold": 80, "action_class": "小修", "scale_band": "点状"}]}}
  ]
}"#;

fn kit_subject(quantity: f64) -> JsonValue {
    parse(&PAVE_KIT.replace("\"QTY\"", &format!("{quantity}")))
}

fn object_field_mut<'a>(value: &'a mut JsonValue, key: &str) -> &'a mut JsonValue {
    let pairs = value.as_object_mut().expect("object");
    &mut pairs
        .iter_mut()
        .find(|(k, _)| k == key)
        .unwrap_or_else(|| panic!("missing object key {key}"))
        .1
}

fn segment_mut(subject: &mut JsonValue) -> &mut JsonValue {
    let segments = object_field_mut(subject, "segments");
    match segments {
        JsonValue::Array(items) => &mut items[0],
        _ => panic!("segments array"),
    }
}

fn coef_value_mut<'a>(subject: &'a mut JsonValue, key: &str) -> &'a mut JsonValue {
    let coefficients = object_field_mut(subject, "coefficients");
    let items = match coefficients {
        JsonValue::Array(items) => items,
        _ => panic!("coefficients array"),
    };
    let entry = items
        .iter_mut()
        .find(|c| c.get("key").and_then(|v| v.as_str()) == Some(key))
        .unwrap_or_else(|| panic!("missing coefficient {key}"));
    object_field_mut(entry, "value")
}

#[test]
fn pavement_sample_matches_legacy() {
    let subject = parse(include_str!("../../../samples/pavement-mqi/s99-2022.json"));
    let records = pavement_mqi::evaluate(&subject, &samples_basis()).expect("sample evaluates");
    assert_eq!(records.len(), 7);

    let pci_a1 = find(&records, "pci.S99-A1");
    assert_eq!(pci_a1.id, "pci.S99-A1@JTG 5210-2018:pci_weight.asphalt");
    assert_eq!(pci_a1.verdict, "ok");
    assert_eq!(
        pci_a1.message,
        "PCI 77.86（中），扣分合计 14.4，分项 distress=85.6，ride_quality=74，rutting=70，skid_resistance=80"
    );
    assert_eq!(ev_f64(pci_a1, "pci"), 77.86);
    assert_eq!(ev_f64(pci_a1, "deducted_total"), 14.4);

    let pci_a2 = find(&records, "pci.S99-A2");
    assert_eq!(
        pci_a2.message,
        "PCI 31.33（差），扣分合计 73.92，分项 distress=26.08，ride_quality=42，rutting=10，skid_resistance=55"
    );
    assert_eq!(ev_f64(pci_a2, "pci"), 31.33);

    let grade_a1 = find(&records, "grade.S99-A1");
    assert_eq!(grade_a1.verdict, "ok");
    assert_eq!(grade_a1.message, "路况等级 中（基线 中，PCI 77.86）");
    let grade_a2 = find(&records, "grade.S99-A2");
    assert_eq!(grade_a2.verdict, "rejected");
    assert_eq!(
        grade_a2.message,
        "路况等级 差（基线 中，PCI 31.33）：低于项目基线"
    );

    let action_a1 = find(&records, "action.S99-A1");
    assert_eq!(action_a1.verdict, "rejected");
    assert_eq!(action_a1.message, "触发养护对策：小修（pci lt 80）");
    let action_a2 = find(&records, "action.S99-A2");
    assert_eq!(action_a2.message, "触发养护对策：大修（pci lt 60）");

    let mqi = find(&records, "mqi.S99");
    assert_eq!(mqi.verdict, "rejected");
    assert_eq!(mqi.message, "MQI 62.35（次：2 路段 / 1500 m）");
    assert_eq!(ev_f64(mqi, "mqi"), 62.35);

    assert_eq!(count_verdict(&records, "rejected"), 4);
    assert_eq!(count_verdict(&records, "ok"), 3);
}

#[test]
fn pavement_pci_90_kit_messages() {
    let subject = kit_subject(250.0);
    let records = pavement_mqi::evaluate(&subject, &samples_basis()).expect("kit evaluates");
    assert_eq!(records.len(), 4);
    assert_eq!(
        find(&records, "pci.S-1").message,
        "PCI 90（优），扣分合计 10，分项 distress=90"
    );
    assert_eq!(find(&records, "pci.S-1").verdict, "ok");
    assert_eq!(ev_f64(find(&records, "pci.S-1"), "pci"), 90.0);
    assert_eq!(ev_f64(find(&records, "pci.S-1"), "deducted_total"), 10.0);
    assert_eq!(
        find(&records, "grade.S-1").message,
        "路况等级 优（基线 中，PCI 90）"
    );
    assert_eq!(
        find(&records, "action.S-1").message,
        "未触发养护对策（PCI 90 高于全部触发阈值）"
    );
    assert_eq!(
        find(&records, "mqi.R1").message,
        "MQI 90（优：1 路段 / 1000 m）"
    );
    for record in &records {
        assert_eq!(record.verdict, "ok");
    }
}

#[test]
fn pavement_grade_boundary_lower_exclusive() {
    // quantity 500 -> deducted 20 -> PCI 80; with lower_exclusive 80 falls to 中.
    let mut subject = kit_subject(500.0);
    for key in ["grade_threshold.pci", "grade_threshold.mqi"] {
        coef_value_mut(&mut subject, key).set("boundary", JsonValue::str("lower_exclusive"));
    }
    let records = pavement_mqi::evaluate(&subject, &samples_basis()).expect("evaluates");
    assert_eq!(
        find(&records, "pci.S-1").message,
        "PCI 80（中），扣分合计 20，分项 distress=80"
    );
    assert_eq!(
        find(&records, "grade.S-1").message,
        "路况等级 中（基线 中，PCI 80）"
    );
    assert_eq!(
        find(&records, "mqi.R1").message,
        "MQI 80（中：1 路段 / 1000 m）"
    );
}

#[test]
fn pavement_rejects_negative_quantity() {
    let subject = kit_subject(-1.0);
    let err = pavement_mqi::evaluate(&subject, &samples_basis()).unwrap_err();
    assert_eq!(err.code, 2);
    assert_eq!(err.message, "distresses[].quantity 不能为负：-1.0");
}

#[test]
fn pavement_unknown_surface_has_no_weight_block() {
    let mut subject = kit_subject(250.0);
    segment_mut(&mut subject).set("surface_type", JsonValue::str("concrete"));
    let err = pavement_mqi::evaluate(&subject, &samples_basis()).unwrap_err();
    assert_eq!(err.code, 2);
    assert_eq!(
        err.message,
        "缺少系数格：pci_weight.concrete（coefficient_missing）"
    );
}

#[test]
fn pavement_unknown_weight_component_is_refused() {
    let mut subject = kit_subject(250.0);
    coef_value_mut(&mut subject, "pci_weight.asphalt")
        .set("weights", parse(r#"{"distress": 1.0, "zzz": 0.0}"#));
    let err = pavement_mqi::evaluate(&subject, &samples_basis()).unwrap_err();
    assert_eq!(err.code, 2);
    assert_eq!(err.message, "路段 S-1 的权重出现未知分项：['zzz']");
}

#[test]
fn pavement_missing_basis_clause_is_clause_missing() {
    let subject = kit_subject(250.0);
    let err = pavement_mqi::evaluate(&subject, &empty_basis("thin")).unwrap_err();
    assert_eq!(err.code, 3);
    assert_eq!(err.name, "ClauseMissing");
    assert_eq!(
        err.message,
        "条文库 thin 无此条款：JTG 5210-2018 pci_weight.asphalt"
    );
}

#[test]
fn pavement_declared_code_must_match_basis() {
    let subject = kit_subject(250.0);
    // A different standard code cannot satisfy the JTG 5210-2018 anchors.
    let other = Basis::from_clauses_json(&parse(
        r#"{"version":"other","clauses":[
            {"code":"JTG D50-2017","clause":"pci_weight.asphalt","version":"2017","text":"x"},
            {"code":"JTG D50-2017","clause":"grade_threshold.pci","version":"2017","text":"x"},
            {"code":"JTG D50-2017","clause":"action_rule.maintenance_trigger","version":"2017","text":"x"},
            {"code":"JTG D50-2017","clause":"mqi_weight.pavement","version":"2017","text":"x"}]}"#,
    ))
    .unwrap();
    let err = pavement_mqi::evaluate(&subject, &other).unwrap_err();
    assert_eq!(err.code, 3);
    assert_eq!(err.name, "ClauseMissing");
    assert_eq!(
        err.message,
        "条文库 other 无此条款：JTG 5210-2018 pci_weight.asphalt"
    );
}

#[test]
fn pavement_missing_coefficients_grid_is_refused() {
    let subject = parse(include_str!("../../../samples/pavement-mqi/s99-2022.json"));
    let basis = samples_basis();
    let records = pavement_mqi::evaluate(&subject, &basis).unwrap();
    assert_eq!(records.len(), 7);
    let mut broken = subject.clone();
    let coefficients = object_field_mut(&mut broken, "coefficients");
    *coefficients = JsonValue::Array(Vec::new());
    let err = pavement_mqi::evaluate(&broken, &basis).unwrap_err();
    assert_eq!(err.code, 2);
    assert_eq!(err.message, "coefficients 必须是非空数组");
}

#[test]
fn pavement_unknown_minimum_grade_is_refused() {
    let mut subject = kit_subject(250.0);
    subject.set("minimum_grade", JsonValue::str("极差"));
    let err = pavement_mqi::evaluate(&subject, &samples_basis()).unwrap_err();
    assert_eq!(err.code, 2);
    assert_eq!(
        err.message,
        "minimum_grade 非法：'极差'（允许 ['优', '良', '中', '次', '差']）"
    );
}

// ===========================================================================
// hazard-scheme-check
// ===========================================================================
fn hazard_sample(name: &str) -> JsonValue {
    match name {
        "formwork" => parse(include_str!(
            "../../../samples/hazard-scheme-check/formwork-high.json"
        )),
        "gen" => parse(include_str!(
            "../../../samples/hazard-scheme-check/gen-0001-deep-pit.json"
        )),
        other => panic!("unknown hazard sample {other}"),
    }
}

fn hazard_card_mut<'a>(subject: &'a mut JsonValue, param_id: &str) -> &'a mut JsonValue {
    let cards = object_field_mut(subject, "cards");
    let items = match cards {
        JsonValue::Array(items) => items,
        _ => panic!("cards array"),
    };
    items
        .iter_mut()
        .find(|c| c.get("param_id").and_then(|v| v.as_str()) == Some(param_id))
        .unwrap_or_else(|| panic!("missing card {param_id}"))
}

#[test]
fn hazard_formwork_sample_matches_legacy() {
    let records = hazard_scheme_check::evaluate(&hazard_sample("formwork"), &hazard_basis())
        .expect("formwork evaluates");
    assert_eq!(records.len(), 10);
    assert_eq!(count_verdict(&records, "rejected"), 2);
    assert_eq!(count_verdict(&records, "ok"), 8);

    let r1 = find(&records, "R-FS-001");
    assert_eq!(r1.id, "R-FS-001@建办质〔2018〕31号:内容清单（条号待核对）");
    assert_eq!(r1.verdict, "ok");
    assert_eq!(r1.message, "已提取到 fs.support.height：8.5m");
    assert_eq!(ev_str(r1, "plan_verdict"), "pass");
    assert_eq!(ev_str(r1, "plan_label"), "通过");
    assert_eq!(ev_str(r1, "source_status"), "待核对");
    assert_eq!(ev_str(r1, "case_id"), "formwork-high-8.5m");
    assert_eq!(ev_str(r1, "category"), "formwork_support");

    let r12 = find(&records, "R-FS-012");
    assert_eq!(r12.message, "实测 8.5m，要求区间 [2,30]m");
    assert_eq!(r12.verdict, "ok");

    let r31 = find(&records, "R-FS-031");
    assert_eq!(r31.verdict, "rejected");
    assert_eq!(ev_str(r31, "plan_verdict"), "fail");
    assert_eq!(ev_str(r31, "plan_label"), "不符合");
    assert_eq!(
        r31.message,
        "实测 1.5m，要求 <= 1.2m；立杆间距实测 1.5m，超过示例上限 1.2m；请复核支撑体系设计计算书。"
    );

    let r51 = find(&records, "R-FS-051");
    assert_eq!(r51.verdict, "rejected");
    assert_eq!(
        r51.message,
        "缺少章节/内容：应急处置措施；请按建办质〔2018〕31号补齐专项方案必备章节。"
    );

    let r101 = find(&records, "R-FS-101");
    assert_eq!(r101.verdict, "ok");
    assert_eq!(r101.message, "触发条件 ≥8，全文存在「专家论证」");
}

#[test]
fn hazard_deep_pit_sample_matches_legacy() {
    let records = hazard_scheme_check::evaluate(&hazard_sample("gen"), &hazard_basis())
        .expect("deep pit evaluates");
    assert_eq!(records.len(), 18);
    assert_eq!(count_verdict(&records, "rejected"), 3);

    let r1 = find(&records, "R-DP-001");
    assert_eq!(r1.message, "已提取到 dp.excavation_depth：4.6m");
    let r21 = find(&records, "R-DP-021");
    assert_eq!(r21.verdict, "rejected");
    assert_eq!(
        r21.message,
        "实测 35mm，要求 <= 30mm；位移控制值实测 35mm，超过示例上限 30mm；请复核监测报警值取值并与设计文件核对。"
    );
    let r22 = find(&records, "R-DP-022");
    assert_eq!(r22.verdict, "ok");
    assert_eq!(r22.message, "实测 35mm，要求区间 [5,100]mm");
    let r42 = find(&records, "R-DP-042");
    assert_eq!(
        r42.message,
        "取值「放坡+土钉墙」在允许集合内（放坡 / 土钉墙 / 桩锚 / 排桩 / 地下连续墙 / 地连墙 / 钢板桩 / SMW / 内支撑 / 锚杆 / 重力式挡墙）"
    );
    let r51 = find(&records, "R-DP-051");
    assert_eq!(r51.message, "必备章节齐套（9 项）");
    assert!(records.iter().all(|r| r.key != "R-DP-101"));
    assert_eq!(
        find(&records, "R-DP-103").message,
        "触发条件 ≥3，全文存在「监测」"
    );
}

#[test]
fn hazard_multi_value_conflict_needs_confirm() {
    let subject = parse(
        r#"{"case_id":"C1","category":"deep_pit","cards":[
            {"param_id":"dp.excavation_depth","value":4.6,"unit":"m"},
            {"param_id":"dp.excavation_depth","value":5.2,"unit":"m"}]}"#,
    );
    let records = hazard_scheme_check::evaluate(&subject, &hazard_basis()).expect("evaluates");
    assert_eq!(records.len(), 6);
    let r63 = find(&records, "R-DP-063");
    assert_eq!(r63.verdict, "ok");
    assert_eq!(ev_str(r63, "plan_verdict"), "needs_confirm");
    assert_eq!(ev_str(r63, "plan_label"), "待人工确认");
    assert_eq!(
        r63.message,
        "同一参数提取到 2 个取值：4.6m、5.2m（疑似多出处冲突），待人工确认"
    );
    assert_eq!(r63.evidence_get("actual"), Some(&parse("[4.6, 5.2]")));
    assert_eq!(find(&records, "R-DP-002").verdict, "rejected");
    assert!(find(&records, "R-DP-002")
        .message
        .contains("未提取到参数 dp.support_type"));
}

#[test]
fn hazard_sanity_failure_stays_ok_with_needs_confirm() {
    let mut subject = hazard_sample("gen");
    hazard_card_mut(&mut subject, "dp.retaining.displacement")
        .set("value", JsonValue::Float(200.0));
    let records = hazard_scheme_check::evaluate(&subject, &hazard_basis()).expect("evaluates");
    let r22 = find(&records, "R-DP-022");
    assert_eq!(r22.verdict, "ok");
    assert_eq!(ev_str(r22, "plan_verdict"), "needs_confirm");
    assert_eq!(ev_str(r22, "plan_label"), "待人工确认");
    assert_eq!(ev_str(r22, "basis_kind"), "sanity");
    assert_eq!(
        r22.message,
        "实测 200mm，要求区间 [5,100]mm；位移控制值实测 200mm 超出合理区间，请与设计文件核对。"
    );
    let r21 = find(&records, "R-DP-021");
    assert_eq!(r21.verdict, "rejected");
    assert_eq!(
        r21.message,
        "实测 200mm，要求 <= 30mm；位移控制值实测 200mm，超过示例上限 30mm；请复核监测报警值取值并与设计文件核对。"
    );
    assert_eq!(find(&records, "R-DP-062").verdict, "ok");
    assert_eq!(find(&records, "R-DP-073").verdict, "ok");
}

#[test]
fn hazard_bad_category_is_refused() {
    let subject = parse(r#"{"case_id":"C","category":"nope","cards":[]}"#);
    let err = hazard_scheme_check::evaluate(&subject, &hazard_basis()).unwrap_err();
    assert_eq!(err.code, 2);
    assert_eq!(
        err.message,
        "category 非法：'nope'（可用 deep_pit, formwork_support）"
    );
}

#[test]
fn hazard_missing_clause_is_clause_missing() {
    let err =
        hazard_scheme_check::evaluate(&hazard_sample("formwork"), &Basis::empty()).unwrap_err();
    assert_eq!(err.code, 3);
    assert_eq!(err.name, "ClauseMissing");
    assert_eq!(
        err.message,
        "条文库 0 无此条款：建办质〔2018〕31号 内容清单（条号待核对）"
    );
}

// ===========================================================================
// excavation-monitor
// ===========================================================================
fn exc_subject(rounds: &str, points: &str, extras: &str) -> JsonValue {
    // Accept either a bare point object (wrapped here) or a ready JSON array.
    let pts = if points.trim_start().starts_with('[') {
        points.to_string()
    } else {
        format!("[{points}]")
    };
    parse(&format!(
        r#"{{"project":"T"{extras},"rounds":{rounds},"points":{pts}}}"#
    ))
}

const CUM_ONLY: &str = r#""control":{"cumulative":{"kind":"design_value","status":"verified","value":25.0,"unit":"mm","evidence":"E"}}"#;

fn point(control: &str, observations: &str) -> String {
    format!(r#"{{"code":"P-01","item_code":"top_h_disp",{control},"observations":{observations}}}"#)
}

fn exc_err(subject: &JsonValue) -> OrganError {
    excavation_monitor::evaluate(subject, &samples_basis()).unwrap_err()
}

#[test]
fn excavation_sample_matches_legacy() {
    let subject = parse(include_str!(
        "../../../samples/excavation-monitor/zhdq.json"
    ));
    let records = excavation_monitor::evaluate(&subject, &samples_basis()).expect("zhdq evaluates");
    assert_eq!(records.len(), 587);
    assert_eq!(count_verdict(&records, "rejected"), 5);
    let r = find(&records, "SYN-CV-01.column_v_disp@R11");
    assert_eq!(
        r.id,
        "SYN-CV-01.column_v_disp@R11@GB 50497-2019:alarm-values"
    );
    assert_eq!(
        r.message,
        "正常：累计变化量 -1.3mm，控制值 8（未达），速率 0.075mm/d（控制值 0.6，未达）"
    );
    assert_eq!(ev_str(r, "state"), "normal");
}

#[test]
fn excavation_cumulative_at_limit_alarms() {
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"}]"#,
        &point(CUM_ONLY, r#"[{"round":1,"value":30.0}]"#),
        "",
    );
    let records = excavation_monitor::evaluate(&subject, &samples_basis()).unwrap();
    assert_eq!(records.len(), 1);
    let r = &records[0];
    assert_eq!(r.key, "P-01.top_h_disp@R1");
    assert_eq!(r.id, "P-01.top_h_disp@R1@GB 50497-2019:alarm-values");
    assert_eq!(r.verdict, "rejected");
    assert_eq!(
        r.message,
        "报警（未闭环）：累计变化量 30mm，控制值 25（达）"
    );
    assert_eq!(ev_str(r, "state"), "alarm");
    assert_eq!(ev_str(r, "trigger_basis"), "cumulative");
    assert_eq!(
        r.evidence_get("first_alarm_round"),
        Some(&JsonValue::Int(1))
    );
    assert_eq!(r.evidence_get("fell_back"), Some(&JsonValue::Bool(false)));
    assert_eq!(
        r.evidence_get("unclosed_carried"),
        Some(&JsonValue::Bool(false))
    );
    assert_eq!(r.evidence_get("prewarning_ratio"), Some(&JsonValue::Null));
}

#[test]
fn excavation_alarm_is_sticky_and_reports_fall_back() {
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"},{"index":2,"observed_on":"2026-01-02"}]"#,
        &point(
            CUM_ONLY,
            r#"[{"round":1,"value":30.0},{"round":2,"value":1.0}]"#,
        ),
        "",
    );
    let records = excavation_monitor::evaluate(&subject, &samples_basis()).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].verdict, "rejected");
    let r2 = &records[1];
    assert_eq!(r2.verdict, "rejected");
    assert_eq!(
        r2.message,
        "报警（未闭环）：累计变化量 1mm，控制值 25（未达）"
    );
    assert_eq!(ev_str(r2, "state"), "alarm");
    assert_eq!(
        r2.evidence_get("unclosed_carried"),
        Some(&JsonValue::Bool(true))
    );
    assert_eq!(r2.evidence_get("fell_back"), Some(&JsonValue::Bool(true)));
    assert_eq!(
        r2.evidence_get("first_alarm_round"),
        Some(&JsonValue::Int(1))
    );
    assert_eq!(ev_str(r2, "trigger_basis"), "cumulative");
}

#[test]
fn excavation_handle_disposition_closes_alarm() {
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"},{"index":2,"observed_on":"2026-01-02"}]"#,
        &point(
            CUM_ONLY,
            r#"[{"round":1,"value":30.0},{"round":2,"value":1.0}]"#,
        ),
        r#","dispositions":[{"point":"P-01","item":"top_h_disp","round":1,"kind":"handle"}]"#,
    );
    let records = excavation_monitor::evaluate(&subject, &samples_basis()).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].verdict, "ok");
    assert_eq!(
        records[0].message,
        "报警已闭环：累计变化量 30mm，控制值 25（达）"
    );
    assert_eq!(ev_str(&records[0], "state"), "alarm_handled");
    assert_eq!(records[1].verdict, "ok");
    assert_eq!(
        records[1].message,
        "正常：累计变化量 1mm，控制值 25（未达）"
    );
    assert_eq!(ev_str(&records[1], "state"), "normal");
}

#[test]
fn excavation_disposition_on_normal_row_is_contract_error() {
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"}]"#,
        &point(CUM_ONLY, r#"[{"round":1,"value":1.0}]"#),
        r#","dispositions":[{"point":"P-01","item":"top_h_disp","round":1,"kind":"handle"}]"#,
    );
    let err = exc_err(&subject);
    assert_eq!(err.code, 3);
    assert_eq!(err.name, "ContractError");
    assert_eq!(
        err.message,
        "处置记录指向未报警的判定行：P-01 R1 top_h_disp（状态 normal）"
    );
}

#[test]
fn excavation_prewarning_ratio_marks_state_without_blocking() {
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"}]"#,
        &point(CUM_ONLY, r#"[{"round":1,"value":18.0}]"#),
        r#","prewarning_ratio":0.7"#,
    );
    let records = excavation_monitor::evaluate(&subject, &samples_basis()).unwrap();
    assert_eq!(records.len(), 1);
    let r = &records[0];
    assert_eq!(r.verdict, "ok");
    assert_eq!(
        r.message,
        "预警：累计变化量 18mm，控制值 25（未达）；达预警比例"
    );
    assert_eq!(ev_str(r, "state"), "prewarning");
    assert_eq!(
        r.evidence_get("prewarning_ratio"),
        Some(&JsonValue::Float(0.7))
    );
}

#[test]
fn excavation_rate_and_cumulative_hit_together_trigger_both() {
    let control = r#""control":{"cumulative":{"kind":"design_value","status":"verified","value":25.0,"unit":"mm","evidence":"E"},"rate":{"kind":"design_value","status":"verified","value":1.0,"unit":"mm/d","evidence":"E"}}"#;
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"},{"index":2,"observed_on":"2026-01-02"}]"#,
        &point(
            control,
            r#"[{"round":1,"value":0.0},{"round":2,"value":30.0}]"#,
        ),
        r#","rate_window_days":5"#,
    );
    let records = excavation_monitor::evaluate(&subject, &samples_basis()).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].verdict, "ok");
    let r2 = &records[1];
    assert_eq!(r2.verdict, "rejected");
    assert_eq!(
        r2.message,
        "报警（未闭环）：累计变化量 30mm，控制值 25（达），速率 30mm/d（控制值 1，达）"
    );
    assert_eq!(ev_str(r2, "trigger_basis"), "both");
    let rate = r2.evidence_get("rate").expect("rate evidence");
    assert_eq!(rate.get("actual"), Some(&JsonValue::Float(30.0)));
    assert_eq!(rate.get("hit"), Some(&JsonValue::Bool(true)));
    assert_eq!(rate.get("window_days"), Some(&JsonValue::Float(5.0)));
}

#[test]
fn excavation_rate_without_window_is_refused() {
    let control = r#""control":{"cumulative":{"kind":"design_value","status":"verified","value":25.0,"unit":"mm","evidence":"E"},"rate":{"kind":"design_value","status":"verified","value":1.0,"unit":"mm/d","evidence":"E"}}"#;
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"}]"#,
        &point(control, r#"[{"round":1,"value":1.0}]"#),
        "",
    );
    let err = exc_err(&subject);
    assert_eq!(err.code, 2);
    assert_eq!(
        err.message,
        "测点 P-01（top_h_disp） 需要速率窗口：subject.rate_window_days 缺失或非正（window_unconfigured）"
    );
}

#[test]
fn excavation_bad_observed_on_is_refused() {
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026/01/01"}]"#,
        &point(CUM_ONLY, r#"[{"round":1,"value":1.0}]"#),
        "",
    );
    let err = exc_err(&subject);
    assert_eq!(err.code, 2);
    assert_eq!(err.message, "observed_on 必须形如 YYYY-MM-DD：'2026/01/01'");
}

#[test]
fn excavation_duplicate_point_is_refused() {
    let p = point(CUM_ONLY, r#"[{"round":1,"value":1.0}]"#);
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"}]"#,
        &format!("{p},{p}"),
        "",
    );
    let err = exc_err(&subject);
    assert_eq!(err.code, 2);
    assert_eq!(err.message, "测点重复：P-01 / top_h_disp");
}

#[test]
fn excavation_item_dict_unknown_is_refused() {
    let p = r#"{"code":"P-01","item_code":"no_such_item","control":{"cumulative":{"kind":"design_value","status":"verified","value":25.0,"unit":"mm","evidence":"E"}},"observations":[]}"#;
    let subject = exc_subject(r#"[{"index":1,"observed_on":"2026-01-01"}]"#, p, "");
    let err = exc_err(&subject);
    assert_eq!(err.code, 2);
    assert_eq!(
        err.message,
        "测点 P-01 的监测项目 'no_such_item' 不在字典里（字典 14 项）"
    );
}

#[test]
fn excavation_control_unit_mismatch_is_refused() {
    let control = r#""control":{"cumulative":{"kind":"design_value","status":"verified","value":25.0,"unit":"cm","evidence":"E"}}"#;
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"}]"#,
        &point(control, r#"[{"round":1,"value":1.0}]"#),
        "",
    );
    let err = exc_err(&subject);
    assert_eq!(err.code, 2);
    assert_eq!(
        err.message,
        "测点 P-01（top_h_disp） control.cumulative 单位不一致：应为 mm，实为 cm（unit_inconsistent）"
    );
}

#[test]
fn excavation_frequency_missed_and_interval_records() {
    let rounds = r#"[{"index":1,"observed_on":"2026-01-01","excavation_depth_m":3.0},
                     {"index":2,"observed_on":"2026-01-02","excavation_depth_m":3.0},
                     {"index":3,"observed_on":"2026-01-03","excavation_depth_m":3.0}]"#;
    let p = point(
        CUM_ONLY,
        r#"[{"round":1,"value":1.0},{"round":2,"value":1.0},{"round":3,"value":1.0}]"#,
    );
    let freq = r#","frequency":{"enabled":["missed","interval"],"interval_limits":[
        {"band":"FREQ-MAX-INTERVAL-D5","max_interval_days":2,"kind":"standard_value","status":"verified","evidence":"证据"}]}"#;
    let subject = exc_subject(rounds, &p, freq);
    let records = excavation_monitor::evaluate(&subject, &samples_basis()).unwrap();
    let freq_records: Vec<&Record> = records
        .iter()
        .filter(|r| r.key.starts_with("freq."))
        .collect();
    assert_eq!(freq_records.len(), 5);
    assert_eq!(freq_records[0].key, "freq.missed@R1");
    assert_eq!(
        freq_records[0].id,
        "freq.missed@R1@GB 50497-2019:monitoring-frequency"
    );
    assert_eq!(freq_records[0].message, "R1 排定轮次 1 个测点均有有效读数");
    assert_eq!(freq_records[2].message, "R3 排定轮次 1 个测点均有有效读数");
    assert_eq!(freq_records[3].key, "freq.interval@R1->R2");
    assert_eq!(
        freq_records[3].message,
        "R1→R2 间隔 1 天 ≤ 上限 2 天（FREQ-MAX-INTERVAL-D5）"
    );
    assert_eq!(
        freq_records[3].evidence_get("gap_days"),
        Some(&JsonValue::Float(1.0))
    );
    assert_eq!(ev_str(freq_records[3], "band"), "FREQ-MAX-INTERVAL-D5");
    assert_eq!(ev_str(freq_records[3], "category"), "over_interval");
    assert!(freq_records.iter().all(|r| r.verdict == "ok"));
}

#[test]
fn excavation_frequency_missed_round_not_imported() {
    let rounds = r#"[{"index":1,"observed_on":"2026-01-01","excavation_depth_m":3.0},
                     {"index":2,"observed_on":"2026-01-02","excavation_depth_m":3.0}]"#;
    let p = point(CUM_ONLY, r#"[{"round":1,"value":1.0}]"#);
    let freq = r#","frequency":{"enabled":["missed"],"interval_limits":[]}"#;
    let subject = exc_subject(rounds, &p, freq);
    let records = excavation_monitor::evaluate(&subject, &samples_basis()).unwrap();
    let freq_records: Vec<&Record> = records
        .iter()
        .filter(|r| r.key.starts_with("freq."))
        .collect();
    assert_eq!(freq_records.len(), 2);
    assert_eq!(freq_records[0].verdict, "ok");
    assert_eq!(freq_records[1].verdict, "rejected");
    assert_eq!(
        freq_records[1].message,
        "R2（2026-01-02）整轮无观测：应核实是没测还是没导入"
    );
    assert_eq!(ev_str(freq_records[1], "gap"), "round_not_imported");
    assert_eq!(
        freq_records[1].evidence_get("rows_present"),
        Some(&JsonValue::Int(0))
    );
}

#[test]
fn excavation_frequency_intensify_after_unclosed_alarm() {
    let rounds =
        r#"[{"index":1,"observed_on":"2026-01-01"},{"index":2,"observed_on":"2026-01-02"}]"#;
    let p = point(
        CUM_ONLY,
        r#"[{"round":1,"value":30.0},{"round":2,"value":1.0}]"#,
    );
    let freq = r#","frequency":{"enabled":["intensify-after-alarm"],"interval_limits":[]}"#;
    let subject = exc_subject(rounds, &p, freq);
    let records = excavation_monitor::evaluate(&subject, &samples_basis()).unwrap();
    let freq_records: Vec<&Record> = records
        .iter()
        .filter(|r| r.key.starts_with("freq."))
        .collect();
    assert_eq!(freq_records.len(), 1);
    let r = freq_records[0];
    assert_eq!(r.key, "freq.intensify@R2");
    assert_eq!(r.verdict, "rejected");
    assert_eq!(r.message, "R2 上一轮有未闭环报警（1 处）但未加密观测");
    assert_eq!(
        r.evidence_get("unclosed_points"),
        Some(&parse(r#"["P-01.top_h_disp"]"#))
    );
    assert_eq!(
        r.evidence_get("clause_ids"),
        Some(&parse(r#"["monitoring-frequency","MOHURD-37"]"#))
    );
}

#[test]
fn excavation_missing_basis_clause_is_clause_missing() {
    let subject = exc_subject(
        r#"[{"index":1,"observed_on":"2026-01-01"}]"#,
        &point(CUM_ONLY, r#"[{"round":1,"value":30.0}]"#),
        "",
    );
    let err = excavation_monitor::evaluate(&subject, &empty_basis("empty")).unwrap_err();
    assert_eq!(err.code, 3);
    assert_eq!(err.name, "ClauseMissing");
    assert_eq!(
        err.message,
        "条文库 empty 无此条款：GB 50497-2019 alarm-values"
    );
}
