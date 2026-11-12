//! Unit tier for the protocol gate: data-free proof that a frame outside the approved lists never reaches a transport.
//! Port of `tools/tests/test_protocol_gate.py` and `test_protocol_gate_branches.py`: the same cases, the same
//! expectations. The expectations are written out independently of the module (and from the fact sheet of the approved
//! lists); the gate itself reads only `spec/dictionary/protocol_<radio>.json`.
//!
//! Not ported because the type system rules them out: `test_only_bytes_and_bytearray` (a frame is `&[u8]`) and the
//! `Link` tests (the core owns no transport; the transport layer calls `Gate::check`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::{json, Value};

use super::*;

// ---- fixtures ------------------------------------------------------------------------------------------------------

fn proto() -> &'static Value {
    &spec().unwrap().protocol_ftx1
}

fn proto3() -> &'static Value {
    &spec().unwrap().protocol_ft3185
}

fn menu() -> &'static Value {
    &spec().unwrap().menu_ftx1
}

fn set(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|k| (*k).to_owned()).collect()
}

fn all_opt() -> BTreeSet<String> {
    proto()["opt_ins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["key"].as_str().unwrap().to_owned())
        .collect()
}

fn none() -> BTreeSet<String> {
    BTreeSet::new()
}
fn cat() -> BTreeSet<String> {
    set(&["cat_settings"])
}
fn p105() -> BTreeSet<String> {
    set(&["p105"])
}
fn rt_extra() -> BTreeSet<String> {
    set(&["rt_extra"])
}
fn link() -> BTreeSet<String> {
    set(&["link_change"])
}
fn union(sets: &[BTreeSet<String>]) -> BTreeSet<String> {
    sets.iter().flatten().cloned().collect()
}

fn entry(list: &str, id: &str) -> &'static Value {
    proto()[list]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == id)
        .unwrap()
}

fn key_set_of(list: &str, id: &str) -> HashSet<String> {
    entry(list, id)["match"]["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap().to_owned())
        .collect()
}

/// Every gate of the FTX-1: both paths, every combination of opt-ins (as the Python fixture `gates`).
fn gates() -> &'static HashMap<(Path, BTreeSet<String>), Gate> {
    static G: OnceLock<HashMap<(Path, BTreeSet<String>), Gate>> = OnceLock::new();
    G.get_or_init(|| {
        let keys: Vec<String> = all_opt().into_iter().collect();
        let mut out = HashMap::new();
        for path in [Path::Read, Path::Write] {
            for mask in 0..(1u32 << keys.len()) {
                let combo: BTreeSet<String> = keys
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask >> i & 1 == 1)
                    .map(|(_, k)| k.clone())
                    .collect();
                out.insert(
                    (path, combo.clone()),
                    Gate::load("ftx1", path, &combo, None).unwrap(),
                );
            }
        }
        out
    })
}

fn g(path: Path, opts: &BTreeSet<String>) -> &'static Gate {
    &gates()[&(path, opts.clone())]
}

fn admitted(gate: &Gate, frame: &[u8]) -> Option<String> {
    gate.check(frame).ok()
}

// ---- frame helpers (independent of the frame codecs) -----------------------------------------------------------------

fn keyed(cmd: &[u8], key: u8, payload: &[u8]) -> Vec<u8> {
    let mut body = cmd.to_vec();
    body.push(key);
    body.extend(payload.iter().map(|b| b.wrapping_add(key)));
    let sum = body.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    body.push(sum);
    body.push(b';');
    body
}

fn a0r(addr: u32, n: u16, key: u8) -> Vec<u8> {
    let mut p = addr.to_be_bytes()[1..].to_vec();
    p.extend(n.to_be_bytes());
    keyed(b"A0R", key, &p)
}

fn a0w_with(addr: u32, data: &[u8], key: u8, padded: bool, header: &[u8]) -> Vec<u8> {
    let mut p = addr.to_be_bytes()[1..].to_vec();
    p.extend((data.len() as u16).to_be_bytes());
    p.extend(data);
    if padded {
        p.extend(vec![0; 1024 - data.len()]);
    }
    keyed(header, key, &p)
}

fn a0w(addr: u32, data: &[u8]) -> Vec<u8> {
    a0w_with(addr, data, 0x31, true, b"A0W")
}

fn ex(key: &str, value: &[u8]) -> Vec<u8> {
    let mut out = format!("EX{};", key.replace('-', "")).into_bytes();
    out.pop();
    out.extend(value);
    out.push(b';');
    out
}

fn exs(key: &str, value: &str) -> Vec<u8> {
    ex(key, &lat(value))
}

fn lat(s: &str) -> Vec<u8> {
    s.chars().map(|c| c as u8).collect()
}

fn hexb(s: &str) -> Vec<u8> {
    s.split_whitespace()
        .map(|p| u8::from_str_radix(p, 16).unwrap())
        .collect()
}

// ---- independent derivation of the item rules from the menu -------------------------------------------------------

fn menu_items() -> Vec<&'static Value> {
    ["items", "vendor_items"]
        .iter()
        .flat_map(|l| menu()[*l].as_array().unwrap().iter())
        .collect()
}

fn radio_key(it: &Value) -> String {
    if let Some(k) = it["radio"]["key"].as_str() {
        return k.to_owned();
    }
    if it["numbering"]["radio"] == "program_key" {
        return it["numbering"]["program_key"].as_str().unwrap().to_owned();
    }
    it["key"].as_str().unwrap().to_owned()
}

fn radio_width(it: &Value) -> Option<usize> {
    if let Some(w) = it["radio"]["cat_width"].as_u64() {
        return Some(w as usize);
    }
    if let Some(d) = it.get("digits") {
        return d.as_u64().map(|d| d as usize);
    }
    (it["value"]["type"] == "text")
        .then(|| it["value"]["chars"].as_u64().map(|c| c as usize))
        .flatten()
}

fn item_by_key() -> HashMap<String, &'static Value> {
    menu_items()
        .into_iter()
        .map(|it| (radio_key(it), it))
        .collect()
}

// ---- read path: the fact-sheet lists ---------------------------------------------------------------------------------

#[test]
fn read_allowed_forms() {
    let gate = g(Path::Read, &none());
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (b"ID;".to_vec(), "R1"),
        (b"VE0;".to_vec(), "R2"),
        (b"VE3;".to_vec(), "R2"),
        (b"VE5;".to_vec(), "R2"),
        (hexb("41 31 72 3b"), "R3"),
        (hexb("41 32 73 3b"), "R3"),
        (exs("01-02-03", ""), "R5"),
        (a0r(0, 1024, 0x30), "R4"),
        (a0r(0x70D6, 1024, 0xEE), "R4"),
        (a0r(0x1F400, 1024, 0x30), "R4"),
        (a0r(0x1F7FF, 1, 0x30), "R4"),
        (a0r(0x1F800 - 1024, 1024, 0), "R4"),
        (a0r(5, 1, 0xFF), "R4"),
    ];
    for (frame, id) in cases {
        assert_eq!(gate.check(&frame).as_deref(), Ok(id), "{frame:?}");
    }
    // byte-exact example of the fact sheet
    assert_eq!(a0r(0, 1024, 0x30), hexb("41 30 52 30 30 30 30 34 30 e7 3b"));
}

#[test]
fn read_refused_forms() {
    let a = |k: u32, n: u16| a0r(k, n, 0x30);
    let full = a0r(0, 1024, 0x30);
    let mut refused: Vec<Vec<u8>> = [
        &b""[..],
        b"ID",
        b"ID0;",
        b"IDX;",
        b"VE;",
        b"VE6;",
        b"VE0 ;",
        b"VE0;;",
        b"ID;ID;",
        b"PS0;",
        b"PS1;",
        b"PS9;",
        b"PS;",
        b"FA014250000;",
        b"FA;",
        b"MR001;",
        b"MW001;",
        b"MT001;",
        b"TX1;",
        b"DGDP;",
        b"EX0102031;",
        b"EX010203-05;",
        b"EX01020;",
        b"EX0102;",
        b"EX010203",
        b"ex010203;",
        b"A1;",
        b"A2;",
        b"A1\x00;",
        b"A2\x72;",
        b"A0W",
        b"A0R",
        b"A0R;",
        b"ID;\n",
        b"\nID;",
        b"ID; ",
        b"id;",
        b"VE0;\x00",
        b"EX010203;;",
        b"EX010203;ID;",
        b"EX01020\xb2;",
    ]
    .iter()
    .map(|f| f.to_vec())
    .collect();
    refused.push(hexb("41 31 72 00"));
    refused.push(hexb("41 31 72 3b 3b"));
    refused.push(hexb("41 31 72 3b 00"));
    refused.push(a0w(0x70D6, &[0; 5]));
    refused.push(a0w_with(0x70D6, &[0; 5], 0x31, false, b"A0W"));
    refused.extend([
        a(0x1F800, 1),
        a(0x1F7FF, 2),
        a(0, 1025),
        a(0, 0),
        a(0x1F400, 1025),
        a(0xFFFFFF, 1),
    ]);
    refused.push([full.clone(), b"ID;".to_vec()].concat());
    refused.push(full[..full.len() - 1].to_vec());
    refused.push([&full[..full.len() - 1], b"X"].concat());
    refused.push([&[0x41, 0x30, 0x52][..], &full[3..full.len() - 2], b"\x00;"].concat());
    let mut bcc = full[..full.len() - 2].to_vec();
    bcc.extend([full[full.len() - 2].wrapping_add(1), 0x3B]);
    refused.push(bcc);
    let one = a(0, 1);
    refused.push([b"A0r".to_vec(), one[3..].to_vec()].concat());
    refused.push([one.clone(), vec![0]].concat());
    refused.push([&one[..one.len() - 1], &[0u8][..]].concat());
    refused.push([one.clone(), one.clone()].concat());
    let valid_write = a0w(0x70D6, &[0; 5]);
    for (path, opts) in [
        (Path::Read, none()),
        (Path::Read, all_opt()),
        (Path::Write, none()),
        (Path::Write, all_opt()),
    ] {
        // the write path admits PS9; and the write forms; everything else in this list is refused on every path
        for frame in &refused {
            if path == Path::Write
                && (frame == b"PS9;" || frame == &valid_write || frame == b"EX010203-05;")
            {
                continue;
            }
            assert_eq!(admitted(g(path, &opts), frame), None, "{path} {frame:?}");
        }
    }
}

