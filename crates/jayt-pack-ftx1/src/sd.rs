//! Format `ftx1_sd`: the FTX-1 microSD MEM LIST and MENU files. A 576-byte banner (nine lines; the ninth names the
//! kind, the file version and the checksum) and a 101,016-byte body obfuscated with a repeating additive key; the plain
//! body (format `ftx1_sd_body`, which is no file format) is a header and copies of regions of the radio image. The
//! rules are those of the core library's module of the same name, without a template.
//!
//! Everything the container is made of is data in the pack's spec: `params.codec` of `ftx1_sd`, `params.assembly` and
//! `params.copies` of `ftx1_sd_body`, and the menu dictionary. What lives in code, not in the dictionary (each marked
//! where used): the CRC-32 and key arithmetic that the `codec` parameters describe, which slots the file lists (the
//! first two slot categories: Normal and PMS), the grouping of the unlisted slots into runs, the layout of the sections
//! of the document, and the byte-run form `sd_bytes` of the radio-document schema (a zlib stream written by the
//! fixed-Huffman run writer below, so that the same bytes give the same text on every platform).

use std::collections::BTreeSet;

use base64::Engine;
use rigpack_codec::format::walker::{self, At, FieldValue};
use rigpack_codec::{Decoded, Detected, Error, Parsed, Result, Secrets};
use serde_json::{json, Map, Value};

use crate::image::{
    bits_of, categories, check_entry_keys, codec, encode_entry, entry, entry_keys, layout_of_len,
    park_unowned_derived, slot_label,
};
use crate::menu;
use crate::normalise;
use crate::spec::{pack_spec, Field, Region};

pub(crate) const FORMAT: &str = "ftx1_sd";
pub(crate) const BODY: &str = "ftx1_sd_body";
const IMAGE: &str = "ftx1_image";
const IMAGE_LAYOUT: &str = "new";
const CHANNEL: &str = "ftx1.channel_record";
const MEM_CH_INFO: &str = "ftx1.mem_ch_info";

/// One file kind of the codec (`MemList`, `Menu`).
#[derive(Debug, Clone)]
pub(crate) struct Kind {
    /// Layout name of `ftx1_sd` / `ftx1_sd_body`.
    pub layout: String,
    /// Name in banner line 9.
    pub banner_name: String,
    /// The type word of the body header.
    pub body_type: u32,
}

/// The container rules of `ftx1_sd`, read from `params.codec` of the format.
#[derive(Debug, Clone)]
pub(crate) struct Codec {
    key: Vec<u8>,
    table: [u32; 256],
    init: u32,
    xorout: u32,
    salt: Vec<u8>,
    pub lines: usize,
    pub width: usize,
    pub blank_lines: usize,
    pub line_end: Vec<u8>,
    pub fill: u8,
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

/// The `codec` member of the format `ftx1_sd` (`params.codec`).
pub(crate) fn codec_params() -> Result<&'static Value> {
    pack_spec()
        .format(FORMAT)
        .and_then(|f| f.params.get("codec"))
        .ok_or_else(|| Error::Spec(format!("{FORMAT}: params.codec missing")))
}

impl Codec {
    /// The codec of the embedded spec.
    pub fn load() -> Result<Codec> {
        let s = pack_spec();
        let c = codec_params()?;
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
    #[cfg(test)]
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

    /// The text of the banner line template (`{name}  {version}  {checksum}`).
    pub fn template(&self) -> &str {
        &self.template
    }

    pub fn kind_by_name(&self, name: &str) -> Option<&Kind> {
        self.kinds.iter().find(|k| k.banner_name == name)
    }

    /// The length of a banner line with its line end.
    pub fn step(&self) -> usize {
        self.width + self.line_end.len()
    }
}

/// Line 9 of the banner as the radio reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BannerLine {
    pub name: String,
    pub version: u32,
    pub checksum: u32,
    /// The banner is byte for byte the one a writer emits.
    pub canonical: bool,
}

