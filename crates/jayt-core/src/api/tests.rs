//! Unit tests of the plain-data API (SPEC R22 unit tier): tiny synthetic inputs, no files.

use serde_json::json;

use super::*;

/// A zero FTX-1 image: the smallest input every file function accepts.
fn image() -> Vec<u8> {
    vec![0u8; 129_011]
}

fn err(r: ApiResult<impl std::fmt::Debug>) -> ApiError {
    match r {
        Err(e) => e,
        Ok(v) => panic!("expected an error, got {v:?}"),
    }
}

#[test]
fn errors_carry_kind_offset_and_region() {
    let e: ApiError = crate::Error::parse(93, "ft3185_rt.header", "bad checksum").into();
    assert_eq!(
        (e.kind, e.offset, e.region.as_deref()),
        ("parse", Some(93), Some("ft3185_rt.header"))
    );
    assert!(e.message.contains("bad checksum"));
    let kinds = [
        (crate::Error::UnknownFormat("x".into()), "unknown_format"),
        (crate::Error::Spec("x".into()), "spec"),
        (crate::Error::Document("x".into()), "document"),
        (crate::Error::Unsupported("x"), "unsupported"),
        (
            crate::Error::TemplateRequired("x".into()),
            "template_required",
        ),
        (crate::Error::MissingCountry("x".into()), "missing_country"),
        (crate::Error::Request("x".into()), "request"),
    ];
    for (core, kind) in kinds {
        let e = ApiError::from(core);
        assert_eq!((e.kind, e.offset, e.region), (kind, None, None));
    }
    let json: crate::Error = serde_json::from_str::<u8>("x").unwrap_err().into();
    assert_eq!(ApiError::from(json).kind, "json");
    use crate::protocol::GateError;
    assert_eq!(
        ApiError::from(GateError::UnknownRadio("x".into())).kind,
        "request"
    );
    assert_eq!(ApiError::from(GateError::Spec("x".into())).kind, "spec");
}

#[test]
fn detect_check_info_of_a_zero_image() {
    let d = detect(&image()).unwrap();
    assert_eq!(d["format"], "ftx1_image");
    assert_eq!(d["radio"], "FTX-1");
    assert_eq!(d["size"], 129_011);
    let c = check(&image(), false).unwrap();
    assert_eq!(c["format"], "ftx1_image");
    assert!(c["findings"].is_array());
    assert!(c["ok"].is_boolean());
    assert!(info(&image()).unwrap().is_object());
    assert_eq!(err(detect(&[0u8; 3])).kind, "unknown_format");
    assert_eq!(err(check(&[0u8; 3], true)).kind, "unknown_format");
    assert_eq!(err(info(&[0u8; 3])).kind, "unknown_format");
}

#[test]
fn strict_check_fails_on_any_finding() {
    let mut bytes = image();
    bytes[100] = 0x55;
    let lax = check(&bytes, false).unwrap();
    let strict = check(&bytes, true).unwrap();
    let all = lax["findings"].as_array().unwrap();
    let errors = all.iter().filter(|f| f["severity"] == "error").count();
    assert_eq!(lax["ok"], errors == 0);
    assert_eq!(strict["ok"], all.is_empty());
}

#[test]
fn export_build_round_trip_and_the_options() {
    let plain = export_document(&image(), false, None).unwrap();
    assert_eq!(plain["radio"], "FTX-1");
    let lossless = export_document(&image(), true, Some("US")).unwrap();
    assert_eq!(lossless["radio"], "FTX-1");
    assert_eq!(
        err(export_document(&image(), false, Some("Atlantis"))).kind,
        "document"
    );
    let built = build(
        &lossless,
        &BuildOptions {
            to: Some("ftx1_image".into()),
            ..BuildOptions::default()
        },
    )
    .unwrap();
    assert_eq!(built.bytes, image());
    assert_eq!(built.facts["errors"], 0);
    assert_eq!(built.facts["bytes"], 129_011);
    assert!(built.facts["notes"].is_array());
    assert!(built.facts["findings"].is_array());
    // the format comes from the document when `to` is absent
    assert_eq!(
        build(&lossless, &BuildOptions::default()).unwrap().bytes,
        image()
    );
    assert_eq!(
        err(build(&json!({}), &BuildOptions::default())).kind,
        "document"
    );
}

