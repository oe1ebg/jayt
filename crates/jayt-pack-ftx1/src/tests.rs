//! Unit tests of the pack with made-up bytes, against the pack's spec and against `jayt-core`. They read no
//! conformance file and no real data.

use std::collections::BTreeSet;
use std::path::Path;

use rigpack_codec::{Error, ExportMode, ExportOptions, ImportOptions, Kit, Pack};
use serde_json::{json, Value};

use crate::adms;
use crate::image::{self, CHANNEL, FORMAT};
use crate::{detect, ftx1_spec, parse, FTX1, PACK_ID};

static KIT: Kit = Kit::new(&[&FTX1]);

const LAYOUTS: [&str; 2] = ["old", "new"];
const FREQ: u32 = 145_000_000;

fn size_of(layout: &str) -> usize {
    let f = ftx1_spec().format(FORMAT).unwrap();
    f.layouts.iter().find(|l| l.name == layout).unwrap().size
}

fn field(key: &str) -> &'static rigpack_spec::Field {
    ftx1_spec().field(&format!("{CHANNEL}.{key}")).unwrap()
}

/// Write the smallest value of each range that starts above 0 into the record at `base`, sub-records included, so that
/// no made-up byte is a stored 0 below a range.
fn put_minimums(img: &mut [u8], record: &str, base: usize) {
    let spec = ftx1_spec();
    for f in spec.record_fields(record) {
        let count = f.count.unwrap_or(1).max(1);
        if let Some(e) = f.element.as_deref() {
            let each = spec.record(e).unwrap().size;
            for i in 0..count {
                put_minimums(img, e, base + f.offset + i * each);
            }
        }
        let min = f.range.as_ref().and_then(|r| r["min"].as_f64());
        let Some(min) = min.filter(|&m| m > 0.0) else {
            continue;
        };
        let scale = match f.scale {
            Some(rigpack_spec::Scale::Int(n)) => n as f64,
            _ => 1.0,
        };
        let raw = (min / scale).ceil() as u64;
        let each = f.size / count;
        let shift = rigpack_spec::mask_of(f)
            .unwrap()
            .map_or(0, |m| m.trailing_zeros());
        for i in 0..count {
            let at = base + f.offset + i * each;
            let bytes = (raw << shift).to_be_bytes();
            for (dst, src) in img[at..at + each].iter_mut().zip(&bytes[8 - each..]) {
                *dst |= src;
            }
        }
    }
}

fn region(layout: &str, key: &str) -> &'static rigpack_spec::Region {
    let r = ftx1_spec().region(&format!("{FORMAT}.{key}")).unwrap();
    assert!(r.layouts.iter().any(|l| l == layout));
    r
}

/// The offset of the channel record of memory slot `slot`.
fn slot_at(layout: &str, slot: usize) -> usize {
    let size = image::record_size().unwrap();
    let c = image::categories(layout)
        .unwrap()
        .into_iter()
        .find(|c| (c.first_slot..c.first_slot + c.count).contains(&slot))
        .unwrap();
    c.offset + (slot - c.first_slot) * size
}

fn info_at(layout: &str, bitmap: &str) -> usize {
    let f = ftx1_spec()
        .field(&format!("ftx1.mem_ch_info.{bitmap}"))
        .unwrap();
    region(layout, "mem_ch_info").offset + f.offset
}

fn set_bit(img: &mut [u8], layout: &str, bitmap: &str, i: usize) {
    img[info_at(layout, bitmap) + i / 8] |= 1 << (i % 8);
}

/// A made-up image: every memory slot blank, the other records zero apart from the range minimums.
fn blank(layout: &str) -> Vec<u8> {
    let spec = ftx1_spec();
    let mut img = vec![0u8; size_of(layout)];
    let cats = image::categories(layout).unwrap();
    for r in &spec.regions {
        let Some(record) = r.record.as_deref() else {
            continue;
        };
        if r.format != FORMAT
            || !r.layouts.iter().any(|l| l == layout)
            || cats.iter().any(|c| c.offset == r.offset)
        {
            continue;
        }
        let size = spec.record(record).unwrap().size;
        for i in 0..r.count.unwrap_or(1) {
            put_minimums(&mut img, record, r.offset + i * size);
        }
    }
    for c in cats {
        let size = image::record_size().unwrap();
        img[c.offset..c.offset + c.count * size].fill(0xFF);
    }
    img
}

/// Put a made-up channel into `slot` and mark it used.
fn use_slot(img: &mut [u8], layout: &str, slot: usize, freq: u32) {
    let at = slot_at(layout, slot);
    let size = image::record_size().unwrap();
    img[at..at + size].fill(0);
    put_minimums(img, CHANNEL, at);
    let f = field("freq");
    img[at + f.offset..at + f.offset + 4].copy_from_slice(&freq.to_be_bytes());
    set_bit(img, layout, "used", slot);
}

