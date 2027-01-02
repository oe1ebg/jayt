//! The clone stream (`ft3185_wire`): mutants of the conformance stream give the same result on both paths, and the
//! three set-aside findings of the image inside a stream.

use super::*;

/// The frames of the made-up stream: start, end, and the sent ranges of the image.
pub(super) const START: [u8; 4] = [0x53, 0x03, 0x00, 0x56];
const END: [u8; 3] = [0x45, 0x01, 0x46];
const SENT: [(usize, usize); 2] = [(0, 16), (48, 6308)];

fn frame(addr: usize, data: &[u8]) -> Vec<u8> {
    let mut f = vec![0x54, (data.len() + 3) as u8, (addr >> 8) as u8, addr as u8];
    f.extend_from_slice(data);
    f.push(f.iter().fold(0u8, |a, &b| a.wrapping_add(b)));
    f
}

/// The stream of `image` in frames of 32 data bytes, cut at `cuts` too.
fn stream_of(image: &[u8], cuts: &[usize]) -> Vec<u8> {
    let mut out = START.to_vec();
    for (from, size) in SENT {
        let mut at = from;
        while at < from + size {
            let to = cuts
                .iter()
                .copied()
                .filter(|&c| c > at)
                .fold((at + 32).min(from + size), usize::min);
            out.extend(frame(at, &image[at..to]));
            at = to;
        }
    }
    out.extend(END);
    out
}

/// The stream fixture of `conformance/files`.
fn fixture() -> Vec<u8> {
    pack_files("files")
        .into_iter()
        .find(|f| f.0 == WIRE)
        .expect("the stream fixture")
        .2
}

fn split(stream: &[u8]) -> Vec<Vec<u8>> {
    let mut at = START.len();
    let mut out = Vec::new();
    while stream[at] == 0x54 {
        let n = usize::from(stream[at + 1]) + 2;
        out.push(stream[at..at + n].to_vec());
        at += n;
    }
    out
}

fn join(frames: &[Vec<u8>]) -> Vec<u8> {
    [START.to_vec(), frames.concat(), END.to_vec()].concat()
}

fn reseal(frame: &mut [u8]) {
    let at = frame.len() - 1;
    frame[at] = frame[..at].iter().fold(0u8, |a, &b| a.wrapping_add(b));
}

/// Both comparisons of one mutant, and the identification of the two paths.
fn differences(bytes: &[u8]) -> Option<String> {
    let strict = (
        KIT.detect(bytes).ok().map(|d| d.2.format),
        jayt_core::detect(bytes).ok().map(|d| d.format),
    );
    if strict.0 != strict.1 {
        return Some(format!("detection differs: {strict:?}"));
    }
    let checked = (
        KIT.check(bytes).ok().and_then(|r| r.format),
        format_of(bytes),
    );
    if checked.0 != checked.1 {
        return Some(format!("identification differs: {checked:?}"));
    }
    compare_file("mutant", bytes).or_else(|| findings_difference("mutant", bytes))
}

