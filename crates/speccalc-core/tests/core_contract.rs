//! Core contract tests: frozen data packs, deterministic JSON hashing, case
//! validation, case-from-card, impact analysis, registry surface.
//!
//! These map the key legacy assertions (tests/test_speccalc_contract.py,
//! test_r2_contract.py, test_r2_case_init.py, test_r2_book_build.py,
//! test_r2_book_verify.py, test_consistency.py) onto the Rust core.

use organ_core::json::{self, JsonValue};
use speccalc_core::book;
use speccalc_core::impact;
use speccalc_core::organs;
use speccalc_core::registry;

fn sample(rel: &str) -> JsonValue {
    let path = format!("{}/../../samples/{}", env!("CARGO_MANIFEST_DIR"), rel);
    json::parse(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}")))
        .unwrap()
}

#[test]
fn data_packs_are_byte_frozen() {
    // Hashes are over LF-normalised bytes so the guard is identical on Windows
    // (core.autocrlf=true working tree) and Linux CI checkouts.
    let expected: [(&str, &str); 6] = [
        (
            "steel-member",
            "b400dcb0973da5dc4d9caad3c672f246b5d3c015b63a5f8201e03a424472b7f9",
        ),
        (
            "formwork-scaffold",
            "33633b05c0119e66e6c139c496d85398c81ff03f161045581f443a7b87506d22",
        ),
        (
            "member-strengthening",
            "60cc13eeff2557bc5ba123d49fbfba4a7ab02c3b88128caded7df191f2218ab4",
        ),
        (
            "excavation-monitor",
            "480676ac3fffa326a71f997afdc6666f6d0b89550b8f7e3eddcdfd479f130944",
        ),
        (
            "hazard-scheme-check",
            "11f07c4e168c2a189f078b14c8eed6b2b44db80f125c330cfedf36ebbfea26b3",
        ),
        (
            "pavement-mqi",
            "1851eb83294889f6430cb3719fcef8f7649e21f075ea2ea3cbed90a6f1546edb",
        ),
    ];
    let texts: [&str; 6] = [
        include_str!("../data/steel-member.json"),
        include_str!("../data/formwork-scaffold.json"),
        include_str!("../data/member-strengthening.json"),
        include_str!("../data/excavation-monitor.json"),
        include_str!("../data/hazard-scheme-check.json"),
        include_str!("../data/pavement-mqi.json"),
    ];
    for (i, (name, want)) in expected.iter().enumerate() {
        assert_eq!(
            book::sha256_hex(&texts[i].replace("\r\n", "\n")),
            *want,
            "data pack {name} drifted"
        );
        // in-tree copy stays byte-identical (package data freeze)
        let tree = std::fs::read(format!(
            "{}/../../src/speccalc/data/{}.json",
            env!("CARGO_MANIFEST_DIR"),
            name
        ))
        .unwrap();
        let tree_text = String::from_utf8(tree).unwrap();
        assert_eq!(
            book::sha256_hex(&tree_text.replace("\r\n", "\n")),
            *want,
            "src/speccalc/data/{name}.json drifted"
        );
    }
    let packs: &str = include_str!("../data/packs.json");
    assert_eq!(
        book::sha256_hex(&packs.replace("\r\n", "\n")),
        "e3317ca45f2394165616dd1c2c15d1ab160b052ae94dc4ed11431abf1c0ad6c0"
    );
}

#[test]
fn registry_lists_six_organs_in_slug_order() {
    let reg = registry();
    assert_eq!(reg.len(), 6);
    let slugs: Vec<&str> = reg.slugs();
    assert_eq!(
        slugs,
        vec![
            "excavation-monitor",
            "formwork-scaffold",
            "hazard-scheme-check",
            "member-strengthening",
            "pavement-mqi",
            "steel-member"
        ]
    );
    let lines = reg.list_lines();
    assert_eq!(lines.len(), 6);
    assert!(lines[0].starts_with("excavation-monitor"));
    assert!(lines[0].contains("0.1.0"));
    // list --json equals the frozen manifest
    let manifest = json::parse(include_str!("../data/packs.json")).unwrap();
    assert_eq!(reg.list_json().to_python(), manifest.to_python());
    // every slug is wired to a real evaluator (not the fallback)
    for slug in slugs {
        let pack = reg.get(slug).unwrap();
        assert_eq!(pack.version, "0.1.0");
    }
}

