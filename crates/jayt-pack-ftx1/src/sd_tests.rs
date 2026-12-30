//! Unit tests of the microSD formats and the menu codec with made-up bytes, against the pack's spec and against
//! `jayt-core`. They read no file from `conformance/` and no real data.

use rigpack_codec::{ExportMode, ExportOptions, ImportOptions, Kit, Pack};
use serde_json::{json, Value};

use crate::menu;
use crate::sd::{self, Codec, BODY, FORMAT};
use crate::tests::source;
use crate::{ftx1_spec, FTX1};

static KIT: Kit = Kit::new(&[&FTX1]);

const BANNER: usize = 576;

fn core_codec() -> jayt_core::format::ftx1_sd::Codec {
    jayt_core::format::ftx1_sd::Codec::load(jayt_core::spec::spec().unwrap()).unwrap()
}

/// A plain body of `layout` (`memlist` or `menu`): the header words of the kind, everything else zero.
fn plain_body(layout: &str) -> Vec<u8> {
    let c = Codec::load().unwrap();
    let kind = c.kinds.iter().find(|k| k.layout == layout).unwrap();
    let mut b = vec![0u8; c.body_size];
    b[..4].copy_from_slice(&kind.body_type.to_le_bytes());
    b[4..8].copy_from_slice(&c.version.to_le_bytes());
    b
}

fn name_of(layout: &str) -> String {
    let c = Codec::load().unwrap();
    c.kinds
        .iter()
        .find(|k| k.layout == layout)
        .unwrap()
        .banner_name
        .clone()
}

/// A canonical, checksummed file around the plain body `plain`.
fn file(layout: &str, plain: &[u8]) -> Vec<u8> {
    let c = Codec::load().unwrap();
    let enc = c.encrypt(plain);
    let mut f = c.banner(&name_of(layout), c.version, c.body_checksum(&enc));
    f.extend(enc);
    f
}

fn region_at(key: &str) -> usize {
    sd::region(key).unwrap().offset
}

/// The file of `layout` with `edit` applied to its plain body.
fn made_up(layout: &str, edit: impl Fn(&mut [u8])) -> Vec<u8> {
    let mut plain = plain_body(layout);
    edit(&mut plain);
    file(layout, &plain)
}

fn export(bytes: &[u8], mode: ExportMode) -> Value {
    KIT.parse(bytes)
        .unwrap()
        .export(ExportOptions { mode })
        .unwrap()
}

fn core_export(bytes: &[u8], mode: jayt_core::ExportMode) -> Value {
    jayt_core::parse(bytes)
        .unwrap()
        .export(jayt_core::ExportOptions {
            mode,
            country: None,
        })
        .unwrap()
}

type Row = (String, String, Option<usize>, String);

fn rows<'a>(findings: impl Iterator<Item = (&'a str, String, Option<usize>, &'a str)>) -> Vec<Row> {
    findings
        .map(|(c, s, o, r)| (c.to_owned(), s.to_lowercase(), o, r.to_owned()))
        .collect()
}

/// The findings of the pack and of the core (without a caller image), which must be equal; the rules of the core.
fn same_findings(bytes: &[u8]) -> (Vec<Row>, Vec<String>) {
    let kit = KIT.check(bytes).unwrap();
    let kit = rows(kit.findings.iter().map(|f| {
        (
            f.code.as_str(),
            format!("{:?}", f.severity),
            f.offset,
            f.region.as_str(),
        )
    }));
    let core = jayt_core::check_report(bytes).unwrap();
    let rules = core.findings.iter().map(|f| f.rule.clone()).collect();
    let core = rows(core.findings.iter().map(|f| {
        (
            f.code.as_str(),
            format!("{:?}", f.severity),
            f.offset,
            f.region.as_str(),
        )
    }));
    assert_eq!(kit, core);
    (kit, rules)
}

