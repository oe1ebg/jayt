//! Unit tests of the stream: made-up bytes only.

use super::*;
use crate::{ft3185_spec, FT3185};
use rigpack_codec::{ExportMode, ExportOptions, ImportOptions, Kit};
use serde_json::{json, Value};

static KIT: Kit = Kit::new(&[&FT3185]);

pub(crate) fn facts() -> Facts {
    Facts::load(ft3185_spec()).unwrap()
}

/// A made-up image: the model code, the two pairs whose range starts above 0, and zero elsewhere.
pub(crate) fn image() -> Vec<u8> {
    let f = facts();
    let mut b = vec![f.fill; f.image_size];
    b[..6].copy_from_slice(b"AH087N");
    for key in ["pag_cdr", "pag_cdt"] {
        let at = ft3185_spec()
            .region("ft3185_image.set_mode")
            .unwrap()
            .offset
            + ft3185_spec()
                .field(&format!("ft3185.set_mode.{key}"))
                .unwrap()
                .offset;
        b[at..at + 2].copy_from_slice(&[1, 1]);
    }
    b
}

/// The frames of `image` that cover the sent ranges, with data lengths taken in turn from `lengths`.
pub(crate) fn frames(image: &[u8], lengths: &[usize]) -> Vec<Vec<u8>> {
    let f = facts();
    let mut out = Vec::new();
    let mut next = lengths.iter().cycle();
    for &(at, size) in &f.sent {
        let mut a = at;
        while a < at + size {
            let n = (*next.next().unwrap()).min(at + size - a);
            out.push(f.data_frame(a, &image[a..a + n]));
            a += n;
        }
    }
    out
}

pub(crate) fn join(frames: &[Vec<u8>]) -> Vec<u8> {
    let f = facts();
    [f.start.clone(), frames.concat(), f.end.clone()].concat()
}

fn import_of(doc: &Value, template: Option<&[u8]>, to: &str) -> rigpack_codec::Result<Vec<u8>> {
    KIT.import(
        doc,
        &ImportOptions {
            to: Some(to.to_owned()),
            template: template.map(<[u8]>::to_vec),
            ..ImportOptions::default()
        },
    )
}

fn document(bytes: &[u8], mode: ExportMode) -> Value {
    KIT.parse(bytes)
        .unwrap()
        .export(ExportOptions { mode })
        .unwrap()
}

#[test]
fn the_data_of_each_frame_is_at_its_address_whatever_the_order() {
    let f = facts();
    let mut img: Vec<u8> = (0..f.image_size).map(|i| (i % 251) as u8).collect();
    for &(at, size) in &f.never_sent {
        img[at..at + size].fill(f.fill);
    }
    let mut list = frames(&img, &[32, 7, 1]);
    assert_eq!(assemble(&f, &join(&list)).unwrap().image, img);
    list.reverse();
    assert_eq!(assemble(&f, &join(&list)).unwrap().image, img);
    // a byte that no frame carries has the fill byte of the facts
    let other = Facts {
        fill: 0xA5,
        ..f.clone()
    };
    let one = assemble(&other, &join(&[f.data_frame(0, &[1, 2])])).unwrap();
    assert_eq!(one.image[..3], [1, 2, 0xA5]);
    assert!(one.image[2..].iter().all(|&b| b == 0xA5));
    assert_eq!((one.frames, one.data_bytes), (1, 2));
}

#[test]
fn equal_consecutive_frames_are_one_run_and_the_info_counts_them() {
    let f = facts();
    let img = image();
    let list = [
        f.data_frame(0, &img[..8]),
        f.data_frame(8, &img[8..16]),
        f.data_frame(48, &img[48..50]),
    ];
    let bytes = join(&list);
    let parsed = KIT.parse(&bytes).unwrap();
    assert_eq!(
        parsed.info().unwrap(),
        json!({"format": FORMAT, "radio": "FT-3185", "model_code": "AH087N",
            "file_size": bytes.len(), "frames": 3, "data_bytes": 18})
    );
    for mode in [ExportMode::default(), ExportMode::Lossless] {
        let doc = document(&bytes, mode);
        assert!(doc.get("pack").is_none() && doc.get("layout").is_none());
        assert_eq!(doc["source"]["file"]["size"], json!(bytes.len()));
        assert_eq!(
            doc["source"]["file"]["sha256"],
            json!(walker::sha256_hex(&bytes))
        );
        assert_eq!(
            doc["vendor"]["wire"],
            json!({"start": "S", "end": "E", "frames": [
                {"addr": 0, "length": 8, "count": 2}, {"addr": 48, "length": 2, "count": 1}]})
        );
    }
}