#[test]
fn p105_reads() {
    let key = |k: usize| format!("05-{:02}-{:02}", k / 100, k % 100);
    for opts in [
        none(),
        cat(),
        link(),
        rt_extra(),
        union(&[cat(), link(), rt_extra()]),
    ] {
        let gate = g(Path::Read, &opts);
        assert!((0..10000).all(|k| admitted(gate, &exs(&key(k), "")).is_none()));
    }
    let gate = g(Path::Read, &p105());
    let got: Vec<String> = (0..10000)
        .filter(|&k| admitted(gate, &exs(&key(k), "")).is_some())
        .map(|k| format!("05{:04}", k))
        .collect();
    let ten = [
        "050101", "050102", "050103", "050104", "050105", "050106", "050107", "050201", "050202",
        "050203",
    ];
    assert_eq!(got, ten);
    let dashed = |k: &str| format!("05-{}-{}", &k[2..4], &k[4..6]);
    assert!(ten
        .iter()
        .all(|k| admitted(gate, &exs(&dashed(k), "")).as_deref() == Some("R7")));
    let r7 = key_set_of("read_allowlist", "R7");
    assert_eq!(r7, ten.iter().map(|k| dashed(k)).collect::<HashSet<_>>());
    for k in [
        "050301", "050401", "050501", "050601", "050602", "050603", "050701", "050108", "050204",
        "050502",
    ] {
        assert_eq!(admitted(gate, &exs(&dashed(k), "")), None);
    }
}

#[test]
fn p105_never_on_write_path() {
    for ((path, _), gate) in gates() {
        if *path != Path::Write {
            continue;
        }
        assert_eq!(admitted(gate, &exs("05-01-01", "")), None);
        assert_eq!(admitted(gate, &exs("05-02-03", "")), None);
    }
    let gate = g(Path::Write, &all_opt());
    assert!((0..10000).all(|k| admitted(
        gate,
        &exs(&format!("05-{:02}-{:02}", k / 100, k % 100), "")
    )
    .is_none()));
}

#[test]
fn every_ex05_set_refused_on_every_path_and_combo() {
    let key = |k: usize| format!("05-{:02}-{:02}", k / 100, k % 100);
    for path in [Path::Read, Path::Write] {
        let gate = g(path, &all_opt());
        for k in 0..10000 {
            for value in ["1", "+010", "A", "0"] {
                assert_eq!(
                    admitted(gate, &exs(&key(k), value)),
                    None,
                    "{path} {}",
                    key(k)
                );
            }
        }
    }
    let ten = [
        101, 102, 103, 104, 105, 106, 107, 201, 202, 203, 301, 401, 501, 601, 602, 603, 701,
    ];
    let sample: Vec<usize> = (0..10000).step_by(37).chain(ten).collect();
    for ((path, opts), gate) in gates() {
        for &k in &sample {
            for value in ["1", "+010", "ABC"] {
                assert_eq!(
                    admitted(gate, &exs(&key(k), value)),
                    None,
                    "{path} {opts:?} {}",
                    key(k)
                );
            }
        }
    }
}

#[test]
fn manual_key_variants_refused() {
    let r5 = key_set_of("read_allowlist", "R5");
    let w3 = key_set_of("write_set", "W3");
    let mut manual = vec!["06-01-09".to_owned(), "08-04-07".to_owned()];
    manual.extend((1..10).map(|i| format!("08-06-{i:02}")));
    for k in &manual {
        assert!(!r5.contains(k) && !w3.contains(k));
        for gate in gates().values() {
            assert_eq!(admitted(gate, &exs(k, "")), None, "{k}");
            for v in ["1", "ABC", "000001"] {
                assert_eq!(admitted(gate, &exs(k, v)), None, "{k} {v}");
            }
        }
    }
    // the radio's own keys are admitted as reads, and their set forms only with a valid value
    let mut own = vec!["06-01-06".to_owned(), "08-04-05".to_owned()];
    own.extend((1..10).map(|i| format!("08-05-{i:02}")));
    for k in &own {
        assert_eq!(
            admitted(g(Path::Read, &none()), &exs(k, "")).as_deref(),
            Some("R5")
        );
        assert_eq!(admitted(g(Path::Read, &all_opt()), &exs(k, "ABC")), None);
        assert_eq!(admitted(g(Path::Write, &all_opt()), &exs(k, "AB;C")), None);
    }
}

#[test]
fn read_key_set_equals_the_menu_derivation() {
    // R5: items with a value and a radio width, radio key, no P1 05
    let mut derived = HashSet::new();
    for it in menu_items() {
        let k = radio_key(it);
        let v = it.get("value").filter(|v| v.is_object());
        let Some(v) = v else { continue };
        if k.starts_with("05-") || v["type"] == "unspecified" || radio_width(it).is_none() {
            continue;
        }
        derived.insert(k);
    }
    let r5 = key_set_of("read_allowlist", "R5");
    assert_eq!(r5, derived);
    assert_eq!(r5.len(), 402);
    // W3: the items RT sends, radio key, no P1 05
    let w3_derived: HashSet<String> = menu_items()
        .into_iter()
        .filter(|it| {
            it["programs"]["sent_by"]
                .as_array()
                .is_some_and(|a| a.iter().any(|s| s == "rt"))
        })
        .map(radio_key)
        .filter(|k| !k.starts_with("05-"))
        .collect();
    let w3 = key_set_of("write_set", "W3");
    assert_eq!(w3, w3_derived);
    assert_eq!(w3.len(), 384);
    assert!(!r5.iter().chain(&w3).any(|k| k.starts_with("05-")));
    // every writable item can also be read back, bar none seen
    assert!(w3.iter().all(|k| r5.contains(k) || k == "03-01-05"));
    let keys: Vec<String> = menu_items().into_iter().map(radio_key).collect();
    let unique: HashSet<&String> = keys.iter().collect();
    assert_eq!(keys.len(), unique.len(), "a radio key names one item");
}

#[test]
fn every_read_key_is_admitted_and_nothing_else_in_the_key_space() {
    let gate = g(Path::Read, &none());
    let r5 = key_set_of("read_allowlist", "R5");
    let mut got = HashSet::new();
    for a in 0..13 {
        for b in 0..10 {
            for c in 0..40 {
                let k = format!("{a:02}-{b:02}-{c:02}");
                if admitted(gate, &exs(&k, "")).is_some() {
                    got.insert(k);
                }
            }
        }
    }
    let expected: HashSet<String> = r5
        .iter()
        .filter(|k| {
            k[..2].parse::<u32>().unwrap() < 13
                && k[3..5].parse::<u32>().unwrap() < 10
                && k[6..].parse::<u32>().unwrap() < 40
        })
        .cloned()
        .collect();
    assert_eq!(got, expected);
}

// ---- write path: A0W -------------------------------------------------------------------------------------------------

fn patterned(addr: u32, n: usize) -> Vec<u8> {
    (0..n).map(|i| (addr as usize + i) as u8).collect()
}

#[test]
fn block_write() {
    let gate = g(Path::Write, &none());
    let ok: [(u32, usize); 9] = [
        (0x70D6, 1024),
        (0x70D6, 1),
        (0x28C0, 445),
        (0x1F7F3 - 1024, 1024),
        (0x1F7F3 - 1, 1),
        (0x2079, 1024),
        (0x2A7D, 448),
        (0x2A7D, 1),
        (0x2C3D - 1, 1),
    ];
    for (addr, n) in ok {
        let data = patterned(addr, n);
        assert_eq!(
            gate.check(&a0w(addr, &data)).as_deref(),
            Ok("W1"),
            "{addr:x} {n}"
        );
        assert_eq!(
            gate.check(&a0w_with(addr, &data, 0xFF, true, b"A0W"))
                .as_deref(),
            Ok("W1")
        );
        assert_eq!(a0w(addr, &data).len(), 1035);
    }
    let long = {
        let mut p = 0x70D6u32.to_be_bytes()[1..].to_vec();
        p.extend(1025u16.to_be_bytes());
        p.extend(vec![0; 1024]);
        keyed(b"A0W", 0x31, &p)
    };
    let dirty = {
        let mut p = 0x70D6u32.to_be_bytes()[1..].to_vec();
        p.extend(5u16.to_be_bytes());
        p.extend([0; 5]);
        p.push(1);
        p.extend(vec![0; 1018]);
        keyed(b"A0W", 0x31, &p)
    };
    let mut flipped = a0w(0x70D6, &[0; 5]);
    let n = flipped.len();
    flipped[n - 2] ^= 1;
    let good = a0w(0x70D6, &[0; 5]);
    let bad: Vec<(&str, Vec<u8>)> = vec![
        ("start of image", a0w(0x0000, &[0; 16])),
        ("between regions", a0w(0x32B1, &[0; 16])),
        ("before MEM-CH", a0w(0x70D6 - 1, &[0; 2])),
        ("crossing image end", a0w(0x1F7F0, &[0; 16])),
        ("past image end", a0w(0x1F7F3, &[0; 1])),
        ("straddles two adjacent regions", a0w(0x28C0 - 10, &[0; 20])),
        ("straddles HOME/PMG", a0w(0x2A7D - 1, &[0; 2])),
        ("straddles into the gap", a0w(0x2C3D - 1, &[0; 2])),
        ("zero length", a0w(0x70D6, b"")),
        ("too long", long),
        ("unpadded", a0w_with(0x70D6, &[0; 5], 0x31, false, b"A0W")),
        ("non-zero padding", dirty),
        ("ack-sized", keyed(b"A0W", 0x31, &[6])),
        ("read header", a0w_with(0x70D6, &[0; 5], 0x31, true, b"A0R")),
        (
            "other header",
            a0w_with(0x70D6, &[0; 5], 0x31, true, b"A1W"),
        ),
        ("flipped BCC", flipped),
        ("no terminator", good[..good.len() - 1].to_vec()),
        ("trailing byte", [good.clone(), vec![0]].concat()),
        ("two frames", [good.clone(), good.clone()].concat()),
    ];
    for (name, frame) in &bad {
        for opts in [none(), all_opt()] {
            assert_eq!(admitted(g(Path::Write, &opts), frame), None, "{name}");
        }
        assert_eq!(admitted(g(Path::Read, &all_opt()), frame), None, "{name}");
    }
}

