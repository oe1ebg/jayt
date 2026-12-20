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

use std::collections::{BTreeMap, BTreeSet, HashMap};

use base64::Engine;
use serde_json::{json, Map, Value};

use super::ft3185_image::{self as img, spec_err, Geo};
use super::walker::{self, At};
use crate::detect::Detected;
use crate::document::{Decoded, Parsed};
use crate::error::{Error, Result};
use crate::menu;
use crate::spec::{spec, Region};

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

/// The step-change flag of a record (rule `ft3185_rt_channel_fields`, row `step_change`): set when the receive frequency
/// is not a multiple of the step size. `step` is the name the radio document shows (the image step names); the sizes
/// known are those of [`STEP_MULTIPLES`], any other step (6.25k, 9k) counts as 5 kHz (rule `ft3185_rt_step`: those read
/// as the RT steps 6.25k and 5k, both unknown to the test).
pub(crate) fn step_change(rx: i64, step: &str) -> bool {
    let size = if STEP_MULTIPLES.contains(&step) {
        (step.trim_end_matches('k').parse::<f64>().unwrap_or(5.0) * 1000.0).round() as i64
    } else {
        5000
    };
    rx % size != 0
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
        let fits = |bits: u32| v >= 0 && (v as u64) >> bits == 0;
        match f.ty {
            "flag" | "bits" => {
                if !fits(f.mask.count_ones()) {
                    return Err(Error::Document(format!(
                        "{DR}.{name}: {v} does not fit the {} bits of the field",
                        f.mask.count_ones()
                    )));
                }
                rec[f.offset] = (rec[f.offset] & !f.mask) | (((v << f.shift) as u8) & f.mask)
            }
            "u8" | "u16le" | "u24le" | "u32le" => {
                if !fits(8 * f.size as u32) {
                    return Err(Error::Document(format!(
                        "{DR}.{name}: {v} does not fit {} byte(s)",
                        f.size
                    )));
                }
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
        let step_change = i64::from(step_change(rx, step_name.unwrap_or("")));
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
        // rule ft3185_rt_vendor_only_keys.pmg_source_row: the four RptFrequency bytes
        let rf = g("rpt_freq")?;
        if rf != 0 {
            if rf & 0xFFFF == 0 {
                rt.insert(
                    "pmg_source_row".into(),
                    ((((rf >> 16) & 0xFF) << 8) | (rf >> 24)).into(),
                );
            } else {
                rt.insert("rpt_freq".into(), rf.into());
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
        e.insert("radio_digest".into(), walker::radio_digest(r).into());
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

/// `vendor.rtsystems.image.home_info`: the four named flags of the HOME flag byte, and `info_unknown` (the high
/// nibble) when it is not 0.
fn home_info_value(f: &img::Flags) -> Value {
    let mut m = Map::new();
    m.insert("used".into(), f.used.into());
    m.insert("show_name".into(), f.show_name.into());
    m.insert("priority".into(), f.priority.into());
    m.insert("scan_skip".into(), f.scan_skip.into());
    if f.unknown != 0 {
        m.insert("info_unknown".into(), f.unknown.into());
    }
    Value::Object(m)
}

/// The plain value of a DTMF memory field of the RT file: the stored text (a trailing `-` included) when the field is
/// printable ASCII of at most `max_text` characters followed only by NUL; else `{"hex": all bytes}`.
fn dtmf_plain(field: &[u8], max_text: usize) -> Value {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    let (text, tail) = field.split_at(end);
    if end <= max_text && text.iter().all(|c| (32..127).contains(c)) && tail.iter().all(|&b| b == 0)
    {
        Value::String(text.iter().map(|&c| char::from(c)).collect())
    } else {
        json!({"hex": walker::hex(field)})
    }
}

/// `vendor.rtsystems.image`: the embedded image as far as the radio sections of the document do not hold it.
fn image_section(image: &[u8], state: &str) -> Result<Map<String, Value>> {
    let g = Geo::load()?;
    let settings = img::settings_doc(image)?;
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
    out.insert("operating_mode".into(), img::operating_mode(image)?);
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
    out.insert("home_info".into(), home_info_value(&f));
    Ok(out)
}

/// A structure record (header, common) as the nested keys below `prefix` of its `doc_key`s; fields that share a
/// `doc_key` are parts of one value, joined with their `doc_join` (done by the walker).
fn structure(record: &str, rec: &[u8], at: At, prefix: &str) -> Result<Value> {
    let mut m = Map::new();
    walker::decode_fields(walker::plans()?.fields(record), rec, at, &mut m)?;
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
    let mut dtmf_values = Vec::with_capacity(n_dtmf);
    for i in 0..n_dtmf {
        let o = o_dtmf + dtmf_size * i;
        let value = dtmf_plain(&bytes[o..o + dtmf_size], dtmf_rec);
        // the image form of the memory: a text only (the image cannot hold the other contents)
        if let Some(b) = value.as_str().and_then(|t| img::dtmf_bytes(t, dtmf_rec)) {
            tmp[dtmf_img + dtmf_rec * i..dtmf_img + dtmf_rec * (i + 1)].copy_from_slice(&b);
        }
        dtmf_values.push(value);
    }
    let mut settings = img::settings_doc(&tmp)?;
    settings.insert("dt_mem".into(), Value::Array(dtmf_values));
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

// ---------------------------------------------------------------------------------------------- build (R9 import)

/// Keys the template supplies to an import when the document lacks them (merge rule, SPEC R9): the vendor-only parts of
/// the RT document. The `overrides` of an entry apply only while the radio entry still has its `radio_digest`, so a
/// merged entry cannot change a radio entry it was not made for.
const MERGED_FROM_TEMPLATE: [&str; 13] = [
    "source.image_state",
    "vendor.rtsystems.header",
    "vendor.rtsystems.common",
    "vendor.rtsystems.rs",
    "vendor.rtsystems.image",
    "vendor.rtsystems.unknown_hex",
    "vendor.rtsystems.unused_slot_records",
    "vendor.rtsystems.channels",
    "vendor.rtsystems.home",
    "vendor.rtsystems.vfo",
    "vendor.rtsystems.special_memories",
    "vendor.rtsystems.rebuild",
    "special.wx",
];

/// `base` with the changes of `d` applied (the inverse of [`delta`]): `null` removes a key, objects merge, anything else
/// replaces.
fn apply_delta(base: &mut Map<String, Value>, d: &Map<String, Value>) {
    for (k, v) in d {
        match (base.get_mut(k), v) {
            (_, Value::Null) => {
                base.remove(k);
            }
            (Some(Value::Object(b)), Value::Object(o)) => apply_delta(b, o),
            (_, Value::Object(o)) => {
                let mut fresh = Map::new();
                apply_delta(&mut fresh, o);
                base.insert(k.clone(), Value::Object(fresh));
            }
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}

impl Conv {
    /// The `delta` the vendor entry `v` stands for (inverse of `vendor_entry`): `rt` and `comment` always, `residual`
    /// and `overrides` as the radio entry allows. `current` is the digest of the radio entry as it is now.
    fn vendor_delta(&self, v: &Value, current: &str) -> Result<Map<String, Value>> {
        let mut d = Map::new();
        let fresh = v.get("radio_digest").and_then(Value::as_str) == Some(current);
        let mut rt = match v.get("rt") {
            Some(Value::Object(o)) => o.clone(),
            _ => Map::new(),
        };
        if let Some(c) = v.get("comment") {
            rt.insert("comment".into(), c.clone());
        }
        if let Some(Value::Object(res)) = v.get("residual") {
            for (k, x) in res {
                // the whole record verbatim belongs to the radio entry it was read with
                if k != "record_hex" || fresh {
                    d.insert(k.clone(), x.clone());
                }
            }
        }
        if fresh {
            if let Some(Value::Object(ov)) = v.get("overrides") {
                for (k, x) in ov {
                    match (k.as_str(), x) {
                        ("rt", Value::Null) => {
                            d.insert("rt".into(), Value::Null);
                        }
                        ("rt", Value::Object(o)) => {
                            for (rk, rv) in o {
                                let val = match (rk.as_str(), rv) {
                                    ("step", Value::String(n)) => {
                                        Value::from(img::enum_value("ft3185_rt.step", n)?)
                                    }
                                    _ => rv.clone(),
                                };
                                rt.insert(rk.clone(), val);
                            }
                        }
                        _ => {
                            d.insert(k.clone(), x.clone());
                        }
                    }
                }
            }
        }
        if d.get("rt") != Some(&Value::Null) && !rt.is_empty() {
            d.insert("rt".into(), Value::Object(rt));
        }
        Ok(d)
    }

    /// The document record of a legacy (RT-side) entry: the inverse of [`Conv::legacy`].
    fn record_of_legacy(&self, l: &Map<String, Value>) -> Result<Vec<u8>> {
        let size = spec()?.record(DR).map_or(295, |r| r.size);
        if let Some(h) = l.get("record_hex").and_then(Value::as_str) {
            return walker::from_hex(h)
                .filter(|b| b.len() == size)
                .ok_or_else(|| Error::Document(format!("record_hex must be {size} bytes of hex")));
        }
        let d = self.dr;
        let mut rec = vec![0u8; size];
        let bad = |k: &str, v: &Value| Error::Document(format!("{k}: unexpected {v}"));
        let num = |k: &str, v: &Value| v.as_i64().ok_or_else(|| bad(k, v));
        // a name from the enum `key`, else the number
        let coded = |k: &str, key: &str, v: &Value| -> Result<Option<i64>> {
            match v {
                Value::String(s) => Ok(Some(img::enum_value(key, s)?)),
                Value::Null => Ok(None),
                other => num(k, other).map(Some),
            }
        };
        for (k, v) in l {
            match k.as_str() {
                "used" => d.put(
                    &mut rec,
                    "used",
                    i64::from(v.as_bool().ok_or_else(|| bad(k, v))?),
                )?,
                "scan_skip" => d.put(
                    &mut rec,
                    "skip",
                    i64::from(v.as_bool().ok_or_else(|| bad(k, v))?),
                )?,
                "name" => d.put_text(&mut rec, "name", v.as_str().ok_or_else(|| bad(k, v))?)?,
                "freq_hz" => d.put(&mut rec, "rx", num(k, v)?)?,
                "tx_freq_hz" => d.put(&mut rec, "tx", num(k, v)?)?,
                "mode" => {
                    if let Some(n) = coded(k, "ftx1_rt.mode", v)? {
                        d.put(&mut rec, "mode", n)?;
                    }
                }
                "rpt" => {
                    if let Some(n) = coded(k, "ftx1_rt.direction", v)? {
                        d.put(&mut rec, "direction", n)?;
                    }
                }
                "tone" => {
                    if let Some(n) = coded(k, "ftx1_rt.tone_mode", v)? {
                        d.put(&mut rec, "tone_mode", n)?;
                    }
                }
                "ctcss_hz" | "ctcss_dec_hz" => {
                    if let Some(n) = coded(k, "ftx1.ctcss", v)? {
                        let f = if k == "ctcss_hz" {
                            "ctcss_enc"
                        } else {
                            "ctcss_dec"
                        };
                        d.put(&mut rec, f, n)?;
                    }
                }
                "dcs" | "dcs_dec" => {
                    if let Some(n) = coded(k, "ftx1.dcs", v)? {
                        let f = if k == "dcs" { "dcs_low" } else { "rx_dcs_code" };
                        d.put(&mut rec, f, n)?;
                    }
                }
                "rt" | "unknown_hex" => {}
                other => {
                    return Err(Error::Document(format!(
                        "{other} is not a key of a document record"
                    )))
                }
            }
        }
        if let Some(Value::Object(rt)) = l.get("rt") {
            let listed = |which: &str, k: &str| {
                self.only[which]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|x| x == k)
            };
            for (k, v) in rt {
                if k == "comment" {
                    d.put_text(&mut rec, "comment", v.as_str().ok_or_else(|| bad(k, v))?)?;
                } else if k == "skip_raw" {
                    d.put(&mut rec, "skip", num(k, v)?)?;
                } else if k == "pmg_source_row" {
                    // rule ft3185_rt_vendor_only_keys.pmg_source_row: bytes 84-85, high byte first
                    let row = num(k, v)?;
                    if !(0..=0xFFFF).contains(&row) || rt.contains_key("rpt_freq") {
                        return Err(Error::Document(format!(
                            "rt.pmg_source_row {row} is out of range or combined with rt.rpt_freq"
                        )));
                    }
                    d.put(
                        &mut rec,
                        "rpt_freq",
                        ((row >> 8) << 16) | ((row & 0xFF) << 24),
                    )?;
                } else if k == "rpt_freq" {
                    d.put(&mut rec, "rpt_freq", num(k, v)?)?;
                } else if listed("flags", k) {
                    d.put(
                        &mut rec,
                        k,
                        i64::from(v.as_bool().ok_or_else(|| bad(k, v))?),
                    )?;
                } else {
                    // an int under its document key (`dcs_rx_hi` is the field `dcs_rx_high`)
                    let field = self.only["document_key"]
                        .as_object()
                        .and_then(|m| m.iter().find(|(_, n)| n.as_str() == Some(k)))
                        .map_or(k.as_str(), |(f, _)| f.as_str());
                    if !listed("ints", field) {
                        return Err(Error::Document(format!("rt.{k} is not a vendor-only key")));
                    }
                    d.put(&mut rec, field, num(k, v)?)?;
                }
            }
        }
        walker::apply_residual(DR, &mut rec, l.get("unknown_hex").and_then(Value::as_str))?;
        Ok(rec)
    }

    /// The document record of the radio entry `r` and its vendor entry `v` (the inverse of [`radio_entry`] and
    /// `vendor_entry`): the entry gives the 16-byte channel record, name and flags; the inverse conversion gives the
    /// RT-side entry, which the vendor entry then completes.
    fn build_record(
        &self,
        r: &Value,
        v: Option<&Value>,
        kind: Kind,
        known: &BTreeSet<String>,
        what: &str,
    ) -> Result<Vec<u8>> {
        let mut m = [0u8; 16];
        img::encode_channel(r, &mut m, known, true, what)?;
        let mut name = [0xFFu8; 8];
        if kind != Kind::Other {
            if let Some(n) = r.get("name") {
                name = img::name_bytes(n, false, what)?;
            }
        }
        let flag = |k: &str, d: bool| r.get(k).and_then(Value::as_bool).unwrap_or(d);
        let c = Converted {
            rec: m,
            name,
            scan_skip: flag("scan_skip", false),
            show_name: flag("show_name", false),
        };
        let inv = self.to_document(
            &c,
            kind != Kind::Other,
            flag("used", true),
            flag("scan_skip", false),
            flag("show_name", false),
        )?;
        let mut l = self.legacy(&inv)?;
        if let Some(v) = v {
            let digest = match r {
                Value::Object(o) => walker::radio_digest(o),
                _ => String::new(),
            };
            apply_delta(&mut l, &self.vendor_delta(v, &digest)?);
        }
        self.record_of_legacy(&l)
    }
}

/// The list `key` of `section` of the vendor part as entries by their `index_key` (`slot` or `index`).
fn vendor_by<'a>(
    doc: &'a Value,
    section: &str,
    index_key: &str,
) -> Result<BTreeMap<usize, &'a Value>> {
    let mut out = BTreeMap::new();
    match walker::get_path(doc, &format!("vendor.rtsystems.{section}")) {
        None => {}
        Some(Value::Array(list)) => {
            for (pos, e) in list.iter().enumerate() {
                let i = e
                    .get(index_key)
                    .and_then(Value::as_u64)
                    .map_or(pos, |n| n as usize);
                if out.insert(i, e).is_some() {
                    return Err(Error::Document(format!(
                        "vendor.rtsystems.{section}: {index_key} {i} is listed twice"
                    )));
                }
            }
        }
        Some(_) => {
            return Err(Error::Document(format!(
                "vendor.rtsystems.{section} must be a list"
            )))
        }
    }
    Ok(out)
}

/// Settings from the vendor program's form `set_mode` (inverse of [`vendor_set_mode`]) plus the DTMF memories: the
/// `settings` object of the image document.
fn settings_from_vendor(set_mode: &Map<String, Value>, dtmf: Option<&Value>) -> Result<Value> {
    let r = rule("ft3185_rt_image_set_mode")?;
    let t = &r["texts"];
    let items = menu::ft3185_items()?;
    let item = |key: &str| -> Result<&'static menu::MenuItem> {
        items
            .iter()
            .find(|i| i.key == key)
            .ok_or_else(|| spec_err(format!("menu item {key} missing")))
    };
    let labels: HashMap<String, String> = spec()?.menu_ft3185["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| {
            Some((
                i["name"].as_str()?.to_owned(),
                i["key"].as_str()?.to_owned(),
            ))
        })
        .collect();
    let mut out = Map::new();
    let mut put = |key: &str, v: Value| -> Result<()> {
        let it = item(key)?;
        let path = it.doc_key.strip_prefix("settings.").unwrap_or(it.doc_key);
        walker::set_path(&mut out, path, v);
        Ok(())
    };
    let bad = |m: String| Error::Document(format!("vendor.rtsystems.image.set_mode: {m}"));
    for name in r["order"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if name == "prg_keys" {
            let mic = r["mic_keys"]["name"].as_str().unwrap_or("mic_keys");
            let keys = r["mic_keys"]["items"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if let Some(Value::Array(vals)) = set_mode.get(mic) {
                for (k, v) in keys.iter().filter_map(Value::as_str).zip(vals) {
                    if !v.is_null() {
                        put(k, v.clone())?;
                    }
                }
            }
            continue;
        }
        if name == "function_list" {
            if let Some(Value::Object(fl)) = set_mode.get("function_list") {
                let mut out_fl = Map::new();
                for (k, v) in fl {
                    let key = v
                        .as_str()
                        .and_then(|s| labels.get(s))
                        .map_or_else(|| v.clone(), |l| l.clone().into());
                    out_fl.insert(k.clone(), key);
                }
                put("function_list", Value::Object(out_fl))?;
            }
            continue;
        }
        let vendor_name = r["names"][name].as_str().unwrap_or(name);
        let Some(v) = set_mode.get(vendor_name).filter(|v| !v.is_null()) else {
            continue;
        };
        let is_bool = r["booleans"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|b| b == name);
        let it = item(name)?;
        let value = match v {
            Value::Bool(b) if is_bool => Value::from(if *b { "ON" } else { "OFF" }),
            Value::Array(a) if name == "pag_cdr" || name == "pag_cdt" => {
                let n: Option<Vec<i64>> = a.iter().map(Value::as_i64).collect();
                let (lo, hi) = (
                    it.value["min"].as_i64().unwrap_or(0),
                    it.value["max"].as_i64().unwrap_or(255),
                );
                match n.as_deref() {
                    Some([x, y]) if (lo..=hi).contains(x) && (lo..=hi).contains(y) => {
                        Value::from(format!("{x:02}.{y:02}"))
                    }
                    _ => v.clone(),
                }
            }
            Value::String(s) => {
                let found = it.value["values"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e["value"].as_str())
                    .find(|n| {
                        t["overrides"][name][*n]
                            .as_str()
                            .map_or_else(|| vendor_text(n, t) == *s, |o| o == s.as_str())
                    });
                match found {
                    Some(n) => Value::from(n),
                    None => {
                        return Err(bad(format!("{vendor_name}: {s:?} is no value of the item")))
                    }
                }
            }
            other => other.clone(),
        };
        put(name, value)?;
    }
    if let Some(d) = dtmf {
        put("dt_mem", d.clone())?;
    }
    Ok(Value::Object(out))
}

/// The image document an RT document embeds, as `ft3185_image::encode` takes it (`raw_names`): the image section of the
/// vendor part plus the weather names of `special.wx`.
fn embedded_image_doc(doc: &Value) -> Result<Value> {
    let g = Geo::load()?;
    let vi = walker::lookup(doc, "vendor.rtsystems.image")?;
    let get = |k: &str| {
        vi.get(k)
            .ok_or_else(|| Error::Document(format!("vendor.rtsystems.image has no key {k}")))
    };
    let set_mode = get("set_mode")?.as_object().ok_or_else(|| {
        Error::Document("vendor.rtsystems.image.set_mode must be an object".into())
    })?;
    // the keys that held byte 59 before it became the operating mode: no migration
    for old in ["arts_mode", "backup_59_other"] {
        if vi.get(old).is_some() {
            return Err(Error::Document(format!(
                "vendor.rtsystems.image.{old} is not a key any more: byte 59 of the embedded image is the operating mode, use vendor.rtsystems.image.operating_mode"
            )));
        }
    }
    // the ARTS flag of the document (settings.other.arts_enable) has its own byte in the file; the image has none
    let settings = settings_from_vendor(set_mode, vi.get("dtmf"))?;
    let (mut channels, mut pms) = (Vec::new(), Vec::new());
    for e in get("channels")?
        .as_array()
        .ok_or_else(|| Error::Document("vendor.rtsystems.image.channels must be a list".into()))?
    {
        if img::entry_slot(&g, e)? < g.nmem {
            channels.push(e.clone());
        } else {
            pms.push(e.clone());
        }
    }
    let with = |head: Value, rec: &Value| -> Value {
        let mut m = match head {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        if let Value::Object(r) = rec {
            m.extend(r.clone());
        }
        Value::Object(m)
    };
    let hinfo = get("home_info")?;
    // `info_unknown` absent means 0: the bits of a template image do not stay
    let mut home_head = json!({"index": 0, "name": get("home_name")?, "info_unknown": 0});
    if let (Some(h), Some(i)) = (home_head.as_object_mut(), hinfo.as_object()) {
        h.extend(i.clone());
    }
    let mut chans = Vec::new();
    for (i, c) in get("pmg_chan")?
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        chans.push(with(json!({ "index": i }), c));
    }
    let mut other = json!({
        "header": {"region": walker::lookup(vi, "header.region")?},
        "extra_info": get("extra_info")?,
    });
    // a missing mode keeps the template's byte (VFO, 0, without one)
    if let (Some(m), Some(v)) = (other.as_object_mut(), vi.get("operating_mode")) {
        m.insert("operating_mode".into(), v.clone());
    }
    Ok(json!({
        "radio": "FT-3185",
        "model_code": walker::lookup(vi, "header.radio_id")?,
        "channels": channels,
        "pms": pms,
        "special": {"wx": walker::lookup(doc, "special.wx")?},
        "home": [with(home_head, get("home")?)],
        "vfo": [with(json!({"index": 0}), get("vfo")?)],
        "pmg": {
            "auto_scan": get("pmg_auto_scan")?, "count": get("pmg_count")?,
            "current": get("pmg_current")?, "channels": chans,
        },
        "settings": settings,
        "other": other,
        "vendor": {"image": {"unused_slot_records": get("unused_slot_records")?}},
    }))
}

/// Put `bytes` at the region `name` (starting at `at` of the region) of the file.
fn put_at(out: &mut [u8], offset: usize, bytes: &[u8]) -> Result<()> {
    out.get_mut(offset..offset + bytes.len())
        .ok_or_else(|| Error::parse(offset, FORMAT, "the file ends before the region"))?
        .copy_from_slice(bytes);
    Ok(())
}

/// The header of the file: the encoded fields of `vendor.rtsystems.header` with their checksum (the sum of bytes 0 to
/// 92, rule `ft3185_rt_header`), or the raw header of `vendor.rtsystems.rebuild` while that still holds the same
/// header fields (spec: `rebuild.note`).
fn header_bytes(doc: &Value, size: usize) -> Result<Vec<u8>> {
    let mut hb = vec![0u8; size];
    walker::encode_record(
        "ft3185_rt.header",
        doc,
        &mut hb,
        0,
        walker::EncodeOptions::STRICT,
    )?;
    let sum = hb[..size - 1].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    hb[size - 1] = sum;
    if let Some(raw) = walker::get_path(doc, "vendor.rtsystems.rebuild.header_b64")
        .and_then(Value::as_str)
        .and_then(|t| base64::engine::general_purpose::STANDARD.decode(t).ok())
        .filter(|b| b.len() == size)
    {
        let same = structure(
            "ft3185_rt.header",
            &raw,
            At::new(0, "ft3185_rt.header"),
            "vendor.rtsystems.header",
        )
        .ok()
            == walker::get_path(doc, "vendor.rtsystems.header").cloned();
        if same {
            return Ok(raw);
        }
    }
    Ok(hb)
}

/// Build the RT file from a complete document (and the template file, if any, for the bytes the document does not
/// describe). The inverse of [`parse`]: see [`Conv::build_record`] for the document records.
fn build_file(doc: &Value, base: Option<&[u8]>) -> Result<Vec<u8>> {
    build_file_noted(doc, base).map(|(bytes, _)| bytes)
}

/// What an RT record stores of `auto_step` and `bell` (rule `ft3185_rt_channel_fields`, rows `auto_step` and `bell`: always
/// set, cleared on HOME; `bell` zero). The one place these values are written down in code.
fn stored_value(key: &str, home: bool) -> Option<Value> {
    match key {
        "auto_step" => Some(Value::Bool(!home)),
        "bell" => Some(Value::from(0)),
        _ => None,
    }
}

/// One note per `auto_step` or `bell` value of the entry `e` (`name`: its label, for example `pmg.channels[0]`; `home`:
/// the HOME record) that differs from what the RT record stores; an absent key gives none.
fn dropped_value_notes(e: &Value, name: &str, home: bool, notes: &mut Vec<String>) {
    for key in ["auto_step", "bell"] {
        if let (Some(v), Some(stored)) = (e.get(key), stored_value(key, home)) {
            if *v != stored {
                notes.push(format!("{name}: {key}={v} not stored by the RT file"));
            }
        }
    }
}

/// [`build_file`] with the notes of the values the RT records cannot store (see [`dropped_value_notes`]).
fn build_file_noted(doc: &Value, base: Option<&[u8]>) -> Result<(Vec<u8>, Vec<String>)> {
    let mut notes: Vec<String> = Vec::new();
    img::check_radio(doc)?;
    let conv = Conv::load()?;
    let g = Geo::load()?;
    let total = spec()?
        .format(FORMAT)
        .and_then(|f| f.layouts.first())
        .map_or(0, |l| l.size);
    let mut out = match base {
        Some(b) if b.len() == total => b.to_vec(),
        Some(b) => {
            return Err(Error::Document(format!(
                "the template file has {} bytes, an RT document has {total}",
                b.len()
            )))
        }
        None => vec![0u8; total],
    };
    let known = img::entry_keys()?;
    let drs = spec()?.record(DR).map_or(295, |r| r.size);
    let reg = |k: &str| region(k).map(|r| (r.offset, r.size, r.count.unwrap_or(1)));
    let (o_header, header_size, _) = reg("header")?;
    let (o_mem, _, n_mem) = reg("memory")?;
    let (o_lim, _, n_lim) = reg("limit")?;
    let (o_vfo, _, _) = reg("vfo")?;
    let (o_home, _, _) = reg("home")?;
    let (o_common, s_common, _) = reg("common")?;
    let (o_dtmf, s_dtmf_all, n_dtmf) = reg("dtmf")?;
    let (o_pmg, _, n_pmg) = reg("rs_pmg")?;
    let (o_flags, s_flags, _) = reg("rs_flags")?;
    let (o_set, s_set, _) = reg("rs_set_mode")?;
    let (o_pmgimg, s_pmgimg, _) = reg("rs_pmg_image")?;
    let (o_wx, _, n_wx) = reg("rs_wx_names")?;
    let (o_state, s_state, _) = reg("image_state")?;
    let (o_img, s_img, _) = reg("image")?;
    let dtmf_size = s_dtmf_all / n_dtmf.max(1);

    // header, common data, image-state marker
    let hb = header_bytes(doc, header_size)?;
    put_at(&mut out, o_header, &hb)?;
    walker::encode_record(
        "ft3185_rt.common",
        doc,
        &mut out[o_common..o_common + s_common],
        0,
        walker::EncodeOptions::STRICT,
    )?;
    walker::encode_record(
        "ft3185_rt.image_state",
        doc,
        &mut out[o_state..o_state + s_state],
        0,
        walker::EncodeOptions::STRICT,
    )?;

    // memory and limit records
    let mut entries: BTreeMap<usize, &Value> = BTreeMap::new();
    for key in ["channels", "pms"] {
        match doc.get(key) {
            None => {}
            Some(Value::Array(list)) => {
                for e in list {
                    let slot = img::entry_slot(&g, e)?;
                    if (key == "channels") != (slot < n_mem) {
                        return Err(Error::Document(format!(
                            "slot {slot} does not belong to {key}"
                        )));
                    }
                    if entries.insert(slot, e).is_some() {
                        return Err(Error::Document(format!("slot {slot} is listed twice")));
                    }
                }
            }
            Some(_) => return Err(Error::Document(format!("{key} must be a list"))),
        }
    }
    let vendor_channels = vendor_by(doc, "channels", "slot")?;
    let mut unused: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    if let Some(runs) = walker::get_path(doc, "vendor.rtsystems.unused_slot_records") {
        for r in runs.as_array().map_or(&[][..], Vec::as_slice) {
            let first = r.get("first_slot").and_then(Value::as_u64);
            let count = r.get("count").and_then(Value::as_u64);
            let rec = r
                .get("record_hex")
                .and_then(Value::as_str)
                .and_then(walker::from_hex)
                .filter(|b| b.len() == drs);
            let (Some(first), Some(count), Some(rec)) = (first, count, rec) else {
                return Err(Error::Document(
                    "unused_slot_records: each run needs first_slot, count and a record_hex of 295 bytes"
                        .into(),
                ));
            };
            if first
                .checked_add(count)
                .is_none_or(|end| end > (n_mem + n_lim) as u64)
            {
                return Err(Error::Document(format!(
                    "unused_slot_records: first_slot {first} and count {count} reach beyond the last of {} slots",
                    n_mem + n_lim
                )));
            }
            for slot in first as usize..(first + count) as usize {
                unused.insert(slot, rec.clone());
            }
        }
    }
    for slot in 0..n_mem + n_lim {
        let o = if slot < n_mem {
            o_mem + slot * drs
        } else {
            o_lim + (slot - n_mem) * drs
        };
        if let Some(e) = entries.get(&slot) {
            let rec = conv.build_record(
                e,
                vendor_channels.get(&slot).copied(),
                Kind::Mem,
                &known,
                &format!("slot {slot}"),
            )?;
            put_at(&mut out, o, &rec)?;
            let list = if slot < n_mem { "channels" } else { "pms" };
            dropped_value_notes(e, &format!("{list}[{slot}]"), false, &mut notes);
        } else if let Some(rec) = unused.get(&slot) {
            put_at(&mut out, o, rec)?;
        } else if base.is_some() {
            out[o] &= !1;
        }
    }

    // VFO, HOME and the five programmable memories (document records)
    let one = |key: &str| -> Result<Option<&Value>> {
        match doc.get(key) {
            None => Ok(None),
            Some(Value::Array(a)) => Ok(a.first()),
            Some(_) => Err(Error::Document(format!("{key} must be a list"))),
        }
    };
    if let Some(e) = one("vfo")? {
        let v = vendor_by(doc, "vfo", "index")?;
        let rec = conv.build_record(e, v.get(&0).copied(), Kind::Other, &known, "vfo")?;
        put_at(&mut out, o_vfo, &rec)?;
        dropped_value_notes(e, "vfo[0]", false, &mut notes);
    }
    if let Some(e) = one("home")? {
        let v = vendor_by(doc, "home", "index")?;
        let rec = conv.build_record(e, v.get(&0).copied(), Kind::Home, &known, "home")?;
        put_at(&mut out, o_home, &rec)?;
        dropped_value_notes(e, "home[0]", true, &mut notes);
    }
    let pmg = doc.get("pmg");
    if let Some(Value::Array(list)) = pmg.and_then(|p| p.get("channels")) {
        if list.len() != n_pmg {
            return Err(Error::Document(format!(
                "pmg.channels must hold {n_pmg} entries"
            )));
        }
        let v = vendor_by(doc, "special_memories", "index")?;
        for (i, e) in list.iter().enumerate() {
            let rec = conv.build_record(
                e,
                v.get(&i).copied(),
                Kind::Other,
                &known,
                &format!("pmg.channels[{i}]"),
            )?;
            put_at(&mut out, o_pmg + i * drs, &rec)?;
            dropped_value_notes(e, &format!("pmg.channels[{i}]"), false, &mut notes);
        }
    }

    // settings: the program's copy of the set-mode block, the DTMF memories, the flags
    if let Some(settings) = doc.get("settings") {
        let mut tmp = vec![0u8; g.size];
        for it in menu::ft3185_items()? {
            // the DTMF memories have their own storage in the file
            if it.key == "dt_mem" {
                continue;
            }
            if let Some(v) = walker::get_path(doc, it.doc_key) {
                img::store_setting(it, v, &mut tmp)?;
            }
        }
        let sm = spec()?.menu_ft3185["bases"]["image_set_mode"]["offset"]
            .as_u64()
            .ok_or_else(|| spec_err("menu base image_set_mode missing"))? as usize;
        put_at(&mut out, o_set, &tmp[sm..sm + s_set])?;
        if let Some(Value::Array(mems)) = settings.get("dt_mem") {
            if mems.len() != n_dtmf {
                return Err(Error::Document(format!(
                    "settings.dt_mem must hold {n_dtmf} memories"
                )));
            }
            for (i, m) in mems.iter().enumerate() {
                let b = if let Some(h) = m.get("hex").and_then(Value::as_str) {
                    // the field as it is
                    walker::from_hex(h)
                        .filter(|b| b.len() == dtmf_size)
                        .ok_or_else(|| {
                            Error::Document(format!(
                                "settings.dt_mem[{i}]: {{\"hex\"}} must be {dtmf_size} bytes of hex"
                            ))
                        })?
                } else {
                    let text = m.as_str().unwrap_or_default().as_bytes().to_vec();
                    if text.len() >= dtmf_size || !text.is_ascii() || text.contains(&0) {
                        return Err(Error::Document(format!(
                            "settings.dt_mem[{i}] is not ASCII text of fewer than {dtmf_size} characters"
                        )));
                    }
                    let mut b = text;
                    b.resize(dtmf_size, 0);
                    b
                };
                put_at(&mut out, o_dtmf + i * dtmf_size, &b)?;
            }
        }
        if let Some(v) = walker::get_path(settings, "other.arts_enable") {
            let it = spec()?.menu_ft3185["other_items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|i| i["key"] == "arts_enable")
                .ok_or_else(|| spec_err("menu item arts_enable missing"))?;
            // a whole byte in the program's copy: the code of the enum value (rt_copy storage)
            let code = match v {
                Value::String(s) => it["value"]["values"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|e| e["value"].as_str() == Some(s.as_str()))
                    .and_then(|e| e["code"].as_i64()),
                other => other.as_i64(),
            };
            out[o_flags] = code.and_then(|c| u8::try_from(c).ok()).ok_or_else(|| {
                Error::Document(format!("settings.other.arts_enable: {v} is no value"))
            })?;
        }
    }

    // the rest of the RadioSpecific structure
    if let Some(v) = walker::get_path(doc, "vendor.rtsystems.rs.busy_carrier_lockout") {
        out[o_flags + 1] = match v {
            Value::Bool(b) => u8::from(*b),
            other => other
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .ok_or_else(|| {
                    Error::Document(format!("rs.busy_carrier_lockout: {other} is no byte"))
                })?,
        };
    }
    debug_assert_eq!(s_flags, 2);
    if let Some(p) = pmg {
        let mut p2 = p.clone();
        let chans = walker::get_path(doc, "vendor.rtsystems.rs.pmg_chan").cloned();
        if let Some(Value::Array(ch)) = chans {
            let prepared: Result<Vec<Value>> = ch
                .iter()
                .enumerate()
                .map(|(i, c)| img::prep_channel(c, &known, &format!("rs.pmg_chan[{i}]")))
                .collect();
            if let Some(m) = p2.as_object_mut() {
                m.insert("channels".into(), Value::Array(prepared?));
            }
            walker::encode_record(
                "ft3185.pmg",
                &json!({ "pmg": p2 }),
                &mut out[o_pmgimg..o_pmgimg + s_pmgimg],
                0,
                walker::EncodeOptions::KEEP,
            )?;
        }
    }
    if let Some(Value::Array(wx)) = walker::get_path(doc, "vendor.rtsystems.rs.wx_names") {
        if wx.len() != n_wx {
            return Err(Error::Document(format!(
                "rs.wx_names must hold {n_wx} names"
            )));
        }
        for (i, n) in wx.iter().enumerate() {
            put_at(
                &mut out,
                o_wx + 8 * i,
                &img::name_bytes(n, true, &format!("rs.wx_names[{i}]"))?,
            )?;
        }
    }

    // the embedded image
    if walker::get_path(doc, "vendor.rtsystems.image").is_some() {
        let base_img = base.map(|b| &b[o_img..o_img + s_img]);
        let image = img::encode(&embedded_image_doc(doc)?, base_img, true)?;
        put_at(&mut out, o_img, &image)?;
    }

    // the undecoded ranges (file offsets)
    walker::apply_unknown_hex(
        &mut out,
        walker::get_path(doc, "vendor.rtsystems.unknown_hex"),
        0,
    )?;
    Ok((out, notes))
}

/// A file that holds nothing but the constants of the format around `image` (rule `template_free`, format
/// `ft3185_rt`): the header of rule `ft3185_rt_header`, the common data with every date and program version zero and the
/// overrides of `f["common_overrides"]`, the image-state marker `f["image_state"]`, the image, and zero document records
/// (not used). It is the base the default template of an RT import is made from.
pub(crate) fn blank_file(image: &[u8], f: &Value) -> Result<Vec<u8>> {
    let total = spec()?
        .format(FORMAT)
        .and_then(|l| l.layouts.first())
        .map_or(0, |l| l.size);
    let mut out = vec![0u8; total];
    let reg = |k: &str| region(k).map(|r| (r.offset, r.size));
    let (o_header, header_size) = reg("header")?;
    let (o_common, s_common) = reg("common")?;
    let (o_state, s_state) = reg("image_state")?;
    let (o_img, s_img) = reg("image")?;
    if image.len() != s_img {
        return Err(Error::Document(format!(
            "the default image has {} bytes, the file holds {s_img}",
            image.len()
        )));
    }

    // header: the zero header with the constants of rule ft3185_rt_header
    let h = spec()?
        .normalisation_rule("ft3185_rt_header")
        .map(|r| &r["params"])
        .ok_or_else(|| spec_err("rule ft3185_rt_header missing"))?;
    let mut header = structure(
        "ft3185_rt.header",
        &vec![0u8; header_size],
        At::new(0, "ft3185_rt.header"),
        "vendor.rtsystems.header",
    )?;
    let set = |v: &mut Value, path: &str, x: &Value| {
        if let Value::Object(m) = v {
            walker::set_path(m, path, x.clone());
        }
    };
    set(&mut header, "header_size", &Value::from(header_size));
    set(&mut header, "radio_name", &h["radio_name"]);
    set(&mut header, "radio_number", &h["radio_number"]);
    set(&mut header, "file_version", &h["file_version"]);
    for part in ["memory", "limit", "home", "vfo"] {
        set(&mut header, &format!("{part}.offset"), &h["offsets"][part]);
        set(&mut header, &format!("{part}.count"), &h["counts"][part]);
    }
    for part in ["memory", "limit", "home", "vfo", "dtmf"] {
        set(&mut header, &format!("{part}.groups"), &h["groups"][part]);
    }
    set(&mut header, "dtmf.offset", &h["offsets"]["dtmf"]);
    set(
        &mut header,
        "radio_specific_offset",
        &h["offsets"]["radio_specific"],
    );
    let doc = json!({"vendor": {"rtsystems": {"header": header}}});
    let hb = header_bytes(&doc, header_size)?;
    put_at(&mut out, o_header, &hb)?;

    // common data: zero (every date and version), then the overrides
    let mut common = structure(
        "ft3185_rt.common",
        &vec![0u8; s_common],
        At::new(0, "ft3185_rt.common"),
        "vendor.rtsystems.common",
    )?;
    for (k, v) in f["common_overrides"].as_object().into_iter().flatten() {
        set(&mut common, k, v);
    }
    // the program versions the file names must be ones the check knows (rule ft3185_rt_program_versions): the oldest
    let known = spec()?
        .check_rule(f["program_version_from"].as_str().unwrap_or_default())
        .and_then(|r| r.params["known"][0].as_str().map(str::to_owned))
        .ok_or_else(|| spec_err("template_free: program_version_from names no check rule"))?;
    for part in ["new", "read_from", "save"] {
        set(
            &mut common,
            &format!("{part}.version"),
            &Value::from(known.clone()),
        );
    }
    let doc = json!({"vendor": {"rtsystems": {"common": common}}});
    walker::encode_record(
        "ft3185_rt.common",
        &doc,
        &mut out[o_common..o_common + s_common],
        0,
        walker::EncodeOptions::STRICT,
    )?;

    let doc = json!({"source": {"image_state": f["image_state"]}});
    walker::encode_record(
        "ft3185_rt.image_state",
        &doc,
        &mut out[o_state..o_state + s_state],
        0,
        walker::EncodeOptions::STRICT,
    )?;
    put_at(&mut out, o_img, image)?;
    Ok(out)
}

/// Import to an RT document (R9): the document merged with the template, built by [`build_file`].
pub fn import(doc: &Value, template: Option<&[u8]>) -> Result<Vec<u8>> {
    let tpl = template.map(img::template_of).transpose()?;
    let merged = img::merge_template(doc, tpl.as_ref(), &MERGED_FROM_TEMPLATE);
    build_file(&merged, tpl.as_ref().and_then(|t| t.rt_file.as_deref()))
}

/// [`import`] with the notes of the `auto_step` and `bell` values the RT records cannot store (one per value).
pub fn import_noted(doc: &Value, template: Option<&[u8]>) -> Result<(Vec<u8>, Vec<String>)> {
    let tpl = template.map(img::template_of).transpose()?;
    let merged = img::merge_template(doc, tpl.as_ref(), &MERGED_FROM_TEMPLATE);
    build_file_noted(&merged, tpl.as_ref().and_then(|t| t.rt_file.as_deref()))
}

/// Build the file back from a parse (R8): the lossless document goes through the encoder of an import, with no template.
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
    build_file(&doc, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_keys_are_the_ones_the_spec_lists() {
        assert_eq!(
            MERGED_FROM_TEMPLATE.to_vec(),
            crate::format::spec_template_keys("ft3185_rt")
        );
    }

    #[test]
    fn python_style_title() {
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

    /// The radio entry and the vendor entry of a document record, as the parser makes them.
    fn entry_of(conv: &Conv, rec: &[u8], kind: Kind) -> (Value, Option<Value>) {
        let mut head = Map::new();
        head.insert("slot".into(), 0.into());
        let (r, d) = radio_entry(
            conv,
            rec,
            head.clone(),
            kind,
            At::new(94, "ft3185_rt.memory"),
        )
        .unwrap();
        let v = (!d.is_empty()).then(|| Value::Object(vendor_entry(conv, head, &d, &r)));
        (Value::Object(r), v)
    }

    fn lossy_record() -> Vec<u8> {
        record(|d, r| {
            d.put(r, "used", 1).unwrap();
            d.put(r, "rx", 145_000_000).unwrap();
            d.put(r, "tx", 145_000_000).unwrap();
            d.put(r, "tx_power", 3).unwrap();
            d.put(r, "step", 2).unwrap();
            d.put(r, "tx_inhibit", 1).unwrap();
            d.put(r, "bank", 9).unwrap();
            d.put(r, "skip", 2).unwrap();
            d.put_text(r, "comment", "hello").unwrap();
            d.put_text(r, "name", "A VERY LONG NAME").unwrap();
        })
    }

    #[test]
    fn a_record_is_rebuilt_from_its_radio_and_vendor_entries() {
        let conv = Conv::load().unwrap();
        let known = img::entry_keys().unwrap();
        for rec in [lossy_record(), record(|_, _| {})] {
            for kind in [Kind::Mem, Kind::Home, Kind::Other] {
                let (r, v) = entry_of(&conv, &rec, kind);
                let back = conv
                    .build_record(&r, v.as_ref(), kind, &known, "t")
                    .unwrap();
                assert_eq!(back, rec);
            }
        }
        // the whole record verbatim: a text that does not re-encode the same way
        let mut odd = lossy_record();
        let name_at = dr().unwrap().fd("name").unwrap().offset;
        odd[name_at..name_at + 2].copy_from_slice(&[0x00, 0xD8]); // a lone surrogate
        let (r, v) = entry_of(&conv, &odd, Kind::Mem);
        assert!(v.as_ref().unwrap()["residual"]["record_hex"].is_string());
        assert_eq!(
            conv.build_record(&r, v.as_ref(), Kind::Mem, &known, "t")
                .unwrap(),
            odd
        );
    }

    #[test]
    fn overrides_apply_only_while_the_radio_entry_has_its_digest() {
        let conv = Conv::load().unwrap();
        let known = img::entry_keys().unwrap();
        let rec = lossy_record();
        let (mut r, v) = entry_of(&conv, &rec, Kind::Mem);
        let v = v.unwrap();
        assert!(v["overrides"].is_object() && v["radio_digest"].is_string());
        // an edited radio entry: the document offset 0 / the step / the power override go, the RT-only values stay
        r["freq_hz"] = json!(145_500_000);
        r["tx_hz"] = json!(145_500_000);
        let edited = conv
            .build_record(&r, Some(&v), Kind::Mem, &known, "t")
            .unwrap();
        let d = conv.dr;
        assert_eq!(d.get(&edited, "rx").unwrap(), 145_500_000);
        assert_eq!(d.get(&edited, "bank").unwrap(), 9);
        assert_eq!(d.get(&edited, "tx_inhibit").unwrap(), 1);
        assert_eq!(d.text(&edited, "comment").unwrap(), "hello");
        // the standard offset the conversion substituted is now the document offset
        assert_eq!(d.get(&edited, "offset").unwrap(), 600_000);
        assert_eq!(d.text(&edited, "name").unwrap(), "A VERY");
        // the vendor entry may be absent
        let plain = conv.build_record(&r, None, Kind::Mem, &known, "t").unwrap();
        assert_eq!(d.get(&plain, "bank").unwrap(), 0);
        // unchanged: the overrides give the document values back
        let (r0, _) = entry_of(&conv, &rec, Kind::Mem);
        let kept = conv
            .build_record(&r0, Some(&v), Kind::Mem, &known, "t")
            .unwrap();
        assert_eq!(d.get(&kept, "offset").unwrap(), 0);
        assert_eq!(d.get(&kept, "step").unwrap(), 2);
        assert_eq!(d.get(&kept, "tx_power").unwrap(), 3);
    }

    #[test]
    fn deltas_apply_nulls_objects_and_values() {
        let mut base = json!({"a": 1, "b": {"x": 1, "y": 2}, "gone": 3})
            .as_object()
            .unwrap()
            .clone();
        let d = json!({"b": {"y": 5, "z": null}, "gone": null, "new": {"k": 1, "n": null}})
            .as_object()
            .unwrap()
            .clone();
        apply_delta(&mut base, &d);
        assert_eq!(
            Value::Object(base),
            json!({"a": 1, "b": {"x": 1, "y": 5}, "new": {"k": 1}})
        );
        // delta then apply gives the actual entry back
        let (b, a) = (
            json!({"p": {"q": 1}, "r": 2}),
            json!({"p": {"q": 3}, "s": 4}),
        );
        let mut m = b.as_object().unwrap().clone();
        apply_delta(&mut m, delta(&b, &a).as_object().unwrap());
        assert_eq!(Value::Object(m), a);
    }

    #[test]
    fn a_legacy_entry_with_a_wrong_value_is_a_document_error() {
        let conv = Conv::load().unwrap();
        let l = |v: Value| conv.record_of_legacy(v.as_object().unwrap());
        assert!(l(json!({"used": 1})).is_err());
        assert!(l(json!({"freq_hz": "x"})).is_err());
        assert!(l(json!({"mode": "NOPE"})).is_err());
        assert!(l(json!({"nope": 1})).is_err());
        assert!(l(json!({"rt": {"nope": 1}})).is_err());
        assert!(l(json!({"rt": {"show_alpha": 3}})).is_err());
        assert!(l(json!({"record_hex": "00"})).is_err());
        assert!(l(json!({"unknown_hex": "00"})).is_err());
        assert_eq!(
            l(json!({"tone": null, "mode": null})).unwrap(),
            vec![0u8; 295]
        );
        let rec = l(json!({"rt": {"dcs_rx_hi": 2, "skip_raw": 2}})).unwrap();
        assert!(l(json!({"rt": {"dcs_rx_hi": 4}})).is_err());
        assert_eq!(conv.dr.get(&rec, "dcs_rx_high").unwrap(), 2);
        assert_eq!(conv.dr.get(&rec, "skip").unwrap(), 2);
    }

    #[test]
    fn the_pmg_source_row_survives_the_document_record_round_trip() {
        let conv = Conv::load().unwrap();
        let l = |v: Value| match v {
            Value::Object(m) => conv.record_of_legacy(&m),
            _ => unreachable!(),
        };
        // bytes 84 and 85, high byte first
        let rec = l(json!({"rt": {"pmg_source_row": 300}})).unwrap();
        assert_eq!(rec[84..86], [0x01, 0x2C]);
        let y = conv.legacy(&rec).unwrap();
        assert_eq!(y["rt"]["pmg_source_row"], json!(300));
        // four bytes that are not a row stay whole
        let rec = l(json!({"rt": {"rpt_freq": 0x1234_5678}})).unwrap();
        assert_eq!(
            conv.legacy(&rec).unwrap()["rt"]["rpt_freq"],
            json!(0x1234_5678)
        );
        // row 0 is the empty field; out of range and both forms together are refused
        assert_eq!(
            l(json!({"rt": {"pmg_source_row": 0}})).unwrap(),
            vec![0u8; 295]
        );
        assert!(l(json!({"rt": {"pmg_source_row": 65536}})).is_err());
        assert!(l(json!({"rt": {"pmg_source_row": -1}})).is_err());
        assert!(l(json!({"rt": {"pmg_source_row": 1, "rpt_freq": 1}})).is_err());
    }

    #[test]
    fn the_vendor_form_of_the_set_mode_block_reads_back_as_settings() {
        let mut img_bytes = vec![0u8; 6356];
        img_bytes[..6].copy_from_slice(b"AH087N");
        let settings = img::settings_doc(&img_bytes).unwrap();
        let vendor = vendor_set_mode(&settings).unwrap();
        let back = settings_from_vendor(&vendor, settings.get("dt_mem")).unwrap();
        for (k, v) in &settings {
            if k != "other" {
                assert_eq!(&back[k], v, "{k}");
            }
        }
        // the vendor spelling of values the dialog shows
        let mut vm = vendor.clone();
        vm.insert("scan_resume".into(), json!("3 s"));
        vm.insert("pager_rx_code".into(), json!([0, 99]));
        let b = settings_from_vendor(&vm, None).unwrap();
        assert_eq!(b["scn_rsm"], json!("3SEC"));
        assert_eq!(b["pag_cdr"], json!([0, 99]));
        vm.insert("scan_resume".into(), json!("never"));
        assert!(settings_from_vendor(&vm, None).is_err());
    }

    #[test]
    fn the_header_is_encoded_with_its_checksum_or_reused_while_it_describes_the_file() {
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../conformance/files/synthetic_ft3185_rt_basic.FT3185"),
        )
        .unwrap();
        let d = Detected {
            format: FORMAT.into(),
            layout: "default".into(),
            radio: "FT-3185".into(),
            size: bytes.len(),
            image_state: None,
            sd_kind: None,
            notes: vec![],
        };
        let p = parse(&d, &bytes).unwrap();
        let mut doc = p.decoded().unwrap().plain.clone();
        let sum = bytes[..93].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(header_bytes(&doc, 94).unwrap(), bytes[..94]);
        assert_eq!(bytes[93], sum);
        // a raw header with a checksum of its own is reused; once the fields change it is not
        let mut raw = bytes[..94].to_vec();
        raw[93] ^= 0xFF;
        walker::set_path(
            doc.as_object_mut().unwrap(),
            "vendor.rtsystems.rebuild.header_b64",
            base64::engine::general_purpose::STANDARD
                .encode(&raw)
                .into(),
        );
        assert_eq!(header_bytes(&doc, 94).unwrap(), raw);
        doc["vendor"]["rtsystems"]["header"]["file_version"] = json!(6);
        let changed = header_bytes(&doc, 94).unwrap();
        assert_eq!(changed[37], 6);
        assert_eq!(
            changed[93],
            changed[..93].iter().fold(0u8, |a, &b| a.wrapping_add(b))
        );
        doc["vendor"]["rtsystems"]["header"] = Value::Null;
        assert!(header_bytes(&doc, 94).is_err());
    }

    #[test]
    fn an_unused_slot_run_beyond_the_last_slot_is_refused() {
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../conformance/files/synthetic_ft3185_rt_basic.FT3185"),
        )
        .unwrap();
        let d = Detected {
            format: FORMAT.into(),
            layout: "default".into(),
            radio: "FT-3185".into(),
            size: bytes.len(),
            image_state: None,
            sd_kind: None,
            notes: vec![],
        };
        let mut doc = parse(&d, &bytes).unwrap().decoded().unwrap().plain.clone();
        assert!(build_file(&doc, Some(&bytes)).is_ok());
        let run = doc["vendor"]["rtsystems"]["unused_slot_records"][0].clone();
        assert!(run.is_object(), "the fixture lists an unused run");
        doc["vendor"]["rtsystems"]["unused_slot_records"][0]["count"] = json!(100_000);
        let e = build_file(&doc, Some(&bytes)).unwrap_err().to_string();
        assert!(e.contains("beyond"), "{e}");
    }

    // ---- notes of the values an RT record cannot store (data-free: the file comes from the defaults of the spec)

    const NOT_STORED: &str = "not stored by the RT file";

    /// An RT file built from the defaults and its lossless document, with at least one memory channel (slot 0).
    fn blank() -> (Vec<u8>, Value) {
        let (bytes, _) = crate::import_with_notes(
            &json!({"radio": "FT-3185"}),
            crate::ImportOptions {
                to: Some(FORMAT.into()),
                region: Some("Europe".into()),
                ..crate::ImportOptions::default()
            },
        )
        .unwrap();
        let mut doc = crate::parse(&bytes)
            .unwrap()
            .export(crate::ExportOptions {
                mode: crate::ExportMode::Lossless,
                country: None,
            })
            .unwrap();
        if doc
            .get("channels")
            .and_then(Value::as_array)
            .is_none_or(|c| c.is_empty())
        {
            let mut e = doc["pmg"]["channels"][0].clone();
            let m = e.as_object_mut().unwrap();
            m.remove("index");
            m.insert("slot".into(), json!(0));
            doc["channels"] = json!([e]);
        }
        (bytes, doc)
    }

    /// `f(entry, is_home)` for every entry of every list the builder writes.
    fn for_entries(doc: &mut Value, mut f: impl FnMut(&mut Value, bool)) {
        for (list, home) in [
            ("channels", false),
            ("pms", false),
            ("vfo", false),
            ("home", true),
        ] {
            if let Some(Value::Array(a)) = doc.get_mut(list) {
                a.iter_mut().for_each(|e| f(e, home));
            }
        }
        if let Some(Value::Array(a)) = doc.get_mut("pmg").and_then(|p| p.get_mut("channels")) {
            a.iter_mut().for_each(|e| f(e, false));
        }
    }

    /// The document with every `auto_step` and `bell` it has set to what the RT record stores.
    fn settled(doc: &Value) -> Value {
        let mut d = doc.clone();
        for_entries(&mut d, |e, home| {
            for key in ["auto_step", "bell"] {
                if e.get(key).is_some() {
                    e[key] = stored_value(key, home).unwrap();
                }
            }
        });
        d
    }

    fn note(entry: &str, key: &str, value: Value) -> String {
        format!("{entry}: {key}={value} {NOT_STORED}")
    }

    #[test]
    fn a_document_with_the_stored_values_gives_no_note() {
        let (bytes, doc) = blank();
        let (_, notes) = import_noted(&doc, Some(&bytes)).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(stored_value("auto_step", false), Some(json!(true)));
        assert_eq!(stored_value("auto_step", true), Some(json!(false)));
        assert_eq!(stored_value("bell", false), Some(json!(0)));
        assert_eq!(stored_value("reverse", false), None);
    }

    #[test]
    fn auto_step_of_a_memory_channel_is_reported_when_it_is_off() {
        let (bytes, mut doc) = blank();
        doc["channels"][0]["auto_step"] = json!(false);
        let (_, notes) = import_noted(&doc, Some(&bytes)).unwrap();
        assert_eq!(notes, [note("channels[0]", "auto_step", json!(false))]);
        doc["channels"][0]["auto_step"] = json!(true);
        assert!(import_noted(&doc, Some(&bytes)).unwrap().1.is_empty());
    }

    #[test]
    fn auto_step_of_home_is_reported_when_it_is_on() {
        let (bytes, mut doc) = blank();
        doc["home"][0]["auto_step"] = json!(true);
        let (_, notes) = import_noted(&doc, Some(&bytes)).unwrap();
        assert_eq!(notes, [note("home[0]", "auto_step", json!(true))]);
        doc["home"][0]["auto_step"] = json!(false);
        assert!(import_noted(&doc, Some(&bytes)).unwrap().1.is_empty());
    }

    #[test]
    fn bell_of_a_programmable_memory_and_of_the_vfo_is_reported() {
        let (bytes, mut doc) = blank();
        doc["pmg"]["channels"][0]["bell"] = json!(2);
        let (_, notes) = import_noted(&doc, Some(&bytes)).unwrap();
        assert_eq!(
            notes,
            ["pmg.channels[0]: bell=2 not stored by the RT file".to_owned()]
        );
        let (bytes, mut doc) = blank();
        doc["vfo"][0]["bell"] = json!(1);
        let (_, notes) = import_noted(&doc, Some(&bytes)).unwrap();
        assert_eq!(
            notes,
            ["vfo[0]: bell=1 not stored by the RT file".to_owned()]
        );
    }

    #[test]
    fn auto_step_of_a_programmable_scan_memory_is_reported_under_pms() {
        let (bytes, mut doc) = blank();
        let first = region("memory").unwrap().count.unwrap_or(1);
        let has_pms = doc
            .get("pms")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if !has_pms {
            let mut e = doc["channels"][0].clone();
            e["slot"] = json!(first);
            doc["pms"] = json!([e]);
        }
        doc["pms"][0]["auto_step"] = json!(false);
        let slot = doc["pms"][0]["slot"].as_u64().unwrap();
        let (_, notes) = import_noted(&doc, Some(&bytes)).unwrap();
        assert_eq!(
            notes,
            [note(&format!("pms[{slot}]"), "auto_step", json!(false))]
        );
        doc["pms"][0]["auto_step"] = json!(true);
        assert!(import_noted(&doc, Some(&bytes)).unwrap().1.is_empty());
    }

    #[test]
    fn both_keys_of_an_entry_give_two_notes_auto_step_first() {
        let (bytes, mut doc) = blank();
        doc["pmg"]["channels"][1]["bell"] = json!(3);
        doc["pmg"]["channels"][1]["auto_step"] = json!(false);
        let (_, notes) = import_noted(&doc, Some(&bytes)).unwrap();
        assert_eq!(
            notes,
            [
                note("pmg.channels[1]", "auto_step", json!(false)),
                note("pmg.channels[1]", "bell", json!(3)),
            ]
        );
    }

    #[test]
    fn absent_keys_give_no_note() {
        // The build itself refuses an entry without `auto_step`, so the rule is checked on the note step alone.
        let mut notes = Vec::new();
        for home in [false, true] {
            dropped_value_notes(&json!({}), "channels[0]", home, &mut notes);
            dropped_value_notes(&json!({"name": "T"}), "home[0]", home, &mut notes);
        }
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn the_notes_come_in_list_order_and_are_the_same_on_every_build() {
        let (bytes, mut doc) = blank();
        // set in the opposite order of the expected notes
        doc["pmg"]["channels"][2]["bell"] = json!(2);
        doc["home"][0]["auto_step"] = json!(true);
        doc["vfo"][0]["bell"] = json!(1);
        doc["channels"][0]["auto_step"] = json!(false);
        let want = [
            note("channels[0]", "auto_step", json!(false)),
            note("vfo[0]", "bell", json!(1)),
            note("home[0]", "auto_step", json!(true)),
            note("pmg.channels[2]", "bell", json!(2)),
        ];
        let (b1, n1) = import_noted(&doc, Some(&bytes)).unwrap();
        let (b2, n2) = import_noted(&doc, Some(&bytes)).unwrap();
        assert_eq!(n1, want);
        assert_eq!(n1, n2);
        assert_eq!(b1, b2);
    }

    #[test]
    fn the_notes_do_not_change_the_bytes() {
        let (bytes, mut doc) = blank();
        doc["pmg"]["channels"][0]["bell"] = json!(2);
        doc["vfo"][0]["bell"] = json!(1);
        doc["home"][0]["auto_step"] = json!(true);
        doc["channels"][0]["auto_step"] = json!(false);
        let (edited, notes) = import_noted(&doc, Some(&bytes)).unwrap();
        assert_eq!(notes.len(), 4, "{notes:?}");
        // Not compared with the settled document: the vendor part of an entry applies only while the entry still has
        // its `radio_digest`, and that digest covers the edited keys, as it did before the notes existed.
        // the entry point without notes builds the same bytes
        assert_eq!(import(&doc, Some(&bytes)).unwrap(), edited);
    }

    #[test]
    fn an_image_style_document_gives_notes_and_the_bytes_of_the_rt_file() {
        let (bytes, mut doc) = blank();
        let mut memories = 0;
        for key in ["channels", "pms"] {
            if let Some(Value::Array(a)) = doc.get_mut(key) {
                for e in a {
                    e["auto_step"] = json!(false);
                    memories += 1;
                }
            }
        }
        assert!(memories >= 1);
        let (edited, notes) = import_noted(&doc, Some(&bytes)).unwrap();
        assert_eq!(notes.len(), memories, "{notes:?}");
        assert!(notes.iter().all(|n| n.ends_with(NOT_STORED)));
        assert_eq!(edited, import(&settled(&doc), Some(&bytes)).unwrap());
    }

    #[test]
    fn a_wrong_length_programmable_memory_list_stays_an_error_without_notes() {
        let (bytes, mut doc) = blank();
        doc["pmg"]["channels"][0]["bell"] = json!(2);
        doc["pmg"]["channels"].as_array_mut().unwrap().pop();
        let e = import_noted(&doc, Some(&bytes)).unwrap_err();
        assert!(matches!(&e, Error::Document(m) if m.starts_with("pmg.channels must hold")));
        assert_eq!(
            e.to_string(),
            import(&doc, Some(&bytes)).unwrap_err().to_string()
        );
    }

    #[test]
    fn a_template_free_import_puts_the_defaults_notes_before_the_rt_notes() {
        let (_, notes) = crate::import_with_notes(
            &json!({
                "radio": "FT-3185",
                "channels": [{"slot": 0, "name": "T", "freq_hz": 145_500_000, "auto_step": false}]
            }),
            crate::ImportOptions {
                to: Some(FORMAT.into()),
                region: Some("Europe".into()),
                ..crate::ImportOptions::default()
            },
        )
        .unwrap();
        let rt = note("channels[0]", "auto_step", json!(false));
        assert_eq!(notes.last(), Some(&rt), "{notes:?}");
        assert!(notes.len() > 1, "{notes:?}");
        assert!(notes[..notes.len() - 1]
            .iter()
            .all(|n| !n.ends_with(NOT_STORED)));
    }

    #[test]
    fn building_needs_a_whole_document_or_a_template() {
        assert!(build_file(&json!({"radio": "FTX-1"}), None).is_err());
        assert!(build_file(&json!({"radio": "FT-3185"}), None).is_err());
        assert!(build_file(&json!({"radio": "FT-3185"}), Some(&[0u8; 10])).is_err());
        assert!(put_at(&mut [0u8; 2], 1, &[1, 2]).is_err());
        assert!(vendor_by(
            &json!({"vendor": {"rtsystems": {"channels": 5}}}),
            "channels",
            "slot"
        )
        .is_err());
        let twice = json!({"vendor": {"rtsystems": {"channels": [{"slot": 1}, {"slot": 1}]}}});
        assert!(vendor_by(&twice, "channels", "slot").is_err());
        let doc = json!({"vendor": {"rtsystems": {"home": [{"a": 1}]}}});
        let by = vendor_by(&doc, "home", "index").unwrap();
        assert!(by.contains_key(&0));
    }

    #[test]
    fn a_dtmf_field_is_text_only_when_it_is_printable_and_nul_padded() {
        let field = |text: &[u8], at: usize, extra: u8| {
            let mut f = vec![0u8; 33];
            f[..text.len()].copy_from_slice(text);
            f[at] = extra;
            f
        };
        assert_eq!(dtmf_plain(&[0; 33], 16), json!(""));
        assert_eq!(dtmf_plain(&field(b"12-", 32, 0), 16), json!("12-"));
        assert_eq!(dtmf_plain(&field(b"A*#", 3, 0), 16), json!("A*#"));
        let sixteen = field(b"0123456789ABCD*#", 32, 0);
        assert_eq!(dtmf_plain(&sixteen, 16), json!("0123456789ABCD*#"));
        // a 17th character, bytes after the first NUL, a control or a non-ASCII byte: the 33 bytes as hex
        for odd in [
            field(b"0123456789ABCD*#7", 32, 0),
            field(b"123", 10, 7),
            field(b"1\x012", 32, 0),
            field(b"1\xc32", 32, 0),
        ] {
            assert_eq!(dtmf_plain(&odd, 16), json!({"hex": walker::hex(&odd)}));
        }
    }

    #[test]
    fn a_build_stores_dtmf_text_and_hex_and_refuses_what_does_not_fit() {
        let (bytes, doc) = blank();
        let n = doc["settings"]["dt_mem"].as_array().unwrap().len();
        let size = 33;
        let reread = |d: &Value| {
            let out = import(d, Some(&bytes)).unwrap();
            let again = crate::parse(&out)
                .unwrap()
                .export(crate::ExportOptions {
                    mode: crate::ExportMode::Lossless,
                    country: None,
                })
                .unwrap();
            (out, again["settings"]["dt_mem"].clone())
        };
        // text
        let mut d = doc.clone();
        d["settings"]["dt_mem"][0] = json!("12A*#");
        let (_, back) = reread(&d);
        assert_eq!(back[0], json!("12A*#"));
        // a field with a non-ASCII byte comes back as hex and rebuilds the same bytes
        let mut raw = vec![0u8; size];
        raw[..2].copy_from_slice(&[b'1', 0xC3]);
        let mut d = doc.clone();
        d["settings"]["dt_mem"][1] = json!({"hex": walker::hex(&raw)});
        let (out, back) = reread(&d);
        assert_eq!(back[1], json!({"hex": walker::hex(&raw)}));
        let mut d2 = doc.clone();
        d2["settings"]["dt_mem"] = back;
        assert_eq!(import(&d2, Some(&bytes)).unwrap(), out);
        // refused: too long, non-ASCII text, wrong hex length, wrong count
        for bad in [
            json!("0".repeat(size)),
            json!("\u{e9}"),
            json!({"hex": "00"}),
        ] {
            let mut d = doc.clone();
            d["settings"]["dt_mem"][0] = bad;
            assert!(import(&d, Some(&bytes)).is_err());
        }
        let mut d = doc.clone();
        d["settings"]["dt_mem"]
            .as_array_mut()
            .unwrap()
            .truncate(n - 1);
        assert!(import(&d, Some(&bytes)).is_err());
    }

    #[test]
    fn the_home_flag_value_has_info_unknown_only_when_set() {
        let at = At::new(0, "t");
        let plain = home_info_value(&img::flags(0x02, at).unwrap());
        assert!(plain.get("info_unknown").is_none());
        let high = home_info_value(&img::flags(0x12, at).unwrap());
        assert_eq!(high["info_unknown"], json!(1));
        assert_eq!(high["show_name"], plain["show_name"]);
    }

    #[test]
    fn a_build_takes_home_info_unknown_from_the_document_and_defaults_it_to_zero() {
        let (_, doc) = blank();
        let home = |d: &Value| embedded_image_doc(d).unwrap()["home"][0]["info_unknown"].clone();
        let mut absent = doc.clone();
        absent["vendor"]["rtsystems"]["image"]["home_info"]
            .as_object_mut()
            .unwrap()
            .remove("info_unknown");
        assert_eq!(home(&absent), json!(0));
        let mut set = doc.clone();
        set["vendor"]["rtsystems"]["image"]["home_info"]["info_unknown"] = json!(1);
        assert_eq!(home(&set), json!(1));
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