#[test]
fn a_damaged_stream_is_refused_with_an_offset_and_the_region() {
    let f = facts();
    let good = f.data_frame(0, &[1, 2, 3]);
    let with = |frames: &[Vec<u8>]| join(frames);
    let at = f.start.len();
    let mut wrong_sum = good.clone();
    *wrong_sum.last_mut().unwrap() ^= 1;
    let mut short = good.clone();
    short[1] = 2;
    let beyond = f.data_frame(f.image_size - 1, &[1, 2]);
    let mut wrong_start = with(&[]);
    wrong_start[0] ^= 1;
    let mut wrong_end = with(&[]);
    *wrong_end.last_mut().unwrap() ^= 1;
    let start = f.start.clone();
    let cases = [
        (wrong_start, 0),
        (with(&[wrong_sum]), at + good.len() - 1),
        (with(&[short]), at + 1),
        ([start.clone(), good[..4].to_vec()].concat(), at),
        ([start.clone(), good[..1].to_vec()].concat(), at),
        (with(&[beyond]), at),
        (
            with(&[good.clone(), f.data_frame(2, &[9])]),
            at + good.len(),
        ),
        (with(&[good.clone(), good.clone()]), at + good.len()),
        ([start.clone(), good.clone()].concat(), at + good.len()),
        (wrong_end, at),
        ([with(&[]), vec![0]].concat(), at),
    ];
    for (bytes, offset) in cases {
        match assemble(&f, &bytes).unwrap_err() {
            Error::Parse { location, .. } => {
                assert_eq!(
                    (location.offset, location.region.as_str()),
                    (offset, FRAMES)
                )
            }
            e => panic!("{e}"),
        }
    }
}

#[test]
fn build_and_lossless_import_give_the_bytes_back() {
    let bytes = join(&frames(&image(), &[32, 16, 5, 7, 24, 1]));
    let parsed = KIT.parse(&bytes).unwrap();
    assert_eq!(KIT.build(&parsed).unwrap(), bytes);
    let doc = document(&bytes, ExportMode::Lossless);
    assert_eq!(import_of(&doc, None, FORMAT).unwrap(), bytes);
}

#[test]
fn a_document_without_a_plan_gets_frames_of_the_largest_default_length() {
    let bytes = join(&frames(&image(), &[facts().max_data]));
    let mut doc = document(&bytes, ExportMode::Lossless);
    doc["vendor"].as_object_mut().unwrap().remove("wire");
    assert_eq!(import_of(&doc, None, FORMAT).unwrap(), bytes);
}

#[test]
fn a_plan_that_does_not_fit_is_a_document_error() {
    let f = facts();
    let bytes = join(&frames(&image(), &[32]));
    let doc = document(&bytes, ExportMode::Lossless);
    let with = |wire: Value| {
        let mut d = doc.clone();
        d["vendor"]["wire"] = wire;
        import_of(&d, None, FORMAT)
    };
    let run = |addr: u64, length: u64, count: u64| json!({"addr": addr, "length": length, "count": count});
    let size = f.image_size as u64;
    let long = f.longest() as u64 + 1;
    let max = u64::MAX;
    for (wire, what) in [
        (json!({"start": "X", "frames": []}), "vendor.wire.start"),
        (json!({"end": 1, "frames": []}), "vendor.wire.end"),
        (json!({}), "list of runs"),
        (
            json!({"frames": [{"length": 1, "count": 1}]}),
            "has no addr",
        ),
        (
            json!({"frames": [{"addr": 0, "count": 1}]}),
            "has no length",
        ),
        (
            json!({"frames": [{"addr": 0, "length": 1}]}),
            "has no count",
        ),
        (json!({"frames": [run(0, 0, 1)]}), "length 0"),
        (json!({"frames": [run(0, long, 1)]}), "outside 1..="),
        (json!({"frames": [run(size - 1, 2, 1)]}), "beyond the image"),
        (json!({"frames": [run(max, 1, 1)]}), "beyond the image"),
        (json!({"frames": [run(max, 1, 0)]}), "beyond the image"),
        (json!({"frames": [run(0, 2, max)]}), "beyond the image"),
        (json!({"frames": [run(1, max / 2, max)]}), "outside 1..="),
        (json!({"frames": [run(0, 1, max)]}), "beyond the image"),
        (json!({"frames": [run(0, 4, 1), run(2, 4, 1)]}), "overlaps"),
        (json!({"frames": []}), "no frame carries it"),
    ] {
        match with(wire).unwrap_err() {
            Error::Document(m) => assert!(m.contains(what), "{what}: {m}"),
            e => panic!("{what}: {e}"),
        }
    }
}

#[test]
fn a_stream_an_image_and_a_document_are_templates_of_the_stream_import() {
    let bytes = join(&frames(&image(), &[32]));
    let doc = document(&bytes, ExportMode::Lossless);
    let img = import_of(&doc, None, "ft3185_image").unwrap();
    // the image of the template gives the bytes the document does not list; the plan comes from the stream
    for template in [&bytes, &img, &serde_json::to_vec(&doc).unwrap()] {
        let out = import_of(&doc, Some(template), FORMAT).unwrap();
        assert_eq!(out, bytes);
    }
    // a stream is a template of an image import, too: it gives the image it carries
    assert_eq!(import_of(&doc, Some(&bytes), "ft3185_image").unwrap(), img);
    assert_eq!(import_of(&doc, Some(&img), "ft3185_image").unwrap(), img);
    // a file of no format of the pack is refused
    let e = import_of(&doc, Some(&[0u8; 7]), FORMAT)
        .unwrap_err()
        .to_string();
    assert!(!e.is_empty());
}