#[test]
fn block_write_never_on_read_path() {
    for opts in [none(), all_opt()] {
        assert_eq!(admitted(g(Path::Read, &opts), &a0w(0x70D6, &[0; 5])), None);
    }
}

#[test]
fn rt_extra_ranges_only_with_the_opt_in() {
    for (addr, n) in [
        (0x205Bu32, 0x2079 - 0x205B),
        (0x205B, 1),
        (0x2C3D, 0x2CC0 - 0x2C3D),
        (0x2CC0 - 1, 1),
    ] {
        let frame = a0w(addr, &vec![0; n as usize]);
        for opts in [none(), cat(), p105(), link()] {
            assert_eq!(
                admitted(g(Path::Write, &opts), &frame),
                None,
                "{addr:x} {n}"
            );
        }
        for opts in [rt_extra(), all_opt()] {
            assert_eq!(g(Path::Write, &opts).check(&frame).as_deref(), Ok("W1"));
        }
        assert_eq!(admitted(g(Path::Read, &all_opt()), &frame), None);
    }
    // still outside even with the opt-in
    for (addr, n) in [(0x205Bu32 - 1, 2usize), (0x2CC0 - 1, 2), (0x2079 - 1, 2)] {
        assert_eq!(
            admitted(g(Path::Write, &all_opt()), &a0w(addr, &vec![0; n])),
            None,
            "{addr:x}"
        );
    }
}

// ---- write path: PS9 and the rest ----------------------------------------------------------------------------------

#[test]
fn power_command() {
    assert_eq!(g(Path::Write, &none()).check(b"PS9;").as_deref(), Ok("W2"));
    assert_eq!(
        g(Path::Write, &all_opt()).check(b"PS9;").as_deref(),
        Ok("W2")
    );
    for opts in [none(), all_opt()] {
        assert_eq!(admitted(g(Path::Read, &opts), b"PS9;"), None);
    }
    for f in [
        &b"PS0;"[..],
        b"PS1;",
        b"PS;",
        b"PS9",
        b"PS9;;",
        b"PS99;",
        b"ps9;",
        b"PS9; ",
        b" PS9;",
        b"PS9;\n",
        b"PS8;",
    ] {
        for opts in [none(), all_opt()] {
            assert_eq!(admitted(g(Path::Write, &opts), f), None, "{f:?}");
        }
    }
}

#[test]
fn refused_commands_on_every_path() {
    let frames: Vec<&[u8]> = vec![
        b"TX1;",
        b"TX0;",
        b"TX;",
        b"MX1;",
        b"MW001;",
        b"MT001;",
        b"MR001;",
        b"FA014250000;",
        b"FB014250000;",
        b"AC002;",
        b"BI1;",
        b"KY1;",
        b"KYabc;",
        b"DGDP;",
        b"PS0;",
        b"PS1;",
        b"FS1;",
        b"UP;",
        b"DN;",
        b"BS1;",
        b"AS1;",
        b"AV1;",
        b"BY;",
        b"EK1;",
        b"RC;",
        b"RD;",
        b"RS;",
        b"RT1;",
        b"RU;",
        b"XT1;",
        b"PR10;",
        b"PR11;",
        b"VX1;",
        b"PL000;",
        b"EX0501011;",
        b"EX9999991;",
        b"EX0000001;",
        b"EX1101021;",
    ];
    for gate in gates().values() {
        for f in &frames {
            assert_eq!(admitted(gate, f), None, "{} {f:?}", gate.path);
        }
    }
}

// ---- CAT settings --------------------------------------------------------------------------------------------------

const CAT_READS: [&str; 22] = [
    "DA;", "PL;", "PR1;", "AO;", "KM1;", "KM2;", "KM3;", "KM4;", "KM5;", "KR;", "KS;", "KP;",
    "SD;", "SS00;", "SS01;", "SS02;", "SS03;", "SS05;", "SS06;", "VX;", "VG;", "VD;",
];