/// Read the banner of `raw` leniently: line 9 split at any white space into name, decimal version and hexadecimal
/// checksum (rule of the `ftx1_sd` banner; the radio does not look at lines 1 to 8).
pub(crate) fn read_banner(codec: &Codec, raw: &[u8]) -> Result<BannerLine> {
    let step = codec.step();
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

// ------------------------------------------------------------------------------------------------- detection

/// A microSD file is detected by its banner: a layout of the file's size, line 9 ending with the line end and reading
/// `name version checksum` with a known kind name. A damaged banner is no detection ([`identify_loose`]).
pub(crate) fn detect(bytes: &[u8]) -> Option<Detected> {
    let f = pack_spec().format(FORMAT)?;
    let c = Codec::load().ok()?;
    let layout = f
        .layouts
        .iter()
        .find(|l| !l.variable && l.size == bytes.len())?;
    let start = (c.lines - 1) * c.step();
    let line = bytes.get(start..start + c.step())?;
    if !line.ends_with(&c.line_end) {
        return None;
    }
    let text = std::str::from_utf8(&line[..c.width]).ok()?;
    if !text.is_ascii() {
        return None;
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() != 3
        || !words[1].bytes().all(|b| b.is_ascii_digit())
        || !words[2].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let kind = c.kind_by_name(words[0])?;
    let layout_name = f
        .layout(&kind.layout)
        .map_or(layout.name.as_str(), |l| l.name.as_str());
    Some(Detected::new(
        FORMAT,
        layout_name,
        f.radio.clone(),
        bytes.len(),
    ))
}

/// A microSD file by the line ends of the banner lines (the part of the banner the radio does not examine), whatever
/// the length and whatever line 9 says.
pub(crate) fn identify_loose(bytes: &[u8]) -> bool {
    let Ok(c) = Codec::load() else { return false };
    if c.width == 0 || c.lines < 2 || c.line_end.is_empty() || bytes.len() < c.lines * c.step() {
        return false;
    }
    (0..c.lines).all(|i| {
        let at = i * c.step() + c.width;
        bytes.get(at..at + c.line_end.len()) == Some(c.line_end.as_slice())
    })
}

// ------------------------------------------------------------------------------------------ byte runs (zlib)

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
pub(crate) fn zlib_runs(data: &[u8]) -> Vec<u8> {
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
pub(crate) fn sd_bytes(raw: &[u8]) -> Value {
    if raw.iter().all(|&b| b == 0) {
        return json!({"length": raw.len(), "zero": true});
    }
    json!({
        "length": raw.len(),
        "sha256": walker::sha256_hex(raw),
        "b64z": base64::engine::general_purpose::STANDARD.encode(zlib_runs(raw)),
    })
}

// -------------------------------------------------------------------------------------------------- the spec

/// `params.assembly` of `ftx1_sd_body`, at the JSON pointer `path`.
pub(crate) fn assembly(path: &str) -> Result<&'static Value> {
    pack_spec()
        .format(BODY)
        .and_then(|f| f.params.get("assembly"))
        .ok_or_else(|| Error::Spec(format!("{BODY}: params.assembly missing")))?
        .pointer(path)
        .ok_or_else(|| Error::Spec(format!("{BODY}.assembly{path} missing")))
}

fn assembly_hex(path: &str) -> Result<Vec<u8>> {
    assembly(path)?
        .as_str()
        .and_then(walker::from_hex)
        .ok_or_else(|| Error::Spec(format!("{BODY}.assembly{path} is not hex")))
}

pub(crate) fn field_of(key: &str) -> Result<&'static Field> {
    pack_spec()
        .field(key)
        .ok_or_else(|| Error::Spec(format!("{key} is not a field")))
}

pub(crate) fn region(key: &str) -> Result<&'static Region> {
    pack_spec()
        .region(key)
        .ok_or_else(|| Error::Spec(format!("{key} is not a region")))
}

/// The pairs (region of the body, region of the image it copies) of `params.copies` of `ftx1_sd_body`, of `layout`.
pub(crate) fn copy_pairs(layout: &str) -> Result<Vec<(&'static Region, &'static Region)>> {
    copy_pairs_of(BODY, layout)
}

/// The pairs (region of `format`, region of the image it copies) of `params.copies` of `format`, of `layout`: the
/// microSD body and the RT document keep their copies there.
pub(crate) fn copy_pairs_of(
    format: &str,
    layout: &str,
) -> Result<Vec<(&'static Region, &'static Region)>> {
    let list = pack_spec()
        .format(format)
        .and_then(|f| f.params.get("copies"))
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Spec(format!("{format}: params.copies missing")))?;
    let mut v = Vec::new();
    for c in list {
        let key = |name: &str| {
            c.get(name)
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Spec(format!("{format}: params.copies.{name} missing")))
        };
        let copy = region(key("region")?)?;
        if copy.layouts.iter().any(|l| l == layout) {
            v.push((copy, region(key("copy_of")?)?));
        }
    }
    v.sort_by_key(|(c, _)| c.offset);
    Ok(v)
}

/// The key of the image region that the region `key` of the body copies, if it is a copy.
pub(crate) fn copy_of(key: &str) -> Option<&'static Region> {
    ["memlist", "menu"].iter().find_map(|l| {
        copy_pairs(l)
            .ok()?
            .into_iter()
            .find(|(c, _)| c.key == key)
            .map(|(_, o)| o)
    })
}

// ------------------------------------------------------------------------------------------------- the body

/// The plain body of a file: header facts and the image the copies make.
struct Body {
    kind: Kind,
    type_word: u32,
    version_word: u32,
    reserved: Vec<u8>,
    image: Vec<u8>,
}