#[test]
fn a_missing_or_malformed_fact_is_a_spec_error_that_names_the_member() {
    let spec = ft3185_spec();
    let wire = spec.format(FORMAT).unwrap().params["wire"].clone();
    let frame = |key: &str| {
        let i = wire["frames"]
            .as_array()
            .unwrap()
            .iter()
            .position(|f| f["key"] == key)
            .unwrap();
        format!("/frames/{i}")
    };
    let (start, data, end) = (frame("start"), frame("data"), frame("end"));
    let outside = json!([{"offset": facts().image_size, "size": 1}]);
    let huge = json!([{"offset": u64::MAX, "size": 2}]);
    // (object, member, the name in the error, malformed values)
    let cases: Vec<(String, &str, &str, Vec<Value>)> = vec![
        ("".into(), "frames", "frames", vec![json!(1)]),
        (
            start,
            "bytes_hex",
            "frames[start].bytes_hex",
            vec![json!(5), json!("zz")],
        ),
        (
            end,
            "bytes_hex",
            "frames[end].bytes_hex",
            vec![json!(""), json!("5")],
        ),
        (
            data.clone(),
            "first_byte_hex",
            "frames[data].first_byte_hex",
            vec![json!("5455"), json!("45")],
        ),
        (
            data.clone(),
            "record",
            "frames[data].record",
            vec![json!(1), json!("ft3185_wire.host_ack")],
        ),
        (
            data,
            "max_data_bytes",
            "frames[data].max_data_bytes",
            vec![json!("32"), json!(0), json!(253)],
        ),
        (
            "/checksum".into(),
            "kind",
            "checksum.kind",
            vec![json!("crc"), json!(1)],
        ),
        (
            "/checksum".into(),
            "width",
            "checksum.width",
            vec![json!(2), json!(-1)],
        ),
        (
            "/address".into(),
            "byte_order",
            "address.byte_order",
            vec![json!("middle")],
        ),
        ("/address".into(), "is", "address.is", vec![json!("word")]),
        (
            "/assembly".into(),
            "target_format",
            "assembly.target_format",
            vec![json!("ft3185_rt")],
        ),
        (
            "/assembly".into(),
            "image_size",
            "assembly.image_size",
            vec![json!(1), json!("6356")],
        ),
        (
            "/assembly".into(),
            "fill_hex",
            "assembly.fill_hex",
            vec![json!("0000"), json!("g0")],
        ),
        (
            "/assembly".into(),
            "sent_ranges",
            "assembly.sent_ranges",
            vec![json!(1), outside.clone(), huge],
        ),
        (
            "/assembly".into(),
            "never_sent",
            "assembly.never_sent",
            vec![json!([{}]), outside],
        ),
        (
            "/document".into(),
            "start",
            "document.start",
            vec![json!(1)],
        ),
        ("/document".into(), "end", "document.end", vec![json!("")]),
    ];
    for (object, member, name, values) in cases {
        for value in std::iter::once(None).chain(values.into_iter().map(Some)) {
            let mut w = wire.clone();
            let m = w.pointer_mut(&object).unwrap().as_object_mut().unwrap();
            match &value {
                Some(v) => m.insert(member.to_owned(), v.clone()),
                None => m.remove(member),
            };
            match Facts::from_wire(&w, spec).unwrap_err() {
                Error::Spec(e) => assert!(e.contains(name), "{name} {value:?}: {e}"),
                e => panic!("{name}: {e}"),
            }
        }
    }
    assert!(Facts::from_wire(&wire, spec).is_ok());
}

#[test]
fn the_other_byte_order_is_read_back() {
    let le = Facts {
        big_endian: false,
        ..facts()
    };
    let frame = le.data_frame(0x0102, &[7]);
    assert_eq!(le.number(&frame, le.address), 0x0102);
    assert_eq!(frame[1 + le.address.offset], 0x02);
}

#[test]
fn detection_takes_the_start_frame_the_size_and_the_loose_rules() {
    let bytes = join(&frames(&image(), &[32]));
    let d = crate::detect(&bytes).unwrap();
    assert_eq!(
        (d.format.as_str(), d.layout.as_str(), d.radio.as_str()),
        (FORMAT, "read_stream", "FT-3185")
    );
    let min = ft3185_spec().format(FORMAT).unwrap().layouts[0].size;
    assert!(crate::detect(&join(&[])).is_ok() && join(&[]).len() == min);
    for short in [&bytes[..min - 1], &bytes[..1], &[]] {
        assert!(crate::detect(short).is_err());
    }
    let loose = |b: &[u8]| crate::detect::loose(FORMAT, b);
    assert!(loose(&bytes));
    let mut one = bytes.clone();
    one[0] ^= 1;
    assert!(crate::detect(&one).is_err() && loose(&one));
    let last = one.len() - 1;
    one[last] ^= 1;
    assert!(!loose(&one));
    assert!(!loose(&[]) && !loose(&image()));
    assert!(!crate::detect::loose("ft3185_image", &bytes));
    assert!(!crate::detect::loose("ft3185_rt", &bytes));
}