fn cat_sets() -> Vec<String> {
    let mut v: Vec<String> = [
        "DA00101810;",
        "DA00000020;",
        "PL001;",
        "PL100;",
        "AO100;",
        "AO001;",
        "KR0;",
        "KR1;",
        "KS004;",
        "KS060;",
        "KS020;",
        "KP00;",
        "KP75;",
        "KP40;",
        "SD00;",
        "SD33;",
        "SD04;",
        "SS0050000;",
        "SS0140000;",
        "SS0210000;",
        "SS03A0000;",
        "SS0590000;",
        "SS06A0000;",
        "SS0620000;",
        "VX0;",
        "VG000;",
        "VG050;",
        "VG100;",
        "VD08;",
        "VD33;",
        "KM1N0CALL;",
        "KM4 some text;",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    v.push(format!("KM5{};", "x".repeat(50)));
    v
}

fn cat_sets_refused() -> Vec<String> {
    let mut v: Vec<String> = [
        "PR10;",
        "PR11;",
        "PR1;;",
        "PR12;",
        "VX1;",
        "PL000;",
        "PL101;",
        "AO000;",
        "AO101;",
        "KR2;",
        "KS003;",
        "KS061;",
        "KP76;",
        "SD34;",
        "DA0010;",
        "DA00210000;",
        "DA00001021;",
        "SS04;",
        "SS0400000;",
        "SS0450000;",
        "SS0700000;",
        "SS04+0050;",
        "SS0060000;",
        "SS0150000;",
        "SS0220000;",
        "SS0510000;",
        "SS0630000;",
        "VG101;",
        "VD34;",
        "PR;",
        "KM;",
        "KM0;",
        "KM6;",
        "KM60;",
        "KM1a;b;",
        "KM1\u{1};",
        "KM1\u{7f};",
        "KY1;",
        "KYabc;",
        "VX;;",
        "vx;",
        "kr0;",
        "KR0",
        "KR0;;",
        "KM1\u{e9};",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    v.push(format!("KM1{};", "x".repeat(51)));
    v
}

#[test]
fn cat_reads_need_the_opt_in() {
    for f in CAT_READS {
        for opts in [none(), p105(), link(), rt_extra()] {
            for path in [Path::Read, Path::Write] {
                assert_eq!(admitted(g(path, &opts), f.as_bytes()), None, "{path} {f}");
            }
        }
        for path in [Path::Read, Path::Write] {
            assert_eq!(g(path, &cat()).check(f.as_bytes()).as_deref(), Ok("R6"));
            assert_eq!(g(path, &all_opt()).check(f.as_bytes()).as_deref(), Ok("R6"));
        }
    }
    let listed: Vec<&str> = entry("read_allowlist", "R6")["match"]["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert_eq!(listed, CAT_READS);
    for f in [
        "SS04;", "SS07;", "PR;", "KM;", "KM0;", "KM6;", "ss00;", "DA ;", "DA;;",
    ] {
        assert_eq!(
            admitted(g(Path::Read, &all_opt()), f.as_bytes()),
            None,
            "{f}"
        );
    }
}

#[test]
fn cat_set_forms_only_with_cat_settings_on_the_write_path() {
    for f in cat_sets() {
        let b = lat(&f);
        for opts in [none(), p105(), link(), rt_extra()] {
            assert_eq!(admitted(g(Path::Write, &opts), &b), None, "{f}");
        }
        for opts in [cat(), all_opt()] {
            assert_eq!(g(Path::Write, &opts).check(&b).as_deref(), Ok("W4"), "{f}");
        }
        for opts in [none(), cat(), all_opt()] {
            assert_eq!(admitted(g(Path::Read, &opts), &b), None, "{f}");
        }
    }
    for f in cat_sets_refused() {
        let b = lat(&f);
        for opts in [none(), cat(), all_opt()] {
            for path in [Path::Read, Path::Write] {
                assert_eq!(admitted(g(path, &opts), &b), None, "{path} {f:?}");
            }
        }
    }
    // a bare KMn; is the read form
    assert_eq!(
        g(Path::Write, &all_opt()).check(b"KM1;").as_deref(),
        Ok("R6")
    );
}

// ---- EX set values -------------------------------------------------------------------------------------------------

fn signed(it: &Value) -> bool {
    it["value"]["min"].as_i64().unwrap() < 0
}

fn render(it: &Value, n: i64) -> String {
    let w = radio_width(it).unwrap();
    if signed(it) {
        format!("{n:+0w$}")
    } else {
        format!("{n:0w$}")
    }
}

fn valid_values(it: &Value) -> Vec<Vec<u8>> {
    let v = &it["value"];
    let w = radio_width(it).unwrap();
    match v["type"].as_str().unwrap() {
        "int" | "code" => {
            let (lo, hi) = (v["min"].as_i64().unwrap(), v["max"].as_i64().unwrap());
            [lo, hi, (lo + hi).div_euclid(2)]
                .iter()
                .map(|&n| render(it, n).into_bytes())
                .collect()
        }
        "enum" => v["values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| format!("{:0w$}", c["code"].as_i64().unwrap()).into_bytes())
            .collect(),
        _ => {
            let mut out = vec![
                vec![0u8; w],
                b"A".to_vec(),
                vec![b'A'; w],
                b"a b~"[..w.min(4)].to_vec(),
            ];
            if w > 1 {
                out.push([vec![b'A'], vec![0; w - 1]].concat());
            }
            out
        }
    }
}

fn invalid_values(it: &Value) -> Vec<Vec<u8>> {
    let v = &it["value"];
    let w = radio_width(it).unwrap();
    let kind = v["type"].as_str().unwrap();
    let mut bad: Vec<String> = vec!["1;".into(), ";".into(), "\u{e9}".into()];
    if kind != "text" {
        bad.extend(["\0", "x", " ", "1 ", " 1"].map(String::from));
    }
    match kind {
        "int" | "code" => {
            let (lo, hi) = (v["min"].as_i64().unwrap(), v["max"].as_i64().unwrap());
            let good = render(it, lo);
            bad.push(render(it, hi + 1));
            bad.push(if lo > 0 {
                render(it, lo - 1)
            } else {
                "-1".repeat(w)
            });
            bad.push(format!("0{good}"));
            bad.push(format!("{good}0"));
            bad.push("0".repeat(w + 3));
            bad.push("9".repeat(w + 4));
            bad.push(format!("+{}", good.trim_start_matches(['+', '-'])));
            bad.push("1.0".into());
            if lo >= 0 {
                bad.push(format!("-{:0>1$}", "1", w - 1));
            }
        }
        "enum" => {
            let codes: Vec<i64> = v["values"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["code"].as_i64().unwrap())
                .collect();
            if let Some(unused) = (0..10i64.pow(w as u32)).find(|n| !codes.contains(n)) {
                bad.push(format!("{unused:0w$}"));
            }
            let first = codes[0];
            bad.push(format!("0{first:0w$}"));
            bad.push(format!("{first:0w$}0"));
            bad.push("-1".into());
            bad.push(format!("+0{}", "0".repeat(w - 1)));
        }
        _ => {
            bad.extend([
                "A".repeat(w + 1),
                "A;B".into(),
                "A\u{1}".into(),
                "A\u{7f}".into(),
                "A\u{e9}".into(),
                "\0".repeat(w + 1),
                "\0A".into(),
                "A\0B".into(),
                "A".repeat(w + 40),
                "A\n".into(),
                "\n".into(),
            ]);
        }
    }
    bad.iter().map(|s| lat(s)).collect()
}

#[test]
fn every_writable_item_takes_its_valid_values_and_refuses_invalid_ones() {
    let items = item_by_key();
    let gate = g(Path::Write, &all_opt());
    let mut keys: Vec<String> = key_set_of("write_set", "W3").into_iter().collect();
    keys.sort();
    for key in keys {
        let it = items[&key];
        for value in valid_values(it) {
            assert_eq!(
                gate.check(&ex(&key, &value)).as_deref(),
                Ok("W3"),
                "{key} {value:?}"
            );
        }
        for value in invalid_values(it) {
            assert_eq!(admitted(gate, &ex(&key, &value)), None, "{key} {value:?}");
        }
        assert_eq!(
            admitted(g(Path::Read, &all_opt()), &ex(&key, &valid_values(it)[0])),
            None,
            "{key}"
        );
    }
}

#[test]
fn ex_set_with_empty_value_is_the_read_form() {
    let gate = g(Path::Write, &none());
    for key in ["01-02-03", "03-01-07"] {
        assert_eq!(gate.check(&exs(key, "")).as_deref(), Ok("R5"));
    }
    assert_eq!(admitted(gate, b"EX010203"), None);
}

#[test]
fn ex_set_keys_outside_the_list_and_items_that_cannot_be_validated() {
    let items = item_by_key();
    let gate = g(Path::Write, &all_opt());
    // a readable item RT does not send cannot be set; an item without a width cannot be set at all
    let w3 = key_set_of("write_set", "W3");
    let mut only_read: Vec<String> = key_set_of("read_allowlist", "R5")
        .difference(&w3)
        .cloned()
        .collect();
    only_read.sort();
    for key in only_read {
        assert_eq!(admitted(gate, &exs(&key, "1")), None, "{key}");
        assert_eq!(admitted(gate, &exs(&key, "1111")), None, "{key}");
    }
    // a write key whose menu item cannot be validated (the menu names it twice): every set of it is refused
    let key = "01-02-03";
    assert!(w3.contains(key));
    let mut twice = menu().clone();
    let dup = items[key].clone();
    twice["vendor_items"].as_array_mut().unwrap().push(dup);
    let g2 = Gate::from_documents(proto(), Some(&twice), Path::Write, &none(), None).unwrap();
    for value in valid_values(items[key]) {
        assert_eq!(admitted(&g2, &ex(key, &value)), None);
        assert_eq!(admitted(gate, &ex(key, &value)).as_deref(), Some("W3"));
    }
}

#[test]
fn link_items_need_link_change() {
    let items = item_by_key();
    let gated = &entry("write_set", "W3")["match"]["gated_keys"];
    assert_eq!(
        gated,
        &json!([{"keys": ["03-01-05", "03-01-06", "03-01-07"], "opt_in": "link_change"}])
    );
    for key in ["03-01-05", "03-01-06", "03-01-07"] {
        let value = valid_values(items[key]).remove(0);
        for opts in [
            none(),
            cat(),
            p105(),
            rt_extra(),
            union(&[cat(), p105(), rt_extra()]),
        ] {
            assert_eq!(
                admitted(g(Path::Write, &opts), &ex(key, &value)),
                None,
                "{key} {opts:?}"
            );
        }
        for opts in [link(), all_opt()] {
            assert_eq!(
                g(Path::Write, &opts).check(&ex(key, &value)).as_deref(),
                Ok("W3"),
                "{key}"
            );
        }
        assert_eq!(admitted(g(Path::Read, &all_opt()), &ex(key, &value)), None);
    }
    // a neighbouring ungated item is not affected
    let value = valid_values(items["03-01-04"]).remove(0);
    assert_eq!(
        g(Path::Write, &none())
            .check(&ex("03-01-04", &value))
            .as_deref(),
        Ok("W3")
    );
}

// ---- deny entries --------------------------------------------------------------------------------------------------

type DenyMatcher = Box<dyn Fn(&[u8]) -> bool>;

fn deny_matchers() -> Vec<(String, DenyMatcher, Vec<String>)> {
    proto()["deny"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let m = &d["match"];
            let excepted: Vec<String> = d["except"]
                .as_array()
                .map(|a| a.iter().map(|e| e.as_str().unwrap().to_owned()).collect())
                .unwrap_or_default();
            let matcher: DenyMatcher = if m["kind"] == "regex" {
                let rx =
                    regex::RegexBuilder::new(&format!("^(?:{})$", m["pattern"].as_str().unwrap()))
                        .dot_matches_new_line(true)
                        .build()
                        .unwrap();
                Box::new(move |b: &[u8]| {
                    rx.is_match(&b.iter().map(|&c| c as char).collect::<String>())
                })
            } else {
                let frames: Vec<Vec<u8>> = m["frames"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| lat(f.as_str().unwrap()))
                    .collect();
                Box::new(move |b: &[u8]| frames.iter().any(|f| f == b))
            };
            (d["id"].as_str().unwrap().to_owned(), matcher, excepted)
        })
        .collect()
}

fn admitted_examples() -> Vec<Vec<u8>> {
    let items = item_by_key();
    let mut out: Vec<Vec<u8>> = vec![
        b"ID;".to_vec(),
        b"VE0;".to_vec(),
        b"VE5;".to_vec(),
        hexb("41 31 72 3b"),
        hexb("41 32 73 3b"),
        a0r(0, 1024, 0x30),
        a0r(0x1F400, 1024, 0x30),
        a0w(0x70D6, &[0; 1024]),
        a0w(0x28C0, &[0; 445]),
        a0w(0x205B, &[0; 1]),
        a0w(0x2C3D, &[0; 1]),
        b"PS9;".to_vec(),
    ];
    out.extend(CAT_READS.iter().map(|f| f.as_bytes().to_vec()));
    out.extend(cat_sets().iter().map(|f| lat(f)));
    let mut r5: Vec<String> = key_set_of("read_allowlist", "R5").into_iter().collect();
    r5.sort();
    out.extend(r5.iter().map(|k| exs(k, "")));
    let mut w3: Vec<String> = key_set_of("write_set", "W3").into_iter().collect();
    w3.sort();
    out.extend(w3.iter().map(|k| ex(k, &valid_values(items[k]).remove(0))));
    out
}

#[test]
fn no_admitted_example_matches_a_deny_entry_except_where_except_allows() {
    let deny = deny_matchers();
    let gate = Gate::load("ftx1", Path::Write, &all_opt(), None).unwrap();
    let mut seen_except = 0;
    for frame in admitted_examples() {
        let id = gate.check(&frame).unwrap();
        for (did, matcher, excepted) in &deny {
            if matcher(&frame) {
                assert!(excepted.contains(&id), "{frame:?} {did} {id}");
                seen_except += 1;
            }
        }
    }
    assert_eq!(seen_except, 1, "only PS9; (D1, excepted for W2)");
    let hits = |f: &[u8]| {
        deny.iter()
            .filter(|(_, m, _)| m(f))
            .map(|(d, _, _)| d.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(hits(b"PS9;"), ["D1"]);
    assert_eq!(hits(b"PS0;"), ["D1"]);
}

#[test]
fn every_deny_entry_has_a_refused_example() {
    let examples: Vec<(&str, Vec<u8>)> = vec![
        ("D1", b"PS0;".to_vec()),
        ("D2", b"TX1;".to_vec()),
        ("D3", b"MW001;".to_vec()),
        ("D4", b"FA014250000;".to_vec()),
        ("D5", b"AC002;".to_vec()),
        ("D6", b"BI1;".to_vec()),
        ("D7", b"KY1;".to_vec()),
        ("D8", b"DGDP;".to_vec()),
        ("D9", exs("05-03-01", "1")),
        ("D10", exs("05-03-01", "")),
        ("D11", exs("06-01-09", "")),
        ("D12", b"PR10;".to_vec()),
        ("D13", b"VX1;".to_vec()),
        ("D14", b"RT1;".to_vec()),
    ];
    let deny = deny_matchers();
    let ids: HashSet<&str> = deny.iter().map(|d| d.0.as_str()).collect();
    assert_eq!(examples.iter().map(|e| e.0).collect::<HashSet<_>>(), ids);
    for (did, frame) in &examples {
        let (_, m, _) = deny.iter().find(|d| d.0 == *did).unwrap();
        assert!(m(frame), "{did}");
        for gate in gates().values() {
            assert_eq!(admitted(gate, frame), None, "{} {did}", gate.path);
        }
    }
}

fn frames_gate(path: Path, admit: &[(&str, &[u8])], deny: &[(&str, &[u8], &[&str])]) -> Gate {
    let frames = |f: &[u8]| Matcher::Frames([f.to_vec()].into_iter().collect());
    Gate {
        path,
        radio: None,
        entries: admit
            .iter()
            .map(|(id, f)| ((*id).to_owned(), frames(f)))
            .collect(),
        deny: deny
            .iter()
            .map(|(id, f, ex)| {
                (
                    (*id).to_owned(),
                    frames(f),
                    ex.iter().map(|e| (*e).to_owned()).collect(),
                )
            })
            .collect(),
    }
}

#[test]
fn a_deny_hit_beats_an_admitting_entry() {
    let tx: &[u8] = b"TX1;";
    // a gate whose only write entry is also a deny hit without `except` must refuse
    let gate = frames_gate(Path::Write, &[("W2", tx)], &[("D3", tx, &[])]);
    assert_eq!(gate.check(tx), Err(Refused::Deny("D3".into())));
    let gate = frames_gate(Path::Write, &[("W2", tx)], &[("D3", tx, &["W2"])]);
    assert_eq!(gate.check(tx).as_deref(), Ok("W2"));
    // an exception counts on both paths
    let gate = frames_gate(Path::Read, &[("R1", tx)], &[("D3", tx, &["R1"])]);
    assert_eq!(gate.check(tx).as_deref(), Ok("R1"));
    let gate = frames_gate(Path::Read, &[("R1", tx)], &[("D3", tx, &["W2"])]);
    assert!(gate.check(tx).is_err());
    // every admitting entry must be named
    let gate = frames_gate(
        Path::Write,
        &[("R1", tx), ("W2", tx)],
        &[("D3", tx, &["W2"])],
    );
    assert!(gate.check(tx).is_err());
    // nothing admits: the path is named
    let gate = frames_gate(Path::Read, &[], &[]);
    assert_eq!(gate.check(tx), Err(Refused::NoEntry(Path::Read)));
    assert_eq!(
        Refused::NoEntry(Path::Write).to_string(),
        "no write path entry admits this frame"
    );
    assert_eq!(
        Refused::Deny("D3".into()).to_string(),
        "deny entry D3 matches this frame"
    );
}

// ---- opt-ins and loading -------------------------------------------------------------------------------------------

#[test]
fn opt_ins_must_be_declared_keys() {
    for bad in ["bogus", "P105", "", "1", "live"] {
        for path in [Path::Read, Path::Write] {
            let r = Gate::load("ftx1", path, &set(&[bad]), None);
            assert!(
                matches!(r, Err(GateError::UnknownOptIn(ref k, _)) if k == bad),
                "{bad}"
            );
            let r = Gate::load("ftx1", path, &set(&["p105", bad]), None);
            assert!(matches!(r, Err(GateError::UnknownOptIn(..))));
        }
    }
    // the FT-3185 declares no opt-in at all
    for bad in ["p105", "x", "live"] {
        let r = Gate::load("ft3185", Path::Read, &set(&[bad]), None);
        assert!(matches!(r, Err(GateError::UnknownOptIn(..))));
    }
    assert!(matches!(
        Gate::load("ft3000", Path::Read, &none(), None),
        Err(GateError::UnknownRadio(ref r)) if r == "ft3000"
    ));
    assert!(GateError::UnknownOptIn("x".into(), vec!["a".into()])
        .to_string()
        .contains("not declared"));
}

#[test]
fn opt_ins_do_not_carry_over_between_gates() {
    let open_gate = Gate::load("ftx1", Path::Read, &p105(), None).unwrap();
    let closed_gate = Gate::load("ftx1", Path::Read, &none(), None).unwrap();
    assert_eq!(open_gate.check(&exs("05-01-01", "")).as_deref(), Ok("R7"));
    assert!(closed_gate.check(&exs("05-01-01", "")).is_err());
    assert!(Gate::load("ftx1", Path::Write, &p105(), None)
        .unwrap()
        .check(&exs("05-01-01", ""))
        .is_err());
}

#[test]
fn every_entry_opt_in_is_declared() {
    let known = all_opt();
    let mut used = BTreeSet::new();
    for list in ["read_allowlist", "write_set", "deny"] {
        for e in proto()[list].as_array().unwrap() {
            used.extend(used_opt_ins(e).unwrap());
        }
    }
    assert!(used.is_subset(&known));
    assert_eq!(used, known);
}

// ---- synthetic dictionaries (the branches the shipped data never takes) -------------------------------------------

fn synthetic(entries: Vec<Value>, deny: Vec<Value>, opt_ins: Option<Value>) -> Value {
    let mut doc = json!({"read_allowlist": entries, "write_set": [], "deny": deny});
    if let Some(o) = opt_ins {
        doc["opt_ins"] = o;
    }
    doc
}

fn clone_frame(addr: u16, data: &[u8]) -> Vec<u8> {
    let mut body = vec![0x52, (data.len() + 3) as u8];
    body.extend(addr.to_be_bytes());
    body.extend(data);
    body.push(body.iter().fold(0u8, |a, &b| a.wrapping_add(b)));
    body
}

fn clone_entry(equals_target: bool) -> Value {
    json!({"id": "C1", "match": {"kind": "clone_data", "max_len": 8, "image_size": 64,
                                  "equals_target": equals_target, "forbidden": []}})
}

#[test]
fn compile_refuses_unknown_match_kind() {
    let doc = synthetic(
        vec![json!({"id": "X1", "match": {"kind": "nonsense"}})],
        vec![],
        None,
    );
    let r = Gate::from_documents(&doc, None, Path::Read, &none(), None);
    assert_eq!(
        r.unwrap_err(),
        GateError::UnknownMatchKind("nonsense".into())
    );
}

#[test]
fn clone_data_without_equals_target_admits_any_data_in_range() {
    let doc = synthetic(vec![clone_entry(false)], vec![], None);
    let gate = Gate::from_documents(&doc, None, Path::Read, &none(), None).unwrap();
    assert_eq!(gate.check(&clone_frame(4, &[1, 2])).as_deref(), Ok("C1"));
    assert!(
        gate.check(&clone_frame(63, &[1, 2])).is_err(),
        "beyond the image"
    );
}

#[test]
fn clone_data_equals_target_needs_a_matching_target() {
    let doc = synthetic(vec![clone_entry(true)], vec![], None);
    let frame = clone_frame(4, &[1, 2]);
    let load = |t: Option<&[u8]>| Gate::from_documents(&doc, None, Path::Read, &none(), t).unwrap();
    assert!(load(None).check(&frame).is_err(), "no target");
    assert!(load(Some(&[0; 10])).check(&frame).is_err(), "wrong size");
    let mut target = vec![0u8; 64];
    target[4..6].copy_from_slice(&[1, 2]);
    assert_eq!(load(Some(&target)).check(&frame).as_deref(), Ok("C1"));
    target[5] = 3;
    assert!(load(Some(&target)).check(&frame).is_err(), "different data");
}

#[test]
fn load_refuses_entry_naming_an_undeclared_opt_in() {
    let entry =
        json!({"id": "X1", "opt_in": "ghost", "match": {"kind": "literal", "frames": ["A;"]}});
    let doc = synthetic(vec![entry], vec![], Some(json!([{"key": "real"}])));
    let r = Gate::from_documents(&doc, None, Path::Read, &none(), None);
    assert_eq!(r.unwrap_err(), GateError::UndeclaredOptIn("X1".into()));
    // a deny entry, a block region and a gated key are checked the same way
    let deny =
        json!({"id": "D1", "opt_in": "ghost", "match": {"kind": "literal", "frames": ["B;"]}});
    let doc = synthetic(vec![], vec![deny], Some(json!([{"key": "real"}])));
    assert!(Gate::from_documents(&doc, None, Path::Read, &none(), None).is_err());
    let region = json!({"id": "W1", "match": {"kind": "block_write", "command": "A0W", "frame_size": 12,
        "min_len": 1, "max_len": 1, "regions": [{"name": "r", "start": 0, "end": 4, "opt_in": "ghost"}]}});
    let mut doc = synthetic(vec![], vec![], Some(json!([{"key": "real"}])));
    doc["write_set"] = json!([region]);
    assert_eq!(
        Gate::from_documents(&doc, None, Path::Write, &none(), None).unwrap_err(),
        GateError::UndeclaredOptIn("W1".into())
    );
    // the write set is not looked at on the read path
    assert!(Gate::from_documents(&doc, None, Path::Read, &none(), None).is_ok());
}

#[test]
fn load_refuses_deny_entry_of_an_unsupported_kind() {
    let allow = json!({"id": "A1", "match": {"kind": "literal", "frames": ["A;"]}});
    let deny = json!({"id": "D1", "match": {"kind": "clone_data", "max_len": 1, "image_size": 1,
                                             "equals_target": false, "forbidden": []}});
    let doc = synthetic(vec![allow], vec![deny], None);
    let r = Gate::from_documents(&doc, None, Path::Read, &none(), None);
    assert_eq!(r.unwrap_err(), GateError::UnsupportedDenyKind("D1".into()));
}

#[test]
fn ex_set_needs_the_menu_document() {
    let entry = json!({"id": "W3", "match": {"kind": "ex_set", "keys": ["01-01-01"]}});
    let mut doc = synthetic(vec![], vec![], None);
    doc["write_set"] = json!([entry]);
    assert_eq!(
        Gate::from_documents(&doc, None, Path::Write, &none(), None).unwrap_err(),
        GateError::MenuMissing("W3".into())
    );
    assert!(GateError::MenuMissing("W3".into())
        .to_string()
        .contains("menu"));
    // a menu without the key: the set is never admitted
    let menu = json!({"items": [], "vendor_items": []});
    let gate = Gate::from_documents(&doc, Some(&menu), Path::Write, &none(), None).unwrap();
    assert!(gate.check(&exs("01-01-01", "1")).is_err());
}

#[test]
fn optional_entries_and_regions_follow_the_enabled_opt_ins() {
    // an entry and a region with an opt-in that is open
    let entries = json!([
        {"id": "O1", "opt_in": "x", "match": {"kind": "literal", "frames": ["O;"]}},
        {"id": "O2", "match": {"kind": "literal_hex", "frames": ["41 42 3b", "4344"]}},
    ]);
    let mut doc = synthetic(vec![], vec![], Some(json!([{"key": "x"}])));
    doc["read_allowlist"] = entries;
    let closed = Gate::from_documents(&doc, None, Path::Read, &none(), None).unwrap();
    let open = Gate::from_documents(&doc, None, Path::Read, &set(&["x"]), None).unwrap();
    assert!(closed.check(b"O;").is_err());
    assert_eq!(open.check(b"O;").as_deref(), Ok("O1"));
    assert_eq!(open.check(b"AB;").as_deref(), Ok("O2"));
    assert_eq!(open.check(b"CD").as_deref(), Ok("O2"));
    assert_eq!(open.path(), Path::Read);
    assert!(format!("{open:?}").contains("O2"));
}

#[test]
fn malformed_documents_are_refused_at_load() {
    let load = |entry: Value| {
        let doc = synthetic(vec![entry], vec![], None);
        Gate::from_documents(&doc, None, Path::Read, &none(), None)
    };
    let lit = |frames: Value| json!({"id": "A", "match": {"kind": "literal", "frames": frames}});
    assert!(load(lit(json!(["\u{20ac}"]))).is_err(), "not Latin-1");
    assert!(load(lit(json!([1]))).is_err(), "frame is not text");
    assert!(load(lit(json!("x"))).is_err(), "frames is not a list");
    assert!(
        load(json!({"id": "A", "match": {"kind": "literal"}})).is_err(),
        "no frames"
    );
    assert!(load(json!({"id": "A"})).is_err(), "no match");
    assert!(
        load(json!({"match": {"kind": "literal", "frames": []}})).is_err(),
        "no id"
    );
    assert!(
        load(json!({"id": "A", "match": {"frames": []}})).is_err(),
        "no kind"
    );
    let hexed = |h: &str| json!({"id": "A", "match": {"kind": "literal_hex", "frames": [h]}});
    for bad in ["4", "zz", "41 3", "\u{e9}\u{e9}"] {
        assert!(load(hexed(bad)).is_err(), "{bad}");
    }
    let block = |field: &str, v: Value| {
        let mut m = json!({"kind": "block_read", "command": "A0R", "frame_size": 11, "min_len": 1,
                           "max_len": 4, "end_limit": 99});
        m[field] = v;
        json!({"id": "A", "match": m})
    };
    assert!(load(block("frame_size", json!("x"))).is_err());
    assert!(load(block("frame_size", json!(-1))).is_err());
    assert!(load(block("command", json!("\u{20ac}"))).is_err());
    let ex_set =
        |g: Value| json!({"id": "A", "match": {"kind": "ex_set", "keys": [], "gated_keys": g}});
    let mut doc = synthetic(vec![], vec![], Some(json!([{"key": "x"}])));
    doc["read_allowlist"] = json!([ex_set(json!([{"keys": ["01-01-01"]}]))]);
    let menu = json!({"items": []});
    assert!(
        Gate::from_documents(&doc, Some(&menu), Path::Read, &none(), None).is_err(),
        "gated key without opt-in"
    );
    doc["read_allowlist"] = json!([ex_set(json!([{"keys": [1], "opt_in": "x"}]))]);
    assert!(Gate::from_documents(&doc, Some(&menu), Path::Read, &none(), None).is_err());
    let clone = |field: &str, v: Value| {
        let mut m = json!({"kind": "clone_data", "max_len": 4, "image_size": 9, "equals_target": false, "forbidden": []});
        m[field] = v;
        json!({"id": "A", "match": m})
    };
    assert!(load(clone("equals_target", json!("yes"))).is_err());
    assert!(load(clone("forbidden", json!([{"start": 1}]))).is_err());
    assert!(load(json!({"id": "A", "match": {"kind": "set_forms", "forms": [{}]}})).is_err());
    assert!(GateError::Spec("x".into())
        .to_string()
        .contains("protocol dictionary"));
    // a document without the lists
    assert!(Gate::from_documents(&json!({}), None, Path::Read, &none(), None).is_err());
    let no_deny = json!({"read_allowlist": []});
    assert!(Gate::from_documents(&no_deny, None, Path::Read, &none(), None).is_err());
    let no_write = json!({"read_allowlist": [], "deny": []});
    assert!(Gate::from_documents(&no_write, None, Path::Read, &none(), None).is_ok());
    assert!(Gate::from_documents(&no_write, None, Path::Write, &none(), None).is_err());
    let bad_opt = json!({"read_allowlist": [], "deny": [], "opt_ins": [{}]});
    assert!(Gate::from_documents(&bad_opt, None, Path::Read, &none(), None).is_err());
    // an opt-in key that is not text counts as undeclared
    let numeric = json!({"read_allowlist": [{"id": "A", "opt_in": 1, "match": {"kind": "literal", "frames": []}}],
                         "deny": [], "opt_ins": []});
    assert!(Gate::from_documents(&numeric, None, Path::Read, &none(), None).is_err());
    // a deny entry without an id or a kind
    let deny_no_id =
        json!({"read_allowlist": [], "deny": [{"match": {"kind": "literal", "frames": []}}]});
    assert!(Gate::from_documents(&deny_no_id, None, Path::Read, &none(), None).is_err());
    let deny_no_kind = json!({"read_allowlist": [], "deny": [{"id": "D", "match": {}}]});
    assert!(Gate::from_documents(&deny_no_kind, None, Path::Read, &none(), None).is_err());
}

#[test]
fn a_block_write_whose_frame_size_does_not_fit_max_len_admits_nothing() {
    // frame_size 13 leaves 8 payload bytes, but 5 + max_len 2 = 7: no frame can be both, so none is admitted
    let doc = json!({
        "read_allowlist": [],
        "write_set": [{"id": "BW", "match": {"kind": "block_write", "command": "BW", "frame_size": 13,
                                              "min_len": 1, "max_len": 2,
                                              "regions": [{"name": "a", "start": 0, "end": 8}]}}],
        "deny": [], "opt_ins": []});
    let gate = Gate::from_documents(&doc, None, Path::Write, &set(&[]), None).unwrap();
    let mut p = 0u32.to_be_bytes()[1..].to_vec();
    p.extend(2u16.to_be_bytes());
    p.extend([1, 1, 0]);
    assert_eq!(
        gate.check(&keyed(b"BW", 7, &p)),
        Err(Refused::NoEntry(Path::Write))
    );
}

#[test]
fn block_frame_matchers_on_a_synthetic_dictionary() {
    // a tiny block format: command "BW", frame = BW key payload(5 + 2 data) bcc ; = 2 + 1 + 7 + 2 = 12
    let doc = json!({
        "read_allowlist": [{"id": "BR", "match": {"kind": "block_read", "command": "BR", "frame_size": 10,
                                                    "min_len": 1, "max_len": 2, "end_limit": 8}}],
        "write_set": [{"id": "BW", "match": {"kind": "block_write", "command": "BW", "frame_size": 12,
                                              "min_len": 1, "max_len": 2,
                                              "regions": [{"name": "a", "start": 0, "end": 4},
                                                          {"name": "b", "start": 6, "end": 8, "opt_in": "x"}]}}],
        "deny": [], "opt_ins": [{"key": "x"}]});
    let w =
        |opts: &[&str]| Gate::from_documents(&doc, None, Path::Write, &set(opts), None).unwrap();
    let read = |addr: u32, n: u16| {
        let mut p = addr.to_be_bytes()[1..].to_vec();
        p.extend(n.to_be_bytes());
        keyed(b"BR", 7, &p)
    };
    let write = |addr: u32, n: u16, pad: &[u8]| {
        let mut p = addr.to_be_bytes()[1..].to_vec();
        p.extend(n.to_be_bytes());
        p.extend(vec![1; usize::from(n)]);
        p.extend(pad);
        keyed(b"BW", 7, &p)
    };
    let gate = w(&[]);
    assert_eq!(gate.check(&read(0, 2)).as_deref(), Ok("BR"));
    assert_eq!(gate.check(&read(6, 2)).as_deref(), Ok("BR"));
    assert!(gate.check(&read(7, 2)).is_err(), "beyond end_limit");
    assert!(gate.check(&read(0, 3)).is_err(), "too long");
    assert!(gate.check(&read(0, 0)).is_err(), "too short");
    assert_eq!(gate.check(&write(0, 2, b"")).as_deref(), Ok("BW"));
    assert_eq!(gate.check(&write(3, 1, b"\0")).as_deref(), Ok("BW"));
    assert!(
        gate.check(&write(3, 2, b"")).is_err(),
        "straddles the end of region a"
    );
    assert!(gate.check(&write(6, 2, b"")).is_err(), "region b needs x");
    assert_eq!(w(&["x"]).check(&write(6, 2, b"")).as_deref(), Ok("BW"));
    assert!(
        w(&["x"]).check(&write(0, 1, b"\x01")).is_err(),
        "padding is zero"
    );
    assert!(w(&["x"]).check(&write(0, 3, b"")).is_err(), "too long");
    assert!(w(&["x"]).check(&write(0, 0, b"\0\0")).is_err(), "too short");
    // a frame of the wrong size or without the terminator
    let mut short = read(0, 2);
    short.pop();
    assert!(gate.check(&short).is_err());
    // a payload of the wrong length for the kind (a read request with a write frame size)
    let odd = json!({"read_allowlist": [{"id": "BR", "match": {"kind": "block_read", "command": "BR", "frame_size": 12,
                       "min_len": 1, "max_len": 2, "end_limit": 8}}], "write_set": [], "deny": []});
    let gate = Gate::from_documents(&odd, None, Path::Read, &none(), None).unwrap();
    assert!(gate
        .check(&keyed(b"BR", 7, &[0, 0, 0, 0, 1, 0, 0]))
        .is_err());
    // a size that cannot hold the command, the key, the BCC and the terminator
    assert_eq!(unkey(b"BR", b"BR", 2), None);
    assert!(!bcc_ok(b""));
}

// ---- FT-3185 -------------------------------------------------------------------------------------------------------

fn image_size() -> usize {
    proto3()["write_set"][1]["match"]["image_size"]
        .as_u64()
        .unwrap() as usize
}

fn target() -> Vec<u8> {
    (0..image_size()).map(|i| (i * 7 + 3) as u8).collect()
}

const ACK: [u8; 3] = [0x06, 0x01, 0x07];

fn host_data(addr: usize, data: &[u8], opcode: u8) -> Vec<u8> {
    let mut body = vec![
        opcode,
        (data.len() + 3) as u8,
        (addr >> 8) as u8,
        (addr & 255) as u8,
    ];
    body.extend(data);
    body.push(body.iter().fold(0u8, |a, &b| a.wrapping_add(b)));
    body
}

fn hd(t: &[u8], addr: usize, n: usize) -> Vec<u8> {
    host_data(addr, &t[addr..addr + n], 0x52)
}

fn gate3(path: Path, target: Option<&[u8]>) -> Gate {
    Gate::load("ft3185", path, &none(), target).unwrap()
}

#[test]
fn ft3185_read_path_admits_only_the_ack() {
    let gate = gate3(Path::Read, None);
    assert_eq!(gate.check(&ACK).as_deref(), Ok("R1"));
    let t = target();
    let refused: Vec<Vec<u8>> = vec![
        vec![],
        [&ACK[..], &[0]].concat(),
        [&[0u8][..], &ACK].concat(),
        [&ACK[..], &ACK].concat(),
        ACK[..2].to_vec(),
        hexb("06 01 08"),
        hexb("06 02 08"),
        hexb("53 03 00 56"),
        hexb("45 01 46"),
        hd(&t, 0x30, 16),
        hexb("54 04 00 30 00 88"),
        hexb("52 04 00 30 20 a6"),
        [&ACK[..], b"\n"].concat(),
        b"\x06\x01\x07\n".to_vec(),
        b"x".to_vec(),
    ];
    for f in &refused {
        assert!(gate.check(f).is_err(), "{f:?}");
    }
    // with a target given the read path still refuses the data frame
    let g3 = gate3(Path::Read, Some(&t));
    assert!(g3.check(&hd(&t, 0x30, 16)).is_err());
}

#[test]
fn ft3185_write_path_admits_the_ack_and_target_equal_data_inside_the_image() {
    let t = target();
    let size = image_size();
    let gate = gate3(Path::Write, Some(&t));
    assert_eq!(gate.check(&ACK).as_deref(), Ok("R1"));
    let cases = [
        (0x00, 16),
        (0x30, 32),
        (0x30, 64),
        (0x30, 1),
        (0x0F, 1),
        (0x00, 1),
        (0x30, 5),
        (0x1000, 24),
        (0x18C4, 16),
        (size - 1, 1),
        (size - 7, 7),
        (size - 64, 64),
    ];
    for (addr, n) in cases {
        let frame = hd(&t, addr, n);
        assert_eq!(frame.len(), n + 5);
        assert_eq!(gate.check(&frame).as_deref(), Ok("W2"), "{addr:x} {n}");
    }
    assert_eq!(
        proto3()["write_set"][0]["id"],
        "W1",
        "the ack is admitted by the read path entry R1 first"
    );
}

#[test]
fn ft3185_write_path_refusals() {
    let t = target();
    let size = image_size();
    let gate = gate3(Path::Write, Some(&t));
    let refused = |frame: &[u8]| assert!(gate.check(frame).is_err(), "{frame:?}");
    // never the calibration bytes 0x10-0x2F: inside, straddling either edge, single bytes at the edges
    for (addr, n) in [
        (0x10, 16),
        (0x20, 16),
        (0x10, 32),
        (0x2F, 1),
        (0x10, 1),
        (0x0F, 2),
        (0x0E, 8),
        (0x2E, 2),
        (0x2F, 5),
        (0x00, 0x30),
        (0x00, 64),
        (0x18, 4),
    ] {
        refused(&hd(&t, addr, n));
    }
    // longer than 64 data bytes
    refused(&hd(&t, 0x30, 65));
    refused(&hd(&t, 0x30, 200));
    // empty data, outside or across the image end
    refused(&host_data(0x30, b"", 0x52));
    refused(&host_data(size, b"\0", 0x52));
    refused(&host_data(
        size - 1,
        &[&t[size - 1..], b"\0"].concat(),
        0x52,
    ));
    refused(&host_data(
        size - 4,
        &[&t[size - 4..], &[0; 4]].concat(),
        0x52,
    ));
    refused(&host_data(0xFFFF, b"\0", 0x52));
    // data differing from the target, by one bit in the first, middle and last byte
    for flip in [0, 7, 15] {
        let mut data = t[0x30..0x40].to_vec();
        data[flip] ^= 1;
        refused(&host_data(0x30, &data, 0x52));
    }
    refused(&host_data(0x30, &t[0x40..0x50], 0x52)); // right bytes, wrong address
                                                     // bad checksum, bad length byte, wrong opcode, wrong size
    let good = hd(&t, 0x30, 16);
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 1;
    refused(&bad);
    for delta in [-1i8, 1] {
        let mut bad = good.clone();
        bad[1] = bad[1].wrapping_add_signed(delta);
        let n = bad.len();
        bad[n - 1] = bad[..n - 1].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        refused(&bad);
    }
    refused(&host_data(0x30, &t[0x30..0x40], 0x54)); // the radio's own data frame
    refused(&host_data(0x30, &t[0x30..0x40], 0x53));
    refused(&[good.clone(), vec![0]].concat());
    refused(&good[..good.len() - 1]);
    refused(&[good.clone(), good.clone()].concat());
    refused(&[good.clone(), ACK.to_vec()].concat());
    refused(&[ACK.to_vec(), good.clone()].concat());
    refused(&hexb("52 04 00 30 20 a6")); // the radio's request
    refused(&hexb("53 03 00 56"));
    refused(&hexb("45 01 46"));
    refused(b"");
    refused(b"\x52");
    refused(&[ACK.to_vec(), vec![0]].concat());
    refused(&ACK[..2]);
    // a length byte below 4 (no data) is not a data frame
    refused(&[0x52, 3, 0, 0x30, 0x85]);
}

#[test]
fn ft3185_write_path_needs_a_target() {
    let t = target();
    let frame = hd(&t, 0x30, 16);
    for tgt in [
        None,
        Some(&t[..t.len() - 1]),
        Some(&[t.clone(), vec![0]].concat()[..]),
        Some(&b""[..]),
    ] {
        let gate = gate3(Path::Write, tgt);
        assert_eq!(gate.check(&ACK).as_deref(), Ok("R1"));
        assert!(gate.check(&frame).is_err());
    }
    // the target is copied at load time
    let mut buf = t.clone();
    let gate = gate3(Path::Write, Some(&buf));
    buf[0x30] ^= 0xFF;
    assert_eq!(gate.check(&frame).as_deref(), Ok("W2"));
}

#[test]
fn ft3185_every_image_range_is_admitted_exactly_when_outside_the_forbidden_range() {
    let t = target();
    let size = image_size();
    let gate = gate3(Path::Write, Some(&t));
    let forbidden = &proto3()["write_set"][1]["match"]["forbidden"][0];
    let (fs, fe) = (
        forbidden["start"].as_u64().unwrap() as usize,
        forbidden["end"].as_u64().unwrap() as usize,
    );
    let addrs: Vec<usize> = (0..80).chain([size - 70, size - 3, size - 1]).collect();
    for addr in addrs {
        for n in [1, 2, 5, 16, 32, 64] {
            if addr + n > size {
                continue;
            }
            let touches = addr < fe && addr + n > fs;
            assert_eq!(
                gate.check(&hd(&t, addr, n)).is_ok(),
                !touches,
                "{addr:x} {n}"
            );
        }
    }
}

#[test]
fn ft3185_read_path_admits_the_ack_despite_deny_d1() {
    let d1 = &proto3()["deny"][0];
    assert_eq!(d1["id"], "D1");
    let excepted: HashSet<&str> = d1["except"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.as_str().unwrap())
        .collect();
    assert!(["R1", "W1", "W2"].iter().all(|e| excepted.contains(e)));
    assert_eq!(gate3(Path::Read, None).check(&ACK).as_deref(), Ok("R1"));
    assert_eq!(
        gate3(Path::Write, Some(&target())).check(&ACK).as_deref(),
        Ok("R1")
    );
}

// ---- property: random and mutated byte strings ---------------------------------------------------------------------

/// xorshift64*: a fixed-seed generator for the corpus tests.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
}

/// Independent statement of what the default read path (no opt-ins) admits.
fn independent_read(frame: &[u8], r5: &HashSet<String>) -> bool {
    if frame == b"ID;" || frame == hexb("41 31 72 3b") || frame == hexb("41 32 73 3b") {
        return true;
    }
    if frame.len() == 4
        && frame.starts_with(b"VE")
        && (b'0'..=b'5').contains(&frame[2])
        && frame[3] == b';'
    {
        return true;
    }
    if frame.len() == 9
        && frame.starts_with(b"EX")
        && frame[8] == b';'
        && frame[2..8].iter().all(u8::is_ascii_digit)
    {
        let d = std::str::from_utf8(&frame[2..8]).unwrap();
        return r5.contains(&format!("{}-{}-{}", &d[0..2], &d[2..4], &d[4..6]));
    }
    let sum = |b: &[u8]| b.iter().fold(0u8, |a, &x| a.wrapping_add(x));
    if frame.len() == 11
        && &frame[..3] == b"A0R"
        && frame[10] == b';'
        && frame[9] == sum(&frame[..9])
    {
        let p: Vec<u8> = frame[4..9]
            .iter()
            .map(|b| b.wrapping_sub(frame[3]))
            .collect();
        let addr = usize::from(p[0]) << 16 | usize::from(p[1]) << 8 | usize::from(p[2]);
        let n = usize::from(p[3]) << 8 | usize::from(p[4]);
        return (1..=1024).contains(&n) && addr + n <= 0x1F800;
    }
    false
}

#[test]
fn random_and_mutated_frames_the_read_path_admits_exactly_the_independent_set() {
    let mut rng = Rng(20261107);
    let gate = g(Path::Read, &none());
    let r5 = key_set_of("read_allowlist", "R5");
    let mut r5_sorted: Vec<&String> = r5.iter().collect();
    r5_sorted.sort();
    let mut seeds: Vec<Vec<u8>> = vec![
        b"ID;".to_vec(),
        b"VE0;".to_vec(),
        hexb("41 31 72 3b"),
        hexb("41 32 73 3b"),
        a0r(0, 1024, 0x30),
        a0r(0x70D6, 7, 9),
        a0r(0x1F7FF, 1, 0xFF),
        exs("01-02-03", ""),
        exs("11-01-04", ""),
        exs("05-01-01", ""),
        exs("08-05-09", ""),
        b"PS9;".to_vec(),
        b"TX1;".to_vec(),
        a0w(0x70D6, &[0; 5]),
        b"KM1;".to_vec(),
        b"EX0102031;".to_vec(),
    ];
    for i in 0..20 {
        seeds.push(exs(r5_sorted[i * r5_sorted.len() / 20], ""));
    }
    let (mut count, mut admit) = (0, 0);
    for _ in 0..60000 {
        let frame: Vec<u8> = if rng.below(4) == 0 {
            let n = rng.below(14);
            (0..n).map(|_| rng.byte()).collect()
        } else {
            let mut b = seeds[rng.below(seeds.len())].clone();
            for _ in 0..[0, 1, 1, 2, 3][rng.below(5)] {
                match rng.below(5) {
                    0 if !b.is_empty() => {
                        let i = rng.below(b.len());
                        b[i] = rng.byte();
                    }
                    1 => {
                        let i = rng.below(b.len() + 1);
                        b.insert(i, rng.byte());
                    }
                    2 if !b.is_empty() => {
                        let i = rng.below(b.len());
                        b.remove(i);
                    }
                    3 if !b.is_empty() => {
                        let i = rng.below(b.len());
                        b[i] ^= 1 << rng.below(8);
                    }
                    4 => {
                        let n = rng.below(b.len() + 1);
                        b.truncate(n);
                    }
                    _ => {}
                }
            }
            b
        };
        let expected = independent_read(&frame, &r5);
        let got = admitted(gate, &frame).is_some();
        assert_eq!(got, expected, "{frame:?}");
        count += 1;
        admit += usize::from(got);
    }
    assert_eq!(count, 60000);
    assert!(
        admit > 500,
        "the mutations really do hit admitted forms ({admit})"
    );
}

#[test]
fn random_frames_never_pass_any_gate_unless_a_listed_form() {
    let mut rng = Rng(7);
    let pure = [
        g(Path::Read, &all_opt()),
        g(Path::Write, &all_opt()),
        g(Path::Write, &none()),
    ];
    for _ in 0..20000 {
        let n = rng.below(20);
        let frame: Vec<u8> = (0..n).map(|_| rng.byte()).collect();
        for gate in pure {
            assert_eq!(admitted(gate, &frame), None, "{frame:?}");
        }
    }
}

// ---- additions: PR1;, text clearing, ACK under D1, portable regexes -------------------------------------------------

#[test]
fn pr1_read_needs_cat_settings_and_its_set_forms_stay_refused() {
    for path in [Path::Read, Path::Write] {
        assert_eq!(admitted(g(path, &none()), b"PR1;"), None);
        assert_eq!(g(path, &cat()).check(b"PR1;").as_deref(), Ok("R6"));
        assert_eq!(g(path, &all_opt()).check(b"PR1;").as_deref(), Ok("R6"));
        for f in [
            &b"PR10;"[..],
            b"PR11;",
            b"PR1x;",
            b"PR12;",
            b"PR0;",
            b"PR1;;",
            b"PR;",
            b"PR1",
        ] {
            assert_eq!(admitted(g(path, &all_opt()), f), None, "{path} {f:?}");
        }
    }
}

#[test]
fn text_items_clear_with_all_nuls_but_not_empty_or_overlong_or_with_semicolon() {
    let gate = g(Path::Write, &none());
    let items = item_by_key();
    let it = items["01-03-28"];
    let w = radio_width(it).unwrap();
    assert_eq!(it["value"]["type"], "text");
    assert_eq!(
        gate.check(&ex("01-03-28", &vec![0; w])).as_deref(),
        Ok("W3")
    );
    assert_eq!(gate.check(&ex("01-03-28", &[0])).as_deref(), Ok("W3"));
    assert_eq!(
        gate.check(&ex("01-03-28", b"")).as_deref(),
        Ok("R5"),
        "the empty value is the read form"
    );
    assert_eq!(
        admitted(gate, &ex("01-03-28", &vec![0; w + 1])),
        None,
        "over width"
    );
    assert_eq!(admitted(gate, &ex("01-03-28", &vec![b'A'; w + 1])), None);
    assert_eq!(admitted(gate, &ex("01-03-28", b"AB;CD")), None);
    assert_eq!(admitted(gate, &ex("01-03-28", b"\0A")), None);
    assert_eq!(
        admitted(g(Path::Read, &all_opt()), &ex("01-03-28", &vec![0; w])),
        None
    );
    // an all-NUL value is not accepted for a numeric item
    assert_eq!(admitted(gate, &ex("01-01-01", &[0; 3])), None);
}

#[test]
fn every_regex_is_portable_to_the_rust_regex_crate() {
    let mut patterns = Vec::new();
    for (name, doc) in [("ftx1", proto()), ("ft3185", proto3())] {
        for list in ["read_allowlist", "write_set", "deny"] {
            for e in doc[list].as_array().unwrap() {
                let m = &e["match"];
                if m["kind"] == "regex" {
                    patterns.push((
                        name,
                        e["id"].as_str().unwrap(),
                        m["pattern"].as_str().unwrap().to_owned(),
                    ));
                } else if m["kind"] == "set_forms" {
                    for f in m["forms"].as_array().unwrap() {
                        patterns.push((
                            name,
                            e["id"].as_str().unwrap(),
                            f["pattern"].as_str().unwrap().to_owned(),
                        ));
                    }
                }
            }
        }
    }
    assert!(patterns.len() > 25);
    for (name, id, pattern) in &patterns {
        assert_eq!(check_portable(pattern), Ok(()), "{name} {id} {pattern}");
        assert!(compile_regex(pattern).is_ok(), "{name} {id} {pattern}");
    }
}

#[test]
fn check_portable_refuses_what_means_something_else_elsewhere() {
    for bad in [
        "(?=a)",
        "(?!a)",
        "(?<=a)",
        "(?<!a)",
        "(?s).*",
        "(?i)a",
        "(a)\\1",
        "(?P<n>a)\\g<n>",
        "(?s:a)",
        "(?#c)",
        "(?<n>a)",
        "\\s",
        "\\w",
        "\\b",
        "\\p{L}",
        "\\k<n>",
        "\\<",
        "\\x4",
        "\\x{41}",
        "\\xzz",
        "a\\",
        "[a[b]]",
        "[[:alpha:]]",
        "[a&&b]",
        "[a--b]",
        "[a~~b]",
        "[]a]",
        "[^]a]",
        "\\0",
        "\\Z",
        "\\A",
        "\\z",
    ] {
        assert!(check_portable(bad).is_err(), "{bad}");
    }
    for good in [
        "PS.*",
        "(?:FA|FB).*",
        "EX05\\d{4}.+;",
        "KM1[\\x20-\\x3a\\x3c-\\x7e]{1,50};",
        "[^a]",
        "[a-c]+",
        "\\.\\-\\;",
        "[(?=]",
        "\\t\\n\\r\\f\\v\\D",
        "a(?:b|c)?",
        "[a\\]b]",
    ] {
        assert_eq!(check_portable(good), Ok(()), "{good}");
    }
    // a pattern the crate itself refuses, an unbalanced one, and the error text
    assert!(matches!(
        compile_regex("a)(b"),
        Err(GateError::Pattern { .. })
    ));
    assert!(matches!(
        compile_regex("(a"),
        Err(GateError::Pattern { .. })
    ));
    assert!(matches!(
        compile_regex("a{2,1}"),
        Err(GateError::Pattern { .. })
    ));
    assert!(matches!(
        compile_regex("(?i)a"),
        Err(GateError::Pattern { .. })
    ));
    assert!(GateError::Pattern {
        pattern: "x".into(),
        reason: "y".into()
    }
    .to_string()
    .contains("\"x\""));
    // a refused pattern in an entry that is open stops the load; in a closed entry it does not
    let entry = |opt: bool| {
        let mut e = json!({"id": "A", "match": {"kind": "regex", "pattern": "(?i)a"}});
        if opt {
            e["opt_in"] = json!("x");
        }
        e
    };
    let doc = synthetic(vec![entry(false)], vec![], Some(json!([{"key": "x"}])));
    assert!(Gate::from_documents(&doc, None, Path::Read, &none(), None).is_err());
    let doc = synthetic(vec![entry(true)], vec![], Some(json!([{"key": "x"}])));
    assert!(Gate::from_documents(&doc, None, Path::Read, &none(), None).is_ok());
    assert!(Gate::from_documents(&doc, None, Path::Read, &set(&["x"]), None).is_err());
    // the match is over the whole frame, with dot-all, read as Latin-1
    let rx = compile_regex("a.b").unwrap();
    assert!(rx.is_match(&latin1_text(b"a\nb")));
    assert!(rx.is_match(&latin1_text(b"a\xe9b")));
    assert!(!rx.is_match(&latin1_text(b"a\nbc")));
    assert!(!rx.is_match(&latin1_text(b"xa\nb")));
}

#[test]
fn the_read_opt_ins_are_derived_from_the_read_allowlist() {
    assert_eq!(
        read_opt_ins("ftx1").unwrap(),
        set(&["cat_settings", "p105"])
    );
    assert!(read_opt_ins("ft3185").unwrap().is_empty());
    assert!(matches!(
        read_opt_ins("ft991"),
        Err(GateError::UnknownRadio(_))
    ));
    // every one of them is declared, and the write-only ones are not among them
    assert!(read_opt_ins("ftx1").unwrap().is_subset(&all_opt()));
    assert!(!read_opt_ins("ftx1").unwrap().contains("link_change"));
}

#[test]
fn the_write_opt_ins_are_derived_from_the_write_set_without_the_ones_closed_on_write() {
    assert_eq!(
        write_opt_ins("ftx1").unwrap(),
        set(&["cat_settings", "link_change", "rt_extra"])
    );
    assert!(write_opt_ins("ft3185").unwrap().is_empty());
    assert!(matches!(
        write_opt_ins("ft991"),
        Err(GateError::UnknownRadio(_))
    ));
    assert!(write_opt_ins("ftx1").unwrap().is_subset(&all_opt()));
    // `p105` belongs to the read path only
    assert!(!write_opt_ins("ftx1").unwrap().contains("p105"));
    assert!(NEVER_ON_WRITE
        .iter()
        .all(|k| !write_opt_ins("ftx1").unwrap().contains(*k)));
}