fn header_bytes(body: &[u8], key: &str) -> Result<Vec<u8>> {
    let f = field_of(&format!("{BODY}.header.{key}"))?;
    let h = region(&format!("{BODY}.header"))?;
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

pub(crate) fn le32(b: &[u8]) -> u32 {
    b.iter().rev().fold(0, |a, &x| (a << 8) | u32::from(x))
}

/// The size of the image the copies are laid into (layout `new` of `ftx1_image`).
pub(crate) fn image_size() -> Result<usize> {
    Ok(pack_spec()
        .format(IMAGE)
        .and_then(|f| f.layout(IMAGE_LAYOUT))
        .ok_or_else(|| Error::Spec(format!("{IMAGE} has no layout {IMAGE_LAYOUT}")))?
        .size)
}

/// Lay the copies of a plain body at their image offsets (the rest of the image is zero): the rule of the pairs of
/// `params.copies`.
pub(crate) fn image_from_body(layout: &str, body: &[u8]) -> Result<Vec<u8>> {
    let mut image = vec![0u8; image_size()?];
    for (r, src) in copy_pairs(layout)? {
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

fn read_body(codec: &Codec, kind: &Kind, body: &[u8]) -> Result<Body> {
    let type_word = le32(&header_bytes(body, "body_type")?);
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
        version_word: le32(&header_bytes(body, "version")?),
        reserved: header_bytes(body, "reserved")?,
        image: image_from_body(&kind.layout, body)?,
    })
}

// ------------------------------------------------------------------------------------------------ the document

fn leaves(v: &Value) -> usize {
    match v {
        Value::Object(m) => m.values().map(leaves).sum(),
        _ => 1,
    }
}

/// The `other` section: the fields outside the menu and the channel lists that the copied blocks hold (fields with a
/// document key below `other.`, of the records of the blocks without a count).
fn other_section(layout: &str, image: &[u8]) -> Result<Value> {
    let s = pack_spec();
    let mut other = Map::new();
    for (r, src) in copy_pairs(layout)? {
        let Some(rk) = r.record.as_deref().filter(|_| r.count.is_none()) else {
            continue;
        };
        let size = s
            .record(rk)
            .ok_or_else(|| Error::Spec(format!("unknown record {rk}")))?
            .size;
        let io = src.offset;
        let rec = image
            .get(io..io + size)
            .ok_or_else(|| Error::parse(io, &r.key, "image ends before the record"))?;
        for f in s.record_fields(rk) {
            let Some(path) = f.doc_key.as_deref().and_then(|k| k.strip_prefix("other.")) else {
                continue;
            };
            if f.kind != "decoded" || f.ty == "record" {
                continue;
            }
            let v = match codec().decode_field(f, rec, At::new(io, &r.key))? {
                FieldValue::Value(Value::Array(a)) => Value::Array(a),
                // rule: a counted field is a list even for a count of one
                FieldValue::Value(v) if f.count.is_some() => Value::Array(vec![v]),
                FieldValue::Value(v) => v,
                FieldValue::Raw(h) => Value::String(h),
            };
            walker::set_path(&mut other, path, v);
        }
    }
    Ok(Value::Object(other))
}

/// The `unknown_hex` listing of the copied blocks (rule `rt_undecoded_listing`): per block the bytes no decoded field
/// covers, without the bytes of a child region (the Menu length field); entries of `entry_records` and counted blocks
/// are decoded as a whole.
fn unknown_listing(layout: &str, image: &[u8]) -> Result<Vec<Value>> {
    let s = pack_spec();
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
    for (r, src) in copy_pairs(layout)? {
        let name = walker::doc_name(r, layout);
        let io = src.offset;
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
                for f in s.record_fields(rk) {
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

fn memlist_sections(body: &Body, plain_body: &[u8]) -> Result<Sections> {
    let s = pack_spec();
    let image = &body.image;
    let cats = categories(IMAGE_LAYOUT)?;
    let rec_size = s.record(CHANNEL).map_or(89, |r| r.size);
    // rule: the file lists the slots of the first two categories (Normal, PMS); the other slots have no record in it
    let listed_cats: Vec<_> = cats
        .iter()
        .filter(|c| c.name == "normal" || c.name == "pms")
        .collect();
    let slots_in_file: usize = listed_cats.iter().map(|c| c.count).sum();

    let mi = region(&format!("{IMAGE}.mem_ch_info"))?;
    let mi_bytes = image
        .get(mi.offset..mi.offset + mi.size)
        .ok_or_else(|| Error::parse(mi.offset, &mi.key, "image ends before the region"))?;
    let mut info = Map::new();
    codec().decode_record(
        MEM_CH_INFO,
        mi_bytes,
        At::new(mi.offset, &mi.key),
        &mut info,
    )?;
    let used = bits_of(info.remove("used"));
    let scan_skip = bits_of(info.remove("scan_skip"));
    let mgrp = bits_of(info.remove("mgrp"));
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
    let home = region(&format!("{IMAGE}.home"))?;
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
    let pmg = region(&format!("{IMAGE}.pmg"))?;
    let list = field_of("ftx1.pmg.channels")?;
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
    // rule derived_bitmaps_follow_slots: derived bits of slots without a used bit are extra bits, too
    let slot_total: usize = cats.iter().map(|c| c.count).sum();
    park_unowned_derived(&mut info, &mut extra, |s| {
        s < slot_total && used.contains(&s)
    })?;
    let derived = walker::get_path(
        &Value::Object(info.clone()),
        "vendor.adms19.mem_ch_info.derived_bits",
    )
    .cloned()
    .unwrap_or_else(|| json!({}));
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

    let pad = region(&format!("{BODY}.pad"))?;
    let pad_doc = sd_bytes(&plain_body[pad.offset..pad.offset + pad.size]);

    let mut doc = Map::new();
    let counts = json!({"normal": channels.len(), "pms": pms.len()});
    let pad_zero = pad_doc.get("zero").is_some();
    doc.insert("channels".into(), Value::Array(channels));
    doc.insert("pms".into(), Value::Array(pms));
    doc.insert("home".into(), Value::Array(home_list));
    doc.insert("memory_info".into(), memory_info);
    doc.insert("pmg".into(), Value::Array(pmg_list));
    doc.insert("other".into(), other_section(&body.kind.layout, image)?);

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

fn menu_sections(body: &Body, plain_body: &[u8]) -> Result<Sections> {
    let s = pack_spec();
    let image = &body.image;
    let rec_size = s.record(CHANNEL).map_or(89, |r| r.size);
    let mut settings = Map::new();
    let mut settings_raw = Map::new();
    let mut function_raw = Map::new();
    for item in menu::items()? {
        let v = item.decode(&item.gather(image));
        let rest = item
            .doc_key
            .strip_prefix("settings.")
            .unwrap_or(item.doc_key);
        match v.shown {
            true => walker::set_path(&mut settings, rest, v.value),
            false if item.function => {
                let k = item
                    .doc_key
                    .strip_prefix("settings.function.")
                    .unwrap_or(item.doc_key);
                function_raw.insert(k.to_owned(), v.legacy);
            }
            false => {
                settings_raw.insert(item.key.to_owned(), v.legacy);
            }
        }
    }
    let qmb = region(&format!("{IMAGE}.qmb"))?;
    let list = field_of("ftx1.qmb.channels")?;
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
        let r = region(&format!("{BODY}.{key}"))?;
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
    doc.insert("other".into(), other_section(&body.kind.layout, image)?);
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
pub(crate) fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let codec = Codec::load()?;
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
                codec.banner_size - codec.step(),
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
    let body = read_body(&codec, &kind, &plain)?;
    let mut sec = if kind.layout == "memlist" {
        memlist_sections(&body, &plain)?
    } else {
        menu_sections(&body, &plain)?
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
    doc.insert("layout".into(), layout_of_len(body.image.len())?.0.into());
    doc.insert(
        "source".into(),
        json!({"format": FORMAT, "file": {"size": bytes.len(), "sha256": walker::sha256_hex(bytes)}}),
    );
    doc.append(&mut sec.doc);
    // rule `tx_derivation`: the stored band shifts of the image the copies make, else the factory shifts
    normalise::apply_tx(&mut doc, &body.image)?;
    doc.insert("vendor".into(), json!({ vendor_key: Value::Object(v) }));
    doc.insert(
        "unknown_hex".into(),
        Value::Array(unknown_listing(&kind.layout, &body.image)?),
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
        secrets: Secrets::new(),
    }))
}

// ------------------------------------------------------------------------------------------------- build

/// A built file and the notes of the builder (things it changed or defaulted that the caller should know). The format
/// returns them through `Format::import_with_notes` (finding K7 of `openspec/notes.md`, closed).
#[derive(Debug, Clone)]
pub(crate) struct Built {
    pub bytes: Vec<u8>,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Build from a document: the safe values win (canonical length field).
    Import,
    /// Re-encode a parse: the values of the file are kept.
    Rebuild,
}

fn doc_err(m: impl Into<String>) -> Error {
    Error::Document(m.into())
}

fn kind_layout_of_doc(doc: &Value) -> Option<&'static str> {
    let has = |p: &str| walker::get_path(doc, p).is_some();
    if has("vendor.sd_memlist") {
        Some("memlist")
    } else if has("vendor.sd_menu") {
        Some("menu")
    } else {
        None
    }
}

/// The kind (`memlist` or `menu`) a document says it is: its `vendor.sd_*` section, else the sections it has.
pub(crate) fn doc_kind(doc: &Value) -> Option<&'static str> {
    kind_layout_of_doc(doc).or_else(|| {
        let has = |k: &str| doc.get(k).is_some();
        if has("settings") || has("qmb") {
            Some("menu")
        } else if has("channels") || has("home") || has("pmg") {
            Some("memlist")
        } else {
            None
        }
    })
}

/// The bytes of a `sd_bytes` value (all zero, or `b64z` with its `sha256`) of the expected length.
fn bytes_of_sd(v: &Value, len: usize, what: &str) -> Result<Vec<u8>> {
    let l = v.get("length").and_then(Value::as_u64);
    if l != Some(len as u64) {
        return Err(doc_err(format!("{what}: length must be {len}")));
    }
    if v.get("zero").and_then(Value::as_bool) == Some(true) {
        return Ok(vec![0; len]);
    }
    let z = v
        .get("b64z")
        .and_then(Value::as_str)
        .ok_or_else(|| doc_err(format!("{what}: needs zero or b64z")))?;
    let raw = walker::b64z_decode(z)?;
    if raw.len() != len {
        return Err(doc_err(format!(
            "{what}: the stream holds {} bytes, length says {len}",
            raw.len()
        )));
    }
    if let Some(h) = v.get("sha256").and_then(Value::as_str) {
        if !h.eq_ignore_ascii_case(&walker::sha256_hex(&raw)) {
            return Err(doc_err(format!("{what}: sha256 does not match the bytes")));
        }
    }
    Ok(raw)
}

fn hex_of(doc: &Value, path: &str, len: usize) -> Result<Option<Vec<u8>>> {
    match walker::get_path(doc, path) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .and_then(walker::from_hex)
            .filter(|b| b.len() == len)
            .map(Some)
            .ok_or_else(|| doc_err(format!("{path} must be {len} bytes of hex"))),
    }
}

/// Copy every region of `layout` that is a copy from the image into the plain body.
fn copy_blocks(layout: &str, image: &[u8], body: &mut [u8]) -> Result<()> {
    for (r, src) in copy_pairs(layout)? {
        let from = image
            .get(src.offset..src.offset + r.size)
            .ok_or_else(|| Error::Spec(format!("{}: copy does not fit the image", r.key)))?;
        body.get_mut(r.offset..r.offset + r.size)
            .ok_or_else(|| Error::parse(r.offset, &r.key, "the body ends inside the region"))?
            .copy_from_slice(from);
    }
    Ok(())
}

/// One list of channel records inside a block (PMG of a MEM LIST, QMB of a MENU): the inverse of the lists of
/// `memlist_sections` / `menu_sections`. Entries are matched by `index` (else by position); all must be there.
fn encode_list(
    doc: &Value,
    path: &str,
    region_key: &str,
    list_key: &str,
    image: &mut [u8],
    strict: bool,
) -> Result<()> {
    let reg = region(region_key)?;
    let list = field_of(list_key)?;
    let rec = pack_spec().record(CHANNEL).map_or(89, |r| r.size);
    let known = entry_keys()?;
    let entries = match doc.get(path) {
        Some(Value::Array(a)) => a.as_slice(),
        None if !strict => return Ok(()),
        None => return Err(doc_err(format!("the document has no {path}"))),
        Some(_) => return Err(doc_err(format!("{path} must be a list"))),
    };
    let n = list.count.unwrap_or(1);
    let mut by_index = std::collections::BTreeMap::new();
    for (pos, e) in entries.iter().enumerate() {
        let idx = e
            .get("index")
            .and_then(Value::as_u64)
            .map_or(pos, |v| v as usize);
        if idx >= n {
            return Err(doc_err(format!(
                "{path}: entry {idx} is beyond the {n} the file holds"
            )));
        }
        if by_index.insert(idx, e).is_some() {
            return Err(doc_err(format!("{path}: entry {idx} is listed twice")));
        }
    }
    for i in 0..n {
        let off = reg.offset + list.offset + i * rec;
        let dst = image
            .get_mut(off..off + rec)
            .ok_or_else(|| Error::parse(off, &reg.key, "image ends before the record"))?;
        match by_index.get(&i) {
            Some(e) => {
                check_entry_keys(e, &known, "")?;
                encode_entry(e, dst, strict)?;
            }
            None if strict => return Err(doc_err(format!("{path} has no entry {i}"))),
            None => {}
        }
    }
    Ok(())
}

/// The fields outside the menu and the channel lists that the copied blocks hold (document keys below `other.`): the
/// inverse of [`other_section`].
fn encode_other(layout: &str, doc: &Value, image: &mut [u8], strict: bool) -> Result<()> {
    for (r, src) in copy_pairs(layout)? {
        let Some(rk) = r.record.as_deref().filter(|_| r.count.is_none()) else {
            continue;
        };
        for f in pack_spec().record_fields(rk) {
            let Some(key) = f.doc_key.as_deref().filter(|k| k.starts_with("other.")) else {
                continue;
            };
            if f.kind != "decoded" || f.ty == "record" {
                continue;
            }
            match walker::get_path(doc, key) {
                Some(v) => codec().encode_field(f, v, image, src.offset)?,
                None if strict => return Err(doc_err(format!("the document has no key {key}"))),
                None => {}
            }
        }
    }
    Ok(())
}

/// The menu items: not shown ones from `settings_raw` / `function_raw` first, then the shown values, so a byte two
/// items share ends with the shown bits. The inverse of the settings loop of `menu_sections`.
fn encode_settings(doc: &Value, vk: &str, image: &mut [u8], strict: bool) -> Result<()> {
    let raw_of = |item: &menu::MenuItem| -> Option<Value> {
        if item.function {
            let k = item
                .doc_key
                .strip_prefix("settings.function.")
                .unwrap_or(item.doc_key);
            walker::get_path(doc, &format!("vendor.{vk}.function_raw")).and_then(|m| m.get(k))
        } else {
            walker::get_path(doc, &format!("vendor.{vk}.settings_raw"))
                .and_then(|m| m.get(item.key))
        }
        .cloned()
    };
    let items = menu::items()?;
    for item in items {
        let shown = walker::get_path(doc, item.doc_key).filter(|v| !v.is_null());
        if shown.is_some() {
            continue;
        }
        match raw_of(item) {
            Some(raw) => item.scatter(image, &item.encode_legacy(&raw)?)?,
            None if strict => {
                return Err(doc_err(format!(
                    "the document has no value for {} ({})",
                    item.doc_key, item.key
                )))
            }
            None => {}
        }
    }
    for item in items {
        if let Some(v) = walker::get_path(doc, item.doc_key).filter(|v| !v.is_null()) {
            item.scatter(image, &item.encode(v)?)?;
        }
    }
    Ok(())
}

fn memlist_image(doc: &Value, base: Option<&[u8]>) -> Result<Vec<u8>> {
    // channels, HOME, MEM-CH INFO and the undecoded listing are those of the image: the image encoder takes them from
    // the `vendor.adms19` keys, which hold the same facts under `vendor.sd_memlist`
    let mut shim = doc.clone();
    if let Some(m) = shim.as_object_mut() {
        m.insert("layout".into(), IMAGE_LAYOUT.into());
        for k in ["mem_ch_info", "unused_slot_records"] {
            if let Some(v) = walker::get_path(doc, &format!("vendor.sd_memlist.{k}")) {
                walker::set_path(m, &format!("vendor.adms19.{k}"), v.clone());
            }
        }
    }
    let mut image = crate::image::encode(&shim, base)?;
    let strict = base.is_none();
    encode_list(
        doc,
        "pmg",
        &format!("{IMAGE}.pmg"),
        "ftx1.pmg.channels",
        &mut image,
        strict,
    )?;
    encode_other("memlist", doc, &mut image, strict)?;
    Ok(image)
}

fn menu_image(doc: &Value, base: Option<&[u8]>) -> Result<Vec<u8>> {
    let size = image_size()?;
    let strict = base.is_none();
    let mut image = match base {
        Some(b) if b.len() == size => b.to_vec(),
        Some(b) => {
            return Err(doc_err(format!(
                "the template image has {} bytes, layout {IMAGE_LAYOUT} needs {size}",
                b.len()
            )))
        }
        None => vec![0u8; size],
    };
    walker::apply_unknown_hex(&mut image, doc.get("unknown_hex"), 0)?;
    encode_list(
        doc,
        "qmb",
        &format!("{IMAGE}.qmb"),
        "ftx1.qmb.channels",
        &mut image,
        strict,
    )?;
    encode_other("menu", doc, &mut image, strict)?;
    encode_settings(doc, "sd_menu", &mut image, strict)?;
    Ok(image)
}

fn put_header(body: &mut [u8], key: &str, value: &[u8]) -> Result<()> {
    let f = field_of(&format!("{BODY}.header.{key}"))?;
    let h = region(&format!("{BODY}.header"))?;
    let at = h.offset + f.offset;
    body.get_mut(at..at + f.size)
        .filter(|d| d.len() == value.len())
        .ok_or_else(|| Error::Spec(format!("{BODY}.header.{key}: size mismatch")))?
        .copy_from_slice(value);
    Ok(())
}

/// The plain body of a file of `kind` from the document and the image.
fn assemble(
    codec: &Codec,
    kind: &Kind,
    doc: &Value,
    image: &[u8],
    tpl: Option<&Tpl>,
    mode: Mode,
    notes: &mut Vec<String>,
) -> Result<Vec<u8>> {
    let vk = format!("sd_{}", kind.layout);
    let mut body = vec![0u8; codec.body_size];
    // header: type word of the kind, version, eight reserved bytes
    put_header(&mut body, "body_type", &kind.body_type.to_le_bytes())?;
    let version = walker::get_path(doc, &format!("vendor.{vk}.container.version"))
        .and_then(Value::as_u64)
        .map_or(Ok(codec.version), u32::try_from)
        .map_err(|_| doc_err("container.version is out of range"))?;
    put_header(&mut body, "version", &version.to_le_bytes())?;
    let reserved = hex_of(doc, &format!("vendor.{vk}.container.reserved_hex"), 8)?
        .unwrap_or(assembly_hex("/header/reserved_hex")?);
    put_header(&mut body, "reserved", &reserved)?;
    copy_blocks(&kind.layout, image, &mut body)?;

    let slot = |key: &str| region(&format!("{BODY}.{key}"));
    if kind.layout == "memlist" {
        let pad = slot("pad")?;
        let bytes = match walker::get_path(doc, "vendor.sd_memlist.pad") {
            Some(v) => bytes_of_sd(v, pad.size, "vendor.sd_memlist.pad")?,
            None => assembly_hex("/memlist/pad_fill_hex")?
                .iter()
                .copied()
                .cycle()
                .take(pad.size)
                .collect(),
        };
        body[pad.offset..pad.offset + pad.size].copy_from_slice(&bytes);
        return Ok(body);
    }

    // MENU: prefix, length field, tail
    let base = tpl.and_then(|t| t.image.as_deref());
    let prefix = slot("prefix")?;
    let word_at = assembly("/menu/prefix/model_word_image_offset")?
        .as_u64()
        .ok_or_else(|| Error::Spec("assembly.menu.prefix.model_word_image_offset missing".into()))?
        as usize;
    // rule `assembly.menu.prefix`: file order is image byte 0x10A, then 0x109; both 00 or both ff means none
    let model_word = base.and_then(|b| {
        let (hi, lo) = (*b.get(word_at + 1)?, *b.get(word_at)?);
        match (hi, lo) {
            (0, 0) | (0xFF, 0xFF) => None,
            _ => Some(vec![hi, lo]),
        }
    });
    let named = hex_of(doc, "vendor.sd_menu.prefix_hex", prefix.size)?;
    if let (Some(n), Some(m), Mode::Import) = (&named, &model_word, mode) {
        if n != m {
            notes.push(format!(
                "the prefix {} is not the model word {} of the template image; it is written as named",
                walker::hex(n),
                walker::hex(m)
            ));
        }
    }
    let chosen = match (named, model_word) {
        (Some(n), _) => n,
        (None, Some(m)) => m,
        (None, None) => {
            let f = assembly_hex("/menu/prefix/fallback_hex")?;
            notes.push(format!(
                "no model word available: the prefix is the fallback {}",
                walker::hex(&f)
            ));
            f
        }
    };
    body[prefix.offset..prefix.offset + prefix.size].copy_from_slice(&chosen);

    let lf = slot("length_field")?;
    let required = assembly_hex("/menu/length_field/value_hex")?;
    let written = match mode {
        Mode::Rebuild => hex_of(doc, "vendor.sd_menu.length_field_hex", lf.size)?
            .unwrap_or_else(|| required.clone()),
        Mode::Import => {
            // the value the source held: the document's, else the template file's, else the template image's
            let add = region(&format!("{BODY}.add"))?;
            let img_add = region(&format!("{IMAGE}.add"))?;
            let source = hex_of(doc, "vendor.sd_menu.length_field_hex", lf.size)?
                .or_else(|| {
                    tpl.and_then(|t| t.plain.as_deref())
                        .and_then(|p| p.get(lf.offset..lf.offset + lf.size))
                        .map(<[u8]>::to_vec)
                })
                .or_else(|| {
                    let at = img_add.offset + (lf.offset - add.offset);
                    base.and_then(|b| b.get(at..at + lf.size))
                        .map(<[u8]>::to_vec)
                });
            if let Some(src) = source.filter(|v| *v != required) {
                notes.push(format!(
                    "the length field of the source is {}, not the required {}: the required value is written",
                    walker::hex(&src),
                    walker::hex(&required)
                ));
            }
            required.clone()
        }
    };
    body[lf.offset..lf.offset + lf.size].copy_from_slice(&written);

    let tail = slot("tail")?;
    let bytes = match walker::get_path(doc, "vendor.sd_menu.tail") {
        Some(v) => bytes_of_sd(v, tail.size, "vendor.sd_menu.tail")?,
        None => {
            // default of the spec (`assembly.menu.tail`): the bytes of the MemList body of the same image at the same
            // body offsets; the alternative is zero, taken when no MemList data is at hand
            let from_template = tpl
                .and_then(|t| {
                    t.plain
                        .as_deref()
                        .filter(|_| t.layout.as_deref() == Some("memlist"))
                })
                .map(<[u8]>::to_vec)
                .or_else(|| {
                    base.and_then(|b| {
                        let mut m = vec![0u8; codec.body_size];
                        copy_blocks("memlist", b, &mut m).map(|_| m).ok()
                    })
                });
            match from_template {
                Some(m) => m[tail.offset..tail.offset + tail.size].to_vec(),
                None => {
                    notes.push(
                        "no MemList data to leave in the tail (assembly.menu.tail): the tail is zero".into(),
                    );
                    vec![0; tail.size]
                }
            }
        }
    };
    body[tail.offset..tail.offset + tail.size].copy_from_slice(&bytes);
    Ok(body)
}

/// What a template supplies: its lossless document, its radio image, its plain body (an SD file) and its kind.
pub(crate) struct Tpl {
    doc: Option<Value>,
    image: Option<Vec<u8>>,
    plain: Option<Vec<u8>>,
    layout: Option<String>,
}

fn template_of(codec: &Codec, bytes: &[u8]) -> Result<Tpl> {
    if let Some(doc) = rigpack_codec::yaml::sniff_document(bytes) {
        let doc: Value = doc.map_err(crate::adms::template_error)?;
        let layout = kind_layout_of_doc(&doc).map(str::to_owned);
        return Ok(Tpl {
            doc: Some(doc),
            image: None,
            plain: None,
            layout,
        });
    }
    let detected = crate::detect(bytes).map_err(crate::adms::template_error)?;
    if detected.format == FORMAT {
        let parsed = crate::parse(bytes).map_err(crate::adms::template_error)?;
        let doc = parsed.export(rigpack_codec::ExportOptions {
            mode: rigpack_codec::ExportMode::Lossless,
        })?;
        let layout = kind_layout_of_doc(&doc)
            .ok_or_else(|| doc_err("the template file has no vendor.sd_* section"))?;
        let plain = codec.decrypt(&bytes[codec.banner_size..]);
        let image = image_from_body(layout, &plain)?;
        return Ok(Tpl {
            doc: Some(doc),
            image: Some(image),
            plain: Some(plain),
            layout: Some(layout.to_owned()),
        });
    }
    let t = crate::adms::template_of(bytes)?;
    Ok(Tpl {
        doc: t.doc,
        image: t.image,
        plain: None,
        layout: None,
    })
}

/// Which file kind the document is: its `vendor.sd_*` section, else the template's kind, else the sections it has.
fn kind_of<'c>(codec: &'c Codec, doc: &Value, tpl: Option<&Tpl>) -> Result<&'c Kind> {
    let layout = kind_layout_of_doc(doc)
        .map(str::to_owned)
        .or_else(|| tpl.and_then(|t| t.layout.clone()))
        .or_else(|| doc_kind(doc).map(str::to_owned))
        .ok_or_else(|| {
            doc_err("the document does not say whether it is a MEM LIST or a MENU file")
        })?;
    codec
        .kinds
        .iter()
        .find(|k| k.layout == layout)
        .ok_or_else(|| Error::Spec(format!("{FORMAT}: no kind {layout}")))
}

