//! Unit tests of the bare-image rules and of the generic byte accounting on an FT-3185 image (data-free).

use super::ft3185::{check_ftx1_image, check_image};
use super::Ctx;

fn image() -> Vec<u8> {
    super::testkit::ft3185_image()
}

type Found = Vec<(String, Option<usize>, String)>;

fn run(bytes: &[u8]) -> Found {
    let mut ctx = Ctx::new().unwrap();
    check_image(&mut ctx, bytes).unwrap();
    ctx.findings
        .into_iter()
        .map(|f| (f.rule, f.offset, f.region))
        .collect()
}

fn one(rule: &str, at: usize, region: &str) -> Found {
    vec![(rule.to_owned(), Some(at), region.to_owned())]
}

#[test]
fn a_valid_image_reports_nothing() {
    assert!(run(&image()).is_empty());
}

#[test]
fn size_ends_the_check_and_the_model_code_is_one_finding() {
    let mut short = image();
    short.truncate(100);
    assert_eq!(run(&short), one("ft3185_image_size", 0, "ft3185_image"));
    let mut long = image();
    long.push(0);
    assert_eq!(run(&long).len(), 1);
    let mut bad = image();
    bad[3] = b'9';
    assert_eq!(
        run(&bad),
        one("ft3185_image_model_code", 0, "ft3185_image.header")
    );
}

#[test]
fn ranges_and_field_ranges_are_found_with_paths() {
    let s = Ctx::new().unwrap().spec;
    let off = |r: &str| s.region(r).unwrap().offset;
    let mut img = image();
    img[off("ft3185_image.reserved_1085") + 5] = 0x5A;
    img[off("ft3185_image.backup_b") + 3] = 0x21;
    img[off("ft3185_image.pmg") + 81] = 6; // PMG count 6, range 0 to 5
    let mut ctx = Ctx::new().unwrap();
    check_image(&mut ctx, &img).unwrap();
    let by_rule = |r: &str| ctx.findings.iter().find(|f| f.rule == r).unwrap();
    assert_eq!(
        by_rule("zero_range_nonzero").offset,
        Some(off("ft3185_image.reserved_1085") + 5)
    );
    assert_eq!(
        by_rule("unknown_range_nonzero").region,
        "ft3185_image.backup_b"
    );
    assert_eq!(by_rule("field_range").path.as_deref(), Some("$.pmg.count"));
}

#[test]
fn an_unknown_range_is_quiet_for_the_content_seen_and_a_warning_for_any_other() {
    let s = Ctx::new().unwrap().spec;
    let h = s.region("ft3185_image.header_reserved").unwrap().offset;
    let mut img = image();
    img[h..h + 9].copy_from_slice(&[0x46, 0x54, 0x2d, 0x33, 0x31, 0x38, 0x35, 0, 0]);
    assert!(run(&img).is_empty());
    img[h + 1] = b'X';
    assert_eq!(
        run(&img),
        one("unknown_range_nonzero", h, "ft3185_image.header_reserved")
    );
}

#[test]
fn an_unused_slot_is_never_reported_and_a_used_one_is() {
    let s = Ctx::new().unwrap().spec;
    let off = |r: &str| s.region(r).unwrap().offset;
    let tone = s
        .fields
        .iter()
        .find(|f| f.key == "ft3185.channel_record.tone_mode")
        .unwrap();
    let mut img = image();
    let power = s
        .fields
        .iter()
        .find(|f| f.key == "ft3185.channel_record.tx_power")
        .unwrap();
    img[off("ft3185_image.mem_chan") + tone.offset] = 0x0F;
    assert!(run(&img).is_empty(), "slot 0 is unused");
    img[off("ft3185_image.mem_chan") + power.offset] |= 0x80; // a valid TX power, so only the tone is wrong
    img[off("ft3185_image.mem_info")] = 1; // the Used bit
    let mut ctx = Ctx::new().unwrap();
    check_image(&mut ctx, &img).unwrap();
    assert_eq!(ctx.findings.len(), 1);
    assert_eq!(ctx.findings[0].rule, "enum_member");
    assert_eq!(ctx.findings[0].path.as_deref(), Some("$.channels[0].tone"));
}

#[test]
fn a_bare_ftx1_image_gets_the_generic_rules() {
    let mut ctx = Ctx::new().unwrap();
    let mut img = vec![0u8; 129_011];
    let tuner = ctx.spec.region("ftx1_image.tuner").unwrap().offset;
    img[tuner + 1] = 7;
    check_ftx1_image(&mut ctx, &img).unwrap();
    assert!(ctx
        .findings
        .iter()
        .any(|f| f.rule == "zero_range_nonzero" && f.offset == Some(tuner + 1)));
    assert!(check_ftx1_image(&mut Ctx::new().unwrap(), &[0; 5]).is_err());
}

#[test]
fn a_binary_image_that_starts_with_an_opening_brace_is_checked_as_a_file() {
    // detection is by size and content; a first byte of 0x7B must not send the file to the JSON path
    let mut img = vec![0u8; 129_011];
    img[0] = b'{';
    let report = super::check_report(&img).expect("checked as a bare FTX-1 image");
    assert_eq!(report.format.as_deref(), Some("ftx1_image"));
    // text that is not a JSON object is no document either: it is identified (and rejected) as a file
    assert!(super::check_report(b"{ not json").is_err());
}
