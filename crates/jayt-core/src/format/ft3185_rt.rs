//! Format `ft3185_rt`: the RT Systems FT-3185 Programmer `.FT3185` document, a raw dump of the program's StdSystemData
//! structure (74,113 bytes): header, 295-byte document records for the memory and limit (PMS) channels, VFO and HOME,
//! common data, DTMF memories, the RadioSpecific structure (PMG records, ARTS and busy-lockout flags, a copy of the
//! set-mode block, an old PMG image copy, weather names), the image-state marker and the embedded radio image.
//!
//! The radio document of the file is the document run through the vendor program's conversion into the radio's
//! encoding (rules `ft3185_rt_*` of `normalisation.json`): each document record becomes a 16-byte channel record plus
//! name and flags, which is decoded like an image ([`super::ft3185_image`]). What the radio entry does not say stays
//! under `vendor.rtsystems`: the RT-only values, the residual bits, and `overrides` where the inverse conversion of the
//! radio entry would give another record (with `radio_digest`, the hash of the radio entry the overrides apply to).
//! The embedded image goes to `vendor.rtsystems.image` as far as the radio sections do not hold it.
//!
//! Rules that live in code (each marked where used): the step sizes the step-change test knows (the prose of rule
//! `ft3185_rt_channel_fields`), the direction decode of the inverse conversion (the numbers are in
//! `ft3185_rt_direction_offset.to_document`, the transmit expressions are its prose), the category labels
//! `Normal`/`PMS` of `vendor.rtsystems.image.channels`, the container kind label and `rebuild.note`, and the text form of
//! `radio_digest` (the JSON of Python's default separators with sorted keys and ASCII escapes).

use std::collections::HashMap;

use base64::Engine;
use serde_json::{json, Map, Value};

use super::ft3185_image::{self as img, Geo};
use super::walker::{self, At};
use crate::detect::Detected;
use crate::document::{Decoded, Parsed};
use crate::error::{Error, Result};
use crate::spec::{spec, Field, Region};

const FORMAT: &str = "ft3185_rt";
const DR: &str = "ft3185_rt.document_record";
/// Container kind label of `vendor.rtsystems.container.kind`.
const KIND: &str = "RT Systems StdSystemData dump";
/// Text of `vendor.rtsystems.rebuild.note`.
const REBUILD_NOTE: &str =
    "raw StdHeader; reused verbatim by the builder while the header fields above are unchanged";
/// Category labels of the embedded image's channels (`vendor.rtsystems.image.channels[].category`).
const CATEGORY: [&str; 2] = ["Normal", "PMS"];
/// Step names whose size the step-change test knows (prose of `ft3185_rt_channel_fields`, row `step_change`); any other
/// step counts as 5 kHz.
const STEP_MULTIPLES: [&str; 8] = ["5k", "10k", "12.5k", "15k", "20k", "25k", "50k", "100k"];

fn spec_err(msg: impl Into<String>) -> Error {
    Error::Spec(msg.into())
}

fn region(key: &str) -> Result<&'static Region> {
    spec()?
        .region(&format!("{FORMAT}.{key}"))
        .ok_or_else(|| spec_err(format!("{FORMAT}.{key} is not a region")))
}

/// Params of a rule of `normalisation.json`.
fn rule(key: &str) -> Result<&'static Value> {
    spec()?
        .normalisation_rule(key)
        .and_then(|r| r.get("params"))
        .ok_or_else(|| spec_err(format!("normalisation.json: no rule {key}")))
}

// ---------------------------------------------------------------------------------------------- document records

/// One field of the document record, prepared for raw reads and writes.
#[derive(Debug)]
struct Fd {
    offset: usize,
    size: usize,
    ty: &'static str,
    mask: u8,
    shift: u32,
}

/// The fields of `ft3185_rt.document_record` by their last key part.
struct Dr {
    f: HashMap<&'static str, Fd>,
}

fn dr() -> Result<&'static Dr> {
    use std::sync::OnceLock;
    static DR_FIELDS: OnceLock<std::result::Result<Dr, String>> = OnceLock::new();
    DR_FIELDS
        .get_or_init(|| {
            let s = spec().map_err(|e| e.to_string())?;
            let mut f = HashMap::new();
            for fld in s.fields.iter().filter(|x| x.record == DR && !x.derived) {
                let name = fld.key.strip_prefix(&format!("{DR}.")).unwrap_or(&fld.key);
                let mask = match &fld.mask {
                    Some(m) => u8::from_str_radix(m.trim_start_matches("0x"), 16)
                        .map_err(|_| format!("{}: bad mask", fld.key))?,
                    None => 0xFF,
                };
                f.insert(
                    name,
                    Fd {
                        offset: fld.offset,
                        size: fld.size,
                        ty: fld.ty.as_str(),
                        mask,
                        shift: mask.trailing_zeros(),
                    },
                );
            }
            Ok(Dr { f })
        })
        .as_ref()
        .map_err(|e| spec_err(e.clone()))
}

impl Dr {
    fn fd(&self, name: &str) -> Result<&Fd> {
        self.f
            .get(name)
            .ok_or_else(|| spec_err(format!("{DR}.{name} is not a field")))
    }

    /// The integer value of a flag, bits or integer field.
    fn get(&self, rec: &[u8], name: &str) -> Result<i64> {
        let f = self.fd(name)?;
        let b = rec
            .get(f.offset..f.offset + f.size)
            .ok_or_else(|| spec_err(format!("{DR}.{name} lies beyond the record")))?;
        Ok(match f.ty {
            "flag" | "bits" => i64::from((b[0] & f.mask) >> f.shift),
            "u8" => i64::from(b[0]),
            "u16le" | "u24le" | "u32le" => b.iter().rev().fold(0, |a, &x| (a << 8) | i64::from(x)),
            other => {
                return Err(spec_err(format!(
                    "{DR}.{name}: type {other} is not an integer"
                )))
            }
        })
    }

    fn put(&self, rec: &mut [u8], name: &str, v: i64) -> Result<()> {
        let f = self.fd(name)?;
        match f.ty {
            "flag" | "bits" => {
                rec[f.offset] = (rec[f.offset] & !f.mask) | (((v << f.shift) as u8) & f.mask)
            }
            "u8" | "u16le" | "u24le" | "u32le" => {
                for i in 0..f.size {
                    rec[f.offset + i] = ((v >> (8 * i)) & 0xFF) as u8;
                }
            }
            other => {
                return Err(spec_err(format!(
                    "{DR}.{name}: type {other} is not an integer"
                )))
            }
        }
        Ok(())
    }

    /// A UTF-16 text field up to its first NUL.
    fn text(&self, rec: &[u8], name: &str) -> Result<String> {
        let f = self.fd(name)?;
        let units: Vec<u16> = rec[f.offset..f.offset + f.size]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let s = String::from_utf16_lossy(&units);
        Ok(s.split('\0').next().unwrap_or_default().to_owned())
    }