fn report(severity: Severity) -> Report {
    Report {
        format: None,
        findings: vec![crate::Finding {
            code: "c".into(),
            severity,
            rule: "r".into(),
            offset: Some(4),
            region: "reg".into(),
            message: "m".into(),
            path: None,
        }],
        notes: vec![],
    }
}

#[test]
fn a_built_file_with_check_errors_is_refused_unless_forced() {
    let e = err(gate_built(
        vec![1],
        vec![],
        false,
        Ok(report(Severity::Error)),
    ));
    assert_eq!(e.kind, "refused");
    assert!(e.message.contains("c [r] at offset 4 in reg: m"));
    let b = gate_built(vec![1], vec!["n".into()], true, Ok(report(Severity::Error))).unwrap();
    assert_eq!(b.facts["errors"], 1);
    assert_eq!(b.facts["notes"][0], "n");
    // a warning does not refuse
    let b = gate_built(vec![1], vec![], false, Ok(report(Severity::Warning))).unwrap();
    assert_eq!(
        (b.facts["errors"].clone(), b.facts["warnings"].clone()),
        (json!(0), json!(1))
    );
    // a check that cannot run refuses as well, and is reported when forced
    let broken = || Err(crate::Error::Spec("boom".into()));
    assert_eq!(
        err(gate_built(vec![1], vec![], false, broken())).kind,
        "refused"
    );
    let b = gate_built(vec![1], vec![], true, broken()).unwrap();
    assert_eq!(b.facts["errors"], 1);
    assert!(b.facts["check_failed"].as_str().unwrap().contains("boom"));
}

#[test]
fn the_country_must_fit() {
    let o = BuildOptions {
        country: Some("US".into()),
        ..BuildOptions::default()
    };
    assert!(import_options(&o).unwrap().country.is_some());
    let o = BuildOptions {
        country: Some("Atlantis".into()),
        ..BuildOptions::default()
    };
    assert_eq!(err(import_options(&o)).kind, "document");
}

#[test]
fn diff_and_dump() {
    let a = image();
    let mut b = image();
    b[200] = 7;
    assert_eq!(diff(&a, &b).unwrap()["differs"], true);
    assert_eq!(diff(&a, &a).unwrap()["differs"], false);
    assert_eq!(err(diff(&a, &[0u8; 2])).kind, "unknown_format");
    assert!(dump_region(&a, "no.such.region", false).is_err());
    assert!(dump_region(&a, "no.such.region", true).is_err());
}

fn ftx1_doc() -> serde_json::Value {
    json!({"radio": "FTX-1", "channels": []})
}

#[test]
fn convert_needs_a_radio_document() {
    let o = ConvertOptions::default();
    assert_eq!(err(convert(&json!({}), "FT-3185", &o)).kind, "document");
    assert_eq!(
        err(convert(&json!({"radio": "FTX-1"}), "FTX-1", &o)).kind,
        "document"
    );
    let c = convert(&ftx1_doc(), "FT-3185", &o).unwrap();
    assert_eq!(c.document["radio"], "FT-3185");
    assert!(c.built.is_none());
}