fn used_image(layout: &str) -> Vec<u8> {
    let mut img = blank(layout);
    for (slot, freq) in [(0, FREQ), (1, 29_500_000), (999, 433_000_000), (1114, FREQ)] {
        use_slot(&mut img, layout, slot, freq);
    }
    img
}

fn core_doc(bytes: &[u8], mode: jayt_core::ExportMode) -> Value {
    jayt_core::parse(bytes)
        .unwrap()
        .export(jayt_core::ExportOptions {
            mode,
            country: None,
        })
        .unwrap()
}

/// The plain document, the lossless document, the info facts and the rebuilt bytes equal those of the core.
fn same_as_core(img: &[u8]) -> Value {
    let kit = KIT.parse(img).unwrap();
    let plain = kit
        .export(ExportOptions {
            mode: ExportMode::Plain,
        })
        .unwrap();
    assert_eq!(plain, core_doc(img, jayt_core::ExportMode::Plain));
    let lossless = kit
        .export(ExportOptions {
            mode: ExportMode::Lossless,
        })
        .unwrap();
    assert_eq!(lossless, core_doc(img, jayt_core::ExportMode::Lossless));
    assert!(plain.get("pack").is_none());
    let core = jayt_core::parse(img).unwrap();
    assert_eq!(kit.info().unwrap(), core.info().unwrap());
    assert_eq!(KIT.build(&kit).unwrap(), img);
    // the lossless document with the file as template gives the file back; the old layout cannot be built from defaults
    assert_eq!(
        KIT.import(
            &lossless,
            &ImportOptions {
                template: Some(img.to_vec()),
                ..ImportOptions::default()
            }
        )
        .unwrap(),
        img
    );
    plain
}

type Row = (String, String, Option<usize>, String);

/// The findings of both paths, equal in code, severity, offset, region and order.
fn findings(img: &[u8]) -> Vec<Row> {
    let row = |c: &str, s: String, o: Option<usize>, r: &str| {
        (c.to_owned(), s.to_lowercase(), o, r.to_owned())
    };
    let kit: Vec<Row> = KIT
        .check(img)
        .unwrap()
        .findings
        .iter()
        .map(|f| row(&f.code, format!("{:?}", f.severity), f.offset, &f.region))
        .collect();
    let core: Vec<Row> = jayt_core::check_report(img)
        .unwrap()
        .findings
        .iter()
        .map(|f| row(&f.code, format!("{:?}", f.severity), f.offset, &f.region))
        .collect();
    assert_eq!(kit, core);
    kit
}

fn has(rows: &[Row], code: &str, offset: usize) -> bool {
    rows.iter().any(|r| r.0 == code && r.2 == Some(offset))
}

#[test]
fn the_kit_validates_the_pack_and_describes_it() {
    KIT.validate().unwrap();
    assert_eq!(FTX1.id(), PACK_ID);
    assert_eq!(FTX1.display_name(), "FTX-1");
    assert!(FTX1.field_types().is_empty());
    let d = &KIT.descriptors()[0];
    assert_eq!(d["id"], "ftx1");
    let keys: Vec<&str> = d["formats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        [FORMAT, adms::FORMAT, crate::sd::FORMAT, crate::rt::FORMAT]
    );
}

const SELECTED: [(&str, &str); 6] = [
    ("fields.json", "fields.schema.json"),
    ("enums.json", "enums.schema.json"),
    ("undecoded.json", "undecoded.schema.json"),
    ("check.json", "check.schema.json"),
    ("normalisation.json", "normalisation.schema.json"),
    ("version.json", "version.schema.json"),
];