    fn put_text(&self, rec: &mut [u8], name: &str, text: &str) -> Result<()> {
        let f = self.fd(name)?;
        let slot = &mut rec[f.offset..f.offset + f.size];
        slot.fill(0);
        for (i, u) in text.encode_utf16().take(f.size / 2).enumerate() {
            slot[2 * i..2 * i + 2].copy_from_slice(&u.to_le_bytes());
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------- conversion rules

/// The rules of the RT <-> radio conversion.
struct Conv {
    dr: &'static Dr,
    dir: &'static Value,
    power: &'static Value,
    step: &'static Value,
    tone: &'static Value,
    mode: &'static Value,
    dcs: &'static Value,
    only: &'static Value,
}

/// `map[key]` as an integer, else `default`.
fn lk(map: &Value, key: i64, default: &Value) -> i64 {
    map.get(key.to_string())
        .or(Some(default))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// 8 name bytes, 16 channel record bytes and the flags of a converted document record.
struct Converted {
    rec: [u8; 16],
    name: [u8; 8],
    scan_skip: bool,
    show_name: bool,
}

impl Conv {
    fn load() -> Result<Conv> {
        Ok(Conv {
            dr: dr()?,
            dir: rule("ft3185_rt_direction_offset")?,
            power: rule("ft3185_rt_power")?,
            step: rule("ft3185_rt_step")?,
            tone: rule("ft3185_rt_tone")?,
            mode: rule("ft3185_rt_mode")?,
            dcs: rule("ft3185_rt_dcs")?,
            only: rule("ft3185_rt_vendor_only_keys")?,
        })
    }

    fn std_offset(&self, rx: i64) -> i64 {
        self.dir["standard_offsets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["low_hz"].as_i64() <= Some(rx) && Some(rx) <= r["high_hz"].as_i64())
            .and_then(|r| r["offset_hz"].as_i64())
            .unwrap_or(0)
    }

    /// Document record -> channel record, name and flags (rules `ft3185_rt_*`, table `ft3185_rt_channel_fields`).
    /// `home`: the HOME record (auto step cleared). `at`: where the record is, for errors.
    fn to_image(&self, rec: &[u8], home: bool, at: At) -> Result<Converted> {
        let d = self.dr;
        let g = |n: &str| d.get(rec, n);
        let (rx, off, direction) = (g("rx")?, g("offset")?, g("direction")?);
        let split = self.dir["rt_numbers"]["split"].as_i64().unwrap_or(5);
        let dmap = &self.dir["to_image"]["direction"];
        let d_img = lk(dmap, direction, &dmap["other"]);
        let word = if direction == split {
            g("tx")?
        } else if off != 0 {
            off
        } else if rx != 0 {
            self.std_offset(rx)
        } else {
            0
        };
        let step = g("step")?;
        let step_name = img::enum_name("ft3185_rt.step", step);
        let size = match step_name {
            Some(n) if STEP_MULTIPLES.contains(&n) => {
                (n.trim_end_matches('k').parse::<f64>().unwrap_or(5.0) * 1000.0).round() as i64
            }
            _ => 5000,
        };
        let step_change = i64::from(rx % size != 0);
        let narrow = lk(
            &self.mode["to_image"],
            g("mode")?,
            &self.mode["to_image_default"],
        );
        let s_img = lk(&self.step["to_image"], step, &self.step["to_image_default"]);
        let t_img = lk(
            &self.tone["to_image"],
            g("tone_mode")?,
            &self.tone["to_image_default"],
        );
        let w_img = lk(
            &self.power["to_image"],
            g("tx_power")?,
            &self.power["to_image_default"],
        );
        let mut m = [0u8; 16];
        m[0] =
            (step_change << 1 | narrow << 2 | g("clock_shift")? << 3 | i64::from(!home) << 5) as u8;
        m[1] = lk(
            &self.dcs["to_image"],
            g("dcs_polarity")?,
            &self.dcs["to_image_default"],
        ) as u8;
        m[2] = (s_img | d_img << 4) as u8;
        m[3] = (t_img | w_img << 4) as u8;
        m[4..8].copy_from_slice(&bcd(rx - rx % 10, at, "rx")?);
        m[8..12].copy_from_slice(&bcd(word - word % 10, at, "offset")?);
        m[12] = g("ctcss_dec")? as u8;
        m[13] = g("ctcss_enc")? as u8;
        m[14] = g("rx_dcs_code")? as u8;
        m[15] = g("dcs_low")? as u8;
        // name (rule ft3185_rt_name.to_radio): six blanks, each character's low byte at its position (NUL skipped)
        let name = d.text(rec, "name")?;
        let mut nb = [0xFFu8; 8];
        if !name.is_empty() {
            nb[..6].fill(b' ');
            for (i, ch) in name.chars().take(6).enumerate() {
                let low = (u32::from(ch) & 0xFF) as u8;
                if low != 0 {
                    nb[i] = low;
                }
            }
        }
        Ok(Converted {
            rec: m,
            name: nb,
            scan_skip: g("skip")? & 1 != 0,
            show_name: g("show_alpha")? != 0,
        })
    }

    /// The inverse conversion (radio -> document record), used to find what the radio entry does not say.
    fn to_document(
        &self,
        c: &Converted,
        with_name: bool,
        used: bool,
        skip: bool,
        show: bool,
    ) -> Result<Vec<u8>> {
        let d = self.dr;
        let mut rec = vec![0u8; spec()?.record(DR).map_or(295, |r| r.size)];
        let m = &c.rec;
        let rx = bcd_get(&m[4..8]);
        let word = bcd_get(&m[8..12]);
        let dd = &self.dir["to_document"];
        let d_img = i64::from(m[2] >> 4);
        let key = d_img.to_string();
        let direction = dd.get(&key).unwrap_or(&dd["other"])["direction"]
            .as_i64()
            .unwrap_or(0);
        let tx = match d_img {
            1 => rx - word,
            2 => rx + word,
            3 => word,
            _ => rx,
        };
        d.put(&mut rec, "used", i64::from(used))?;
        d.put(&mut rec, "rx", rx)?;
        d.put(&mut rec, "offset", word)?;
        d.put(&mut rec, "direction", direction)?;
        d.put(&mut rec, "tx", tx & 0xFFFF_FFFF)?;
        d.put(
            &mut rec,
            "mode",
            lk(
                &self.mode["to_document"],
                i64::from((m[0] >> 2) & 1),
                &self.mode["to_document_default"],
            ),
        )?;
        d.put(
            &mut rec,
            "step",
            lk(
                &self.step["to_document"],
                i64::from(m[2] & 15),
                &self.step["to_document_default"],
            ),
        )?;
        d.put(
            &mut rec,
            "tone_mode",
            lk(
                &self.tone["to_document"],
                i64::from(m[3] & 15),
                &self.tone["to_document_default"],
            ),
        )?;
        d.put(
            &mut rec,
            "tx_power",
            lk(
                &self.power["to_document"],
                i64::from(m[3] >> 4),
                &self.power["to_document_default"],
            ),
        )?;
        d.put(&mut rec, "clock_shift", i64::from((m[0] >> 3) & 1))?;
        d.put(
            &mut rec,
            "dcs_polarity",
            lk(&self.dcs["to_document"], i64::from(m[1] & 1), &json!(0)),
        )?;
        d.put(&mut rec, "ctcss_dec", i64::from(m[12]))?;
        d.put(&mut rec, "ctcss_enc", i64::from(m[13]))?;
        d.put(&mut rec, "rx_dcs_code", i64::from(m[14]))?;
        d.put(&mut rec, "dcs_low", i64::from(m[15]))?;
        d.put(&mut rec, "show_alpha", i64::from(show))?;
        d.put(&mut rec, "skip", i64::from(skip))?;
        let nb = if with_name { c.name } else { [0xFF; 8] };
        // rule ft3185_rt_name.to_document: first byte FF = empty; else bytes 0-5, FF -> NUL, trailing blanks cut
        let text: String = if nb[0] == 0xFF {
            String::new()
        } else {
            nb[..6]
                .iter()
                .map(|&b| if b == 0xFF { '\0' } else { char::from(b) })
                .collect::<String>()
                .trim_end_matches(' ')
                .to_owned()
        };
        d.put_text(&mut rec, "name", &text)?;
        Ok(rec)
    }

    /// The RT-side entry of a document record (what the radio entry is compared with).
    fn legacy(&self, rec: &[u8]) -> Result<Map<String, Value>> {
        let d = self.dr;
        let g = |n: &str| d.get(rec, n);
        let mut y = Map::new();
        y.insert("used".into(), (g("used")? != 0).into());
        y.insert("scan_skip".into(), (g("skip")? == 1).into());
        y.insert("name".into(), d.text(rec, "name")?.into());
        y.insert("freq_hz".into(), g("rx")?.into());
        y.insert("tx_freq_hz".into(), g("tx")?.into());
        y.insert(
            "mode".into(),
            radio_name("ftx1_rt.mode", "ft3185.mode", g("mode")?, None),
        );
        y.insert(
            "rpt".into(),
            radio_name(
                "ftx1_rt.direction",
                "ft3185.offset_dir",
                g("direction")?,
                None,
            ),
        );
        let names = self.tone["document_names"].as_array();
        y.insert(
            "tone".into(),
            radio_name(
                "ftx1_rt.tone_mode",
                "ft3185.tone_mode",
                g("tone_mode")?,
                names,
            ),
        );
        y.insert(
            "ctcss_hz".into(),
            enum_or_raw("ftx1.ctcss", g("ctcss_enc")?),
        );
        y.insert(
            "ctcss_dec_hz".into(),
            enum_or_raw("ftx1.ctcss", g("ctcss_dec")?),
        );
        y.insert("dcs".into(), enum_or_raw("ftx1.dcs", g("dcs_low")?));
        y.insert("dcs_dec".into(), enum_or_raw("ftx1.dcs", g("rx_dcs_code")?));
        let mut rt = Map::new();
        for k in self.only["flags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if g(k)? != 0 {
                rt.insert(k.to_owned(), true.into());
            }
        }
        for k in self.only["ints"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let v = g(k)?;
            if v != 0 {
                let name = self.only["document_key"][k].as_str().unwrap_or(k);
                rt.insert(name.to_owned(), v.into());
            }
        }
        if g("skip")? > 1 {
            rt.insert("skip_raw".into(), g("skip")?.into());
        }
        let comment = d.text(rec, "comment")?;
        if !comment.is_empty() {
            rt.insert("comment".into(), comment.clone().into());
        }
        if !rt.is_empty() {
            y.insert("rt".into(), Value::Object(rt));
        }
        if let Some(h) = walker::residual_hex(DR, rec)? {
            y.insert("unknown_hex".into(), h.into());
        }
        let mut rebuilt = rec.to_vec();
        d.put_text(&mut rebuilt, "name", &d.text(rec, "name")?)?;
        d.put_text(&mut rebuilt, "comment", &comment)?;
        if rebuilt != rec {
            y.insert("record_hex".into(), walker::hex(rec).into());
        }
        Ok(y)
    }
}

/// BCD, least significant byte first, four bytes of 10 Hz units; a value that does not fit has no image form.
fn bcd(hz: i64, at: At, what: &str) -> Result<[u8; 4]> {
    let units = hz / 10;
    if !(0..100_000_000).contains(&units) {
        return Err(Error::parse(
            at.offset,
            at.region,
            format!("{what} {hz} Hz does not fit the four BCD bytes of the radio image"),
        ));
    }
    let mut out = [0u8; 4];
    let mut v = units;
    for o in &mut out {
        let two = v % 100;
        *o = ((two / 10) << 4 | (two % 10)) as u8;
        v /= 100;
    }
    Ok(out)
}

/// Inverse of [`bcd`] for bytes the conversion wrote (digits above 9 read as their nibble value).
fn bcd_get(b: &[u8]) -> i64 {
    b.iter().rev().fold(0, |a, &x| {
        a * 100 + i64::from(x >> 4) * 10 + i64::from(x & 0xF)
    }) * 10
}

fn enum_or_raw(key: &str, raw: i64) -> Value {
    img::enum_name(key, raw).map_or_else(|| Value::from(raw), Value::from)
}

/// The radio's name of a document value when the radio has that value, else the document's raw number
/// (`ft3185_rt_vendor_only_keys.override_forms.radio_keys`). `numbered`: the document numbers that have a name
/// (rule `ft3185_rt_tone`).
fn radio_name(rt_enum: &str, radio_enum: &str, raw: i64, numbered: Option<&Vec<Value>>) -> Value {
    let n = img::enum_name(rt_enum, raw);
    if let Some(list) = numbered {
        return if list.iter().any(|v| v.as_i64() == Some(raw)) {
            n.map_or(Value::Null, Value::from)
        } else {
            raw.into()
        };
    }
    let radio_has = |n: &str| img::enum_value(radio_enum, n).is_ok();
    match n {
        Some(n) if radio_has(n) && n != "SPLIT" => n.into(),
        _ => raw.into(),
    }
}

/// Difference of two RT-side entries: what `act` has or changes against `base`, `null` for what it lacks.
fn delta(base: &Value, act: &Value) -> Value {
    match (base, act) {
        (Value::Object(b), Value::Object(a)) => {
            let mut out = Map::new();
            for (k, v) in a {
                match b.get(k) {
                    None => {
                        out.insert(k.clone(), v.clone());
                    }
                    Some(bv) if bv != v => {
                        out.insert(
                            k.clone(),
                            if bv.is_object() && v.is_object() {
                                delta(bv, v)
                            } else {
                                v.clone()
                            },
                        );
                    }
                    _ => {}
                }
            }
            for k in b.keys().filter(|k| !a.contains_key(*k)) {
                out.insert(k.clone(), Value::Null);
            }
            Value::Object(out)
        }
        _ => act.clone(),
    }
}

// ---------------------------------------------------------------------------------------------- digest

/// JSON text as Python's `json.dumps(v, sort_keys=True)` writes it (separators `, ` and `: `, non-ASCII escaped).
fn py_json(v: &Value, out: &mut String) {
    use std::fmt::Write as _;
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let _ = write!(out, "{n}");
        }
        Value::String(s) => {
            out.push('"');
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\u{8}' => out.push_str("\\b"),
                    '\u{c}' => out.push_str("\\f"),
                    ' '..='~' => out.push(c),
                    _ => {
                        let mut buf = [0u16; 2];
                        for u in c.encode_utf16(&mut buf) {
                            let _ = write!(out, "\\u{u:04x}");
                        }
                    }
                }
            }
            out.push('"');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                py_json(x, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            out.push('{');
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                py_json(&Value::String(k.clone()), out);
                out.push_str(": ");
                py_json(&m[k], out);
            }
            out.push('}');
        }
    }
}