/// Documents, info and bytes of a made-up file equal those of the core.
fn same_as_core(bytes: &[u8]) -> Value {
    let kit = KIT.parse(bytes).unwrap();
    let plain = export(bytes, ExportMode::Plain);
    assert_eq!(plain, core_export(bytes, jayt_core::ExportMode::Plain));
    let lossless = export(bytes, ExportMode::Lossless);
    assert_eq!(
        lossless,
        core_export(bytes, jayt_core::ExportMode::Lossless)
    );
    let core = jayt_core::parse(bytes).unwrap();
    assert_eq!(kit.info().unwrap(), core.info().unwrap());
    let built = KIT.build(&kit).unwrap();
    assert_eq!(built, core.build().unwrap());
    assert_eq!(built, bytes);
    let back = KIT.import(&lossless, &ImportOptions::default()).unwrap();
    assert_eq!(
        back,
        jayt_core::import(&lossless, jayt_core::ImportOptions::default()).unwrap()
    );
    plain
}

// ------------------------------------------------------------------------------------------ the selection

#[test]
fn each_moved_member_equals_its_source_and_leaves_its_old_place() {
    let src = source("fields.json");
    let format = |v: &Value, key: &str| -> Value {
        v["formats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["key"] == key)
            .unwrap()
            .clone()
    };
    let spec = ftx1_spec();
    let raw = spec.dictionary("fields.json").unwrap();
    // the codec
    let sd = format(raw, FORMAT);
    assert_eq!(sd["params"]["codec"], format(&src, FORMAT)["codec"]);
    assert!(sd.get("codec").is_none());
    assert_eq!(
        spec.format(FORMAT).unwrap().params["codec"],
        sd["params"]["codec"]
    );
    // the assembly
    let body = format(raw, BODY);
    assert_eq!(body["params"]["assembly"], format(&src, BODY)["assembly"]);
    assert!(body.get("assembly").is_none());
    assert_eq!(sd::assembly("").unwrap(), &body["params"]["assembly"]);
    // the copy pairs, 20 of them, and no region keeps `copy_of`
    let pairs: Vec<Value> = src["regions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["format"] == BODY && r.get("copy_of").is_some())
        .map(|r| json!({"region": r["key"], "copy_of": r["copy_of"]}))
        .collect();
    assert_eq!(pairs.len(), 20);
    assert_eq!(body["params"]["copies"], json!(pairs));
    assert!(spec
        .regions
        .iter()
        .filter(|r| r.format == BODY)
        .all(|r| r.copy_of.is_none()));
    // the pack reads the pairs back: per layout, in body order
    let memlist = sd::copy_pairs("memlist").unwrap();
    assert!(!memlist.is_empty());
    assert!(memlist.windows(2).all(|w| w[0].0.offset <= w[1].0.offset));
}

#[test]
fn the_pack_refuses_a_spec_that_lacks_a_moved_member() {
    let sources = |edit: &dyn Fn(&mut Value)| -> Vec<Value> {
        let mut v: Vec<Value> = crate::select::SOURCES.iter().map(|n| source(n)).collect();
        edit(&mut v[0]);
        v
    };
    let error = |v: Vec<Value>| crate::select::select(&v).map(|_| ()).unwrap_err();
    let format_of = |v: &mut Value, key: &str| -> usize {
        v["formats"]
            .as_array()
            .unwrap()
            .iter()
            .position(|f| f["key"] == key)
            .unwrap()
    };
    let e = error(sources(&|v| {
        let at = format_of(v, FORMAT);
        v["formats"][at].as_object_mut().unwrap().remove("codec");
    }));
    assert!(e.contains("codec"), "{e}");
    let e = error(sources(&|v| {
        let at = format_of(v, BODY);
        v["formats"][at].as_object_mut().unwrap().remove("assembly");
    }));
    assert!(e.contains("assembly"), "{e}");
    let e = error(sources(&|v| {
        for r in v["regions"].as_array_mut().unwrap() {
            r.as_object_mut().unwrap().remove("copy_of");
        }
    }));
    assert!(e.contains("copies"), "{e}");
}

// ------------------------------------------------------------------------------------------------ detection

#[test]
fn a_banner_is_detected_and_a_damaged_one_is_only_identified_loosely() {
    let format = FTX1.formats()[2];
    assert_eq!(format.key(), FORMAT);
    for layout in ["memlist", "menu"] {
        let good = made_up(layout, |_| {});
        let d = crate::detect(&good).unwrap();
        let core = jayt_core::detect(&good).unwrap();
        assert_eq!((d.format.as_str(), d.layout.as_str()), (FORMAT, layout));
        assert_eq!((d.format, d.layout), (core.format, core.layout));
        // a damaged banner: a name that is no kind
        let mut bad = good.clone();
        bad[8 * 64] = b'X';
        assert!(crate::detect(&bad).is_err());
        assert!(jayt_core::detect(&bad).is_err());
        assert!(format.identify_loose(&bad));
        // a file of another size is not detected, and is identified loosely by its line ends
        let mut long = good.clone();
        long.push(0);
        assert!(crate::detect(&long).is_err());
        assert!(format.identify_loose(&long));
        assert!(!format.identify_loose(&good[..100]));
        // the check names the format of the damaged file, as the core does
        let kit = KIT.check(&bad).unwrap();
        let core = jayt_core::check_report(&bad).unwrap();
        assert_eq!(kit.format, core.format);
        assert_eq!(kit.format.as_deref(), Some(FORMAT));
    }
    // no file is detected as the plain body
    assert!(FTX1.formats().iter().all(|f| f.key() != BODY));
    assert!(ftx1_spec().format(BODY).is_some_and(|f| !f.file));
}

// ---------------------------------------------------------------------------------- documents, build, import

#[test]
fn made_up_files_give_the_documents_info_and_bytes_of_the_core() {
    for layout in ["memlist", "menu"] {
        let doc = same_as_core(&made_up(layout, |_| {}));
        assert!(doc["vendor"].get(format!("sd_{layout}")).is_some());
        assert!(doc.get("unknown_hex").is_some());
        assert!(doc.get("pack").is_none());
    }
    let parsed = KIT.parse(&made_up("menu", |_| {})).unwrap();
    assert_eq!(parsed.detected().pack, "ftx1");
    assert_eq!(parsed.detected().format, FORMAT);
}

#[test]
fn import_always_writes_the_required_length_field_and_parse_then_build_keeps_the_stored_one() {
    let at = region_at("ftx1_sd_body.length_field");
    let stored = made_up("menu", |b| {
        b[at..at + 4].copy_from_slice(&[0, 0, 0x10, 0x64])
    });
    let kit = KIT.parse(&stored).unwrap();
    // parse then build keeps the stored value (the same bytes as the core builds)
    assert_eq!(KIT.build(&kit).unwrap(), stored);
    assert_eq!(jayt_core::parse(&stored).unwrap().build().unwrap(), stored);
    // import writes `00 00 10 63`, as the core does
    let doc = export(&stored, ExportMode::Lossless);
    assert_eq!(doc["vendor"]["sd_menu"]["length_field_hex"], "00001064");
    let got = KIT.import(&doc, &ImportOptions::default()).unwrap();
    let core = jayt_core::format::ftx1_sd::import_noted(&doc, None).unwrap();
    assert_eq!(got, core.bytes);
    let plain = core_codec().decrypt(&got[BANNER..]);
    assert_eq!(&plain[at..at + 4], &[0, 0, 0x10, 0x63]);
    // the note of the builder says that the stored value was another; the kit's import has no channel for it (K7)
    let built = sd::compose(&doc, None, sd::Mode::Import).unwrap();
    assert_eq!(built.bytes, got);
    assert_eq!(built.notes, core.notes);
    assert!(built.notes.iter().any(|n| n.contains("length field")));
}

#[test]
fn import_refuses_a_template_and_an_incomplete_document() {
    let doc = export(&made_up("memlist", |_| {}), ExportMode::Lossless);
    let with_template = ImportOptions {
        template: Some(vec![1, 2, 3]),
        ..ImportOptions::default()
    };
    assert!(KIT.import(&doc, &with_template).is_err());
    // a part the document lacks
    for part in ["pmg", "home", "channels", "other"] {
        let mut d = doc.clone();
        d.as_object_mut().unwrap().remove(part);
        let kit = KIT.import(&d, &ImportOptions::default());
        let core = jayt_core::import(&d, jayt_core::ImportOptions::default());
        assert_eq!(kit.is_err(), core.is_err(), "{part}");
    }
    let mut no_pmg = doc.clone();
    no_pmg.as_object_mut().unwrap().remove("pmg");
    assert!(KIT.import(&no_pmg, &ImportOptions::default()).is_err());
    // a document that does not say which kind it is, and one of another radio
    let kindless = json!({"radio": "FTX-1"});
    assert!(KIT
        .import(
            &kindless,
            &ImportOptions {
                to: Some(FORMAT.into()),
                ..ImportOptions::default()
            }
        )
        .is_err());
    let mut other = doc;
    other["radio"] = "FT-3185".into();
    assert!(sd::compose(&other, None, sd::Mode::Import).is_err());
}

// ------------------------------------------------------------------------------------------------- the check

#[test]
fn a_banner_that_differs_only_in_spacing_is_a_warning_and_the_kit_adds_no_round_trip_finding() {
    let mut bytes = made_up("memlist", |_| {});
    let line: Vec<u8> = {
        let c = Codec::load().unwrap();
        let crc = c.body_checksum(&bytes[BANNER..]);
        let mut t = format!("MemList 80 {crc:08X}").into_bytes();
        t.resize(62, b' ');
        t
    };
    bytes[512..574].copy_from_slice(&line);
    let kit = KIT.check(&bytes).unwrap();
    let core = jayt_core::check_report(&bytes).unwrap();
    // the core notes that the banner is written in its canonical form and has no round-trip finding
    assert!(core
        .notes
        .iter()
        .any(|n| n.contains("the banner is written in its canonical form")));
    assert!(core.findings.iter().all(|f| f.rule != "rebuild_equals"));
    let rule = |r: &[rigpack_codec::Finding]| -> Vec<String> {
        r.iter()
            .filter(|f| f.code != "round-trip")
            .map(|f| f.rule.clone())
            .collect()
    };
    assert_eq!(rule(&kit.findings), ["sd_banner_spacing"]);
    // the pack names the banner as written in canonical form (K8, closed): the kit has no round-trip finding, and its
    // report carries the note of the range
    assert!(
        kit.findings.iter().all(|f| f.code != "round-trip"),
        "{:?}",
        kit.findings
    );
    assert!(
        kit.notes
            .iter()
            .any(|n| n.contains("the banner is written in the canonical form")),
        "{:?}",
        kit.notes
    );
    // the build writes the canonical banner and the same body
    let built = KIT.build(&KIT.parse(&bytes).unwrap()).unwrap();
    assert_eq!(built[BANNER..], bytes[BANNER..]);
    assert_ne!(built[..BANNER], bytes[..BANNER]);
}

#[test]
fn sd_banner_shape_fires_like_the_core() {
    let mut bytes = made_up("memlist", |_| {});
    // line 9 with two words only
    let text = b"MemList  80";
    bytes[512..512 + 62].fill(b' ');
    bytes[512..512 + text.len()].copy_from_slice(text);
    let (rows, rules) = same_findings(&bytes);
    assert_eq!(rules, ["sd_banner_shape"]);
    assert_eq!(rows[0].2, Some(512));
    assert!(KIT.parse(&bytes).is_err());
    // line 9 with four words
    let mut four = made_up("menu", |_| {});
    four[512..512 + 62].fill(b' ');
    four[512..512 + 18].copy_from_slice(b"Menu  80  AAAA  BB");
    let (_, rules) = same_findings(&four);
    assert_eq!(rules, ["sd_banner_shape"]);
}

#[test]
fn sd_prefix_model_word_needs_the_caller_image_that_the_pack_cannot_receive() {
    // a Menu file whose prefix differs from the model word of an image (the word is 0x10A, then 0x109)
    let prefix = region_at("ftx1_sd_body.prefix");
    let bytes = made_up("menu", |b| b[prefix..prefix + 2].copy_from_slice(&[1, 2]));
    let mut image = vec![0u8; sd::image_size().unwrap()];
    image[0x10A] = 7;
    image[0x109] = 8;
    // the core with an image fires the rule
    let with = jayt_core::check_with(
        &bytes,
        &jayt_core::CheckOptions {
            image: Some(&image),
        },
    )
    .unwrap();
    assert!(with
        .findings
        .iter()
        .any(|f| f.rule == "sd_prefix_model_word"));
    // the core without an image, and the pack, do not (K6): the findings are equal
    let (_, rules) = same_findings(&bytes);
    assert!(rules.iter().all(|r| r != "sd_prefix_model_word"));
}

/// The first byte of a used channel record of the Normal copy and its record size.
fn normal_record() -> (usize, usize) {
    let size = ftx1_spec().record("ftx1.channel_record").unwrap().size;
    (region_at("ftx1_sd_body.normal"), size)
}

fn set_used(body: &mut [u8], bit: usize) {
    let f = ftx1_spec().field("ftx1.mem_ch_info.used").unwrap();
    body[region_at("ftx1_sd_body.mem_ch_info") + f.offset + bit / 8] |= 1 << (bit % 8);
}

#[test]
fn field_range_fires_like_the_core() {
    // a one-byte field with a plain unsigned range below 255: its maximum plus one
    let f = ftx1_spec()
        .record_fields("ftx1.channel_record")
        .into_iter()
        .find(|f| {
            f.size == 1
                && f.mask.is_none()
                && f.count.is_none()
                && f.enum_key.is_none()
                && f.scale.is_none()
                && f.ty.starts_with('u')
                && f.range
                    .as_ref()
                    .and_then(|r| r["max"].as_u64())
                    .is_some_and(|m| m < 255)
        })
        .expect("a field with a range maximum");
    let max = f.range.as_ref().unwrap()["max"].as_u64().unwrap() as u8;
    let (at, _) = normal_record();
    let bytes = made_up("memlist", |b| {
        set_used(b, 0);
        b[at + f.offset] = max + 1;
    });
    let (rows, rules) = same_findings(&bytes);
    assert!(rules.iter().any(|r| r == "field_range"), "{rules:?}");
    assert!(rows.iter().any(|r| r.2 == Some(BANNER + at + f.offset)));
}

#[test]
fn bitmap_mag_unused_fires_like_the_core() {
    let f = ftx1_spec()
        .fields_of("ftx1.mem_ch_info")
        .find(|f| {
            f.ty == "bitmap"
                && f.doc_key
                    .as_deref()
                    .is_some_and(|k| k.contains("derived_bits.mag_"))
        })
        .expect("a derived bitmap");
    let at = region_at("ftx1_sd_body.mem_ch_info") + f.offset;
    let bytes = made_up("memlist", |b| b[at] |= 1 << 3);
    let (rows, rules) = same_findings(&bytes);
    assert!(rules.iter().any(|r| r == "bitmap_mag_unused"), "{rules:?}");
    assert!(rows.iter().any(|r| r.2 == Some(BANNER + at)));
}

// `outside_listed_nonzero`: no field-less bit of a made-up SD body makes the core fire it (the spec accounts for
// every bit of the body records), so the rule is covered in `sd_check::tests` with a made-up plan.

#[test]
fn a_wrong_size_checksum_or_kind_gives_the_findings_of_the_core() {
    let good = made_up("memlist", |_| {});
    let (_, rules) = same_findings(&good[..1000]);
    assert_eq!(rules, ["sd_size"]);
    let mut crc = good.clone();
    crc[BANNER + 40] ^= 1;
    let (_, rules) = same_findings(&crc);
    assert!(rules.iter().any(|r| r == "sd_crc"));
    // the body type word of the other kind: the banner names the kind, the body says another
    let mut kind = plain_body("menu");
    kind[4] = plain_body("memlist")[4];
    let wrong = file("memlist", &kind);
    assert!(jayt_core::check_report(&wrong).is_ok());
    let (_, rules) = same_findings(&wrong);
    assert!(rules.iter().any(|r| r == "sd_kind"), "{rules:?}");
}

// ---------------------------------------------------------------------------------------------- menu codec

/// The first menu item of the dictionary that has the stored `encoding` (`text`, `s8`, anything else is big-endian).
fn item_with(encoding: &str) -> &'static menu::MenuItem {
    let dict = menu::dictionary().unwrap();
    let key = ["items", "function_items"]
        .iter()
        .flat_map(|t| dict[*t].as_array().unwrap())
        .filter(|i| i["kind"] == "value" && i.get("doc_key").is_some())
        .find(|i| {
            let e = i["storage"]["image"]["encoding"]
                .as_str()
                .unwrap_or_default();
            match encoding {
                "text" | "s8" => e == encoding,
                _ => e != "text" && e != "s8",
            }
        })
        .and_then(|i| i["key"].as_str())
        .unwrap_or_else(|| panic!("no {encoding} item"));
    menu::items()
        .unwrap()
        .iter()
        .find(|i| i.key == key)
        .unwrap()
}

/// A value inside the item's range or form.
fn sample(item: &menu::MenuItem) -> Value {
    let v = item.value;
    match v["type"].as_str() {
        Some("int") => v["min"].clone(),
        Some("enum") => v["values"][0]["value"].clone(),
        Some("code") => json!(0),
        _ => json!("A"),
    }
}

#[test]
fn an_item_of_each_encoding_decodes_and_encodes_like_the_core() {
    for encoding in ["text", "s8", "be"] {
        let item = item_with(encoding);
        let core = jayt_core::menu::ftx1_item(item.doc_key).unwrap();
        let value = if encoding == "text" {
            json!("AB")
        } else {
            sample(item)
        };
        let bytes = item.encode(&value).unwrap();
        assert_eq!(bytes, core.encode(&value).unwrap(), "{}", item.key);
        let (ours, theirs) = (item.decode(&bytes), core.decode(&bytes));
        assert_eq!(ours.value, value, "{}", item.key);
        assert_eq!(
            (ours.shown, &ours.value, &ours.legacy),
            (theirs.shown, &theirs.value, &theirs.legacy)
        );
        // the legacy form of an item that is not shown goes back to the same bytes
        assert_eq!(item.encode_legacy(&ours.legacy).unwrap(), bytes);
        // zero bytes read like the core's
        let zero = vec![0u8; item.stored_len()];
        let (ours, theirs) = (item.decode(&zero), core.decode(&zero));
        assert_eq!(
            (ours.shown, &ours.value, &ours.legacy),
            (theirs.shown, &theirs.value, &theirs.legacy)
        );
    }
}

#[test]
fn every_item_of_the_dictionary_encodes_then_decodes_to_its_value_like_the_core() {
    let items = menu::items().unwrap();
    assert!(items.len() > 100);
    let mut function = 0;
    for item in items {
        function += usize::from(item.function);
        let core = jayt_core::menu::ftx1_item(item.doc_key).unwrap();
        assert_eq!((item.key, item.function), (core.key, core.function));
        let value = sample(item);
        let kit = item.encode(&value);
        let theirs = core.encode(&value);
        assert_eq!(kit.is_ok(), theirs.is_ok(), "{}", item.key);
        let (Ok(kit), Ok(theirs)) = (kit, theirs) else {
            continue;
        };
        assert_eq!(kit, theirs, "{}", item.key);
        assert_eq!(item.decode(&kit).value, value, "{}", item.key);
        assert_eq!(item.decode(&kit).shown, core.decode(&kit).shown);
        // the bytes land in the cells of an image and come back
        let mut image = vec![0u8; sd::image_size().unwrap()];
        item.scatter(&mut image, &kit).unwrap();
        assert_eq!(item.gather(&image), kit, "{}", item.key);
    }
    assert!(function > 0);
}

#[test]
fn a_value_outside_the_range_or_the_form_of_an_item_is_refused_and_names_the_item() {
    let int = menu::items()
        .unwrap()
        .iter()
        .find(|i| i.value["type"] == "int" && i.value["max"].is_i64() && !i.doc_key.is_empty())
        .unwrap();
    let too_big = json!(int.value["max"].as_i64().unwrap() + 1_000_000);
    let e = int.encode(&too_big).unwrap_err().to_string();
    assert!(e.contains(int.doc_key), "{e}");
    assert!(jayt_core::menu::ftx1_item(int.doc_key)
        .unwrap()
        .encode(&too_big)
        .is_err());
    assert!(int.encode(&json!("x")).is_err());
    assert!(int.encode(&json!(1.5)).is_err());
    let en = menu::items()
        .unwrap()
        .iter()
        .find(|i| i.value["type"] == "enum")
        .unwrap();
    let e = en.encode(&json!("no such value")).unwrap_err().to_string();
    assert!(e.contains(en.doc_key), "{e}");
    let text = item_with("text");
    let long = "A".repeat(text.stored_len() + 1);
    assert!(text
        .encode(&json!(long))
        .unwrap_err()
        .to_string()
        .contains(text.doc_key));
    assert!(text.encode(&json!("\u{e9}")).is_err());
    assert!(text.encode(&json!(5)).is_err());
    let s8 = item_with("s8");
    assert!(s8.encode(&json!(100_000)).is_err());
    // a legacy value of the wrong width
    assert!(int.encode_legacy(&json!({"hex": "00"})).is_ok() == (int.stored_len() == 1));
    assert!(int.encode_legacy(&json!(-1)).is_err());
}

#[test]
fn the_menu_codec_reads_the_embedded_dictionary_only() {
    let dict = menu::dictionary().unwrap();
    assert_eq!(dict, &source("menu_ftx1.json"));
    let value_items: usize = ["items", "function_items"]
        .iter()
        .flat_map(|t| dict[*t].as_array().unwrap())
        .filter(|i| i["kind"] == "value" && i.get("doc_key").is_some())
        .count();
    assert_eq!(menu::items().unwrap().len(), value_items);
}

#[test]
fn a_crc_32_check_value_and_the_key_round_trip() {
    let c = Codec::load().unwrap();
    assert_eq!(c.crc32(b"123456789"), 0xCBF4_3926);
    let plain: Vec<u8> = (0..300u32).map(|i| (i * 7) as u8).collect();
    assert_eq!(c.decrypt(&c.encrypt(&plain)), plain);
    assert_eq!(
        c.banner("Menu", 80, 0x2F97_3F7F),
        core_codec().banner("Menu", 80, 0x2F97_3F7F)
    );
}

#[test]
fn the_byte_run_writer_gives_the_text_of_the_core() {
    for data in [
        vec![],
        vec![0u8; 3],
        vec![7u8; 300],
        (0..=255u8).collect::<Vec<_>>(),
    ] {
        assert_eq!(
            sd::zlib_runs(&data),
            jayt_core::format::ftx1_sd::zlib_runs(&data)
        );
        assert_eq!(
            sd::sd_bytes(&data),
            jayt_core::format::ftx1_sd::sd_bytes(&data)
        );
    }
}
