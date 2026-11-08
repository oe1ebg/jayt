//! Unit tests of the RT document rules (data-free: the documents are built here from the header rules and regions).

use super::rt::{check_ft3185, check_ftx1};
use super::{sum8, Ctx};
use crate::spec::Spec;

/// Write the header of a document family from the constants of its `normalisation.json` rule and the checksum.
fn put_header(s: &Spec, b: &mut [u8], fmt: &str, rule: &str, layout_in_params: bool) {
    let p = &s.normalisation_rule(rule).unwrap()["params"];
    for f in s.fields_of(&format!("{fmt}.header")) {
        let name = f.key.rsplit('.').next().unwrap();
        let at = f.offset;
        let put = |b: &mut [u8], v: u64| {
            let bytes = v.to_le_bytes();
            b[at..at + f.size].copy_from_slice(&bytes[..f.size]);
        };
        match name {
            "header_size" => put(b, 94),
            "radio_name" | "radio_number" => {
                let t = p[name].as_str().unwrap().as_bytes();
                b[at..at + t.len()].copy_from_slice(t);
            }
            "file_version" => put(b, p["file_version"].as_u64().unwrap()),
            "radio_specific_offset" if layout_in_params => {
                put(b, p["offsets"]["radio_specific"].as_u64().unwrap())
            }
            "radio_specific_offset" => put(
                b,
                s.region(&format!("{fmt}.radio_specific")).unwrap().offset as u64,
            ),
            n => {
                if let Some(sec) = n.strip_suffix("_groups") {
                    put(b, p["groups"][sec].as_u64().unwrap());
                } else if let Some(sec) = n.strip_suffix("_offset") {
                    put(b, s.region(&format!("{fmt}.{sec}")).unwrap().offset as u64);
                } else if let Some(sec) = n.strip_suffix("_count") {
                    let g = p["groups"][sec].as_u64().unwrap();
                    put(
                        b,
                        s.region(&format!("{fmt}.{sec}"))
                            .unwrap()
                            .count
                            .unwrap_or(1) as u64
                            / g,
                    );
                }
            }
        }
    }
    b[93] = sum8(&b[..93]);
}

/// Known program versions in the common data (the `send_to` step stays 0.0.0) and the known structure version.
fn put_common(s: &Spec, b: &mut [u8], fmt: &str, versions: &str, structure: &str) {
    let known = s.check_rule(versions).unwrap().params["known"][0]
        .as_str()
        .unwrap();
    let parts: Vec<u64> = known.split('.').map(|x| x.parse().unwrap()).collect();
    let base = s.region(&format!("{fmt}.common")).unwrap().offset;
    for f in s.fields_of(&format!("{fmt}.common")) {
        if let (Some(k), Some(part)) = (f.doc_key.as_deref(), f.doc_part) {
            if k.ends_with(".version") && !k.contains("send_to") {
                let bytes = parts[part].to_le_bytes();
                b[base + f.offset..base + f.offset + f.size].copy_from_slice(&bytes[..f.size]);
            }
        }
        if f.key.ends_with(".struct_version") {
            b[base + f.offset] = s.check_rule(structure).unwrap().params["known"][0]
                .as_u64()
                .unwrap() as u8;
        }
    }
}

fn ft3185_doc(s: &Spec) -> Vec<u8> {
    let mut b = vec![0u8; 74_113];
    put_header(s, &mut b, "ft3185_rt", "ft3185_rt_header", true);
    put_common(
        s,
        &mut b,
        "ft3185_rt",
        "ft3185_rt_program_versions",
        "ft3185_rt_struct_version",
    );
    let state = s.region("ft3185_rt.image_state").unwrap().offset;
    b[state..state + 9].copy_from_slice(b"READIMAGE");
    let img = s.region("ft3185_rt.image").unwrap().offset;
    let image = super::testkit::ft3185_image();
    b[img..img + image.len()].copy_from_slice(&image);
    b
}

