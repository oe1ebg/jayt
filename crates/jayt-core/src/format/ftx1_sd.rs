//! Format `ftx1_sd`: the FTX-1 microSD MEM LIST and MENU files. A 576-byte banner (nine lines; the ninth names the
//! kind, the file version and the checksum) and a 101,016-byte body obfuscated with a repeating additive key; the plain
//! body (format `ftx1_sd_body`) is a header and copies of regions of the radio image. This module reads the banner
//! (as the radio does: line 9 split at white space), checks the CRC-32 of the obfuscated body, removes the key, lays
//! the copies back at their image offsets and decodes the image with the generic walker into the radio document;
//! the container facts and the bytes that are not image data become `vendor.sd_memlist` / `vendor.sd_menu`.
//!
//! Everything the container is made of is data in `fields.json` (`ftx1_sd` `codec`, `ftx1_sd_body` `assembly`, the
//! regions with `copy_of`) and `menu_ftx1.json`. What lives in code, not in the dictionary (each marked where used):
//! the CRC-32 and key arithmetic that the `codec` parameters describe, which slots the file lists (the first two
//! slot categories: Normal and PMS), the grouping of the unlisted slots into runs, the layout of the sections of the
//! document, and the byte-run form `sd_bytes` of the radio-document schema (a zlib stream written by the fixed-Huffman
//! run writer below, so that the same bytes give the same text on every platform).

use std::collections::BTreeSet;

use base64::Engine;
use serde_json::{json, Map, Value};

use super::ftx1_image::{categories, layout_of_len, slot_label};
use super::walker::{self, At, Decoded as Fv};
use crate::detect::Detected;
use crate::document::{Decoded, Parsed};
use crate::error::{Error, Result};
use crate::menu;
use crate::spec::{spec, Spec};

const FORMAT: &str = "ftx1_sd";
const BODY: &str = "ftx1_sd_body";
const IMAGE: &str = "ftx1_image";
const IMAGE_LAYOUT: &str = "new";
const CHANNEL: &str = "ftx1.channel_record";
const MEM_CH_INFO: &str = "ftx1.mem_ch_info";

/// One file kind of the codec (`MemList`, `Menu`).
#[derive(Debug, Clone)]
pub struct Kind {
    /// Layout name of `ftx1_sd` / `ftx1_sd_body`.
    pub layout: String,
    /// Name in banner line 9.
    pub banner_name: String,
    /// The type word of the body header.
    pub body_type: u32,
}

/// The container rules of `ftx1_sd`, read from `fields.json`.
#[derive(Debug, Clone)]
pub struct Codec {
    key: Vec<u8>,
    table: [u32; 256],
    init: u32,
    xorout: u32,
    salt: Vec<u8>,
    lines: usize,
    width: usize,
    blank_lines: usize,
    line_end: Vec<u8>,
    fill: u8,
    template: String,
    /// The version word of banner and body header.
    pub version: u32,
    pub kinds: Vec<Kind>,
    pub banner_size: usize,
    pub body_size: usize,
}

fn spec_err(what: &str) -> Error {
    Error::Spec(format!("{FORMAT}: codec {what} missing or malformed"))
}

fn hex_param(v: &Value, name: &str) -> Result<Vec<u8>> {
    v.get(name)
        .and_then(Value::as_str)
        .and_then(walker::from_hex)
        .ok_or_else(|| spec_err(name))
}

fn num_param(v: &Value, name: &str) -> Result<u32> {
    let s = v
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| spec_err(name))?;
    u32::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| spec_err(name))
}

fn uint(v: &Value, name: &str) -> Result<usize> {
    v.get(name)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| spec_err(name))
}