#[test]
fn a_convert_template_is_a_document_or_bytes() {
    let template = |t| ConvertOptions {
        template: Some(t),
        ..ConvertOptions::default()
    };
    let not_ft3185 = Template::Document(json!({"radio": "FTX-1"}));
    assert_eq!(
        err(convert(&ftx1_doc(), "FT-3185", &template(not_ft3185))).kind,
        "document"
    );
    let as_bytes = Template::Bytes(b"{\"radio\": \"FTX-1\"}".to_vec());
    assert_eq!(
        err(convert(&ftx1_doc(), "FT-3185", &template(as_bytes))).kind,
        "document"
    );
    let junk = Template::Bytes(vec![1, 2, 3]);
    assert_eq!(
        err(convert(&ftx1_doc(), "FT-3185", &template(junk))).kind,
        "unknown_format"
    );
}

#[test]
fn convert_can_build_the_target_file() {
    let o = ConvertOptions {
        to: Some("ft3185_image".into()),
        region: Some("USA".into()),
        ..ConvertOptions::default()
    };
    let c = convert(&ftx1_doc(), "FT-3185", &o).unwrap();
    let built = c.built.unwrap();
    assert!(!built.bytes.is_empty());
    assert!(built.facts["notes"].as_array().unwrap().len() >= c.notes.len());
    // the region is never defaulted silently
    let o = ConvertOptions {
        to: Some("ft3185_image".into()),
        ..ConvertOptions::default()
    };
    assert!(convert(&ftx1_doc(), "FT-3185", &o).is_err());
}

#[test]
fn yaml_round_trip() {
    let doc = json!({"radio": "FTX-1", "channels": [{"slot": 3, "name": "TEST"}]});
    let text = document_to_yaml(&doc);
    assert!(text.contains("radio: FTX-1"));
    assert_eq!(document_from_yaml(&text).unwrap(), doc);
    assert_eq!(err(document_from_yaml("a: [")).kind, "document");
    assert_eq!(document_of(text.as_bytes()).unwrap(), doc);
    assert_eq!(document_of(&image()).unwrap()["radio"], "FTX-1");
}

#[test]
fn lookups() {
    assert!(spec_version().unwrap()["spec_version"].is_string());
    let l = dict_lookup("FA", None).unwrap();
    assert_eq!(l["count"], l["entries"].as_array().unwrap().len());
    assert!(
        dict_lookup("FA", Some(1)).unwrap()["count"]
            .as_u64()
            .unwrap()
            <= 1
    );
    assert_eq!(err(dict_lookup(" ", None)).kind, "request");
    let s = dict_search("frequency", Some(0)).unwrap();
    assert_eq!(s["shown"], 1, "a limit of 0 is raised to 1");
    assert!(s["total"].as_u64().unwrap() >= 1);
    assert!(
        dict_search("frequency", Some(100_000)).unwrap()["shown"]
            .as_u64()
            .unwrap()
            <= 200
    );
    assert_eq!(err(dict_search("", None)).kind, "request");
    assert!(cat_describe("FA", None).unwrap().is_object());
    assert_eq!(err(cat_describe("FA", Some("IC-7300"))).kind, "request");
    assert!(tones(None).unwrap().is_object());
    assert!(tones(Some("FT-3185")).unwrap().is_object());
    assert_eq!(err(tones(Some("x"))).kind, "request");
}

fn doc() -> serde_json::Value {
    json!({
        "radio": "FTX-1",
        "channels": [{"slot": 1, "number": 1, "name": "ONE"}],
        "settings": {"apo": 3}
    })
}

#[test]
fn channel_edits_return_a_new_document() {
    let d = doc();
    let got = channels_get(&d, None, None).unwrap();
    assert_eq!(got["count"], 1);
    assert_eq!(got["list"], "channels");
    assert_eq!(got["radio"], "FTX-1");
    assert_eq!(
        channels_get(&d, Some("channels"), Some(&[1])).unwrap()["count"],
        1
    );
    assert_eq!(err(channels_get(&d, None, Some(&[9]))).kind, "request");
    assert_eq!(err(channels_get(&d, Some("pmg"), None)).kind, "request");

    let fields = json!({"name": "TWO"});
    let set = channels_set(&d, None, 1, fields.as_object().unwrap()).unwrap();
    assert_eq!(set["created"], false);
    assert_eq!(set["document"]["channels"][0]["name"], "TWO");
    assert_eq!(d["channels"][0]["name"], "ONE", "the input is not changed");
    let reserved = json!({"slot": 4});
    assert_eq!(
        err(channels_set(&d, None, 1, reserved.as_object().unwrap())).kind,
        "request"
    );

    let gone = channels_delete(&d, None, &[1]).unwrap();
    assert_eq!(gone["removed"], 1);
    assert_eq!(gone["document"]["channels"], json!([]));
    assert_eq!(err(channels_delete(&d, None, &[5])).kind, "request");
}

