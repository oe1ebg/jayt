//! Unit tests of the clone-stream rules (data-free: the streams are built here from the frame grammar).

use super::wire::check;
use super::{sum8, Ctx};

fn frame(addr: usize, data: &[u8]) -> Vec<u8> {
    let mut f = vec![0x54, (data.len() + 3) as u8, (addr >> 8) as u8, addr as u8];
    f.extend_from_slice(data);
    f.push(sum8(&f));
    f
}

/// A valid image.
fn image() -> Vec<u8> {
    super::testkit::ft3185_image()
}

fn plan() -> Vec<(usize, usize)> {
    let mut p = vec![(0, 16)];
    let mut a = 48;
    while a < 6356 {
        let n = 32.min(6356 - a);
        p.push((a, n));
        a += n;
    }
    p
}

fn stream(img: &[u8], plan: &[(usize, usize)]) -> Vec<u8> {
    let mut out = vec![0x53, 0x03, 0x00, 0x56];
    for &(a, n) in plan {
        out.extend(frame(a, &img[a..a + n]));
    }
    out.extend([0x45, 0x01, 0x46]);
    out
}

type Found = Vec<(String, Option<usize>)>;

fn run(bytes: &[u8]) -> Found {
    let mut ctx = Ctx::new().unwrap();
    check(&mut ctx, bytes).unwrap();
    ctx.findings
        .into_iter()
        .map(|f| (f.rule, f.offset))
        .collect()
}

fn rules(found: &Found) -> Vec<&str> {
    found.iter().map(|(r, _)| r.as_str()).collect()
}

fn one(rule: &str, at: usize) -> Found {
    vec![(rule.to_owned(), Some(at))]
}

#[test]
fn a_valid_stream_reports_nothing_and_any_frame_sizes_tile() {
    let img = image();
    assert!(run(&stream(&img, &plan())).is_empty());
    let mut mixed = vec![(0, 16)];
    let mut a = 48;
    for n in [5usize, 7, 24, 32].iter().cycle() {
        if a >= 6356 {
            break;
        }
        let n = (*n).min(6356 - a);
        mixed.push((a, n));
        a += n;
    }
    assert!(run(&stream(&img, &mixed)).is_empty());
}

#[test]
fn start_frame_kind_and_truncation_end_the_check() {
    let img = image();
    let good = stream(&img, &plan());
    let mut bad = good.clone();
    bad[0] = 0x52;
    assert_eq!(run(&bad), one("ft3185_wire_start", 0));
    assert_eq!(run(&[0x53]), one("ft3185_wire_start", 0));
    // the first frame is 4 + 16 + 1 bytes long; the next one begins at 4 + 21
    let mut kind = good.clone();
    kind[4 + 21] = 0x55;
    assert_eq!(run(&kind), one("ft3185_wire_parse", 4 + 21));
    let cut = good[..good.len() - 20].to_vec();
    assert_eq!(rules(&run(&cut)), ["ft3185_wire_parse"]);
    // a length below 3, and a frame cut right after its kind byte
    let mut short = vec![0x53, 0x03, 0x00, 0x56, 0x54, 0x02];
    assert_eq!(rules(&run(&short)), ["ft3185_wire_parse"]);
    short.truncate(5);
    assert_eq!(rules(&run(&short)), ["ft3185_wire_parse"]);
}

#[test]
fn frame_checksum_range_overlap_and_never_sent() {
    let img = image();
    let good = stream(&img, &plan());
    let mut bad = good.clone();
    let last_of_first = 4 + 21 - 1;
    bad[last_of_first] ^= 1;
    assert_eq!(run(&bad), one("ft3185_wire_frame_checksum", last_of_first));

    let end = good.len() - 3;
    let with = |extra: Vec<u8>| {
        let mut v = good[..end].to_vec();
        v.extend(extra);
        v.extend([0x45, 0x01, 0x46]);
        v
    };
    let beyond = run(&with(frame(6350, &[0; 10])));
    assert!(rules(&beyond).contains(&"ft3185_wire_frame_range"));
    assert_eq!(
        run(&with(frame(48, &img[48..80]))),
        one("ft3185_wire_overlap", end)
    );
    assert_eq!(
        run(&with(frame(16, &[0; 32]))),
        one("ft3185_wire_never_sent", end)
    );
    // an address above the image is a field_range finding too
    let high = run(&with(frame(7000, &[0; 4])));
    assert!(
        rules(&high).contains(&"field_range") && rules(&high).contains(&"ft3185_wire_frame_range")
    );
    // more than 32 data bytes in a frame: the length leaves its range
    let long = run(&with(frame(48, &[0; 40])));
    assert!(rules(&long).contains(&"field_range"));
}

#[test]
fn coverage_end_frame_and_trailing_bytes() {
    let img = image();
    let p = plan();
    let missing = stream(&img, &p[..10]);
    assert_eq!(
        run(&missing),
        one("ft3185_wire_coverage", missing.len() - 3)
    );
    let good = stream(&img, &p);
    let mut no_end = good[..good.len() - 3].to_vec();
    assert_eq!(run(&no_end), one("ft3185_wire_end", no_end.len()));
    no_end.extend([0x45, 0x01, 0x47]);
    assert_eq!(run(&no_end), one("ft3185_wire_end", good.len() - 3));
    no_end.truncate(good.len() - 1); // an end frame cut short
    assert_eq!(rules(&run(&no_end)), ["ft3185_wire_end"]);
    let mut trail = good.clone();
    trail.extend([1, 2, 3]);
    assert_eq!(run(&trail), one("ft3185_wire_trailing", good.len()));
}

#[test]
fn image_rules_report_offsets_inside_the_frames() {
    let mut img = image();
    img[3] = b'9';
    assert_eq!(
        run(&stream(&img, &plan())),
        one("ft3185_image_model_code", 8)
    );
    let mut img = image();
    img[4229 + 5] = 0x5A; // reserved_1085, kind zero
    let bytes = stream(&img, &plan());
    let found = run(&bytes);
    assert_eq!(rules(&found), ["zero_range_nonzero"]);
    assert_eq!(bytes[found[0].1.unwrap()], 0x5A);
}