impl Codec {
    /// The codec of the embedded spec.
    pub fn load(s: &Spec) -> Result<Codec> {
        let fmt = s
            .format(FORMAT)
            .ok_or_else(|| Error::Spec(format!("{FORMAT} is not a format")))?;
        let c = &fmt.codec;
        let part = |name: &str| c.get(name).ok_or_else(|| spec_err(name));
        let key = hex_param(part("obfuscation")?, "key_hex")?;
        let ck = part("checksum")?;
        if ck.get("kind").and_then(Value::as_str) != Some("crc32")
            || ck.get("reflected").and_then(Value::as_bool) != Some(true)
        {
            return Err(spec_err("checksum kind"));
        }
        // the polynomial is given in normal form; the reflected CRC uses its bit reversal
        let poly = num_param(ck, "polynomial")?.reverse_bits();
        let mut table = [0u32; 256];
        for (n, slot) in table.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { (c >> 1) ^ poly } else { c >> 1 };
            }
            *slot = c;
        }
        let banner = part("banner")?;
        let fill = *hex_param(banner, "fill_hex")?
            .first()
            .ok_or_else(|| spec_err("fill_hex"))?;
        let kinds = part("kinds")?
            .as_array()
            .ok_or_else(|| spec_err("kinds"))?
            .iter()
            .map(|k| {
                Ok(Kind {
                    layout: k
                        .get("layout")
                        .and_then(Value::as_str)
                        .ok_or_else(|| spec_err("kinds.layout"))?
                        .to_owned(),
                    banner_name: k
                        .get("banner_name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| spec_err("kinds.banner_name"))?
                        .to_owned(),
                    body_type: uint(k, "body_type")? as u32,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let region_size = |key: &str| {
            s.region(key)
                .map(|r| r.size)
                .ok_or_else(|| Error::Spec(format!("{key} is not a region")))
        };
        let codec = Codec {
            key,
            table,
            init: num_param(ck, "init")?,
            xorout: num_param(ck, "xorout")?,
            salt: hex_param(ck, "appended_hex")?,
            lines: uint(banner, "lines")?,
            width: uint(banner, "line_width")?,
            blank_lines: uint(banner, "blank_lines")?,
            line_end: hex_param(banner, "line_end_hex")?,
            fill,
            template: banner
                .get("template")
                .and_then(Value::as_str)
                .ok_or_else(|| spec_err("template"))?
                .to_owned(),
            version: uint(part("version")?, "value")? as u32,
            kinds,
            banner_size: region_size("ftx1_sd.banner")?,
            body_size: region_size("ftx1_sd.body")?,
        };
        if codec.key.is_empty()
            || codec.banner_size != (codec.width + codec.line_end.len()) * codec.lines
        {
            return Err(spec_err("banner size"));
        }
        Ok(codec)
    }

    /// Add the key to a plain body (obfuscate).
    pub fn encrypt(&self, plain: &[u8]) -> Vec<u8> {
        let n = self.key.len();
        plain
            .iter()
            .enumerate()
            .map(|(i, b)| b.wrapping_add(self.key[i % n]))
            .collect()
    }

    /// Subtract the key from an obfuscated body.
    pub fn decrypt(&self, enc: &[u8]) -> Vec<u8> {
        let n = self.key.len();
        enc.iter()
            .enumerate()
            .map(|(i, b)| b.wrapping_sub(self.key[i % n]))
            .collect()
    }

    /// The CRC-32 of the codec over `data` alone (init, reflected polynomial, final xor).
    pub fn crc32(&self, data: &[u8]) -> u32 {
        self.crc_run(data, &[])
    }

    fn crc_run(&self, a: &[u8], b: &[u8]) -> u32 {
        let mut c = self.init;
        for &x in a.iter().chain(b) {
            c = self.table[((c ^ u32::from(x)) & 0xFF) as usize] ^ (c >> 8);
        }
        c ^ self.xorout
    }

    /// The banner checksum of an obfuscated body: the CRC-32 of the body followed by the appended bytes.
    pub fn body_checksum(&self, enc: &[u8]) -> u32 {
        self.crc_run(enc, &self.salt)
    }

    /// The canonical banner of a file (writers emit only this).
    pub fn banner(&self, name: &str, version: u32, crc: u32) -> Vec<u8> {
        let line = self
            .template
            .replace("{name}", name)
            .replace("{version}", &version.to_string())
            .replace("{checksum}", &format!("{crc:08X}"));
        let mut blank = vec![self.fill; self.width];
        blank.extend(&self.line_end);
        let mut out = blank.repeat(self.blank_lines);
        let mut text = line.into_bytes();
        text.resize(self.width.max(text.len()), self.fill);
        out.extend(text);
        out.extend(&self.line_end);
        out
    }

    fn kind_by_name(&self, name: &str) -> Option<&Kind> {
        self.kinds.iter().find(|k| k.banner_name == name)
    }
}

/// Line 9 of the banner as the radio reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerLine {
    pub name: String,
    pub version: u32,
    pub checksum: u32,
    /// The banner is byte for byte the one a writer emits.
    pub canonical: bool,
}

/// Read the banner of `raw` leniently: line 9 split at any white space into name, decimal version and hexadecimal
/// checksum (rule of the `ftx1_sd` banner; the radio does not look at lines 1 to 8).
pub fn read_banner(codec: &Codec, raw: &[u8]) -> Result<BannerLine> {
    let step = codec.width + codec.line_end.len();
    let start = (codec.lines - 1) * step;
    let at = |msg: &str| Error::parse(start, "ftx1_sd.banner", msg.to_owned());
    let line = raw
        .get(start..start + step)
        .ok_or_else(|| at("the file ends inside the banner"))?;
    let Some(text) = line.strip_suffix(codec.line_end.as_slice()) else {
        return Err(at("banner line 9 does not end with the line end"));
    };
    let text = std::str::from_utf8(text)
        .ok()
        .filter(|t| t.is_ascii())
        .ok_or_else(|| at("banner line 9 is not ASCII"))?;
    let words: Vec<&str> = text.split_whitespace().collect();
    let [name, version, checksum] = words.as_slice() else {
        return Err(at("banner line 9 is not \"name version checksum\""));
    };
    let version: u32 = version
        .parse()
        .map_err(|_| at("banner version is not a decimal number"))?;
    let crc =
        u32::from_str_radix(checksum, 16).map_err(|_| at("banner checksum is not hexadecimal"))?;
    let canonical = checksum.len() == 8
        && codec.kind_by_name(name).is_some()
        && raw[..codec.banner_size] == codec.banner(name, version, crc)[..];
    Ok(BannerLine {
        name: (*name).to_owned(),
        version,
        checksum: crc,
        canonical,
    })
}

// ---------------------------------------------------------------------------------------------- byte runs (zlib)

/// Literal/length symbol of the fixed Huffman table of RFC 1951 3.2.6: (code, bit count).
fn fixed_code(sym: u32) -> (u32, u32) {
    match sym {
        0..=143 => (0x30 + sym, 8),
        144..=255 => (0x190 + sym - 144, 9),
        256..=279 => (sym - 256, 7),
        _ => (0xC0 + sym - 280, 8),
    }
}

/// Length codes 257..=284 of RFC 1951: (symbol, extra bits, smallest length).
const LEN_BASE: [(u32, u32, usize); 28] = [
    (257, 0, 3),
    (258, 0, 4),
    (259, 0, 5),
    (260, 0, 6),
    (261, 0, 7),
    (262, 0, 8),
    (263, 0, 9),
    (264, 0, 10),
    (265, 1, 11),
    (266, 1, 13),
    (267, 1, 15),
    (268, 1, 17),
    (269, 2, 19),
    (270, 2, 23),
    (271, 2, 27),
    (272, 2, 31),
    (273, 3, 35),
    (274, 3, 43),
    (275, 3, 51),
    (276, 3, 59),
    (277, 4, 67),
    (278, 4, 83),
    (279, 4, 99),
    (280, 4, 115),
    (281, 5, 131),
    (282, 5, 163),
    (283, 5, 195),
    (284, 5, 227),
];

struct Bits {
    acc: u64,
    n: u32,
    out: Vec<u8>,
}

impl Bits {
    /// Append `n` bits of `value`; a Huffman code is packed starting with its most significant bit.
    fn put(&mut self, value: u32, n: u32, msb_first: bool) {
        let v = if msb_first && n > 0 {
            value.reverse_bits() >> (32 - n)
        } else {
            value
        };
        self.acc |= u64::from(v) << self.n;
        self.n += n;
        while self.n >= 8 {
            self.out.push((self.acc & 0xFF) as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    fn code(&mut self, sym: u32) {
        let (c, n) = fixed_code(sym);
        self.put(c, n, true);
    }
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// A valid zlib stream (RFC 1950 with one fixed-Huffman block of RFC 1951) for `data` that does not depend on any
/// zlib implementation: a run of one repeated byte is a literal followed by distance-1 matches of up to 258 bytes.
/// The same input gives the same bytes on every platform; any zlib decoder reads it.
pub fn zlib_runs(data: &[u8]) -> Vec<u8> {
    let mut w = Bits {
        acc: 0,
        n: 0,
        out: Vec::new(),
    };
    w.put(1, 1, false); // final block
    w.put(1, 2, false); // fixed Huffman
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        w.code(u32::from(b));
        let mut j = i + 1;
        while j < data.len() && data[j] == b {
            j += 1;
        }
        let mut run = j - i - 1;
        i = j;
        while run >= 3 {
            let length = run.min(258);
            let (sym, extra, base) = if length == 258 {
                (285, 0, 258)
            } else {
                LEN_BASE
                    .iter()
                    .rev()
                    .find(|x| x.2 <= length)
                    .copied()
                    .unwrap_or(LEN_BASE[0])
            };
            w.code(sym);
            if extra > 0 {
                w.put((length - base) as u32, extra, false);
            }
            w.put(0, 5, true); // distance code 0 = distance 1
            run -= length;
        }
        for _ in 0..run {
            w.code(u32::from(b));
        }
    }
    w.put(0, 7, true); // end of block
    if w.n > 0 {
        let pad = 8 - w.n;
        w.put(0, pad, false);
    }
    let mut out = vec![0x78, 0x01];
    out.extend(w.out);
    out.extend(adler32(data).to_be_bytes());
    out
}

/// The document form of a run of bytes the file keeps verbatim (schema `sd_bytes`): all zero, or hash plus `b64z`.
pub fn sd_bytes(raw: &[u8]) -> Value {
    if raw.iter().all(|&b| b == 0) {
        return json!({"length": raw.len(), "zero": true});
    }
    json!({
        "length": raw.len(),
        "sha256": walker::sha256_hex(raw),
        "b64z": base64::engine::general_purpose::STANDARD.encode(zlib_runs(raw)),
    })
}

// ---------------------------------------------------------------------------------------------- the body

/// The plain body of a file: header facts and the image the copies make.
struct Body {
    kind: Kind,
    type_word: u32,
    version_word: u32,
    reserved: Vec<u8>,
    image: Vec<u8>,
}

fn field_of(s: &'static Spec, key: &str) -> Result<&'static crate::spec::Field> {
    s.fields
        .iter()
        .find(|f| f.key == key)
        .ok_or_else(|| Error::Spec(format!("{key} is not a field")))
}

fn header_bytes(body: &[u8], key: &str, s: &'static Spec) -> Result<Vec<u8>> {
    let f = field_of(s, &format!("{BODY}.header.{key}"))?;
    let h = s
        .region(&format!("{BODY}.header"))
        .ok_or_else(|| Error::Spec(format!("{BODY}.header is not a region")))?;
    let at = h.offset + f.offset;
    body.get(at..at + f.size)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| {
            Error::parse(
                at,
                format!("{BODY}.header"),
                "the body ends inside the header",
            )
        })
}

fn le32(b: &[u8]) -> u32 {
    b.iter().rev().fold(0, |a, &x| (a << 8) | u32::from(x))
}

/// The regions of the body that copy an image region, in body order.
fn copies(s: &'static Spec, layout: &str) -> Vec<&'static crate::spec::Region> {
    let mut v: Vec<_> = s
        .regions
        .iter()
        .filter(|r| {
            r.format == BODY && r.copy_of.is_some() && r.layouts.iter().any(|l| l == layout)
        })
        .collect();
    v.sort_by_key(|r| r.offset);
    v
}

fn region(s: &'static Spec, key: &str) -> Result<&'static crate::spec::Region> {
    s.region(key)
        .ok_or_else(|| Error::Spec(format!("{key} is not a region")))
}

/// Lay the copies of a plain body at their image offsets (the rest of the image is zero): the rule of
/// `ftx1_sd_body` regions with `copy_of`.
fn image_from_body(s: &'static Spec, layout: &str, body: &[u8]) -> Result<Vec<u8>> {
    let size = s
        .format(IMAGE)
        .and_then(|f| f.layout(IMAGE_LAYOUT))
        .ok_or_else(|| Error::Spec(format!("{IMAGE} has no layout {IMAGE_LAYOUT}")))?
        .size;
    let mut image = vec![0u8; size];
    for r in copies(s, layout) {
        let src = region(s, r.copy_of.as_deref().unwrap_or_default())?;
        let from = body
            .get(r.offset..r.offset + r.size)
            .ok_or_else(|| Error::parse(r.offset, &r.key, "the body ends inside the region"))?;
        let to = image
            .get_mut(src.offset..src.offset + r.size)
            .ok_or_else(|| Error::Spec(format!("{}: copy does not fit the image", r.key)))?;
        to.copy_from_slice(from);
    }
    Ok(image)
}

fn read_body(s: &'static Spec, codec: &Codec, kind: &Kind, body: &[u8]) -> Result<Body> {
    let type_word = le32(&header_bytes(body, "body_type", s)?);
    if type_word != kind.body_type {
        return Err(Error::parse(
            codec.banner_size,
            format!("{BODY}.header"),
            format!(
                "the banner names {}, the body type word is {type_word}",
                kind.banner_name
            ),
        ));
    }
    Ok(Body {
        kind: kind.clone(),
        type_word,
        version_word: le32(&header_bytes(body, "version", s)?),
        reserved: header_bytes(body, "reserved", s)?,
        image: image_from_body(s, &kind.layout, body)?,
    })
}

// ---------------------------------------------------------------------------------------------- the document

fn entry(rec: &[u8], at: At, head: Map<String, Value>) -> Result<Value> {
    let mut m = head;
    walker::decode_record(CHANNEL, rec, at, &mut m)?;
    if let Some(h) = walker::residual_hex(CHANNEL, rec)? {
        m.insert("unknown_hex".into(), h.into());
    }
    Ok(Value::Object(m))
}

fn bits_of(v: Option<Value>) -> BTreeSet<usize> {
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_u64().map(|n| n as usize))
            .collect(),
        _ => BTreeSet::new(),
    }
}

fn leaves(v: &Value) -> usize {
    match v {
        Value::Object(m) => m.values().map(leaves).sum(),
        _ => 1,
    }
}

/// The `other` section: the fields outside the menu and the channel lists that the copied blocks hold (fields with a
/// document key below `other.`, of the records of the blocks without a count).
fn other_section(s: &'static Spec, layout: &str, image: &[u8]) -> Result<Value> {
    let plans = walker::plans()?;
    let mut other = Map::new();
    for r in copies(s, layout) {
        let Some(rk) = r.record.as_deref().filter(|_| r.count.is_none()) else {
            continue;
        };
        let size = s
            .record(rk)
            .ok_or_else(|| Error::Spec(format!("unknown record {rk}")))?
            .size;
        let io = region(s, r.copy_of.as_deref().unwrap_or_default())?.offset;
        let rec = image
            .get(io..io + size)
            .ok_or_else(|| Error::parse(io, &r.key, "image ends before the record"))?;
        for f in plans.fields(rk) {
            let Some(path) = f.doc_key.as_deref().and_then(|k| k.strip_prefix("other.")) else {
                continue;
            };
            if f.kind != "decoded" || f.ty == "record" {
                continue;
            }
            let v = match walker::decode_field(f, rec, At::new(io, &r.key))? {
                Fv::Value(Value::Array(a)) => Value::Array(a),
                // rule: a counted field is a list even for a count of one
                Fv::Value(v) if f.count.is_some() => Value::Array(vec![v]),
                Fv::Value(v) => v,
                Fv::Raw(h) => Value::String(h),
            };
            walker::set_path(&mut other, path, v);
        }
    }
    Ok(Value::Object(other))
}

/// The `unknown_hex` listing of the copied blocks (rule `rt_undecoded_listing`): per block the bytes no decoded field
/// covers, without the bytes of a child region (the Menu length field); entries of `entry_records` and counted blocks
/// are decoded as a whole.
fn unknown_listing(s: &'static Spec, layout: &str, image: &[u8]) -> Result<Vec<Value>> {
    let rule = s
        .normalisation_rule("rt_undecoded_listing")
        .map(|r| &r["params"])
        .ok_or_else(|| Error::Spec("rt_undecoded_listing missing".into()))?;
    let min_zero = rule["min_zero_run"]
        .as_u64()
        .ok_or_else(|| Error::Spec("rt_undecoded_listing.min_zero_run missing".into()))?
        as usize;
    let entry_records: Vec<&str> = rule["entry_records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let plans = walker::plans()?;
    let mut spans: Vec<(String, usize, usize)> = Vec::new();
    let mut add = |name: &str, a: usize, b: usize| {
        if b <= a {
            return;
        }
        match spans.last_mut() {
            Some(l) if l.0 == name && l.2 == a => l.2 = b,
            _ => spans.push((name.to_owned(), a, b)),
        }
    };
    for r in copies(s, layout) {
        let name = walker::doc_name(r, layout);
        let io = region(s, r.copy_of.as_deref().unwrap_or_default())?.offset;
        let skip: Vec<(usize, usize)> = s
            .regions
            .iter()
            .filter(|c| {
                c.parent.as_deref() == Some(r.key.as_str()) && c.layouts.iter().any(|l| l == layout)
            })
            .map(|c| (io + c.offset - r.offset, io + c.offset - r.offset + c.size))
            .collect();
        let mut put = |a: usize, b: usize| {
            let mut pieces = vec![(a, b)];
            for &(ss, se) in &skip {
                pieces = pieces
                    .into_iter()
                    .flat_map(|(x, y)| {
                        if se <= x || ss >= y {
                            vec![(x, y)]
                        } else {
                            let mut v = Vec::new();
                            if x < ss {
                                v.push((x, ss));
                            }
                            if se < y {
                                v.push((se, y));
                            }
                            v
                        }
                    })
                    .collect();
            }
            for (x, y) in pieces {
                add(&name, x, y);
            }
        };
        match r.record.as_deref() {
            None if r.kind == "unknown" || r.kind == "zero" => put(io, io + r.size),
            Some(rk) if r.count.is_none() && !entry_records.contains(&rk) => {
                let size = s.record(rk).map_or(0, |x| x.size);
                let mut dec = vec![false; size];
                for f in plans.fields(rk) {
                    if f.kind == "decoded" {
                        for d in dec.iter_mut().skip(f.offset).take(f.size) {
                            *d = true;
                        }
                    }
                }
                let mut i = 0;
                while i < size {
                    if dec[i] {
                        i += 1;
                    } else {
                        let mut j = i;
                        while j < size && !dec[j] {
                            j += 1;
                        }
                        put(io + i, io + j);
                        i = j;
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (name, a, b) in spans {
        for (off, len, zero) in walker::segment(image, a, b, min_zero) {
            out.push(walker::unknown_entry(
                &name,
                off,
                &image[off..off + len],
                zero,
            ));
        }
    }
    Ok(out)
}

struct Sections {
    doc: Map<String, Value>,
    vendor: Map<String, Value>,
    info: Map<String, Value>,
}

fn memlist_sections(s: &'static Spec, body: &Body, plain_body: &[u8]) -> Result<Sections> {
    let image = &body.image;
    let cats = categories(IMAGE_LAYOUT)?;
    let rec_size = s.record(CHANNEL).map_or(89, |r| r.size);
    // rule: the file lists the slots of the first two categories (Normal, PMS); the other slots have no record in it
    let listed_cats: Vec<_> = cats
        .iter()
        .filter(|c| c.name == "normal" || c.name == "pms")
        .collect();
    let slots_in_file: usize = listed_cats.iter().map(|c| c.count).sum();

    let mi = region(s, &format!("{IMAGE}.mem_ch_info"))?;
    let mi_bytes = image
        .get(mi.offset..mi.offset + mi.size)
        .ok_or_else(|| Error::parse(mi.offset, &mi.key, "image ends before the region"))?;
    let mut info = Map::new();
    walker::decode_record(
        MEM_CH_INFO,
        mi_bytes,
        At::new(mi.offset, &mi.key),
        &mut info,
    )?;
    let used = bits_of(info.remove("used"));
    let scan_skip = bits_of(info.remove("scan_skip"));
    let mgrp = bits_of(info.remove("mgrp"));
    let derived = walker::get_path(
        &Value::Object(info.clone()),
        "vendor.adms19.mem_ch_info.derived_bits",
    )
    .cloned()
    .unwrap_or_else(|| json!({}));
    let memory_info = info.remove("memory_info").unwrap_or_else(|| json!({}));

    let slot_offset = |slot: usize| {
        cats.iter()
            .find(|c| (c.first_slot..c.first_slot + c.count).contains(&slot))
            .map(|c| (c, c.offset + (slot - c.first_slot) * rec_size))
    };
    let mut channels = Vec::new();
    let mut pms = Vec::new();
    let mut listed = BTreeSet::new();
    for slot in (0..slots_in_file).filter(|s| used.contains(s)) {
        let Some((cat, off)) = slot_offset(slot) else {
            continue;
        };
        let rec = &image[off..off + rec_size];
        let mut head = Map::new();
        head.insert("slot".into(), slot.into());
        head.insert(
            "number".into(),
            slot_label(&cat.name, slot - cat.first_slot).into(),
        );
        head.insert("used".into(), true.into());
        head.insert("scan_skip".into(), scan_skip.contains(&slot).into());
        head.insert("mgrp".into(), mgrp.contains(&slot).into());
        let key = format!("{IMAGE}.mem_ch_{IMAGE_LAYOUT}.{}", cat.name);
        let e = entry(rec, At::new(off, &key), head)?;
        if cat.name == "normal" {
            channels.push(e);
        } else {
            pms.push(e);
        }
        listed.insert(slot);
    }

    // HOME
    let home = region(s, &format!("{IMAGE}.home"))?;
    let bands = s
        .enumeration("ftx1.home_band")
        .ok_or_else(|| Error::Spec("enum ftx1.home_band missing".into()))?;
    let mut home_list = Vec::new();
    for i in 0..home.count.unwrap_or(1) {
        let off = home.offset + i * rec_size;
        let rec = image
            .get(off..off + rec_size)
            .ok_or_else(|| Error::parse(off, &home.key, "image ends before the record"))?;
        let mut head = Map::new();
        let band = bands
            .values
            .iter()
            .find(|v| v.value == i as i64)
            .map_or(Value::from(i), |v| Value::String(v.name.clone()));
        head.insert("band".into(), band);
        head.insert("index".into(), i.into());
        home_list.push(entry(rec, At::new(off, &home.key), head)?);
    }

    // PMG
    let pmg = region(s, &format!("{IMAGE}.pmg"))?;
    let list = field_of(s, "ftx1.pmg.channels")?;
    let mut pmg_list = Vec::new();
    for i in 0..list.count.unwrap_or(1) {
        let off = pmg.offset + list.offset + i * rec_size;
        let rec = image
            .get(off..off + rec_size)
            .ok_or_else(|| Error::parse(off, &pmg.key, "image ends before the record"))?;
        let mut head = Map::new();
        head.insert("index".into(), i.into());
        pmg_list.push(entry(rec, At::new(off, &pmg.key), head)?);
    }

    // bits no listed channel owns
    let mut extra = Map::new();
    for (key, set) in [("used", &used), ("scan_skip", &scan_skip), ("mgrp", &mgrp)] {
        let list: Vec<Value> = set
            .iter()
            .filter(|b| !listed.contains(b))
            .map(|&b| Value::from(b))
            .collect();
        if !list.is_empty() {
            extra.insert(key.into(), Value::Array(list));
        }
    }
    let used_without_record = extra
        .get("used")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let mut mci = Map::new();
    mci.insert("derived_bits".into(), derived);
    if !extra.is_empty() {
        mci.insert("extra_bits".into(), Value::Object(extra));
    }

    // slots of the file that no listed channel uses keep their record, in runs of equal records
    let unused: Vec<Value> = walker::runs(
        (0..slots_in_file)
            .filter(|s| !used.contains(s))
            .filter_map(|slot| slot_offset(slot).map(|(_, off)| (slot, image[off..off + rec_size].to_vec()))),
    )
    .into_iter()
    .map(|(first, count, rec)| json!({"first_slot": first, "count": count, "record_hex": walker::hex(&rec)}))
    .collect();

    let pad = region(s, &format!("{BODY}.pad"))?;
    let pad_doc = sd_bytes(&plain_body[pad.offset..pad.offset + pad.size]);

    let mut doc = Map::new();
    let counts = json!({"normal": channels.len(), "pms": pms.len()});
    let pad_zero = pad_doc.get("zero").is_some();
    doc.insert("channels".into(), Value::Array(channels));
    doc.insert("pms".into(), Value::Array(pms));
    doc.insert("home".into(), Value::Array(home_list));
    doc.insert("memory_info".into(), memory_info);
    doc.insert("pmg".into(), Value::Array(pmg_list));
    doc.insert("other".into(), other_section(s, &body.kind.layout, image)?);

    let mut v = Map::new();
    v.insert("mem_ch_info".into(), Value::Object(mci));
    v.insert("unused_slot_records".into(), Value::Array(unused));
    v.insert("pad".into(), pad_doc);
    let mut facts = Map::new();
    facts.insert("slots_used".into(), counts);
    facts.insert(
        "used_bits_without_record".into(),
        used_without_record.into(),
    );
    facts.insert("pad_zero".into(), pad_zero.into());
    Ok(Sections {
        doc,
        vendor: v,
        info: facts,
    })
}

fn menu_sections(s: &'static Spec, body: &Body, plain_body: &[u8]) -> Result<Sections> {
    let image = &body.image;
    let rec_size = s.record(CHANNEL).map_or(89, |r| r.size);
    let mut settings = Map::new();
    let mut settings_raw = Map::new();
    let mut function_raw = Map::new();
    for item in menu::ftx1_items()? {
        let v = item.decode(&item.gather(image));
        let rest = item
            .doc_key
            .strip_prefix("settings.")
            .unwrap_or(&item.doc_key);
        match v.shown {
            Some(val) => walker::set_path(&mut settings, rest, val),
            None if item.function => {
                let k = item
                    .doc_key
                    .strip_prefix("settings.function.")
                    .unwrap_or(&item.doc_key);
                function_raw.insert(k.to_owned(), v.raw);
            }
            None => {
                settings_raw.insert(item.key.clone(), v.raw);
            }
        }
    }
    let qmb = region(s, &format!("{IMAGE}.qmb"))?;
    let list = field_of(s, "ftx1.qmb.channels")?;
    let mut qmb_list = Vec::new();
    for i in 0..list.count.unwrap_or(1) {
        let off = qmb.offset + list.offset + i * rec_size;
        let rec = image
            .get(off..off + rec_size)
            .ok_or_else(|| Error::parse(off, &qmb.key, "image ends before the record"))?;
        let mut head = Map::new();
        head.insert("index".into(), i.into());
        qmb_list.push(entry(rec, At::new(off, &qmb.key), head)?);
    }
    let shown = leaves(&Value::Object(settings.clone()));
    let items_raw = settings_raw.len() + function_raw.len();

    let slice = |key: &str| -> Result<&[u8]> {
        let r = region(s, &format!("{BODY}.{key}"))?;
        plain_body
            .get(r.offset..r.offset + r.size)
            .ok_or_else(|| Error::parse(r.offset, &r.key, "the body ends inside the region"))
    };
    let tail = sd_bytes(slice("tail")?);
    let tail_zero = tail.get("zero").is_some();
    let mut v = Map::new();
    v.insert("prefix_hex".into(), walker::hex(slice("prefix")?).into());
    v.insert(
        "length_field_hex".into(),
        walker::hex(slice("length_field")?).into(),
    );
    if !settings_raw.is_empty() {
        v.insert("settings_raw".into(), Value::Object(settings_raw));
    }
    if !function_raw.is_empty() {
        v.insert("function_raw".into(), Value::Object(function_raw));
    }
    v.insert("tail".into(), tail);

    let mut doc = Map::new();
    doc.insert("settings".into(), Value::Object(settings));
    doc.insert("qmb".into(), Value::Array(qmb_list));
    doc.insert("other".into(), other_section(s, &body.kind.layout, image)?);
    let mut facts = Map::new();
    facts.insert("items_shown".into(), shown.into());
    facts.insert("items_raw".into(), items_raw.into());
    facts.insert("tail_zero".into(), tail_zero.into());
    Ok(Sections {
        doc,
        vendor: v,
        info: facts,
    })
}

/// Parse a file detected as `ftx1_sd`.
pub fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let s = spec()?;
    let codec = Codec::load(s)?;
    if bytes.len() != codec.banner_size + codec.body_size {
        return Err(Error::parse(
            0,
            FORMAT,
            format!(
                "{} bytes, a microSD file has {}",
                bytes.len(),
                codec.banner_size + codec.body_size
            ),
        ));
    }
    let mut detected = detected.clone();
    let line = read_banner(&codec, bytes)?;
    let kind = codec
        .kind_by_name(&line.name)
        .ok_or_else(|| {
            Error::parse(
                codec.banner_size - codec.width - codec.line_end.len(),
                "ftx1_sd.banner",
                format!("banner name {:?} is no known kind", line.name),
            )
        })?
        .clone();
    if !line.canonical {
        detected.notes.push(
            "banner is not in the canonical form (spacing or blank lines; check rule sd_banner_spacing)".into(),
        );
    }
    let enc = &bytes[codec.banner_size..];
    let calc = codec.body_checksum(enc);
    if calc != line.checksum {
        return Err(Error::parse(
            codec.banner_size,
            "ftx1_sd.body",
            format!(
                "checksum: banner {:08X}, computed {calc:08X}",
                line.checksum
            ),
        ));
    }
    let plain = codec.decrypt(enc);
    let body = read_body(s, &codec, &kind, &plain)?;
    let mut sec = if kind.layout == "memlist" {
        memlist_sections(s, &body, &plain)?
    } else {
        menu_sections(s, &body, &plain)?
    };

    let vendor_key = format!("sd_{}", kind.layout);
    let mut v = Map::new();
    v.insert(
        "container".into(),
        json!({
            "banner_version": line.version,
            "type": body.type_word,
            "version": body.version_word,
            "reserved_hex": walker::hex(&body.reserved),
        }),
    );
    v.extend(sec.vendor);
    let mut doc = Map::new();
    doc.insert("radio".into(), detected.radio.clone().into());
    doc.insert(
        "layout".into(),
        layout_of_len(body.image.len())?.name.clone().into(),
    );
    doc.insert(
        "source".into(),
        json!({"format": FORMAT, "file": {"size": bytes.len(), "sha256": walker::sha256_hex(bytes)}}),
    );
    doc.append(&mut sec.doc);
    doc.insert("vendor".into(), json!({ vendor_key: Value::Object(v) }));
    doc.insert(
        "unknown_hex".into(),
        Value::Array(unknown_listing(s, &kind.layout, &body.image)?),
    );

    let mut info = Map::new();
    info.insert("format".into(), FORMAT.into());
    info.insert("radio".into(), detected.radio.clone().into());
    info.insert("kind".into(), kind.layout.clone().into());
    info.insert("file_size".into(), bytes.len().into());
    info.insert(
        "banner".into(),
        json!({"name": line.name, "version": line.version, "checksum": format!("{:08X}", line.checksum)}),
    );
    info.insert(
        "body".into(),
        json!({"offset": codec.banner_size, "length": plain.len(), "type": body.type_word, "version": body.version_word}),
    );
    info.append(&mut sec.info);
    Ok(Parsed::new(detected, bytes.to_vec()).with_decoded(Decoded {
        plain: Value::Object(doc),
        lossless_extra: Vec::new(),
        info: Value::Object(info),
        shifts: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::ZlibDecoder;
    use std::io::Read;

    fn codec() -> Codec {
        Codec::load(spec().unwrap()).unwrap()
    }

    fn inflate(z: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        ZlibDecoder::new(z).read_to_end(&mut out).unwrap();
        out
    }

    /// A syntactically valid, checksummed file of `kind` around the plain body `plain`.
    pub(crate) fn file(c: &Codec, name: &str, plain: &[u8]) -> Vec<u8> {
        let enc = c.encrypt(plain);
        let mut f = c.banner(name, c.version, c.body_checksum(&enc));
        f.extend(enc);
        f
    }

    fn detected() -> Detected {
        Detected {
            format: FORMAT.into(),
            layout: "memlist".into(),
            radio: "FTX-1".into(),
            size: 101_592,
            image_state: None,
            sd_kind: Some("MemList".into()),
            notes: vec![],
        }
    }

    fn plain_body(c: &Codec, kind: &Kind) -> Vec<u8> {
        let mut b = vec![0u8; c.body_size];
        b[..4].copy_from_slice(&kind.body_type.to_le_bytes());
        b[4..8].copy_from_slice(&c.version.to_le_bytes());
        b
    }

    #[test]
    fn crc32_is_the_standard_one() {
        assert_eq!(codec().crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(codec().crc32(b""), 0);
    }

    #[test]
    fn the_key_is_added_and_removed() {
        let c = codec();
        let plain: Vec<u8> = (0..200u32).map(|i| (i * 7) as u8).collect();
        let enc = c.encrypt(&plain);
        assert_ne!(enc, plain);
        assert_eq!(enc[0], plain[0].wrapping_add(0x1E));
        assert_eq!(c.decrypt(&enc), plain);
    }

    #[test]
    fn codec_facts_come_from_the_spec() {
        let c = codec();
        assert_eq!((c.banner_size, c.body_size, c.version), (576, 101_016, 80));
        assert_eq!(c.kinds.len(), 2);
        let b = c.banner("Menu", 80, 0x2F97_3F7F);
        assert_eq!(b.len(), 576);
        assert!(b.ends_with(
            b"Menu  80  2F973F7F"
                .iter()
                .chain(&[b' '; 44])
                .chain(b"\r\n")
                .copied()
                .collect::<Vec<u8>>()
                .as_slice()
        ));
    }

    #[test]
    fn the_banner_is_read_leniently_and_canonical_is_detected() {
        let c = codec();
        let canon = c.banner("MemList", 80, 0xDEAD_BEEF);
        let l = read_banner(&c, &canon).unwrap();
        assert_eq!(
            (l.name.as_str(), l.version, l.checksum, l.canonical),
            ("MemList", 80, 0xDEAD_BEEF, true)
        );
        // other spacing, tabs, lower-case hex, a short checksum: read like the radio, not canonical
        let mut odd = canon.clone();
        let start = 8 * 64;
        let line = format!("{:<62}", "MemList\t80 deadbeef");
        odd[start..start + 62].copy_from_slice(line.as_bytes());
        let l = read_banner(&c, &odd).unwrap();
        assert_eq!(
            (l.version, l.checksum, l.canonical),
            (80, 0xDEAD_BEEF, false)
        );
        let mut short = canon.clone();
        let line = format!("{:<62}", "MemList  80  BEEF");
        short[start..start + 62].copy_from_slice(line.as_bytes());
        assert!(!read_banner(&c, &short).unwrap().canonical);
        // blank lines that are not blank: still read, not canonical
        let mut text = canon.clone();
        text[3] = b'x';
        assert!(!read_banner(&c, &text).unwrap().canonical);
        // an unknown name is read but not canonical
        let other = c.banner("Other", 80, 1);
        assert!(!read_banner(&c, &other).unwrap().canonical);
    }

    #[test]
    fn a_broken_banner_is_a_parse_error_with_offset_and_region() {
        let c = codec();
        let canon = c.banner("Menu", 80, 1);
        let bad = |edit: &dyn Fn(&mut Vec<u8>)| {
            let mut b = canon.clone();
            edit(&mut b);
            read_banner(&c, &b).unwrap_err()
        };
        let e = bad(&|b| b[574] = b'x');
        assert_eq!(e.location().unwrap().offset, 512);
        assert_eq!(e.location().unwrap().region, "ftx1_sd.banner");
        bad(&|b| b[512] = 0xC3);
        bad(&|b| b[515] = 0xFF);
        bad(&|b| b[520..530].fill(b' '));
        bad(&|b| b[521] = b'x');
        bad(&|b| b[525] = b'g');
        assert!(read_banner(&c, &canon[..100]).is_err());
    }

    #[test]
    fn zlib_runs_is_a_valid_stream_for_every_kind_of_run() {
        for data in [
            vec![],
            vec![0u8],
            vec![0u8; 3],
            vec![7u8; 4],
            vec![0xFFu8; 1000],
            vec![9u8; 259],
            vec![9u8; 260],
            (0..=255u8).collect::<Vec<_>>(),
            [vec![1u8; 300], vec![200u8; 5], vec![3u8, 4, 5]].concat(),
            (0..5000u32)
                .map(|i| if i % 7 < 3 { 0 } else { (i % 251) as u8 })
                .collect(),
        ] {
            assert_eq!(inflate(&zlib_runs(&data)), data, "{} bytes", data.len());
        }
        // deterministic: a fixed text for a fixed input
        assert_eq!(
            base64::engine::general_purpose::STANDARD.encode(zlib_runs(&[5u8; 10])),
            "eAFjhQMAAR0AMw=="
        );
    }

    #[test]
    fn sd_bytes_has_two_forms() {
        assert_eq!(sd_bytes(&[0, 0, 0]), json!({"length": 3, "zero": true}));
        let v = sd_bytes(&[1, 1, 1, 1, 2]);
        assert_eq!(v["length"], 5);
        assert_eq!(v["sha256"], walker::sha256_hex(&[1, 1, 1, 1, 2]));
        let z = base64::engine::general_purpose::STANDARD
            .decode(v["b64z"].as_str().unwrap())
            .unwrap();
        assert_eq!(inflate(&z), [1, 1, 1, 1, 2]);
    }

    #[test]
    fn an_empty_memlist_body_parses_and_a_bad_checksum_is_refused() {
        let c = codec();
        let kind = c.kind_by_name("MemList").unwrap().clone();
        let f = file(&c, "MemList", &plain_body(&c, &kind));
        let p = parse(&detected(), &f).unwrap();
        let info = p.info().unwrap();
        assert_eq!(info["kind"], "memlist");
        assert_eq!(info["slots_used"], json!({"normal": 0, "pms": 0}));
        assert!(p.detected().notes.is_empty());
        let mut bad = f.clone();
        bad[600] ^= 1;
        let e = parse(&detected(), &bad).unwrap_err();
        assert_eq!(e.location().unwrap().offset, 576);
        assert_eq!(e.location().unwrap().region, "ftx1_sd.body");
        // a wrong size, an unknown kind and a kind that disagrees with the type word
        assert!(parse(&detected(), &f[..1000]).is_err());
        let other = file(&c, "Other", &plain_body(&c, &kind));
        assert!(parse(&detected(), &other).is_err());
        let menu_name = file(&c, "Menu", &plain_body(&c, &kind));
        let e = parse(&detected(), &menu_name).unwrap_err();
        assert!(e.to_string().contains("type word"), "{e}");
        let mut short = plain_body(&c, &kind);
        short.truncate(10);
        assert!(read_body(spec().unwrap(), &c, &kind, &short).is_err());
    }

    #[test]
    fn a_banner_with_other_spacing_parses_with_a_note() {
        let c = codec();
        let kind = c.kind_by_name("Menu").unwrap().clone();
        let plain = plain_body(&c, &kind);
        let mut f = file(&c, "Menu", &plain);
        let crc = c.body_checksum(&f[576..]);
        let line = format!("{:<62}", format!("Menu 80 {crc:x}"));
        f[512..574].copy_from_slice(line.as_bytes());
        let p = parse(&detected(), &f).unwrap();
        assert_eq!(p.detected().notes.len(), 1);
        assert_eq!(p.info().unwrap()["banner"]["version"], 80);
    }

    #[test]
    fn menu_documents_hold_the_container_facts() {
        let c = codec();
        let kind = c.kind_by_name("Menu").unwrap().clone();
        let f = file(&c, "Menu", &plain_body(&c, &kind));
        let p = parse(&detected(), &f).unwrap();
        let doc = p
            .export(crate::ExportOptions {
                mode: crate::ExportMode::Plain,
                country: None,
            })
            .unwrap();
        assert_eq!(doc["vendor"]["sd_menu"]["container"]["type"], 1);
        assert_eq!(doc["vendor"]["sd_menu"]["tail"]["zero"], true);
        assert_eq!(doc["layout"], "new");
        assert_eq!(doc["qmb"].as_array().unwrap().len(), 10);
        assert!(doc.get("channels").is_none());
    }
}