fn ftx1_doc(s: &Spec) -> Vec<u8> {
    let mut b = vec![0u8; 559_460];
    put_header(s, &mut b, "ftx1_rt", "rt_header", false);
    put_common(
        s,
        &mut b,
        "ftx1_rt",
        "rt_program_versions",
        "rt_struct_version",
    );
    let m = s.region("ftx1_rt.image_state_new").unwrap();
    b[m.offset..m.offset + 9].copy_from_slice(b"NEWIMAGE-");
    b
}

type Found = Vec<(String, Option<usize>, String, Option<String>)>;

fn run_ft3185(b: &[u8]) -> Found {
    let mut ctx = Ctx::new().unwrap();
    check_ft3185(&mut ctx, b).unwrap();
    ctx.findings
        .into_iter()
        .map(|f| (f.rule, f.offset, f.region, f.path))
        .collect()
}

fn run_ftx1(b: &[u8]) -> Found {
    let mut ctx = Ctx::new().unwrap();
    check_ftx1(&mut ctx, b).unwrap();
    ctx.findings
        .into_iter()
        .map(|f| (f.rule, f.offset, f.region, f.path))
        .collect()
}

fn rules(f: &Found) -> Vec<&str> {
    f.iter().map(|x| x.0.as_str()).collect()
}

#[test]
fn a_valid_ft3185_document_reports_nothing() {
    let s = Ctx::new().unwrap().spec;
    assert_eq!(run_ft3185(&ft3185_doc(s)), Vec::new());
}

#[test]
fn ft3185_layout_header_versions_marker_and_image() {
    let s = Ctx::new().unwrap().spec;
    let good = ft3185_doc(s);
    // size ends the check
    let mut cut = good.clone();
    cut.truncate(70_000);
    assert_eq!(rules(&run_ft3185(&cut)), ["ft3185_rt_layout"]);
    // checksum
    let mut b = good.clone();
    b[93] ^= 1;
    assert_eq!(rules(&run_ft3185(&b)), ["ft3185_rt_header_checksum"]);
    // a constant and a section offset, checksum kept right
    let mut b = good.clone();
    b[43] = b'M';
    b[93] = sum8(&b[..93]);
    let f = run_ft3185(&b);
    assert_eq!(
        (rules(&f), f[0].1),
        (vec!["ft3185_rt_header_constants"], Some(38))
    );
    let mut b = good.clone();
    b[48] ^= 1; // memory offset
    b[93] = sum8(&b[..93]);
    assert_eq!(rules(&run_ft3185(&b)), ["ft3185_rt_header_constants"]);
    // program version and structure version
    let common = s.region("ft3185_rt.common").unwrap().offset;
    let mut b = good.clone();
    b[common + 25] = 20;
    let f = run_ft3185(&b);
    assert_eq!(f[0].0, "ft3185_rt_program_versions");
    assert_eq!(
        f[0].3.as_deref(),
        Some("$.vendor.rtsystems.common.save.version")
    );
    let mut b = good.clone();
    b[common + 81] = 7;
    let f = run_ft3185(&b);
    assert_eq!(
        (f[0].0.as_str(), f[0].1),
        ("ft3185_rt_struct_version", Some(common + 81))
    );
    // marker: a known other one is fine, an unknown one is a finding
    let state = s.region("ft3185_rt.image_state").unwrap().offset;
    let mut b = good.clone();
    b[state..state + 9].copy_from_slice(b"NEWIMAGE-");
    assert!(run_ft3185(&b).is_empty());
    b[state..state + 9].copy_from_slice(b"WRITIMAGE");
    let f = run_ft3185(&b);
    assert_eq!(
        (f[0].0.as_str(), f[0].1),
        ("ft3185_rt_image_marker", Some(state))
    );
    // the embedded image: model code and a zero range at their file offsets
    let img = s.region("ft3185_rt.image").unwrap().offset;
    let mut b = good.clone();
    b[img + 3] = b'9';
    assert_eq!(run_ft3185(&b)[0].1, Some(img));
    let mut b = good.clone();
    let z = s.region("ft3185_image.reserved_1085").unwrap().offset;
    b[img + z + 2] = 5;
    let f = run_ft3185(&b);
    assert_eq!(
        (f[0].0.as_str(), f[0].1),
        ("zero_range_nonzero", Some(img + z + 2))
    );
    // a document record is checked in every record: an unnamed bit of the first one
    let mem = s.region("ft3185_rt.memory").unwrap().offset;
    let mut b = good.clone();
    b[mem] = 1; // Used
    b[mem + 70] = 9; // unknown_70 is a zero field
    let f = run_ft3185(&b);
    assert!(f.iter().any(|x| x.0 == "zero_range_nonzero"
        && x.1 == Some(mem + 70)
        && x.2 == "ft3185_rt.memory"));
}