/// `radio_digest` (rule `ft3185_rt_vendor_only_keys.digest`): the first 16 hex digits of the SHA-256 of the radio
/// entry as JSON with sorted keys, without `tx_hz` and `tx_derived_by`.
fn digest(r: &Map<String, Value>) -> String {
    let c: Map<String, Value> = r
        .iter()
        .filter(|(k, _)| k.as_str() != "tx_hz" && k.as_str() != "tx_derived_by")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut text = String::new();
    py_json(&Value::Object(c), &mut text);
    walker::sha256_hex(text.as_bytes())[..16].to_owned()
}

// ---------------------------------------------------------------------------------------------- entries

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mem,
    Home,
    Other,
}

/// The vendor entry of what the radio entry `r` does not say: RT-only values (`rt`, `comment`), residual bits and
/// `overrides` against the inverse conversion, with the `radio_digest` of `r`.
fn vendor_entry(
    conv: &Conv,
    head: Map<String, Value>,
    d: &Map<String, Value>,
    r: &Map<String, Value>,
) -> Map<String, Value> {
    let mut d = d.clone();
    let mut ov = Map::new();
    let mut res = Map::new();
    for k in ["unknown_hex", "record_hex"] {
        if let Some(v) = d.remove(k) {
            res.insert(k.into(), v);
        }
    }
    let mut rt = if d.get("rt") == Some(&Value::Null) {
        d.remove("rt");
        ov.insert("rt".into(), Value::Null);
        Map::new()
    } else {
        match d.remove("rt") {
            Some(Value::Object(o)) => o,
            _ => Map::new(),
        }
    };
    let mut moved = Map::new();
    for k in conv.only["override_keys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if let Some(v) = rt.remove(k) {
            moved.insert(k.to_owned(), v);
        }
    }
    if let Some(s) = moved.get("step").and_then(Value::as_i64) {
        if let Some(n) = img::enum_name("ft3185_rt.step", s) {
            moved.insert("step".into(), n.into());
        }
    }
    if !moved.is_empty() {
        ov.insert("rt".into(), Value::Object(moved));
    }
    ov.extend(d);
    let mut e = head;
    if let Some(c) = rt.remove("comment") {
        e.insert("comment".into(), c);
    }
    if !rt.is_empty() {
        e.insert("rt".into(), Value::Object(rt));
    }
    if !res.is_empty() {
        e.insert("residual".into(), Value::Object(res));
    }
    if !ov.is_empty() {
        e.insert("radio_digest".into(), digest(r).into());
        e.insert("overrides".into(), Value::Object(ov));
    }
    e
}

