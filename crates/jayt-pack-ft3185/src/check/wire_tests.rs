//! Unit tests of the stream rules: made-up bytes only.

use crate::format::ft3185_wire::tests::{facts, frames, image, join};
use crate::{ft3185_spec, FT3185};
use rigpack_codec::Kit;

static KIT: Kit = Kit::new(&[&FT3185]);

/// `(rule, offset, region)` of the findings of `bytes`.
fn findings(bytes: &[u8]) -> Vec<(String, usize, String)> {
    KIT.check(bytes)
        .unwrap()
        .findings
        .into_iter()
        .map(|f| (f.rule, f.offset.unwrap(), f.region))
        .collect()
}

fn one(rule: &str, offset: usize) -> Vec<(String, usize, String)> {
    let region = if rule == "ft3185_wire_start" {
        "ft3185_wire.start"
    } else {
        "ft3185_wire.frames"
    };
    vec![(rule.to_owned(), offset, region.to_owned())]
}

fn rules(bytes: &[u8]) -> Vec<String> {
    findings(bytes).into_iter().map(|f| f.0).collect()
}

fn good() -> Vec<Vec<u8>> {
    frames(&image(), &[32, 16, 5])
}

#[test]
fn a_valid_stream_with_any_frame_lengths_has_no_finding() {
    for lengths in [&[32][..], &[1], &[7, 24, 3], &[32, 16, 5, 7, 24]] {
        assert_eq!(findings(&join(&frames(&image(), lengths))), []);
    }
}

#[test]
fn the_start_rule_and_the_parse_rule_end_the_check() {
    let mut bytes = join(&good());
    bytes[0] ^= 1;
    assert_eq!(findings(&bytes), one("ft3185_wire_start", 0));
    let f = facts();
    let first = f.start.len();
    for tail in [vec![0x99], vec![f.marker], vec![f.marker, 2, 0, 0, 0]] {
        let bytes = [f.start.clone(), tail].concat();
        // the loose identification needs the other rules: keep a model code and the end frame
        let mut list = good();
        list.push(bytes[first..].to_vec());
        let whole = [f.start.clone(), list.concat()].concat();
        let at = whole.len() - (bytes.len() - first);
        let got = findings(&whole);
        assert_eq!(got, one("ft3185_wire_parse", at), "{whole:?}");
    }
}

#[test]
fn a_wrong_checksum_still_supplies_its_data() {
    let mut list = good();
    let at = facts().start.len() + list[0].len() - 1;
    *list[0].last_mut().unwrap() ^= 1;
    assert_eq!(
        findings(&join(&list)),
        one("ft3185_wire_frame_checksum", at)
    );
}

#[test]
fn frames_beyond_the_image_over_others_and_over_never_sent_bytes() {
    let f = facts();
    let list = good();
    let end = join(&list).len() - f.end.len();
    let with = |extra: Vec<u8>| {
        let mut l = list.clone();
        l.push(extra);
        join(&l)
    };
    assert_eq!(
        findings(&with(f.data_frame(f.image_size - 1, &[0, 0]))),
        one("ft3185_wire_frame_range", end)
    );
    assert_eq!(
        findings(&with(f.data_frame(48, &[0]))),
        one("ft3185_wire_overlap", end)
    );
    let (never, _) = f.never_sent[0];
    assert_eq!(
        findings(&with(f.data_frame(never, &[0]))),
        one("ft3185_wire_never_sent", end)
    );
}

#[test]
fn a_length_or_an_address_outside_its_range_is_a_value_finding() {
    let f = facts();
    let list = good();
    let end = join(&list).len() - f.end.len();
    for (frame, offset) in [
        (f.data_frame(f.image_size, &[0]), 1 + f.address.offset),
        (
            f.data_frame(f.image_size - 1, &[0; 33]),
            1 + f.length.offset,
        ),
    ] {
        let mut l = list.clone();
        l.push(frame);
        let got = findings(&join(&l));
        assert!(got.contains(&(
            "field_range".into(),
            end + offset,
            "ft3185_wire.frames".into()
        )));
        assert!(got.iter().any(|g| g.0 == "ft3185_wire_frame_range"));
    }
}

#[test]
fn coverage_end_and_trailing() {
    let f = facts();
    let mut list = good();
    list.pop();
    let bytes = join(&list);
    assert_eq!(
        findings(&bytes),
        one("ft3185_wire_coverage", bytes.len() - f.end.len())
    );
    let good = join(&self::good());
    let at = good.len() - f.end.len();
    assert_eq!(findings(&good[..at]), one("ft3185_wire_end", at));
    let mut wrong = good.clone();
    *wrong.last_mut().unwrap() ^= 1;
    assert_eq!(findings(&wrong), one("ft3185_wire_end", at));
    let trailing = [good.clone(), vec![1, 2]].concat();
    assert_eq!(findings(&trailing), one("ft3185_wire_trailing", good.len()));
}

#[test]
fn a_finding_of_the_image_has_the_offset_inside_its_frame() {
    let f = facts();
    let set_mode = ft3185_spec()
        .region("ft3185_image.set_mode")
        .unwrap()
        .offset;
    let pag = ft3185_spec()
        .field("ft3185.set_mode.pag_cdr")
        .unwrap()
        .offset;
    let mut img = image();
    // a stored 0 below a range is "not set" (`unset_value`) and gives no finding; and a wrong model code
    img[set_mode + pag] = 0;
    img[0] = b'X';
    let list = frames(&img, &[32]);
    let bytes = join(&list);
    let file_offset = |local: usize| {
        let mut at = f.start.len();
        for frame in &list {
            let addr = f.number(frame, f.address);
            let n = f.number(frame, f.length) - f.data.offset;
            if (addr..addr + n).contains(&local) {
                return at + 1 + f.data.offset + local - addr;
            }
            at += frame.len();
        }
        panic!("no frame carries {local}");
    };
    let got = findings(&bytes);
    let rule = "ft3185_image_model_code";
    assert!(
        got.iter().any(|g| g.0 == rule && g.1 == file_offset(0)),
        "{rule}: {got:?}"
    );
    assert!(
        !got.iter()
            .any(|g| g.0 == "field_range" && g.1 == file_offset(set_mode + pag)),
        "{got:?}"
    );
    // without the frame that carries the first bytes there is no finding at them
    assert!(!rules(&join(&list[1..])).contains(&"ft3185_image_model_code".to_owned()));
}

#[test]
fn a_memory_finding_keeps_its_document_path() {
    let at = |key: &str| {
        ft3185_spec()
            .region(&format!("ft3185_image.{key}"))
            .unwrap()
            .offset
    };
    let mut img = image();
    img[at("mem_info") + 1] = 0x01;
    img[at("mem_chan") + 16 + 3] = 0xFF;
    let paths: Vec<String> = KIT
        .check(&join(&frames(&img, &[32])))
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.code == "value")
        .filter_map(|f| f.path)
        .collect();
    assert_eq!(paths, ["$.channels[0].tx_power", "$.channels[0].tone"]);
}