pub(crate) fn source(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../spec/dictionary")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn the_selected_files_follow_the_kit_schemas() {
    for (name, schema) in SELECTED {
        let v = ftx1_spec().dictionary(name).unwrap();
        rigpack_spec::schema::validate(schema, v, name).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let v = ftx1_spec().dictionary("version.json").unwrap();
    assert_eq!(v["radios"], json!(["FTX-1"]));
}

#[test]
fn each_selected_object_equals_its_source_apart_from_the_shape_changes() {
    let pack_formats = [
        json!(FORMAT),
        json!(adms::FORMAT),
        json!(crate::sd::FORMAT),
        json!(crate::sd::BODY),
        json!(crate::rt::FORMAT),
    ];
    for (file, table) in [
        ("fields.json", "formats"),
        ("fields.json", "regions"),
        ("fields.json", "records"),
        ("fields.json", "fields"),
        ("enums.json", "enums"),
        ("undecoded.json", "ranges"),
        ("check.json", "codes"),
        ("check.json", "rules"),
        ("normalisation.json", "rules"),
    ] {
        let sel = ftx1_spec().dictionary(file).unwrap();
        let src = source(file);
        let all: Vec<Value> = src[table]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                let mut x = x.clone();
                let m = x.as_object_mut().unwrap();
                if file == "fields.json" {
                    m.remove("ksy");
                }
                if table == "fields" {
                    m.remove("menu");
                }
                // the moved members of the microSD formats (`params.codec`, `params.assembly`, `params.copies`)
                if table == "regions" && (m["format"] == crate::sd::BODY || m["format"] == RT) {
                    m.remove("copy_of");
                }
                if table == "regions" && RT_IMAGE.contains(&m["key"].as_str().unwrap_or_default()) {
                    m.insert("kind".into(), json!("structure"));
                }
                if table == "formats" && m["key"] == RT {
                    m.insert("params".into(), json!({"copies": rt_copies()}));
                }
                if table == "formats" && m["key"] == crate::sd::FORMAT {
                    let codec = m.remove("codec").unwrap();
                    m.insert("params".into(), json!({"codec": codec}));
                }
                if table == "formats" && m["key"] == crate::sd::BODY {
                    let assembly = m.remove("assembly").unwrap();
                    let copies: Vec<Value> = source("fields.json")["regions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|r| r["format"] == crate::sd::BODY && r.get("copy_of").is_some())
                        .map(|r| json!({"region": r["key"], "copy_of": r["copy_of"]}))
                        .collect();
                    m.insert(
                        "params".into(),
                        json!({"assembly": assembly, "copies": copies}),
                    );
                }
                if table == "fields" || table == "enums" {
                    m.remove("radios");
                }
                if file == "check.json" && table == "rules" {
                    let ours = m["formats"].as_array().unwrap().iter();
                    let ours: Vec<&Value> = ours.filter(|f| pack_formats.contains(f)).collect();
                    let ours = json!(ours);
                    m.insert("formats".into(), ours);
                }
                x
            })
            .collect();
        let selected = sel[table].as_array().unwrap();
        assert!(!selected.is_empty(), "{file} {table}");
        for x in selected {
            // the one addition of the selection to a field: `default`, on the channel record only
            let mut x = x.clone();
            if table == "fields" && x["record"] == crate::select::CHANNEL_RECORD {
                x.as_object_mut().unwrap().remove("default");
            }
            let x = &x;
            assert!(all.contains(x), "{file} {table}: {x}");
            if let Some(f) = x.get("formats").and_then(Value::as_array) {
                assert!(f.iter().all(|f| pack_formats.contains(f)), "{f:?}");
            }
        }
    }
    let formats = &ftx1_spec().dictionary("fields.json").unwrap()["formats"];
    assert_eq!(formats.as_array().unwrap().len(), 5);
}

const RT: &str = "ftx1_rt";
const RT_IMAGE: [&str; 2] = ["ftx1_rt.image_old", "ftx1_rt.image_new"];