/// The radio entry of a document record and the delta between the RT-side entry of the record and that of its
/// inverse conversion.
fn radio_entry(
    conv: &Conv,
    rec: &[u8],
    head: Map<String, Value>,
    kind: Kind,
    at: At,
) -> Result<(Map<String, Value>, Map<String, Value>)> {
    let c = conv.to_image(rec, kind == Kind::Home, at)?;
    let mut r = head;
    if kind != Kind::Other {
        r.insert("used".into(), (kind == Kind::Mem).into());
        r.insert("scan_skip".into(), c.scan_skip.into());
        r.insert("show_name".into(), c.show_name.into());
        r.insert("priority".into(), false.into());
        r.insert("name".into(), img::name_doc(&c.name));
    }
    r.extend(img::record_with_tx(
        &c.rec,
        At::new(at.offset, "ft3185_image.mem_chan"),
    )?);
    let flag = |k: &str, d: bool| r.get(k).and_then(Value::as_bool).unwrap_or(d);
    let inv = conv.to_document(
        &c,
        kind != Kind::Other,
        flag("used", true),
        flag("scan_skip", false),
        flag("show_name", false),
    )?;
    let d = delta(
        &Value::Object(conv.legacy(&inv)?),
        &Value::Object(conv.legacy(rec)?),
    );
    let d = match d {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    Ok((r, d))
}

fn strip_derived(mut m: Map<String, Value>) -> Map<String, Value> {
    for k in img::DERIVED_KEYS {
        m.remove(k);
    }
    m
}

// ---------------------------------------------------------------------------------------------- vendor sections

/// Python's `str.title()`: the first cased letter of every run of letters upper case, the rest lower case.
fn py_title(s: &str) -> String {
    let mut prev = false;
    s.chars()
        .flat_map(|c| {
            let cased = c.is_alphabetic();
            let out: Vec<char> = if !cased {
                vec![c]
            } else if prev {
                c.to_lowercase().collect()
            } else {
                c.to_uppercase().collect()
            };
            prev = cased;
            out
        })
        .collect()
}

/// `^([0-9]+(?:\.[0-9]+)?)(MS|SEC|MIN|H)$`: the number and the unit (`unit_spacing.pattern` of the rule).
fn split_unit(v: &str) -> Option<(&str, &str)> {
    let at = v.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let (num, unit) = v.split_at(at);
    let mut parts = num.split('.');
    let well = parts
        .next()
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && parts
            .next()
            .is_none_or(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && parts.next().is_none();
    well.then_some((num, unit))
}

fn vendor_text(v: &str, t: &Value) -> String {
    if t["keep"].as_array().into_iter().flatten().any(|k| k == v) {
        return v.to_owned();
    }
    if let Some((num, unit)) = split_unit(v) {
        if let Some(u) = t["unit_spacing"]["units"][unit].as_str() {
            return format!("{num} {u}");
        }
    }
    if t["title_case"] == true {
        py_title(v)
    } else {
        v.to_owned()
    }
}

/// `vendor.rtsystems.image.set_mode`: the settings under the vendor program's names and texts (rule
/// `ft3185_rt_image_set_mode`).
fn vendor_set_mode(settings: &Map<String, Value>) -> Result<Map<String, Value>> {
    let r = rule("ft3185_rt_image_set_mode")?;
    let t = &r["texts"];
    let labels: HashMap<String, String> = spec()?.menu_ft3185["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| {
            Some((
                i["key"].as_str()?.to_owned(),
                i["name"].as_str()?.to_owned(),
            ))
        })
        .collect();
    let mut out = Map::new();
    for item in r["order"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if item == "prg_keys" {
            let keys: Vec<Value> = r["mic_keys"]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|k| settings.get(k).cloned().unwrap_or(Value::Null))
                .collect();
            out.insert(
                r["mic_keys"]["name"]
                    .as_str()
                    .unwrap_or("mic_keys")
                    .to_owned(),
                Value::Array(keys),
            );
            continue;
        }
        if item == "function_list" {
            let mut fl = Map::new();
            if let Some(Value::Object(f)) = settings.get("function_list") {
                for (k, v) in f {
                    let shown = v
                        .as_str()
                        .and_then(|s| labels.get(s))
                        .map_or_else(|| v.clone(), |l| l.clone().into());
                    fl.insert(k.clone(), shown);
                }
            }
            out.insert("function_list".into(), Value::Object(fl));
            continue;
        }
        let other = settings.get("other").and_then(|o| o.get(item));
        let mut v = other
            .or_else(|| settings.get(item))
            .cloned()
            .unwrap_or(Value::Null);
        let is_bool = r["booleans"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|b| b == item);
        let is_code = item == "pag_cdr" || item == "pag_cdt";
        v = match &v {
            Value::String(s) if is_bool && (s == "OFF" || s == "ON") => Value::Bool(s == "ON"),
            Value::String(s) if is_code => Value::Array(
                s.split('.')
                    .map(|p| p.parse::<i64>().map_or(Value::Null, Value::from))
                    .collect(),
            ),
            Value::String(s) => t["overrides"][item][s.as_str()]
                .as_str()
                .map_or_else(|| vendor_text(s, t), str::to_owned)
                .into(),
            _ => v,
        };
        let name = r["names"][item].as_str().unwrap_or(item);
        out.insert(name.to_owned(), v);
    }
    Ok(out)
}