#[test]
fn channel_lists_come_from_the_schema_and_regions_from_the_tiling() {
    let l = channel_lists("ftx1").unwrap();
    assert_eq!(l["radio"], "FTX-1");
    let rows = l["lists"].as_array().unwrap();
    let get = |n: &str| rows.iter().find(|r| r["list"] == n).unwrap().clone();
    assert_eq!(get("channels")["create"], true);
    assert_eq!(get("channels")["delete"], true);
    assert_eq!(get("band_stack.vfo_a")["fixed_size"], 45);
    assert_eq!(get("band_stack.vfo_a")["delete"], false);
    assert_eq!(get("home")["address"], "index");
    assert!(channel_lists("ft3185").unwrap()["lists"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["list"] == "special.wx" && r["address"] == "position"));
    assert_eq!(err(channel_lists("FTX-1")).kind, "request");

    let r = regions(&image()).unwrap();
    let rows = r.as_array().unwrap();
    assert!(rows.len() > 5);
    let home = rows.iter().find(|x| x["key"] == "ftx1_image.home").unwrap();
    assert_eq!(home["space"], "file");
    assert!(home["size"].as_u64().unwrap() > 0);
    assert!(rows.iter().any(|x| x["parent"].is_string()));
    assert_eq!(err(regions(&[0u8, 1, 2])).kind, "unknown_format");
}

#[test]
fn setting_edits_return_a_new_document() {
    let d = doc();
    assert_eq!(settings_get(&d, Some("apo")).unwrap()["value"], 3);
    assert!(settings_get(&d, None).unwrap()["value"].is_object());
    assert_eq!(err(settings_get(&d, Some("nope"))).kind, "request");
    let set = settings_set(&d, "apo", &json!(5)).unwrap();
    assert_eq!(set["old"], 3);
    assert_eq!(set["new"], 5);
    assert_eq!(set["document"]["settings"]["apo"], 5);
    assert_eq!(d["settings"]["apo"], 3);
    assert_eq!(err(settings_set(&d, "apo", &json!("x"))).kind, "request");
}

#[test]
fn link_settings_come_from_the_spec() {
    let f = link_settings("ftx1").unwrap();
    assert_eq!(f["default_baud"], 38400);
    assert_eq!(f["radio_name"], "FTX-1");
    assert_eq!(f["data_bits"], 8);
    assert_eq!(f["parity"], "none");
    assert!(f["allowed_bauds"]
        .as_array()
        .unwrap()
        .contains(&json!(38400)));
    assert_eq!(f["assert_dtr_rts"], false);
    assert_eq!(link_settings("ft3185").unwrap()["assert_dtr_rts"], true);
    assert_eq!(err(link_settings("ic7300")).kind, "request");
}