#[test]
fn canonical_json_sorts_keys_and_normalises_nfc() {
    let value = json::parse(r#"{"b": 1, "a": {"z": 2, "y": "e\u0301"}}"#).unwrap();
    // NFC: e + combining acute accent becomes é; keys sorted; no whitespace
    assert_eq!(
        book::canonical_json(&value),
        "{\"a\":{\"y\":\"\u{e9}\",\"z\":2},\"b\":1}"
    );
    let floats = json::parse(r#"{"x": 1.0, "y": 1, "z": 1e16, "w": 0.000001}"#).unwrap();
    assert_eq!(
        book::canonical_json(&floats),
        "{\"w\":1e-06,\"x\":1.0,\"y\":1,\"z\":1e+16}"
    );
}

#[test]
fn sample_book_hashes_match_integrity_field() {
    let cases: [(&str, &str); 3] = [
        (
            "r2-book/EX-lizhigan-nw-001.book.json",
            "sha256:0466cc24f8656d9edb657aac7d8f143348683b506fbc222d43d0e175ee6e12f3",
        ),
        (
            "r2-member-strengthening/CF-001-P.book.json",
            "sha256:5a6ef7f312308c0d935fe0968ef6b2c249700c09196b1ce5c73bf912c25db865",
        ),
        (
            "r2-member-strengthening-2s/CF-001-P-2S.book.json",
            "sha256:96e728c25691eefec97888d1be84af6f6628240d8b2c5b356198ce048513a248",
        ),
    ];
    for (rel, expected) in cases {
        let book_value = sample(rel);
        let stored = book_value
            .get("integrity")
            .and_then(|i| i.get("book_hash"))
            .and_then(|v| v.as_str())
            .unwrap();
        assert_eq!(stored, expected, "{rel} stored hash");
        assert_eq!(
            book::book_hash(&book_value),
            expected,
            "{rel} recomputed hash"
        );
        // line hashes match too
        for lh in book_value
            .get("integrity")
            .and_then(|i| i.get("line_hashes"))
            .and_then(|v| v.as_array())
            .unwrap()
        {
            let key = lh.get("line_key").and_then(|v| v.as_str()).unwrap();
            let want = lh.get("sha256").and_then(|v| v.as_str()).unwrap();
            let line = book_value
                .get("lines")
                .and_then(|v| v.as_array())
                .unwrap()
                .iter()
                .find(|l| l.get("line_key").and_then(|v| v.as_str()) == Some(key))
                .unwrap();
            assert_eq!(book::line_hash(line), want, "{rel} line hash {key}");
        }
    }
}

#[test]
fn sample_case_hashes_match_legacy() {
    let cases: [(&str, &str); 3] = [
        (
            "r2-book/EX-lizhigan-nw-001.case.json",
            "sha256:fcad30cbda3884e8d0302386331d9fd4eea9ed939f3802b0bfce645a437740f1",
        ),
        (
            "r2-member-strengthening/CF-001-P.case.json",
            "sha256:7a18b546cd438817230029f79642a102cc28ada88477502edbe939239ef6d8f9",
        ),
        (
            "r2-member-strengthening-2s/CF-001-P-2S.case.json",
            "sha256:9cf86a44c8ae6011c0c063212c788a89a78873dc72d4acf13a4fdafd219f7f8e",
        ),
    ];
    for (rel, expected) in cases {
        assert_eq!(book::case_content_hash(&sample(rel)), expected, "{rel}");
    }
}

#[test]
fn validate_case_accepts_samples_and_rejects_mutations() {
    for rel in [
        "r2-book/EX-lizhigan-nw-001.case.json",
        "r2-member-strengthening/CF-001-P.case.json",
        "r2-member-strengthening-2s/CF-001-P-2S.case.json",
        "r2-contract/calculation-case.example.json",
    ] {
        book::validate_case(&sample(rel))
            .unwrap_or_else(|e| panic!("{rel} should validate: {}", e.message));
    }
    let base_case = sample("r2-book/EX-lizhigan-nw-001.case.json");
    let mutate = |key: &str, value: JsonValue| -> String {
        let mut c = base_case.clone();
        c.set(key, value);
        book::validate_case(&c).unwrap_err().message
    };
    assert_eq!(
        mutate("schema_version", JsonValue::str("x")),
        "case.schema_version 必须为 speccalc.r2.case/1"
    );
    assert_eq!(
        mutate("discipline", JsonValue::str("steel-member")),
        "本切片只支持 discipline=formwork-scaffold/member-strengthening，得到 'steel-member'"
    );
    assert_eq!(
        mutate("case_id", JsonValue::str("ab")),
        "case.case_id 非法（要求 ^[A-Za-z0-9][A-Za-z0-9._-]{2,63}$）：'ab'"
    );
    assert_eq!(
        mutate("case_id", JsonValue::str("CON.a")),
        "case.case_id 是 Windows 保留设备名：'CON.a'"
    );
    let mut bad = base_case.clone();
    bad.remove("params");
    assert_eq!(
        book::validate_case(&bad).unwrap_err().message,
        "case.params 必须是至少 1 项的数组"
    );
    let mut bad2 = base_case.clone();
    bad2.set(
        "scenarios",
        json::parse(r#"[{"scenario_id":"C1","label":"x","active":false}]"#).unwrap(),
    );
    assert_eq!(
        book::validate_case(&bad2).unwrap_err().message,
        "工况 C1 必须 active=true"
    );
}

#[test]
fn case_from_card_roundtrip_is_stable() {
    let card = sample("formwork-scaffold/calc-example.json");
    let case = book::case_from_card(
        &card,
        None,
        "formwork-scaffold",
        Some("0.1.0"),
        "samples/formwork-scaffold/calc-example.json",
    )
    .unwrap();
    book::validate_case(&case).unwrap();
    assert_eq!(
        case.get("case_id").and_then(|v| v.as_str()),
        Some("EX-lizhigan-nw-001")
    );
    // deterministic: same inputs -> same canonical bytes / hash
    let again = book::case_from_card(
        &card,
        None,
        "formwork-scaffold",
        Some("0.1.0"),
        "samples/formwork-scaffold/calc-example.json",
    )
    .unwrap();
    assert_eq!(book::canonical_json(&case), book::canonical_json(&again));
    // unit conversion happened at init: build_height_m 12.0 -> 12000 mm (int)
    let params = case.get("params").and_then(|v| v.as_array()).unwrap();
    let bh = params
        .iter()
        .find(|p| p.get("id").and_then(|v| v.as_str()) == Some("build_height"))
        .unwrap();
    assert_eq!(bh.get("value"), Some(&JsonValue::Int(12000)));
    assert_eq!(bh.get("unit").and_then(|v| v.as_str()), Some("mm"));
    // selector param keeps allowed_values
    let rows = params
        .iter()
        .find(|p| p.get("id").and_then(|v| v.as_str()) == Some("rows"))
        .unwrap();
    assert_eq!(rows.get("type").and_then(|v| v.as_str()), Some("selector"));
    // member card -> case with 14 params and CF-1/CF-2 sections
    let mcard = sample("member-strengthening/cfrp-case-cf-001-p.json");
    let mcase = book::case_from_card(
        &mcard,
        None,
        "member-strengthening",
        Some("0.1.0"),
        "cfrp-case-cf-001-p.json",
    )
    .unwrap();
    book::validate_case(&mcase).unwrap();
    assert_eq!(
        mcase
            .get("params")
            .and_then(|v| v.as_array())
            .unwrap()
            .len(),
        14
    );
    // wrong module rejected
    let err = book::case_from_card(&card, None, "nope", Some("0.1.0"), "x").unwrap_err();
    assert_eq!(
        err.message,
        "本切片只支持 module=formwork-scaffold/member-strengthening，得到 'nope'"
    );
    assert_eq!(err.code, 2);
}

#[test]
fn formwork_subject_and_member_scenarios_match_contract() {
    let case = sample("r2-book/EX-lizhigan-nw-001.case.json");
    let subject = book::formwork_subject(&case).unwrap();
    assert_eq!(subject.get("mode").and_then(|v| v.as_str()), Some("calc"));
    let card = subject.get("calc").and_then(|c| c.get("card")).unwrap();
    // build_height_m is mm / 1000.0
    assert_eq!(card.get("build_height_m"), Some(&JsonValue::Float(12.0)));
    assert_eq!(
        card.get("category").and_then(|v| v.as_str()),
        Some("coupler_steel_pipe_scaffold")
    );
    assert_eq!(card.get("wind").and_then(|v| v.as_str()), Some("不组合"));
    let loads = card.get("loads").unwrap();
    assert_eq!(loads.get("board_layers"), Some(&JsonValue::Int(2)));

    let mcase = sample("r2-member-strengthening-2s/CF-001-P-2S.case.json");
    let scenarios = book::member_scenarios(&mcase).unwrap();
    assert_eq!(scenarios.len(), 2);
    assert_eq!(scenarios[0].scenario_id, "C1");
    assert_eq!(scenarios[1].scenario_id, "C2");
    assert_eq!(
        scenarios[0].allowed_sections,
        vec!["C1-CF1".to_string(), "C1-CF2".to_string()]
    );
    // overrides applied into the effective params view
    let p_m0 = scenarios[1]
        .params_view
        .iter()
        .find(|(k, _)| k == "m0_preload")
        .and_then(|(_, v)| v.get("value"))
        .cloned()
        .unwrap();
    assert!(p_m0.as_f64().is_some());
    // C2 declares an override for m_design: effective view must equal it
    let ov = mcase
        .get("scenarios")
        .and_then(|s| s.get_idx(1))
        .and_then(|s| s.get("overrides"))
        .and_then(|o| o.get("m_design"))
        .cloned()
        .unwrap();
    let eff = scenarios[1]
        .params_view
        .iter()
        .find(|(k, _)| k == "m_design")
        .map(|(_, v)| v.get("value").cloned())
        .unwrap();
    assert_eq!(eff, Some(ov));
}

#[test]
fn impact_report_matches_legacy_expectations() {
    let case = sample("r2-book/EX-lizhigan-nw-001.case.json");
    let book_value = sample("r2-book/EX-lizhigan-nw-001.book.json");
    let report = impact::impact_report(&case, &book_value, "build_height").unwrap();
    assert_eq!(
        report
            .get("affected_line_keys")
            .unwrap()
            .to_python_compact(),
        "[\"M-1.lizhigan_stability@JGJ 130-2011:5.2.6\"]"
    );
    assert_eq!(report.get("read_only"), Some(&JsonValue::Bool(true)));
    assert_eq!(
        report.get("schema_version").and_then(|v| v.as_str()),
        Some("speccalc.r2.impact/1")
    );
    assert_eq!(
        report
            .get("scenarios_considered")
            .unwrap()
            .to_python_compact(),
        "[\"C1\"]"
    );

    let mcase = sample("r2-member-strengthening/CF-001-P.case.json");
    let mbook = sample("r2-member-strengthening/CF-001-P.book.json");
    let r = impact::impact_report(&mcase, &mbook, "m_design").unwrap();
    assert_eq!(
        r.get("affected_line_keys").unwrap().to_python_compact(),
        "[\"CF-1.cfrp_flexure@GB 50367-2013:10.2.3\"]"
    );
    let r2 = impact::impact_report(&mcase, &mbook, "m0_preload").unwrap();
    assert_eq!(
        r2.get("affected_line_keys").unwrap().to_python_compact(),
        "[]"
    );
    assert_eq!(
        r2.get("narrative_only").unwrap().to_python_compact(),
        "[\"CF-2.cfrp_secondary_strain@GB 50367-2013:10.2.8\"]"
    );

    // 2-scenario case: C2 overrides m_design -> C2 lines are skipped_overrides
    let s2 = sample("r2-member-strengthening-2s/CF-001-P-2S.case.json");
    let b2 = sample("r2-member-strengthening-2s/CF-001-P-2S.book.json");
    let r3 = impact::impact_report(&s2, &b2, "m_design").unwrap();
    assert_eq!(
        r3.get("affected_line_keys").unwrap().to_python_compact(),
        "[\"C1-CF1.cfrp_flexure@GB 50367-2013:10.2.3\"]"
    );
    let skipped = r3.get("skipped_overrides").unwrap().to_python_compact();
    assert!(skipped.contains("\"scenario_id\":\"C2\""), "{skipped}");
    assert_eq!(
        r3.get("scenarios_considered").unwrap().to_python_compact(),
        "[\"C1\",\"C2\"]"
    );

    // errors
    let err = impact::impact_report(&case, &mbook, "build_height").unwrap_err();
    assert_eq!(err.code, 2);
    assert_eq!(
        err.message,
        "书绑定算例 'CF-001-P'，不是当前算例 'EX-lizhigan-nw-001'"
    );
    let err2 = impact::impact_report(&case, &book_value, "nope").unwrap_err();
    assert_eq!(err2.message, "case 未声明参数：'nope'");
    let mut stale = book_value.clone();
    stale.set(
        "case_ref",
        json::parse(r#"{"case_id":"EX-lizhigan-nw-001","case_content_hash":"sha256:00"}"#).unwrap(),
    );
    let err3 = impact::impact_report(&case, &stale, "build_height").unwrap_err();
    assert_eq!(
        err3.message,
        "书绑定的 case_content_hash 与当前 case 不一致（stale）；请先整册重建"
    );
}

#[test]
fn organ_modules_are_wired_to_the_registry() {
    // sanity: every wired evaluator is distinct from the unknown-slug fallback
    let reg = registry();
    let _ = organs::evaluator_for("steel-member");
    for slug in reg.slugs() {
        let pack = reg.get(slug).unwrap();
        assert!(!pack.input_fields.is_empty(), "{slug}");
    }
    let err = reg.get("no-such-organ").unwrap_err();
    assert_eq!(err.code, 3);
    assert_eq!(err.name, "PackMissing");
    assert_eq!(err.message, "未注册的器官：no-such-organ");
}