fn bool_or_raw(v: u8) -> Value {
    if v <= 1 {
        Value::Bool(v == 1)
    } else {
        Value::from(v)
    }
}

/// `vendor.rtsystems.image`: the embedded image as far as the radio sections of the document do not hold it.
fn image_section(image: &[u8], state: &str) -> Result<Map<String, Value>> {
    let g = Geo::load()?;
    let settings = img::settings_doc(image)?;
    let (arts, b59_other) = img::backup_byte_59(image)?;
    let rec_at = |key: &str| -> Result<Map<String, Value>> {
        let o = img::off(key)?;
        Ok(strip_derived(img::record_values(
            &image[o..o + g.cr],
            At::new(o, &format!("ft3185_image.{key}")),
        )?))
    };
    let mut out = Map::new();
    out.insert("state".into(), state.into());
    out.insert(
        "header".into(),
        json!({"radio_id": String::from_utf8_lossy(&image[..6]), "region": image[6]}),
    );
    out.insert(
        "set_mode".into(),
        Value::Object(vendor_set_mode(&settings)?),
    );
    out.insert("arts_mode".into(), arts.into());
    out.insert("backup_59_other".into(), b59_other.into());
    out.insert(
        "dtmf".into(),
        settings.get("dt_mem").cloned().unwrap_or(Value::Null),
    );
    out.insert("vfo".into(), Value::Object(rec_at("vfo")?));
    out.insert("home".into(), Value::Object(rec_at("home")?));
    out.insert("extra_info".into(), img::extra_info(image)?);
    let mut channels = Vec::new();
    for slot in 0..g.nslot {
        if image[g.info_off(slot)] & 1 == 0 {
            continue;
        }
        let mut e = strip_derived(img::slot_entry(image, &g, slot, true)?);
        e.insert(
            "category".into(),
            CATEGORY[usize::from(slot >= g.nmem)].into(),
        );
        channels.push(Value::Object(e));
    }
    out.insert("channels".into(), Value::Array(channels));
    out.insert(
        "unused_slot_records".into(),
        Value::Array(img::unused_runs(image, &g)),
    );
    let po = img::off("pmg")?;
    let pmg_rec = &image[po..po + spec()?.record("ft3185.pmg").map_or(83, |r| r.size)];
    let (block, n) = img::pmg_block(pmg_rec, At::new(po, "ft3185_image.pmg"))?;
    let mut chan = Vec::new();
    for i in 0..n {
        let o = po + i * g.cr;
        chan.push(Value::Object(strip_derived(img::record_values(
            &image[o..o + g.cr],
            At::new(o, "ft3185_image.pmg"),
        )?)));
    }
    out.insert("pmg_chan".into(), Value::Array(chan));
    for (k, v) in [
        ("pmg_auto_scan", "auto_scan"),
        ("pmg_count", "count"),
        ("pmg_current", "current"),
    ] {
        out.insert(k.into(), block.get(v).cloned().unwrap_or(Value::Null));
    }
    let hn = img::off("home_name")?;
    out.insert("home_name".into(), img::fixed_text(&image[hn..hn + g.name]));
    let hi = img::off("home_info")?;
    let f = img::flags(image[hi], At::new(hi, "ft3185_image.home_info"))?;
    out.insert(
        "home_info".into(),
        json!({"used": f.used, "show_name": f.show_name, "priority": f.priority, "scan_skip": f.scan_skip}),
    );
    Ok(out)
}

/// A value built of parts: its `doc_key`, the separator and the (position, text) of each part.
type Joined = (String, String, Vec<(usize, String)>);

/// A structure record (header, common) as the nested keys below `prefix` of its `doc_key`s; fields that share a
/// `doc_key` are parts of one value, joined with their `doc_join`.
fn structure(record: &str, rec: &[u8], at: At, prefix: &str) -> Result<Value> {
    let p = walker::plans()?;
    let (parts, plain): (Vec<&Field>, Vec<&Field>) = p
        .fields(record)
        .iter()
        .copied()
        .partition(|f| f.doc_part.is_some());
    let mut m = Map::new();
    walker::decode_fields(&plain, rec, at, &mut m)?;
    let mut joined: Vec<Joined> = Vec::new();
    for f in parts {
        let (Some(key), Some(part)) = (&f.doc_key, f.doc_part) else {
            continue;
        };
        let text = match walker::decode_field(f, rec, at)? {
            walker::Decoded::Value(v) => v.to_string(),
            walker::Decoded::Raw(h) => h,
        };
        let join = f.doc_join.clone().unwrap_or_default();
        match joined.iter_mut().find(|j| &j.0 == key) {
            Some(j) => j.2.push((part, text)),
            None => joined.push((key.clone(), join, vec![(part, text)])),
        }
    }
    for (key, join, mut ps) in joined {
        ps.sort_by_key(|p| p.0);
        let v: Vec<String> = ps.into_iter().map(|p| p.1).collect();
        walker::set_path(&mut m, &key, v.join(&join).into());
    }
    let root = Value::Object(m);
    walker::get_path(&root, prefix)
        .cloned()
        .ok_or_else(|| spec_err(format!("{record} decodes to nothing below {prefix}")))
}