/// The `{region, copy_of}` pairs of the regions of `ftx1_rt` in the shared dictionary, in region order.
fn rt_copies() -> Vec<Value> {
    source("fields.json")["regions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["format"] == RT && r.get("copy_of").is_some())
        .map(|r| json!({"region": r["key"], "copy_of": r["copy_of"]}))
        .collect()
}

/// The 21 regions of `ftx1_rt` that the build step changes: the 19 copies lose `copy_of` (their pairs stand in
/// `params.copies` of the format, in source region order) and the two image regions are `structure`. Each of them
/// equals its source in every other member (`ksy` is left out by the selection).
#[test]
fn the_rt_regions_that_change_equal_their_source_in_every_other_member() {
    let src = source("fields.json");
    let selected = ftx1_spec().dictionary("fields.json").unwrap()["regions"]
        .as_array()
        .unwrap();
    let (mut copies, mut images) = (0, 0);
    for r in src["regions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["format"] == RT)
    {
        let key = r["key"].as_str().unwrap();
        let mut want = r.as_object().unwrap().clone();
        want.remove("ksy");
        let mut changed = false;
        if want.remove("copy_of").is_some() {
            copies += 1;
            changed = true;
        }
        if RT_IMAGE.contains(&key) {
            images += 1;
            changed = true;
            assert_eq!(r["kind"], "decoded", "{key}");
            want.insert("kind".into(), json!("structure"));
        }
        let got = selected.iter().find(|x| x["key"] == key).unwrap();
        // every region is in the selection and equals its source apart from the shape changes
        assert_eq!(got, &Value::Object(want), "{key}");
        assert!(ftx1_spec().region(key).unwrap().copy_of.is_none(), "{key}");
        let _ = changed;
    }
    assert_eq!((copies, images), (19, 2));
    let pairs = ftx1_spec().format(RT).unwrap().params["copies"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(pairs.len(), 19);
    assert_eq!(pairs, rt_copies());
}

#[test]
fn each_menu_link_left_out_also_stands_in_the_menu_dictionary() {
    let menu = source("menu_ftx1.json");
    let selected = ftx1_spec().dictionary("fields.json").unwrap()["fields"]
        .as_array()
        .unwrap();
    assert!(selected.iter().all(|f| f.get("menu").is_none()));
    let kept: BTreeSet<&str> = selected.iter().filter_map(|f| f["key"].as_str()).collect();
    let mut checked = 0;
    for f in source("fields.json")["fields"].as_array().unwrap() {
        let (Some(key), Some(link)) = (f["key"].as_str(), f.get("menu")) else {
            continue;
        };
        if !kept.contains(key) {
            continue;
        }
        let links = link
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![link.clone()]);
        for link in &links {
            let item = ["items", "vendor_items", "function_items"]
                .iter()
                .filter_map(|t| menu[*t].as_array())
                .flatten()
                .find(|i| i["key"] == *link)
                .unwrap_or_else(|| panic!("{key}: no menu item {link}"));
            let cells = item["storage"]["image"]["cells"].as_array().unwrap();
            assert!(cells.iter().any(|c| c["field"] == key), "{key}: {link}");
            checked += 1;
        }
    }
    assert!(checked > 0);
}

#[test]
fn countries_menu_and_named_rules_are_pack_data() {
    let spec = ftx1_spec();
    assert_eq!(
        spec.dictionary("countries.json").unwrap(),
        &source("normalisation.json")["countries"]
    );
    let norm = spec.dictionary("normalisation.json").unwrap();
    assert!(norm.get("countries").is_none());
    for key in [
        "tx_derivation",
        "rt_country",
        "rt_band_shifts",
        "rt_undecoded_listing",
        "rt_layout_detection",
        "rt_header",
        "rt_direction",
        "rt_mode_map",
        "rt_tone_map",
        "rt_name",
        "rt_five_mhz_usb",
        "rt_clarifier",
        "rt_noise_blanker_byte",
        "rt_filter_record",
        "rt_document_slots",
        "rt_vendor_only_keys",
    ] {
        assert!(spec.normalisation_rule(key).is_some(), "{key}");
    }
    assert_eq!(
        spec.dictionary("menu_ftx1.json").unwrap(),
        &source("menu_ftx1.json")
    );
}

#[test]
fn the_selection_of_the_shared_dictionaries_succeeds() {
    let sources: Vec<Value> = crate::select::SOURCES.iter().map(|n| source(n)).collect();
    let out = crate::select::select(&sources).unwrap();
    assert_eq!(out.files.len(), 6);
    assert_eq!(out.countries, sources[4]["countries"]);
    assert_eq!(
        crate::select::FORMATS,
        [
            FORMAT,
            crate::adms::FORMAT,
            crate::sd::FORMAT,
            crate::sd::BODY,
            crate::rt::FORMAT
        ]
    );
    assert_eq!(crate::select::RADIO, "FTX-1");
}

#[test]
fn an_image_is_detected_by_the_size_of_its_layout_only() {
    let image_format = FTX1.formats()[0];
    for layout in LAYOUTS {
        let img = blank(layout);
        let d = detect(&img).unwrap();
        let core = jayt_core::detect(&img).unwrap();
        assert_eq!((d.format.as_str(), d.layout.as_str()), (FORMAT, layout));
        assert_eq!((d.format, d.layout), (core.format, core.layout));
        assert_eq!(d.radio, "FTX-1");
        assert_eq!(d.pack, PACK_ID);
        assert!(!image_format.identify_loose(&img));
        let mut long = img.clone();
        long.push(0);
        for bad in [&img[..img.len() - 1], &long[..], &[]] {
            assert!(detect(bad).is_err());
            assert!(parse(bad).is_err());
            assert!(jayt_core::parse(bad).is_err());
            assert!(KIT.check(bad).is_err());
            assert!(jayt_core::check_report(bad).is_err());
            assert!(!image_format.identify_loose(bad));
        }
    }
}

#[test]
fn documents_info_and_bytes_equal_those_of_the_core() {
    for layout in LAYOUTS {
        same_as_core(&blank(layout));
        let mut img = used_image(layout);
        // an unnamed record bit, an unused-slot record of its own and unlisted bitmap bits
        img[slot_at(layout, 0) + 1] |= 0x10;
        img[slot_at(layout, 5)] = 1;
        set_bit(&mut img, layout, "scan_skip", 7);
        set_bit(&mut img, layout, "used", 1127);
        set_bit(&mut img, layout, "mag_all", 50);
        same_as_core(&img);
    }
}

/// `tx_hz` and `tx_derived_by` of the first channel.
fn tx_of(img: &[u8]) -> (i64, String) {
    let doc = same_as_core(img);
    let e = &doc["channels"][0];
    (
        e["tx_hz"].as_i64().unwrap(),
        e["tx_derived_by"].as_str().unwrap().to_owned(),
    )
}

/// The raw value of the repeater shift field with the document value `name`.
fn set_rpt(img: &mut [u8], layout: &str, name: &str) {
    let f = field("rpt");
    let e = ftx1_spec()
        .enumeration(f.enum_key.as_deref().unwrap())
        .unwrap();
    let raw = e.values.iter().find(|v| v.name == name).unwrap().value as u8;
    let mask = rigpack_spec::mask_of(f).unwrap().map_or(0xFF, |m| m as u8);
    let at = slot_at(layout, 0) + f.offset;
    img[at] = (img[at] & !mask) | (raw << mask.trailing_zeros());
}

#[test]
fn tx_follows_the_rule_with_factory_and_stored_shifts() {
    let spec = ftx1_spec();
    let rx = i64::from(FREQ);
    let bands = &spec.normalisation_rule("rt_band_shifts").unwrap()["params"]["bands"];
    let factory = bands[2]["factory_shift_hz"].as_i64().unwrap();
    let menu = spec.dictionary("menu_ftx1.json").unwrap();
    let item = menu["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["key"] == bands[2]["menu_item"])
        .unwrap();
    let cell = &item["storage"]["image"]["cells"][0];
    for layout in LAYOUTS {
        let mut img = blank(layout);
        use_slot(&mut img, layout, 0, FREQ);
        set_rpt(&mut img, layout, "SIMP");
        assert_eq!(tx_of(&img), (rx, "simplex".to_owned()));
        set_rpt(&mut img, layout, "-");
        // all four stored shifts 0: the factory shifts
        let zero_shifts = img.clone();
        let mut cleared = img.clone();
        for i in menu["items"].as_array().unwrap() {
            if bands
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["menu_item"] == i["key"])
            {
                for c in i["storage"]["image"]["cells"].as_array().unwrap() {
                    let at = c["offset"].as_u64().unwrap() as usize;
                    let n = c["size"].as_u64().unwrap() as usize;
                    cleared[at..at + n].fill(0);
                }
            }
        }
        assert_eq!(
            tx_of(&cleared),
            (rx - factory, "band-shift:factory".to_owned())
        );
        // a stored shift
        let mut stored = zero_shifts;
        let at = cell["offset"].as_u64().unwrap() as usize;
        let n = cell["size"].as_u64().unwrap() as usize;
        stored[at + n - 1] = 7;
        let (tx, by) = tx_of(&stored);
        assert_eq!(by, "band-shift");
        assert!(tx < rx);
        // automatic repeater shift
        let auto = spec
            .enumeration(field("rpt").enum_key.as_deref().unwrap())
            .unwrap()
            .values
            .iter()
            .map(|v| v.name.clone())
            .find(|n| !["SIMP", "-", "+"].contains(&n.as_str()));
        if let Some(auto) = auto {
            set_rpt(&mut img, layout, &auto);
            let by = tx_of(&img).1;
            assert!(by == "ambiguous" || by.starts_with("ars:"), "{by}");
        }
        // split
        let split = field("split");
        let mask = rigpack_spec::mask_of(split).unwrap().map_or(1, |m| m as u8);
        img[slot_at(layout, 0) + split.offset] |= mask;
        assert_eq!(tx_of(&img).1, "split");
    }
}

#[test]
fn a_template_of_the_right_kind_is_merged_and_any_other_is_refused() {
    let img = used_image("new");
    let lossless = KIT
        .parse(&img)
        .unwrap()
        .export(ExportOptions {
            mode: ExportMode::Lossless,
        })
        .unwrap();
    for template in [img.clone(), serde_json::to_vec(&lossless).unwrap()] {
        let options = ImportOptions {
            template: Some(template),
            ..ImportOptions::default()
        };
        let got = FTX1.formats()[0].import(&lossless, &options).unwrap();
        assert_eq!(got, img);
    }
    // a file of another radio, of another size or another format is no template
    for template in [vec![1u8, 2, 3], vec![0u8; 129_012], b"{ not json".to_vec()] {
        let options = ImportOptions {
            template: Some(template),
            ..ImportOptions::default()
        };
        let e = FTX1.formats()[0].import(&lossless, &options).unwrap_err();
        assert!(matches!(e, Error::Document(_)), "{e}");
    }
}

#[test]
fn a_document_without_a_template_is_refused_or_built_from_defaults_as_the_core_does() {
    let img = used_image("new");
    let doc = same_as_core(&img);
    let refused = |change: &dyn Fn(&mut Value)| {
        let mut d = doc.clone();
        change(&mut d);
        let kit = FTX1.formats()[0].import(&d, &ImportOptions::default());
        let core = jayt_core::import(
            &d,
            jayt_core::ImportOptions {
                to: Some("ftx1_image".into()),
                ..jayt_core::ImportOptions::default()
            },
        );
        assert_eq!(kit.is_err(), core.is_err(), "{kit:?} {core:?}");
        // a build from defaults gives the bytes of the core
        if let (Ok(k), Ok(c)) = (&kit, &core) {
            assert_eq!(k, c);
        }
    };
    refused(&|d| d["radio"] = json!("FT-3185"));
    refused(&|d| d["layout"] = json!("nope"));
    refused(&|d| d["channels"][0]["nope"] = json!(1));
    refused(&|d| d["channels"][0] = json!(1));
    refused(&|d| {
        let e = d["channels"][0].clone();
        d["channels"].as_array_mut().unwrap().push(e);
    });
    refused(&|d| d["channels"][0]["slot"] = json!(999));
    refused(&|d| {
        let e = d["channels"][0].as_object_mut().unwrap();
        e.remove("slot");
        e.remove("number");
    });
    refused(&|d| {
        d["home"].as_array_mut().unwrap().pop();
    });
    refused(&|d| d["home"] = json!(1));
    refused(&|d| d["channels"] = json!(1));
    refused(&|d| d["vendor"]["adms19"]["unused_slot_records"][0]["count"] = json!(100_000));
    refused(&|d| d["vendor"]["adms19"]["unused_slot_records"][0]["record_hex"] = json!("00"));
    refused(&|d| d["vendor"]["adms19"]["mem_ch_info"]["extra_bits"] = json!({"used": [5000]}));
    refused(&|d| d["vendor"]["adms19"]["mem_ch_info"]["derived_bits"] = json!([1]));
    refused(&|d| d["unknown_hex"][0]["offset"] = json!(10_000_000));
    refused(&|d| {
        d.as_object_mut().unwrap().remove("layout");
    });
}

/// The first decoded channel field that `pick` accepts, with a byte of its own.
fn channel_field(pick: impl Fn(&rigpack_spec::Field) -> bool) -> &'static rigpack_spec::Field {
    ftx1_spec()
        .record_fields(CHANNEL)
        .into_iter()
        .find(|f| f.kind == "decoded" && f.mask.is_none() && f.size == 1 && pick(f))
        .unwrap()
}

#[test]
fn findings_of_damaged_images_equal_those_of_the_core() {
    let spec = ftx1_spec();
    for layout in LAYOUTS {
        let img = used_image(layout);
        findings(&img);
        let at = slot_at(layout, 0);

        // a bad enum code
        let f = ftx1_spec()
            .record_fields(CHANNEL)
            .into_iter()
            .find(|f| f.kind == "decoded" && f.enum_key.is_some() && f.size == 1)
            .unwrap();
        let mut bad = img.clone();
        bad[at + f.offset] |= rigpack_spec::mask_of(f).unwrap().map_or(0xFF, |m| m as u8);
        assert!(has(&findings(&bad), "value", at + f.offset), "{}", f.key);

        // a value outside its range
        let f = channel_field(|f| f.range.is_some() && f.enum_key.is_none());
        let mut bad = img.clone();
        bad[at + f.offset] = 0x7F;
        assert!(has(&findings(&bad), "value", at + f.offset), "{}", f.key);

        // a padding bit of a bitmap
        let mut bad = img.clone();
        set_bit(&mut bad, layout, "scan_skip", 1126);
        let byte = info_at(layout, "scan_skip") + 1126 / 8;
        assert!(has(&findings(&bad), "value", byte));

        // a derived bit of an unused slot
        let mut bad = img.clone();
        set_bit(&mut bad, layout, "mag_vhf", 50);
        let byte = info_at(layout, "mag_vhf") + 50 / 8;
        assert!(has(&findings(&bad), "value", byte));

        // a non-zero reserved byte
        let range = spec
            .undecoded
            .iter()
            .find(|u| {
                u.kind == "zero" && u.offset.is_some() && u.layouts.iter().any(|l| l == layout)
            })
            .expect("a zero range placed by offset");
        let at = range.offset.unwrap();
        let mut bad = img.clone();
        bad[at] = 1;
        assert!(has(&findings(&bad), "unknown-bytes", at), "{}", range.key);
    }
}

#[test]
fn findings_of_nested_channel_records_equal_those_of_the_core() {
    let spec = ftx1_spec();
    let mut tried = 0;
    for layout in LAYOUTS {
        let img = used_image(layout);
        // the first channel record of each region that holds channel records as sub-records, and the HOME records
        for region in ["band_stack", "pmg", "qmb", "home"] {
            let r = spec.region(&format!("{FORMAT}.{region}")).unwrap();
            let record = r.record.as_deref().unwrap();
            let base = if record == CHANNEL {
                r.offset
            } else {
                let f = spec
                    .record_fields(record)
                    .into_iter()
                    .find(|f| f.element.as_deref() == Some(CHANNEL))
                    .unwrap();
                r.offset + f.offset
            };
            // the leading bytes, where bytes hold two fields; a later stepped field would meet the kit finding K4
            for at in base..base + 6 {
                let mut bad = img.clone();
                bad[at] = 0xFF;
                tried += findings(&bad).len();
            }
        }
    }
    assert!(tried > 0);
}

#[test]
fn unused_slots_and_placeholder_records_give_no_record_finding() {
    for layout in LAYOUTS {
        let clean = findings(&blank(layout));
        // an unused slot may hold anything
        let mut img = blank(layout);
        img[slot_at(layout, 3)..slot_at(layout, 4)].fill(0x7F);
        assert_eq!(findings(&img), clean);
        // a used slot with the 0xFF placeholder record
        set_bit(&mut img, layout, "used", 4);
        assert_eq!(findings(&img), clean);
    }
}

// ------------------------------------------------------------------------------------------------- ADMS container

/// A made-up container around `img`, written by the pack from the facts a document would hold.
fn container(img: &[u8], change: &dyn Fn(&mut Value)) -> Vec<u8> {
    let mut doc = KIT
        .parse(img)
        .unwrap()
        .export(ExportOptions {
            mode: ExportMode::Plain,
        })
        .unwrap();
    doc["source"]["format"] = json!(adms::FORMAT);
    doc["model_code"] = json!("AH084M");
    doc["vendor"]["adms19"]["container"] = json!({
        "stream": {"root_id": 1, "header_id": -1, "major": 1, "minor": 0},
        "library": adms::known_libraries()[0],
        "root_class": "ADMS19.FObject",
        "memory_usage": img.len(),
        "comments_dictionary": {"version": 1, "hash_size": 3},
    });
    let comments = json!({"length": 5, "null_runs": [[1, 3]], "text": {"0": "made up"}});
    doc["vendor"]["adms19"]["comments"] = json!({"MEM-CH": comments, "HOME": comments});
    change(&mut doc);
    KIT.import(&doc, &ImportOptions::default()).unwrap()
}

/// Both paths give the same findings, at least one.
fn differs_from_clean(bytes: &[u8]) {
    assert!(!findings(bytes).is_empty());
}

#[test]
fn a_container_gives_the_documents_and_bytes_of_the_core() {
    for layout in LAYOUTS {
        let bytes = container(&used_image(layout), &|_| {});
        assert_eq!(detect(&bytes).unwrap().format, adms::FORMAT);
        same_as_core(&bytes);
        findings(&bytes);
    }
}

#[test]
fn another_library_name_is_no_container() {
    let mut bytes = container(&used_image("new"), &|_| {});
    let name = adms::known_libraries()[0].as_bytes();
    let at = bytes.windows(name.len()).position(|w| w == name).unwrap();
    bytes[at] = b'X';
    assert!(detect(&bytes).is_err());
    assert!(jayt_core::detect(&bytes).is_err());
}

#[test]
fn container_findings_equal_those_of_the_core() {
    let img = used_image("new");
    let good = container(&img, &|_| {});
    // a record type that the grammar does not accept, after the image
    let mut broken = good.clone();
    let after = jayt_core::parse(&good).unwrap().info().unwrap();
    let after = (after["image_offset"].as_u64().unwrap() as usize) + img.len();
    broken[after] = 0x63;
    differs_from_clean(&broken);
    for (path, value) in [
        ("stream.root_id", json!(7)),
        ("stream.header_id", json!(7)),
        ("stream.major", json!(7)),
        ("stream.minor", json!(7)),
        ("root_class", json!("Made.Up")),
        ("memory_usage", json!(12)),
    ] {
        differs_from_clean(&container(&img, &|d| {
            let mut at = &mut d["vendor"]["adms19"]["container"];
            for key in path.split('.') {
                at = &mut at[key];
            }
            *at = value.clone();
        }));
    }
    differs_from_clean(&container(&img, &|d| d["model_code"] = json!("ZZ000Z")));
    // an array length that is the size of no layout
    let mut short = good.clone();
    let start = after - img.len();
    short[start - 5..start - 1].copy_from_slice(&(img.len() as i32 - 1).to_le_bytes());
    short.remove(start);
    differs_from_clean(&short);
}

#[test]
fn a_container_around_an_old_layout_image_rebuilds_in_both_paths() {
    let bytes = container(&used_image("old"), &|_| {});
    same_as_core(&bytes);
    assert_eq!(jayt_core::parse(&bytes).unwrap().build().unwrap(), bytes);
}

/// The import bytes of both paths for `doc`.
fn import_of_both(doc: &Value) -> Vec<u8> {
    let kit = KIT.import(doc, &ImportOptions::default()).unwrap();
    let core = jayt_core::import(doc, jayt_core::ImportOptions::default()).unwrap();
    assert!(kit == core);
    kit
}

#[test]
fn an_edited_document_does_not_reuse_the_raw_container() {
    let bytes = container(&used_image("new"), &|_| {});
    let lossless = KIT
        .parse(&bytes)
        .unwrap()
        .export(ExportOptions {
            mode: ExportMode::Lossless,
        })
        .unwrap();
    assert!(import_of_both(&lossless) == bytes);
    let mut edited = lossless.clone();
    edited["vendor"]["adms19"]["comments"]["HOME"]["text"]["4"] = json!("another");
    edited["vendor"]["adms19"]["container"]["comments_dictionary"]["hash_size"] = json!(7);
    assert!(import_of_both(&edited) != bytes);
    // a comment whose length prefix has two bytes
    edited["vendor"]["adms19"]["comments"]["MEM-CH"]["text"]["0"] = json!("x".repeat(200));
    let long = import_of_both(&edited);
    findings(&long);
}

#[test]
fn a_container_template_is_merged_and_an_incomplete_document_builds_from_defaults() {
    let bytes = container(&used_image("new"), &|_| {});
    let mut doc = same_as_core(&bytes);
    let options = ImportOptions {
        template: Some(bytes.clone()),
        ..ImportOptions::default()
    };
    assert_eq!(KIT.import(&doc, &options).unwrap(), bytes);
    // without the container facts and without a template the build starts from the defaults of rule `template_free`
    doc["vendor"]["adms19"]
        .as_object_mut()
        .unwrap()
        .remove("container");
    let (_, notes) = KIT
        .import_with_notes(&doc, &ImportOptions::default())
        .unwrap();
    assert!(!notes.is_empty());
    // a document of the old layout cannot be built from defaults
    doc["layout"] = json!("old");
    let e = KIT.import(&doc, &ImportOptions::default()).unwrap_err();
    assert!(matches!(e, Error::Document(_)), "{e}");
}

/// The selection keeps the tables of its radio, value for value, and none of the other radio's; the files still have
/// the spec version of the shared dictionaries.
#[test]
fn the_selection_keeps_the_tables_of_the_radio_unchanged() {
    let src = source("fields.json");
    let want: Vec<&Value> = src["tables"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["key"].as_str().unwrap().starts_with("ftx1."))
        .collect();
    assert_eq!(want.len(), 11);
    let sel = ftx1_spec().dictionary("fields.json").unwrap();
    let got: Vec<&Value> = sel["tables"].as_array().unwrap().iter().collect();
    assert_eq!(got, want);
    assert!(got
        .iter()
        .all(|t| !t["key"].as_str().unwrap().starts_with("ft3185.")));
    // the seven list tables are id tables with an `id_key` and a sort by slot, the others position tables
    let ids = [
        ("ftx1.channels", 0, 998),
        ("ftx1.pms", 999, 1098),
        ("ftx1.special.five_mhz", 1099, 1113),
        ("ftx1.special.emg", 1114, 1114),
        ("ftx1.special.wx", 1115, 1124),
    ];
    for t in &got {
        let key = t["key"].as_str().unwrap();
        match ids.iter().find(|i| i.0 == key) {
            Some((_, min, max)) => {
                assert_eq!(t["identity"], "id", "{key}");
                assert_eq!(
                    t["id_key"],
                    json!({"key": "slot", "min": min, "max": max}),
                    "{key}"
                );
                assert_eq!(
                    t["sort"],
                    json!({"key": "slot", "direction": "asc"}),
                    "{key}"
                );
            }
            None => assert_eq!(t["identity"], "position", "{key}"),
        }
        assert!(
            ftx1_spec().record(t["record"].as_str().unwrap()).is_some(),
            "{t}"
        );
    }
    // each fixed-size list has its table, with its size as `min_live`
    for (key, size) in [
        ("ftx1.home", 5),
        ("ftx1.band_stack.vfo_a", 45),
        ("ftx1.band_stack.vfo_b", 45),
        ("ftx1.vfo", 2),
        ("ftx1.qmb", 10),
        ("ftx1.pmg", 5),
    ] {
        let t = got
            .iter()
            .find(|t| t["key"] == key)
            .unwrap_or_else(|| panic!("no table {key}"));
        assert_eq!(t["min_live"], size, "{key}");
    }
    assert_eq!(src["spec_version"], "0.12.0");
    for file in ["enums.json", "check.json", "version.json"] {
        assert_eq!(source(file)["spec_version"], "0.12.0", "{file}");
    }
}

/// The entry defaults the selection reads: the table of the cross rule, found by the keys the selection names.
fn entry_defaults() -> Value {
    let norm = source("normalisation.json");
    let rule = norm["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == "cross_ft3185_to_ftx1")
        .unwrap();
    rule["params"]["ftx1_defaults"].clone()
}

#[test]
fn each_channel_field_has_the_default_of_the_entry_table_and_no_other_field_has_one() {
    let table = entry_defaults();
    assert!(table.is_object());
    let selected = ftx1_spec().dictionary("fields.json").unwrap()["fields"].clone();
    let source_fields = source("fields.json")["fields"].clone();
    assert!(source_fields
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f.get("default").is_none()));
    let mut with_default = 0;
    for f in selected.as_array().unwrap() {
        let key = f["key"].as_str().unwrap();
        let wants = f["record"] == crate::select::CHANNEL_RECORD
            && f["doc_key"].is_string()
            && f.get("derived") != Some(&json!(true));
        assert_eq!(f.get("default").is_some(), wants, "{key}");
        if !wants {
            continue;
        }
        with_default += 1;
        let at = f["doc_key"]
            .as_str()
            .unwrap()
            .split('.')
            .try_fold(&table, |v, k| v.get(k));
        let want = match at {
            Some(v) => v.clone(),
            None => {
                // only a field that the radio stores no value in may lack a table value: it gets the zero of its type
                assert!(
                    matches!(f["kind"].as_str(), Some("zero" | "unknown")),
                    "{key}"
                );
                if f["type"] == "flag" {
                    json!(false)
                } else {
                    json!(0)
                }
            }
        };
        assert_eq!(f["default"], want, "{key}");
    }
    assert_eq!(with_default, 26);
}