/// The document with the keys of `vendor.<vk>` that rule `import_merge` lists for `ftx1_sd` filled in from a template of
/// the same kind when the document lacks them.
fn merge(doc: &Value, vk: &str, tpl: Option<&Tpl>) -> Result<Value> {
    let mut merged = doc.clone();
    if let (Some(t), Some(m)) = (tpl.and_then(|t| t.doc.as_ref()), merged.as_object_mut()) {
        for key in crate::adms::rule_keys(FORMAT)? {
            let path = format!("vendor.{vk}.{key}");
            if walker::get_path(doc, &path).is_none() {
                if let Some(v) = walker::get_path(t, &path) {
                    walker::set_path(m, &path, v.clone());
                }
            }
        }
    }
    Ok(merged)
}

/// Build the file of a document. A document of another radio, one that does not say which kind it is and one that
/// lacks a required part are document errors.
pub(crate) fn compose(doc: &Value, template: Option<&[u8]>, mode: Mode) -> Result<Built> {
    let codec = Codec::load()?;
    if let Some(r) = doc.get("radio").and_then(Value::as_str) {
        if r != "FTX-1" {
            return Err(doc_err(format!(
                "a {FORMAT} file is for the FTX-1, the document is for {r}"
            )));
        }
    }
    let tpl = template.map(|t| template_of(&codec, t)).transpose()?;
    let kind = kind_of(&codec, doc, tpl.as_ref())?.clone();
    let vk = format!("sd_{}", kind.layout);
    let same_kind = tpl.as_ref().and_then(|t| t.layout.as_deref()) == Some(kind.layout.as_str());
    let merged = merge(
        doc,
        &vk,
        tpl.as_ref().filter(|_| same_kind && mode == Mode::Import),
    )?;
    let base = tpl.as_ref().and_then(|t| t.image.as_deref());
    let image = if kind.layout == "memlist" {
        memlist_image(&merged, base)?
    } else {
        menu_image(&merged, base)?
    };
    let mut notes = Vec::new();
    let plain = assemble(
        &codec,
        &kind,
        &merged,
        &image,
        tpl.as_ref(),
        mode,
        &mut notes,
    )?;
    let enc = codec.encrypt(&plain);
    let crc = codec.body_checksum(&enc);
    let banner_version =
        walker::get_path(&merged, &format!("vendor.{vk}.container.banner_version"))
            .and_then(Value::as_u64)
            .map_or(Ok(codec.version), u32::try_from)
            .map_err(|_| doc_err("container.banner_version is out of range"))?;
    let mut bytes = codec.banner(&kind.banner_name, banner_version, crc);
    bytes.extend(enc);
    Ok(Built { bytes, notes })
}