fn assert_same(mutants: Vec<(String, Vec<u8>)>) {
    let failures: Vec<String> = mutants
        .iter()
        .filter_map(|(name, bytes)| differences(bytes).map(|d| format!("{name}: {d}")))
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {}:\n{}",
        failures.len(),
        mutants.len(),
        failures
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn mutants_for_every_stream_rule_give_the_same_findings() {
    let good = fixture();
    let frames = split(&good);
    let end = good.len() - END.len();
    let with = |extra: Vec<u8>| {
        let mut l = frames.clone();
        l.push(extra);
        join(&l)
    };
    let edit = |i: usize, at: usize, value: u8, seal: bool| {
        let mut l = frames.clone();
        l[i][at] = value;
        if seal {
            reseal(&mut l[i]);
        }
        join(&l)
    };
    let mut reversed = frames.clone();
    reversed.reverse();
    let mut wrong_end = good.clone();
    wrong_end[end + 2] ^= 1;
    let mut wrong_start = good.clone();
    wrong_start[0] ^= 1;
    let mut mutants: Vec<(String, Vec<u8>)> = [
        ("valid", good.clone()),
        ("reversed", join(&reversed)),
        ("start", wrong_start),
        ("kind", edit(1, 0, 0x99, false)),
        ("length below", edit(1, 1, 2, false)),
        ("length long", edit(1, 1, 0xFF, false)),
        ("truncated", good[..end - 5].to_vec()),
        ("checksum", edit(1, 5, 0xEE, false)),
        ("beyond", with(frame(6355, &[0, 0]))),
        ("address range", with(frame(7000, &[0]))),
        ("length range", with(frame(6000, &[0; 40]))),
        ("overlap", with(frames[1].clone())),
        ("never sent", with(frame(16, &[0; 4]))),
        ("coverage", join(&frames[..frames.len() - 1])),
        ("no end", good[..end].to_vec()),
        ("wrong end", wrong_end),
        ("short end", good[..end + 1].to_vec()),
        ("trailing", [good.clone(), vec![0, 1]].concat()),
    ]
    .into_iter()
    .map(|(n, b)| (n.to_owned(), b))
    .collect();
    // single bytes over the frames and the image data, with and without a right checksum
    for i in (0..frames.len()).step_by(7) {
        let len = frames[i].len();
        for at in [0, 1, 2, 3, 4, len / 2, len - 2, len - 1] {
            for seal in [false, true] {
                let value = frames[i][at] ^ 0x5A;
                mutants.push((
                    format!("frame {i} byte {at} {seal}"),
                    edit(i, at, value, seal),
                ));
            }
        }
    }
    assert_same(mutants);
}

#[test]
fn damage_at_every_place_of_a_detection_rule_is_identified_alike() {
    let good = fixture();
    let n = good.len();
    let places = (0..14).chain(n - 3..n);
    let mut mutants = vec![("empty".to_owned(), Vec::new())];
    for at in places {
        let mut changed = good.clone();
        changed[at] ^= 0x5A;
        let mut missing = good.clone();
        missing.remove(at);
        let mut added = good.clone();
        added.insert(at, 0xAA);
        mutants.push((format!("changed {at}"), changed));
        mutants.push((format!("missing {at}"), missing));
        mutants.push((format!("added {at}"), added));
    }
    for len in 1..=8 {
        mutants.push((format!("first {len}"), good[..len].to_vec()));
    }
    mutants.push(("start and end".to_owned(), [&START[..], &END[..]].concat()));
    mutants.push(("image".to_owned(), blank_image()));
    assert_same(mutants);
}

#[test]
fn a_stored_zero_below_a_range_is_not_set_in_a_stream() {
    let at = pag_cdr_offset();
    let mut image = blank_image();
    image[at..at + 2].copy_from_slice(&[0x00, 0x33]);
    image[k2_offset()] = 0x04;
    let bytes = stream_of(&image, &[]);
    let map = ImageMap::of(&bytes);
    let (pag, k2) = (
        map.file_offset(at).unwrap(),
        map.file_offset(k2_offset()).unwrap(),
    );
    assert_ne!((pag, k2), (at, k2_offset()));
    let (kit, core) = offsets_of(&bytes, "value");
    assert!(
        !kit.contains(&pag) && !core.contains(&pag),
        "{kit:?} {core:?}"
    );
    let (kit, core) = offsets_of(&bytes, "known-undecoded");
    // K2: rigpack #414 fixed it at the pin, so neither path has a finding at the byte
    assert!(
        !kit.contains(&k2) && !core.contains(&k2),
        "{kit:?} {core:?}"
    );
    assert_eq!(findings_difference("k1", &bytes), None);
}

#[test]
fn only_the_kit_reports_k3_with_the_elements_in_two_frames() {
    let at = pag_cdr_offset();
    let mut image = blank_image();
    image[at..at + 2].copy_from_slice(&[0x33, 0x33]);
    let bytes = stream_of(&image, &[at + 1]);
    let map = ImageMap::of(&bytes);
    let (first, second) = (
        map.file_offset(at).unwrap(),
        map.file_offset(at + 1).unwrap(),
    );
    assert!(second > first + 1, "the elements are in two frames");
    let (kit, core) = offsets_of(&bytes, "value");
    assert!(kit.contains(&first) && kit.contains(&second), "{kit:?}");
    assert!(core.contains(&first) && !core.contains(&second), "{core:?}");
    assert_eq!(findings_difference("k3", &bytes), None);
}

#[test]
fn a_finding_outside_the_conditions_is_a_difference_in_a_stream() {
    let at = pag_cdr_offset();
    let mut image = blank_image();
    image[at + 1] = 0x33;
    let bytes = stream_of(&image, &[]);
    let map = ImageMap::of(&bytes);
    let pag = map.file_offset(at).unwrap();
    let k2 = map.file_offset(k2_offset()).unwrap();
    let found = |code: &str, offset: usize, message: &str| KitFinding {
        row: (code.into(), "error".into(), Some(offset), "region".into()),
        message: message.into(),
    };
    let zero = "ft3185.set_mode.pag_cdr: 0 is outside its range";
    let spec = ft3185_spec();
    let differs = |f: KitFinding| difference_of(spec, &bytes, &[f], &[]).is_some();
    // K1 is closed: a kit finding for a stored 0 is a difference
    assert!(differs(found("value", pag, zero)));
    // K2 is fixed by the kit (rigpack #414): a finding at its byte is a difference
    assert!(differs(found("known-undecoded", k2, "content")));
    // at the offsets that a linear mapping would give
    assert!(differs(found("value", at, zero)));
    assert!(differs(found("known-undecoded", k2_offset(), "content")));
    // about the length or the address of a frame
    for place in [START.len() + 1, START.len() + 2] {
        assert!(differs(found(
            "value",
            place,
            "ft3185_wire.data_frame.length 0 is outside its range"
        )));
        assert!(differs(found("value", place, zero)));
    }
    // a finding of jayt that the kit lacks
    for code in ["value", "known-undecoded", "structure"] {
        let row: Row = (code.into(), "error".into(), Some(pag), "region".into());
        assert!(difference_of(spec, &bytes, &[], &[row]).is_some());
    }
}
