//! Unit tests of the microSD rules (data-free: the files are built here from the codec of `fields.json`).

use super::sd::{check, crc32};
use super::{hex_bytes, CheckOptions, Ctx};

const STEP: usize = 64;

fn codec() -> serde_json::Value {
    Ctx::new()
        .unwrap()
        .spec
        .format("ftx1_sd")
        .unwrap()
        .codec
        .clone()
}

/// The banner of 9 lines.
fn banner(line9: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..8 {
        out.extend([b' '; 62]);
        out.extend(b"\r\n");
    }
    let mut l = line9.as_bytes().to_vec();
    l.resize(62, b' ');
    out.extend(l);
    out.extend(b"\r\n");
    out
}

/// A file from a plain body; `crc_ok` false writes a wrong checksum.
fn file(name: &str, version: u32, plain: &[u8], crc_ok: bool) -> Vec<u8> {
    let c = codec();
    let key = hex_bytes(c["obfuscation"]["key_hex"].as_str().unwrap()).unwrap();
    let body: Vec<u8> = plain
        .iter()
        .enumerate()
        .map(|(i, &p)| p.wrapping_add(key[i % key.len()]))
        .collect();
    let appended = hex_bytes(c["checksum"]["appended_hex"].as_str().unwrap()).unwrap();
    let mut crc = crc32(&[&body, &appended]);
    if !crc_ok {
        crc ^= 1;
    }
    let mut out = banner(&format!("{name}  {version}  {crc:08X}"));
    out.extend(body);
    out
}

fn plain_body(body_type: u32, version: u32, menu: bool) -> Vec<u8> {
    let mut p = vec![0u8; 101_016];
    p[0..4].copy_from_slice(&body_type.to_le_bytes());
    p[4..8].copy_from_slice(&version.to_le_bytes());
    if menu {
        p[4094..4098].copy_from_slice(&[0, 0, 0x10, 0x63]);
    }
    p
}

type Found = Vec<(String, Option<usize>, String)>;

fn run_with(bytes: &[u8], opts: &CheckOptions) -> Found {
    let mut ctx = Ctx::new().unwrap();
    check(&mut ctx, bytes, opts).unwrap();
    ctx.findings
        .into_iter()
        .map(|f| (f.rule, f.offset, f.region))
        .collect()
}

fn run(bytes: &[u8]) -> Found {
    run_with(bytes, &CheckOptions::default())
}

fn rules(f: &Found) -> Vec<&str> {
    f.iter().map(|x| x.0.as_str()).collect()
}

fn memlist() -> Vec<u8> {
    file("MemList", 80, &plain_body(0, 80, false), true)
}

fn menu() -> Vec<u8> {
    file("Menu", 80, &plain_body(1, 80, true), true)
}

#[test]
fn valid_files_report_nothing_that_the_banner_or_body_header_decides() {
    for f in [memlist(), menu()] {
        let found = run(&f);
        let structural = [
            "sd_size",
            "sd_banner_shape",
            "sd_banner_name",
            "sd_banner_version",
            "sd_banner_spacing",
            "sd_banner_blank",
            "sd_crc",
            "sd_kind",
            "sd_body_version",
            "sd_menu_length_field",
        ];
        assert!(
            !found.iter().any(|x| structural.contains(&x.0.as_str())),
            "{found:?}"
        );
    }
}

#[test]
fn size_banner_shape_name_version_and_blank_lines() {
    let ml = memlist();
    assert_eq!(
        run(&ml[..ml.len() - 100]),
        vec![("sd_size".to_owned(), Some(0), "ftx1_sd".to_owned())]
    );
    // blank line text
    let mut b = ml.clone();
    b[100] = b'X';
    let f = run(&b);
    assert_eq!((f[0].0.as_str(), f[0].1), ("sd_banner_blank", Some(100)));
    // line 9 without CR LF, and without three words
    let mut b = ml.clone();
    b[8 * STEP + 62] = b'x';
    assert_eq!(rules(&run(&b)), ["sd_banner_shape"]);
    let mut b = ml.clone();
    b[8 * STEP..8 * STEP + 62].fill(b' ');
    assert_eq!(rules(&run(&b)), ["sd_banner_shape"]);
    // an unknown name ends the check, a different version is one finding
    let b = file("Memlist", 80, &plain_body(0, 80, false), true);
    assert_eq!(
        run(&b),
        vec![(
            "sd_banner_name".to_owned(),
            Some(8 * STEP),
            "ftx1_sd.banner".to_owned()
        )]
    );
    let b = file("MemList", 81, &plain_body(0, 80, false), true);
    let f = run(&b);
    assert_eq!(f[0].0, "sd_banner_version");
    assert_eq!(f[0].1, Some(8 * STEP + "MemList".len() + 2));
}