#[test]
fn a_valid_ftx1_document_reports_no_error() {
    let s = Ctx::new().unwrap().spec;
    let f = run_ftx1(&ftx1_doc(s));
    assert!(f.is_empty(), "{f:?}");
}

#[test]
fn ftx1_layout_header_versions_and_tail() {
    let s = Ctx::new().unwrap().spec;
    let good = ftx1_doc(s);
    // no marker, and a marker in a file that is too short for its layout
    let none = vec![0u8; 559_460];
    assert_eq!(rules(&run_ftx1(&none)), ["rt_layout"]);
    let mut short = good.clone();
    short.truncate(500_000);
    let f = run_ftx1(&short);
    assert_eq!(
        (rules(&f), f[0].1, f[0].2.as_str()),
        (vec!["rt_layout"], Some(0), "ftx1_rt")
    );
    // checksum and section table
    let mut b = good.clone();
    b[93] ^= 1;
    assert_eq!(rules(&run_ftx1(&b)), ["rt_header_checksum"]);
    let mut b = good.clone();
    b[48] ^= 1; // memory offset
    b[93] = sum8(&b[..93]);
    let f = run_ftx1(&b);
    assert_eq!((rules(&f), f[0].1), (vec!["rt_header_checksum"], Some(48)));
    // a constant (the radio name) and a version
    let mut b = good.clone();
    b[1] = b'X';
    b[93] = sum8(&b[..93]);
    assert_eq!(rules(&run_ftx1(&b)), ["rt_header_constants"]);
    let common = s.region("ftx1_rt.common").unwrap().offset;
    let mut b = good.clone();
    b[common + 25] = 71;
    assert_eq!(rules(&run_ftx1(&b)), ["rt_program_versions"]);
    // a send_to version of 0.0.0 is accepted, any other unknown one is not
    let mut b = good.clone();
    b[common + 34] = 1;
    assert_eq!(rules(&run_ftx1(&b)), ["rt_program_versions"]);
    // the tail behind the layout is a zero region of any length
    let mut b = good.clone();
    b.extend([0u8; 50]);
    assert!(run_ftx1(&b).is_empty());
    b.extend([3u8, 4]);
    let f = run_ftx1(&b);
    assert_eq!(
        (rules(&f), f[0].1, f[0].2.as_str()),
        (
            vec!["zero_range_nonzero"],
            Some(559_510),
            "ftx1_rt.tail_new"
        )
    );
    // the embedded image: an enum code at slot 0 is reported with its document path once the slot is used
    let cats = crate::format::ftx1_image::categories("new").unwrap();
    let img = s.region("ftx1_rt.image_new").unwrap().offset;
    let mode = s
        .fields
        .iter()
        .find(|f| f.key == "ftx1.channel_record.mode")
        .unwrap();
    let info = s.region("ftx1_image.mem_ch_info").unwrap().offset;
    let mut b = good.clone();
    b[img + info + 4] |= 1; // used bit of slot 0
    b[img + cats[0].offset + mode.offset] = 0x0F;
    let f = run_ftx1(&b);
    let e = f
        .iter()
        .find(|x| x.0 == "enum_member")
        .expect("enum finding");
    assert_eq!(
        e.3.as_deref(),
        Some("$.vendor.rtsystems.image.channels[0].mode")
    );
    assert_eq!(e.2, "ftx1_image.mem_ch_new.normal");
}