#[test]
fn link_settings_usb_ids_come_from_the_dictionary() {
    let dictionaries = [
        (
            "ftx1",
            include_str!("../../../../spec/dictionary/protocol_ftx1.json"),
        ),
        (
            "ft3185",
            include_str!("../../../../spec/dictionary/protocol_ft3185.json"),
        ),
    ];
    for (radio, text) in dictionaries {
        let dict: serde_json::Value = serde_json::from_str(text).unwrap();
        let hex = |k: &str| {
            let s = dict["link"]["transport"][k].as_str().unwrap();
            u64::from_str_radix(s.trim_start_matches("0x"), 16).unwrap()
        };
        let ids = &link_settings(radio).unwrap()["usb_ids"];
        assert_eq!(ids["vid"].as_u64().unwrap(), hex("vid"), "{radio} vid");
        assert_eq!(ids["pid"].as_u64().unwrap(), hex("pid"), "{radio} pid");
        assert_eq!(ids.as_object().unwrap().len(), 2);
    }
}

#[test]
fn a_build_template_is_a_file_or_a_document() {
    let lossless = export_document(&image(), true, None).unwrap();
    for template in [
        Template::Bytes(image()),
        Template::Document(lossless.clone()),
    ] {
        let o = BuildOptions {
            template: Some(template),
            ..BuildOptions::default()
        };
        assert_eq!(build(&lossless, &o).unwrap().bytes, image());
    }
}

#[test]
fn a_convert_region_is_validated_with_or_without_a_build() {
    let o = ConvertOptions {
        region: Some("Atlantis".into()),
        ..ConvertOptions::default()
    };
    assert_eq!(err(convert(&ftx1_doc(), "FT-3185", &o)).kind, "request");
}

#[test]
fn the_limit_is_clamped_to_one_to_two_hundred() {
    assert_eq!(clamp(None), 20);
    assert_eq!(clamp(Some(-5)), 1);
    assert_eq!(clamp(Some(0)), 1);
    assert_eq!(clamp(Some(7)), 7);
    assert_eq!(clamp(Some(5000)), 200);
}

fn port(name: &str, vid: u64, pid: u64, interface: u64) -> serde_json::Value {
    json!({"name": name, "kind": "usb", "vid": vid, "pid": pid, "interface": interface})
}

#[test]
fn ports_are_classified_from_their_description() {
    let out = classify_ports(&json!([
        port("/dev/cu.A", 0x10c4, 0xea70, 0),
        port("/dev/cu.B", 0x10c4, 0xea70, 1),
        {"name": "/dev/cu.C", "kind": "weird"},
        {"name": "/dev/cu.D", "vid": 1, "pid": 2, "manufacturer": null},
    ]))
    .unwrap();
    let classes: Vec<_> = out
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["class"].as_str().unwrap()))
        .collect();
    assert_eq!(
        classes,
        [
            ("/dev/cu.A", "candidate"),
            ("/dev/cu.B", "not_programming"),
            ("/dev/cu.C", "other"),
            ("/dev/cu.D", "other"),
        ]
    );
    assert_eq!(out[0]["radios"], json!(["ftx1"]));
    assert_eq!(out[0]["offered"], true);
    assert_eq!(out[2]["kind"], "unknown");
    assert_eq!(classify_ports(&json!([])).unwrap(), json!([]));
    for bad in [json!({}), json!([5]), json!([{"vid": 1}])] {
        assert_eq!(err(classify_ports(&bad)).kind, "request");
    }
}

#[test]
fn every_error_kind_the_api_produces_is_in_the_contract() {
    let contract = error_kinds().unwrap();
    assert_eq!(contract.len(), 13);
    let produced = [
        "parse",
        "unknown_format",
        "spec",
        "document",
        "unsupported",
        "template_required",
        "missing_country",
        "request",
        "json",
        "refused",
    ];
    for k in produced {
        assert!(
            contract.iter().any(|c| c == k),
            "{k} is not in the contract"
        );
    }
    let link: ApiError = crate::link::LinkError::Spec("x".into()).into();
    assert_eq!(link.kind, "spec");
    let baud: ApiError = crate::link::LinkError::Baud(1, vec![2]).into();
    assert_eq!(baud.kind, "request");
    let json: ApiError = serde_json::from_str::<u8>("x").unwrap_err().into();
    assert_eq!(json.kind, "json");
}