/// Build the file back from a parse (parse then build is byte-identical apart from a banner that is not the
/// canonical one): the document of the parse goes through the same encoder, keeping the file's length field and
/// prefix.
pub(crate) fn build(parsed: &Parsed) -> Result<Vec<u8>> {
    let d = parsed
        .decoded()
        .ok_or(Error::Unsupported("build of this format"))?;
    let mut doc = d.plain.clone();
    for (path, value) in &d.lossless_extra {
        if let Some(m) = doc.as_object_mut() {
            walker::set_path(m, path, value.clone());
        }
    }
    compose(&doc, None, Mode::Rebuild).map(|b| b.bytes)
}

/// The bytes of a parsed file that a build writes in canonical form (kit finding K8, closed): the banner of a file
/// whose banner is not byte for byte the canonical one (other spacing or blank lines; check rule `sd_banner_spacing`).
/// The radio reads both spellings the same.
pub(crate) fn canonical_ranges(
    parsed: &rigpack_codec::Parsed,
) -> Vec<rigpack_codec::check::CanonicalRange> {
    let Ok(codec) = Codec::load() else {
        return Vec::new();
    };
    match read_banner(&codec, parsed.bytes()) {
        Ok(line) if !line.canonical => vec![rigpack_codec::check::CanonicalRange::new(
            0,
            codec.banner_size,
            "the banner is written in the canonical form (spacing and blank lines)",
        )],
        _ => Vec::new(),
    }
}