// ---------------------------------------------------------------------------------------------- the document

/// Parse a file detected as `ft3185_rt`.
pub fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let conv = Conv::load()?;
    let g = Geo::load()?;
    let total = spec()?
        .format(FORMAT)
        .and_then(|f| f.layouts.first())
        .map_or(0, |l| l.size);
    if bytes.len() != total {
        return Err(Error::parse(
            bytes.len().min(total),
            FORMAT,
            format!("{} bytes, an RT document has {total}", bytes.len()),
        ));
    }
    let drs = spec()?.record(DR).map_or(295, |r| r.size);
    let reg = |k: &str| region(k).map(|r| (r.offset, r.size, r.count.unwrap_or(1)));
    let (o_header, _, _) = reg("header")?;
    let (o_mem, _, n_mem) = reg("memory")?;
    let (o_lim, _, n_lim) = reg("limit")?;
    let (o_vfo, _, _) = reg("vfo")?;
    let (o_home, _, _) = reg("home")?;
    let (o_common, s_common, _) = reg("common")?;
    let (o_dtmf, _, n_dtmf) = reg("dtmf")?;
    let (o_pmg, _, n_pmg) = reg("rs_pmg")?;
    let (o_flags, _, _) = reg("rs_flags")?;
    let (o_set, s_set, _) = reg("rs_set_mode")?;
    let (o_pmgimg, s_pmgimg, _) = reg("rs_pmg_image")?;
    let (o_wx, _, n_wx) = reg("rs_wx_names")?;
    let (o_state, s_state, _) = reg("image_state")?;
    let (o_img, s_img, _) = reg("image")?;
    let header_size = region("header")?.size;
    let dtmf_size = spec()?
        .record("ft3185_rt.dtmf_memory")
        .map_or(33, |r| r.size);
    let image = &bytes[o_img..o_img + s_img];
    let sha = walker::sha256_hex(bytes);

    let mut doc = Map::new();
    doc.insert("radio".into(), detected.radio.clone().into());
    walker::decode_record(
        "ft3185_rt.image_state",
        &bytes[o_state..o_state + s_state],
        At::new(o_state, "ft3185_rt.image_state"),
        &mut doc,
    )?;
    let state = doc["source"]["image_state"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    doc["source"]["format"] = FORMAT.into();
    doc["source"]["file"] = json!({"size": bytes.len(), "sha256": sha});

    // channels: the document records of the memory and limit areas
    let slot_rec = |slot: usize| -> (usize, &'static str) {
        if slot < n_mem {
            (o_mem + slot * drs, "ft3185_rt.memory")
        } else {
            (o_lim + (slot - n_mem) * drs, "ft3185_rt.limit")
        }
    };
    let (mut channels, mut pms, mut vch, mut used) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for slot in 0..n_mem + n_lim {
        let (o, key) = slot_rec(slot);
        let rec = &bytes[o..o + drs];
        if rec[0] & 1 == 0 {
            continue;
        }
        used.push(slot);
        let mut head = Map::new();
        head.insert("slot".into(), slot.into());
        head.insert("number".into(), g.label(slot).into());
        let (r, d) = radio_entry(&conv, rec, head, Kind::Mem, At::new(o, key))?;
        if !d.is_empty() {
            let mut h = Map::new();
            h.insert("slot".into(), slot.into());
            vch.push(Value::Object(vendor_entry(&conv, h, &d, &r)));
        }
        if slot < n_mem {
            channels.push(Value::Object(r));
        } else {
            pms.push(Value::Object(r));
        }
    }
    doc.insert("channels".into(), Value::Array(channels.clone()));
    let pms_count = pms.len();
    doc.insert("pms".into(), Value::Array(pms));
    doc.insert("special".into(), json!({"wx": img::wx_doc(image, &g)?}));

    let index = |i: usize| {
        let mut m = Map::new();
        m.insert("index".into(), i.into());
        m
    };
    let (mut v_home, mut v_vfo) = (Vec::new(), Vec::new());
    let (hr, hd) = radio_entry(
        &conv,
        &bytes[o_home..o_home + drs],
        index(0),
        Kind::Home,
        At::new(o_home, "ft3185_rt.home"),
    )?;
    if !hd.is_empty() {
        v_home.push(Value::Object(vendor_entry(&conv, index(0), &hd, &hr)));
    }
    doc.insert("home".into(), Value::Array(vec![Value::Object(hr)]));
    let (vr, vd) = radio_entry(
        &conv,
        &bytes[o_vfo..o_vfo + drs],
        index(0),
        Kind::Other,
        At::new(o_vfo, "ft3185_rt.vfo"),
    )?;
    if !vd.is_empty() {
        v_vfo.push(Value::Object(vendor_entry(&conv, index(0), &vd, &vr)));
    }
    doc.insert("vfo".into(), Value::Array(vec![Value::Object(vr)]));

    // PMG: the five special memories (document records) and the auto-scan, count and current of the PMG image copy
    let (mut pm_ent, mut special) = (Vec::new(), Vec::new());
    for i in 0..n_pmg {
        let o = o_pmg + i * drs;
        let (r, d) = radio_entry(
            &conv,
            &bytes[o..o + drs],
            index(i),
            Kind::Other,
            At::new(o, "ft3185_rt.rs_pmg"),
        )?;
        if !d.is_empty() {
            special.push(Value::Object(vendor_entry(&conv, index(i), &d, &r)));
        }
        pm_ent.push(Value::Object(r));
    }
    let pi = &bytes[o_pmgimg..o_pmgimg + s_pmgimg];
    let (mut pmg, _) = img::pmg_block(pi, At::new(o_pmgimg, "ft3185_rt.rs_pmg_image"))?;
    pmg.insert("channels".into(), Value::Array(pm_ent));
    let pmg_count = pmg.get("count").and_then(Value::as_i64).unwrap_or(0);
    doc.insert("pmg".into(), Value::Object(pmg));

    // settings: the program's copy of the set-mode block, the document's DTMF memories, the ARTS byte
    let mut tmp = vec![0u8; g.size];
    let sm = spec()?.menu_ft3185["bases"]["image_set_mode"]["offset"]
        .as_u64()
        .ok_or_else(|| spec_err("menu base image_set_mode missing"))? as usize;
    tmp[sm..sm + s_set].copy_from_slice(&bytes[o_set..o_set + s_set]);
    let dtmf_img = img::off("dtmf")?;
    let dtmf_rec = spec()?.record("ft3185.dtmf").map_or(160, |r| r.size) / n_dtmf.max(1);
    for i in 0..n_dtmf {
        let o = o_dtmf + dtmf_size * i;
        let raw = bytes[o..o + dtmf_size]
            .split(|&b| b == 0)
            .next()
            .unwrap_or_default();
        let text = std::str::from_utf8(raw)
            .ok()
            .filter(|t| t.is_ascii())
            .ok_or_else(|| Error::parse(o, "ft3185_rt.dtmf", "DTMF memory is not ASCII"))?;
        let b = img::dtmf_bytes(text, dtmf_rec).ok_or_else(|| {
            Error::parse(
                o,
                "ft3185_rt.dtmf",
                "DTMF memory is longer than the image holds",
            )
        })?;
        tmp[dtmf_img + dtmf_rec * i..dtmf_img + dtmf_rec * (i + 1)].copy_from_slice(&b);
    }
    let mut settings = img::settings_doc(&tmp)?;
    let arts_raw = bytes[o_flags];
    let arts = spec()?.menu_ft3185["other_items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|i| i["key"] == "arts_enable")
        .and_then(|i| i["value"]["values"].as_array())
        .and_then(|vs| {
            vs.iter()
                .find(|e| e["code"].as_i64() == Some(i64::from(arts_raw)))
        })
        .map_or_else(|| Value::from(arts_raw), |e| e["value"].clone());
    if let Some(Value::Object(o)) = settings.get_mut("other") {
        o.insert("arts_enable".into(), arts);
    }
    doc.insert("settings".into(), Value::Object(settings));

    // vendor.rtsystems
    let mut v = Map::new();
    v.insert(
        "header".into(),
        structure(
            "ft3185_rt.header",
            &bytes[o_header..o_header + header_size],
            At::new(o_header, "ft3185_rt.header"),
            "vendor.rtsystems.header",
        )?,
    );
    v.insert(
        "common".into(),
        structure(
            "ft3185_rt.common",
            &bytes[o_common..o_common + s_common],
            At::new(o_common, "ft3185_rt.common"),
            "vendor.rtsystems.common",
        )?,
    );
    v.insert(
        "container".into(),
        json!({"kind": KIND, "total_size": bytes.len(), "image_state": state}),
    );
    let vendor_channels = vch.len();
    v.insert("channels".into(), Value::Array(vch));
    v.insert("home".into(), Value::Array(v_home));
    v.insert("vfo".into(), Value::Array(v_vfo));
    v.insert("special_memories".into(), Value::Array(special));
    let unused = (0..n_mem + n_lim).filter(|s| !used.contains(s)).map(|s| {
        let (o, _) = slot_rec(s);
        (s, bytes[o..o + drs].to_vec())
    });
    v.insert(
        "unused_slot_records".into(),
        Value::Array(
            walker::runs(unused)
                .into_iter()
                .map(|(a, n, rec)| json!({"first_slot": a, "count": n, "record_hex": walker::hex(&rec)}))
                .collect(),
        ),
    );
    let mut rs_pmg = Vec::new();
    for i in 0..n_pmg {
        let o = i * g.cr;
        rs_pmg.push(Value::Object(strip_derived(img::record_values(
            &pi[o..o + g.cr],
            At::new(o_pmgimg + o, "ft3185_rt.rs_pmg_image"),
        )?)));
    }
    let wx: Vec<Value> = (0..n_wx)
        .map(|i| img::fixed_text(&bytes[o_wx + 8 * i..o_wx + 8 * i + 8]))
        .collect();
    v.insert(
        "rs".into(),
        json!({"busy_carrier_lockout": bool_or_raw(bytes[o_flags + 1]), "pmg_chan": rs_pmg, "wx_names": wx}),
    );
    v.insert("image".into(), Value::Object(image_section(image, &state)?));
    // the unknown ranges: the RS copy of the set-mode block, then those of the embedded image
    let mut regs: Vec<(String, usize, usize)> = Vec::new();
    for (name, a, b) in img::undecoded_ranges()? {
        if sm <= a && a < sm + s_set {
            regs.push((
                name.replace("image:", "rs:"),
                o_set + a - sm,
                o_set + b - sm,
            ));
        }
    }
    regs.extend(
        img::undecoded_ranges()?
            .into_iter()
            .map(|(n, a, b)| (n, o_img + a, o_img + b)),
    );
    regs.sort_by_key(|r| r.1);
    v.insert(
        "unknown_hex".into(),
        Value::Array(img::unknown_list(bytes, &regs)?),
    );
    walker::set_path(&mut doc, "vendor.rtsystems", Value::Object(v));

    let rebuild = json!({
        "header_b64": base64::engine::general_purpose::STANDARD.encode(&bytes[o_header..o_header + header_size]),
        "note": REBUILD_NOTE,
    });
    let info = json!({
        "format": FORMAT, "radio": detected.radio, "file_size": bytes.len(), "image_state": state,
        "model_code": String::from_utf8_lossy(&image[..6]),
        "slots_used": {"channels": channels.len(), "pms": pms_count},
        "pmg_count": pmg_count, "vendor_entries": vendor_channels,
    });
    Ok(
        Parsed::new(detected.clone(), bytes.to_vec()).with_decoded(Decoded {
            plain: Value::Object(doc),
            lossless_extra: vec![("vendor.rtsystems.rebuild".into(), rebuild)],
            info,
            shifts: None,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_style_json_and_title() {
        let v = json!({"b": [1, "a\"é\u{1F600}"], "a": null, "c": true});
        let mut s = String::new();
        py_json(&v, &mut s);
        // the escapes are written as backslash + u + digits
        let esc = |hex: &str| format!("{}u{hex}", char::from(92u8));
        let want = format!(
            "{{\"a\": null, \"b\": [1, \"a{}\"{}{}{}\"], \"c\": true}}",
            char::from(92u8),
            esc("00e9"),
            esc("d83d"),
            esc("de00")
        );
        assert_eq!(s, want);
        assert_eq!(py_title("WX-CH"), "Wx-Ch");
        assert_eq!(py_title("1 MIN"), "1 Min");
        assert_eq!(py_title("MANUAL"), "Manual");
    }

    #[test]
    fn unit_texts_follow_the_rule() {
        let t = &rule("ft3185_rt_image_set_mode").unwrap()["texts"];
        assert_eq!(vendor_text("OFF", t), "OFF");
        assert_eq!(vendor_text("0.5H", t), "0.5 h");
        assert_eq!(vendor_text("450MS", t), "450 ms");
        assert_eq!(vendor_text("3SEC", t), "3 s");
        assert_eq!(vendor_text("30MIN", t), "30 min");
        assert_eq!(vendor_text("AUTO", t), "Auto");
        assert_eq!(split_unit("1.5H"), Some(("1.5", "H")));
        assert_eq!(split_unit("H"), None);
        assert_eq!(split_unit("1..5H"), None);
        assert_eq!(split_unit("ABC"), None);
    }

    #[test]
    fn delta_reports_additions_changes_and_removals() {
        let base = json!({"a": 1, "b": {"x": 1, "y": 2}, "gone": 3});
        let act = json!({"a": 1, "b": {"x": 1, "y": 5}, "new": true});
        assert_eq!(
            delta(&base, &act),
            json!({"b": {"y": 5}, "gone": null, "new": true})
        );
        assert_eq!(delta(&json!(1), &json!(2)), json!(2));
    }

    #[test]
    fn bcd_round_trips_and_refuses_what_does_not_fit() {
        let at = At::new(0, "x");
        assert_eq!(
            bcd(145_500_000, at, "rx").unwrap(),
            [0x00, 0x00, 0x55, 0x14]
        );
        assert_eq!(bcd_get(&[0x00, 0x00, 0x55, 0x14]), 145_500_000);
        assert!(bcd(4_294_967_290, at, "rx").is_err());
        assert!(bcd(-10, at, "rx").is_err());
    }

    #[test]
    fn radio_names_fall_back_to_the_document_number() {
        // a name the radio has
        assert_eq!(
            radio_name("ftx1_rt.mode", "ft3185.mode", 0, None),
            json!("FM")
        );
        // a name the radio lacks
        assert_eq!(radio_name("ftx1_rt.mode", "ft3185.mode", 1, None), json!(1));
        assert_eq!(
            radio_name("ftx1_rt.mode", "ft3185.mode", 99, None),
            json!(99)
        );
        let numbered = vec![json!(0), json!(1)];
        assert_eq!(
            radio_name("ftx1_rt.tone_mode", "ft3185.tone_mode", 1, Some(&numbered)),
            json!("ENC")
        );
        assert_eq!(
            radio_name("ftx1_rt.tone_mode", "ft3185.tone_mode", 4, Some(&numbered)),
            json!(4)
        );
    }

    fn record(f: impl Fn(&Dr, &mut [u8])) -> Vec<u8> {
        let d = dr().unwrap();
        let mut rec = vec![0u8; 295];
        f(d, &mut rec);
        rec
    }

    #[test]
    fn document_fields_read_and_write_by_name() {
        let d = dr().unwrap();
        let mut rec = record(|d, r| {
            d.put(r, "used", 1).unwrap();
            d.put(r, "rx", 145_500_000).unwrap();
            d.put(r, "direction", 5).unwrap();
            d.put(r, "tx_power", 7).unwrap();
            d.put_text(r, "name", "CALL1").unwrap();
        });
        assert_eq!(d.get(&rec, "rx").unwrap(), 145_500_000);
        assert_eq!(d.get(&rec, "direction").unwrap(), 5);
        assert_eq!(d.get(&rec, "tx_power").unwrap(), 7);
        assert_eq!(d.text(&rec, "name").unwrap(), "CALL1");
        d.put(&mut rec, "direction", 1).unwrap();
        assert_eq!(d.get(&rec, "direction").unwrap(), 1);
        assert!(d.get(&rec, "nope").is_err());
        assert!(d.get(&rec, "name").is_err());
        assert!(d.put(&mut rec, "name", 1).is_err());
    }

    #[test]
    fn a_record_converts_to_the_image_form_and_back() {
        let conv = Conv::load().unwrap();
        let rec = record(|d, r| {
            d.put(r, "used", 1).unwrap();
            d.put(r, "rx", 145_625_000).unwrap();
            d.put(r, "tx", 145_025_000).unwrap();
            d.put(r, "direction", 1).unwrap();
            d.put(r, "tx_power", 7).unwrap();
            d.put(r, "step", 4).unwrap();
            d.put_text(r, "name", "RPT A").unwrap();
        });
        let at = At::new(94, "ft3185_rt.memory");
        let c = conv.to_image(&rec, false, at).unwrap();
        // 2 m channel without an offset takes the standard 600 kHz; 12.5 kHz step; Turbo is image nibble 2
        assert_eq!(bcd_get(&c.rec[8..12]), 600_000);
        assert_eq!(c.rec[2] >> 4, 1);
        assert_eq!(c.rec[3] >> 4, 2);
        assert_eq!(c.rec[0] & 0x20, 0x20);
        assert_eq!(&c.name, b"RPT A \xff\xff");
        let home = conv.to_image(&rec, true, at).unwrap();
        assert_eq!(home.rec[0] & 0x20, 0);
        let back = conv.to_document(&c, true, true, false, false).unwrap();
        let (dr, d) = (conv.dr, conv.dr);
        assert_eq!(dr.get(&back, "rx").unwrap(), 145_625_000);
        assert_eq!(d.get(&back, "tx").unwrap(), 145_025_000);
        assert_eq!(d.text(&back, "name").unwrap(), "RPT A");
        let mut bad = rec.clone();
        conv.dr.put(&mut bad, "rx", 4_000_000_000).unwrap();
        assert!(conv.to_image(&bad, false, at).is_err());
    }

    #[test]
    fn rt_only_values_and_changed_records_make_a_vendor_entry() {
        let conv = Conv::load().unwrap();
        let rec = record(|d, r| {
            d.put(r, "used", 1).unwrap();
            d.put(r, "rx", 145_000_000).unwrap();
            d.put(r, "tx", 145_000_000).unwrap();
            d.put(r, "tx_power", 1).unwrap();
            d.put(r, "tx_inhibit", 1).unwrap();
            d.put_text(r, "comment", "hello").unwrap();
        });
        let mut head = Map::new();
        head.insert("slot".into(), 0.into());
        let (r, d) = radio_entry(
            &conv,
            &rec,
            head.clone(),
            Kind::Mem,
            At::new(94, "ft3185_rt.memory"),
        )
        .unwrap();
        assert_eq!(r["tx_power"], json!("LOW2"));
        let e = vendor_entry(&conv, head, &d, &r);
        assert_eq!(e["comment"], json!("hello"));
        assert_eq!(e["rt"]["tx_inhibit"], json!(true));
        // the document offset 0 shows as the standard offset in the radio entry: an override
        assert_eq!(e["overrides"]["rt"]["offset"], Value::Null);
        assert_eq!(e["radio_digest"].as_str().unwrap().len(), 16);
    }

    #[test]
    fn structures_join_version_parts() {
        let rec = vec![0u8; 82];
        let mut rec = rec;
        rec[5] = 6;
        rec[6] = 1;
        rec[7] = 19;
        let v = structure(
            "ft3185_rt.common",
            &rec,
            At::new(0, "x"),
            "vendor.rtsystems.common",
        )
        .unwrap();
        assert_eq!(v["new"]["version"], json!("6.1.19"));
        assert!(structure(
            "ft3185_rt.common",
            &rec,
            At::new(0, "x"),
            "vendor.rtsystems.nope"
        )
        .is_err());
    }

    #[test]
    fn a_wrong_size_is_refused_with_an_offset() {
        let d = Detected {
            format: FORMAT.into(),
            layout: "default".into(),
            radio: "FT-3185".into(),
            size: 5,
            image_state: None,
            sd_kind: None,
            notes: vec![],
        };
        assert!(parse(&d, &[0u8; 5]).unwrap_err().location().is_some());
    }
}