#[test]
fn spacing_checksum_kind_and_body_version() {
    let ml = memlist();
    // one space between the words: it reads the same, a warning
    let line = String::from_utf8_lossy(&ml[8 * STEP..8 * STEP + 62]).into_owned();
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut b = ml.clone();
    let mut l9 = words.join(" ").into_bytes();
    l9.resize(62, b' ');
    b[8 * STEP..8 * STEP + 62].copy_from_slice(&l9);
    assert_eq!(rules(&run(&b)), ["sd_banner_spacing"]);
    // checksum
    let b = file("MemList", 80, &plain_body(0, 80, false), false);
    assert_eq!(
        run(&b),
        vec![(
            "sd_crc".to_owned(),
            Some(8 * STEP + "MemList".len() + 2 + 2 + 2),
            "ftx1_sd.banner".to_owned()
        )]
    );
    // the banner says Menu, the body says MemList
    let b = file("Menu", 80, &plain_body(0, 80, false), true);
    let f = run(&b);
    assert_eq!((f[0].0.as_str(), f[0].1), ("sd_kind", Some(8 * STEP)));
    // the body version word
    let b = file("MemList", 80, &plain_body(0, 81, false), true);
    let f = run(&b);
    assert_eq!(
        (f[0].0.as_str(), f[0].1),
        ("sd_body_version", Some(576 + 4))
    );
}

#[test]
fn body_ranges_have_file_offsets_behind_the_banner() {
    let s = Ctx::new().unwrap().spec;
    let pad = s.region("ftx1_sd_body.pad").unwrap().offset;
    let mut p = plain_body(0, 80, false);
    p[pad + 3] = 0x5A;
    let f = run(&file("MemList", 80, &p, true));
    assert!(f.contains(&(
        "zero_range_nonzero".to_owned(),
        Some(576 + pad + 3),
        "ftx1_sd_body.pad".to_owned()
    )));
    // an unknown range with its own entry in a Menu file
    let bs = s.region("ftx1_sd_body.band_select").unwrap().offset;
    let mut p = plain_body(1, 80, true);
    p[bs + 2] = 0x21;
    let f = run(&file("Menu", 80, &p, true));
    assert!(f.contains(&(
        "unknown_range_nonzero".to_owned(),
        Some(576 + bs + 2),
        "ftx1_sd_body.band_select".to_owned()
    )));
    // the tuner copy: an image range of kind zero applies inside the copy
    let t = s.region("ftx1_sd_body.tuner").unwrap().offset;
    let mut p = plain_body(1, 80, true);
    p[t + 7] = 9;
    let f = run(&file("Menu", 80, &p, true));
    assert!(f.contains(&(
        "zero_range_nonzero".to_owned(),
        Some(576 + t + 7),
        "ftx1_sd_body.tuner".to_owned()
    )));
}

#[test]
fn menu_length_field_and_prefix() {
    let lf = 4094;
    let mut p = plain_body(1, 80, true);
    p[lf + 2] = 0;
    p[lf + 3] = 0;
    let f = run(&file("Menu", 80, &p, true));
    assert!(f.contains(&(
        "sd_menu_length_field".to_owned(),
        Some(576 + lf),
        "ftx1_sd_body.length_field".to_owned()
    )));
    // 00001063 stands at the position of an older firmware: still a finding (its message names the generation)
    let older = 4084;
    p[older + 2] = 0x10;
    p[older + 3] = 0x63;
    let mut ctx = Ctx::new().unwrap();
    check(
        &mut ctx,
        &file("Menu", 80, &p, true),
        &CheckOptions::default(),
    )
    .unwrap();
    let m = ctx
        .findings
        .iter()
        .find(|f| f.rule == "sd_menu_length_field")
        .unwrap();
    assert!(m.message.contains("firmware"), "{}", m.message);

    // the prefix is compared with the model word of an image, when one is given
    let mut image = vec![0u8; 129_011];
    image[265] = 0x11;
    image[266] = 0x22;
    let mut p = plain_body(1, 80, true);
    p[16] = 0x22;
    p[17] = 0x11;
    let ok = file("Menu", 80, &p, true);
    let opts = CheckOptions {
        image: Some(&image),
    };
    assert!(!rules(&run_with(&ok, &opts)).contains(&"sd_prefix_model_word"));
    p[16] = 0x33;
    let bad = file("Menu", 80, &p, true);
    let f = run_with(&bad, &opts);
    assert!(f.contains(&(
        "sd_prefix_model_word".to_owned(),
        Some(576 + 16),
        "ftx1_sd_body.prefix".to_owned()
    )));
    assert!(
        !rules(&run(&bad)).contains(&"sd_prefix_model_word"),
        "no image, no comparison"
    );
    // an image with no model word is not compared
    image[265] = 0xFF;
    image[266] = 0xFF;
    assert!(!rules(&run_with(
        &bad,
        &CheckOptions {
            image: Some(&image)
        }
    ))
    .contains(&"sd_prefix_model_word"));
}
