//! Conversion between a document channel of an RT file (295-byte record, its own mode and direction numbers, a
//! 44-byte filter record) and a radio channel (89-byte image record). The rules and tables are those of
//! `normalisation.json`: `rt_band_shifts`, `rt_direction`, `rt_mode_map`, `rt_tone_map`, `rt_name`, `rt_clarifier`,
//! `rt_noise_blanker_byte`, `rt_filter_record` and the ARS tables of `countries`. Code carries only the order in which
//! the prose rules of `rt_direction` apply (degrade, promote, split).

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;

use super::walker::{plans, raw_get, raw_put, Plans, Raw};
use crate::error::{Error, Result};
use crate::spec::{spec, Field};

const DR: &str = "ftx1_rt.document_record";
const CR: &str = "ftx1.channel_record";

struct Band {
    low: i64,
    high: i64,
    factory: i64,
    doc_key: String,
}

struct FilterCopy {
    filter_offset: usize,
    size: usize,
    image_offset: usize,
    mask: Option<u8>,
}

/// The conversion tables, built once from the spec.
pub struct Rules {
    bands: Vec<Band>,
    valid_above: i64,
    valid_max: i64,
    none_marker: i64,
    /// country number -> (low Hz, high Hz, offset Hz, direction is minus)
    ars: HashMap<i64, Vec<(i64, i64, i64, bool)>>,
    fallback_country: i64,
    rt_numbers: HashMap<String, i64>,
    name_of: HashMap<i64, String>,
    /// RT direction name -> (radio direction name, split flag)
    to_radio: HashMap<String, (String, bool)>,
    rpt_code: HashMap<String, i64>,
    rt2img_mode: HashMap<i64, i64>,
    img2rt_mode: HashMap<i64, i64>,
    mode_default: (i64, i64),
    rt2img_tone: HashMap<i64, i64>,
    img2rt_tone: HashMap<i64, i64>,
    tone_default: (i64, i64),
    name_chars: usize,
    filter_map: Vec<FilterCopy>,
    clar: Vec<(String, String)>,
    nb: (String, String),
    /// `rt_five_mhz_usb`: first slot, last slot, RT mode name, adjustment.
    pub five_mhz: (usize, usize, String, i64),
    /// `rt_vendor_only_keys`: flags, integers, document key where it differs.
    pub vendor_flags: Vec<String>,
    pub vendor_ints: Vec<String>,
    pub vendor_key: HashMap<String, String>,
}

fn param<'a>(rule: &str) -> Result<&'a Value> {
    spec()?
        .normalisation_rule(rule)
        .and_then(|r| r.get("params"))
        .ok_or_else(|| Error::Spec(format!("normalisation.json: no rule {rule}")))
}

fn text(v: &Value, what: &str) -> Result<String> {
    v.as_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::Spec(format!("normalisation.json: {what} is not a string")))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

/// Map RT enum values to radio enum values of the same name (`enum_map`), in table order.
fn enum_map(ix: &Plans, rt: &str, radio: &str) -> Result<(HashMap<i64, i64>, HashMap<i64, i64>)> {
    let s = spec()?;
    let table = s
        .enumeration(rt)
        .ok_or_else(|| Error::Spec(format!("enums.json has no enum {rt}")))?;
    let (mut fwd, mut back) = (HashMap::new(), HashMap::new());
    for v in &table.values {
        if let Some(code) = ix.enum_code(radio, &v.name) {
            fwd.insert(v.value, code);
        }
    }
    for v in &table.values {
        if let Some(&code) = fwd.get(&v.value) {
            back.insert(code, v.value);
        }
    }
    Ok((fwd, back))
}

/// The rules of the embedded spec.
pub fn rules() -> Result<&'static Rules> {
    static R: OnceLock<std::result::Result<Rules, String>> = OnceLock::new();
    R.get_or_init(|| Rules::load().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| Error::Spec(e.clone()))
}

impl Rules {
    fn load() -> Result<Rules> {
        let s = spec()?;
        let ix = plans()?;
        let shifts = param("rt_band_shifts")?;
        let mut bands = Vec::new();
        for b in shifts["bands"].as_array().into_iter().flatten() {
            bands.push(Band {
                low: crate::normalise::int(&b["low_hz"], "low_hz")?,
                high: crate::normalise::int(&b["high_hz"], "high_hz")?,
                factory: crate::normalise::int(&b["factory_shift_hz"], "factory_shift_hz")?,
                doc_key: text(&b["doc_key"], "doc_key")?,
            });
        }
        let mut ars = HashMap::new();
        for c in s.normalisation["countries"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let mut table = Vec::new();
            for e in c["ars"].as_array().into_iter().flatten() {
                table.push((
                    crate::normalise::int(&e["low_hz"], "low_hz")?,
                    crate::normalise::int(&e["high_hz"], "high_hz")?,
                    crate::normalise::int(&e["offset_hz"], "offset_hz")?,
                    e["direction"] == "minus",
                ));
            }
            ars.insert(crate::normalise::int(&c["number"], "number")?, table);
        }
        let dir = param("rt_direction")?;
        let rt_numbers: HashMap<String, i64> = dir["rt_numbers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_i64().map(|n| (k.clone(), n)))
            .collect();
        let mut to_radio = HashMap::new();
        for (k, v) in dir["to_radio"].as_object().into_iter().flatten() {
            to_radio.insert(
                k.clone(),
                (
                    text(&v["direction"], "direction")?,
                    v["split"].as_bool().unwrap_or(false),
                ),
            );
        }
        let mm = param("rt_mode_map")?;
        let tm = param("rt_tone_map")?;
        let (rt2img_mode, img2rt_mode) = enum_map(
            ix,
            &text(&mm["rt_enum"], "rt_enum")?,
            &text(&mm["radio_enum"], "radio_enum")?,
        )?;
        let (rt2img_tone, img2rt_tone) = enum_map(
            ix,
            &text(&tm["rt_enum"], "rt_enum")?,
            &text(&tm["radio_enum"], "radio_enum")?,
        )?;
        let rpt_code = s
            .enumeration("ftx1.rpt_dir")
            .ok_or_else(|| Error::Spec("enums.json has no enum ftx1.rpt_dir".into()))?
            .values
            .iter()
            .map(|v| (v.name.clone(), v.value))
            .collect();
        let mut filter_map = Vec::new();
        for e in param("rt_filter_record")?["map"]
            .as_array()
            .into_iter()
            .flatten()
        {
            filter_map.push(FilterCopy {
                filter_offset: crate::normalise::int(&e["filter_offset"], "filter_offset")?
                    as usize,
                size: crate::normalise::int(&e["size"], "size")? as usize,
                image_offset: crate::normalise::int(&e["image_offset"], "image_offset")? as usize,
                mask: match e["mask"].as_str() {
                    Some(m) => Some(
                        u8::from_str_radix(m.trim_start_matches("0x"), 16)
                            .map_err(|_| Error::Spec(format!("rt_filter_record: bad mask {m}")))?,
                    ),
                    None => None,
                },
            });
        }
        let mut clar = Vec::new();
        for p in param("rt_clarifier")?["pairs"]
            .as_array()
            .into_iter()
            .flatten()
        {
            clar.push((
                text(&p["rt_field"], "rt_field")?,
                text(&p["radio_field"], "radio_field")?,
            ));
        }
        let nbp = param("rt_noise_blanker_byte")?;
        let five = param("rt_five_mhz_usb")?;
        let vk = param("rt_vendor_only_keys")?;
        Ok(Rules {
            bands,
            valid_above: crate::normalise::int(&shifts["valid_above_hz"], "valid_above_hz")?,
            valid_max: crate::normalise::int(&shifts["valid_max_hz"], "valid_max_hz")?,
            none_marker: crate::normalise::int(&shifts["none_marker_hz"], "none_marker_hz")?,
            ars,
            fallback_country: crate::normalise::int(&param("rt_country")?["fallback"], "fallback")?,
            name_of: rt_numbers.iter().map(|(k, v)| (*v, k.clone())).collect(),
            rt_numbers,
            to_radio,
            rpt_code,
            rt2img_mode,
            img2rt_mode,
            mode_default: (
                crate::normalise::int(&mm["unmapped_to_radio"], "unmapped_to_radio")?,
                crate::normalise::int(&mm["unmapped_to_rt"], "unmapped_to_rt")?,
            ),
            rt2img_tone,
            img2rt_tone,
            tone_default: (
                crate::normalise::int(&tm["unmapped_to_radio"], "unmapped_to_radio")?,
                crate::normalise::int(&tm["unmapped_to_rt"], "unmapped_to_rt")?,
            ),
            name_chars: crate::normalise::int(&param("rt_name")?["radio_chars"], "radio_chars")?
                as usize,
            filter_map,
            clar,
            nb: (
                text(&nbp["rt_field"], "rt_field")?,
                text(&nbp["radio_field"], "radio_field")?,
            ),
            five_mhz: (
                crate::normalise::int(&five["first_slot"], "first_slot")? as usize,
                crate::normalise::int(&five["last_slot"], "last_slot")? as usize,
                text(&five["rt_mode"], "rt_mode")?,
                crate::normalise::int(&five["adjust_hz"], "adjust_hz")?,
            ),
            vendor_flags: strings(&vk["flags"]),
            vendor_ints: strings(&vk["ints"]),
            vendor_key: vk["document_key"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                .collect(),
        })
    }

    /// The four band names' doc keys of the RPT SHIFT settings, in band order.
    pub fn band_doc_keys(&self) -> Vec<&str> {
        self.bands.iter().map(|b| b.doc_key.as_str()).collect()
    }

    /// A stored shift outside (valid_above, valid_max] is replaced by the factory shift of its band (the program does
    /// this when it opens a document).
    pub fn clamp_shifts(&self, shifts: &[i64; 4]) -> [i64; 4] {
        let mut out = [0; 4];
        for ((o, &v), b) in out.iter_mut().zip(shifts).zip(&self.bands) {
            *o = if self.valid_above < v && v <= self.valid_max {
                v
            } else {
                b.factory
            };
        }
        out
    }

    /// `(offset Hz, direction is minus)` of the automatic repeater shift at `rx`; `(0, None)` outside the table.
    fn ars(&self, rx: i64, country: i64) -> (i64, Option<bool>) {
        let table = self
            .ars
            .get(&country)
            .or_else(|| self.ars.get(&self.fallback_country));
        table
            .into_iter()
            .flatten()
            .find(|(lo, hi, _, _)| *lo <= rx && rx <= *hi)
            .map_or((0, None), |&(_, _, off, minus)| (off, Some(minus)))
    }

    fn band_offset(&self, rx: i64, shifts: &[i64; 4]) -> i64 {
        self.bands
            .iter()
            .zip(shifts)
            .find(|(b, _)| b.low <= rx && rx <= b.high)
            .map_or(0, |(_, &s)| s)
    }

    fn rt_number(&self, name: &str) -> i64 {
        self.rt_numbers.get(name).copied().unwrap_or(0)
    }

    /// Radio channel -> (transmit frequency, offset, RT direction number) by `rt_direction` `to_document`.
    pub fn derive_tx(
        &self,
        rx: i64,
        rpt: &str,
        split: bool,
        tx_word: i64,
        shifts: &[i64; 4],
        country: i64,
    ) -> (i64, i64, i64) {
        if split {
            return (tx_word, 0, self.rt_number("split"));
        }
        let (mut off, adir) = if rpt == "ARS" {
            self.ars(rx, country)
        } else {
            (self.band_offset(rx, shifts), None)
        };
        if off == self.none_marker {
            off = 0;
        }
        match rpt {
            "-" => (rx - off, off, self.rt_number("minus")),
            "SIMP" => (rx, 0, self.rt_number("simplex")),
            "+" => (rx + off, off, self.rt_number("plus")),
            _ => (
                match adir {
                    Some(true) => rx - off,
                    Some(false) => rx + off,
                    None => rx,
                },
                off,
                self.rt_number("ars"),
            ),
        }
    }

    /// Document channel -> (radio direction name, split flag, transmit word) by the rules of `rt_direction`:
    /// `ars_degrade`, then `ars_promote`, then `split_promote`.
    pub fn radio_direction(
        &self,
        rx: i64,
        tx: i64,
        offset: i64,
        rt_dir: i64,
        shifts: &[i64; 4],
        country: i64,
    ) -> (&str, bool, i64) {
        let mut name = self.name_of.get(&rt_dir).map_or("other", String::as_str);
        let (aoff, adir) = self.ars(rx, country);
        if name == "ars" && offset != aoff {
            name = if rx == tx {
                "simplex"
            } else if tx < rx {
                "minus"
            } else {
                "plus"
            };
        }
        if name == "minus" || name == "plus" {
            if offset == aoff && adir == Some(name == "minus") {
                name = "ars";
            } else if offset != self.band_offset(rx, shifts) {
                name = "split";
            }
        }
        let (dir, split) = self
            .to_radio
            .get(name)
            .map_or(("SIMP", false), |(d, s)| (d.as_str(), *s));
        (dir, split, if split { tx } else { 0 })
    }
}

/// A field of a record by its short name.
struct Fields {
    by_name: HashMap<String, &'static Field>,
}

impl Fields {
    fn of(ix: &Plans, record: &str) -> Fields {
        let prefix = format!("{record}.");
        Fields {
            by_name: ix
                .fields(record)
                .iter()
                .filter_map(|f| {
                    f.key
                        .strip_prefix(&prefix)
                        .filter(|n| !n.contains('.'))
                        .map(|n| (n.to_owned(), *f))
                })
                .collect(),
        }
    }

    fn get(&self, name: &str) -> Result<&'static Field> {
        self.by_name
            .get(name)
            .copied()
            .ok_or_else(|| Error::Spec(format!("fields.json: no field {name} in the record")))
    }
}

/// The two record layouts with their fields by name.
pub struct Conv {
    dr: Fields,
    cr: Fields,
    rules: &'static Rules,
    ix: &'static Plans,
}

/// The converter of the embedded spec.
pub fn conv() -> Result<&'static Conv> {
    static C: OnceLock<std::result::Result<Conv, String>> = OnceLock::new();
    C.get_or_init(|| {
        let ix = plans().map_err(|e| e.to_string())?;
        Ok(Conv {
            dr: Fields::of(ix, DR),
            cr: Fields::of(ix, CR),
            rules: rules().map_err(|e| e.to_string())?,
            ix,
        })
    })
    .as_ref()
    .map_err(|e| Error::Spec(e.clone()))
}

fn int(r: Raw) -> i64 {
    match r {
        Raw::Int(v) => v,
        _ => 0,
    }
}

impl Conv {
    pub fn rules(&self) -> &'static Rules {
        self.rules
    }

    /// The value of document record field `name`.
    pub fn g(&self, rec: &[u8], name: &str) -> Result<i64> {
        Ok(int(raw_get(self.dr.get(name)?, rec, 0)?))
    }

    /// Store `v` into document record field `name`.
    pub fn p(&self, rec: &mut [u8], name: &str, v: i64) -> Result<()> {
        raw_put(self.dr.get(name)?, rec, 0, v)
    }

    /// The document record field `name`.
    pub fn dr_field(&self, name: &str) -> Result<&'static Field> {
        self.dr.get(name)
    }

    fn gi(&self, m: &[u8], name: &str) -> Result<i64> {
        Ok(int(raw_get(self.cr.get(name)?, m, 0)?))
    }

    fn pi(&self, m: &mut [u8], name: &str, v: i64) -> Result<()> {
        raw_put(self.cr.get(name)?, m, 0, v)
    }

    /// Document record + filter record -> 89-byte radio channel record.
    pub fn rt_to_image(
        &self,
        rec: &[u8],
        df: &[u8],
        shifts: &[i64; 4],
        country: i64,
        cr_size: usize,
    ) -> Result<Vec<u8>> {
        let r = self.rules;
        let mut m = vec![0u8; cr_size];
        let (rx, tx, off) = (
            self.g(rec, "rx")?,
            self.g(rec, "tx")?,
            self.g(rec, "offset")?,
        );
        let (rpt, split, txword) =
            r.radio_direction(rx, tx, off, self.g(rec, "direction")?, shifts, country);
        let code = r
            .rpt_code
            .get(rpt)
            .copied()
            .ok_or_else(|| Error::Spec(format!("enum ftx1.rpt_dir has no value {rpt}")))?;
        self.pi(&mut m, "rpt", code)?;
        self.pi(&mut m, "split", i64::from(split))?;
        self.pi(&mut m, "freq_tx", txword)?;
        self.pi(&mut m, "freq", rx)?;
        let mode = r
            .rt2img_mode
            .get(&self.g(rec, "mode")?)
            .copied()
            .unwrap_or(r.mode_default.0);
        self.pi(&mut m, "mode", mode)?;
        let tone = r
            .rt2img_tone
            .get(&self.g(rec, "tone_mode")?)
            .copied()
            .unwrap_or(r.tone_default.0);
        self.pi(&mut m, "tone", tone)?;
        for n in [
            "ipo", "att", "sdx", "digi_nar", "tuner", "dnr", "ssb_nar", "cw_nar", "rtty_nar",
            "pkt_nar", "dg_id_rx", "dg_id_tx",
        ] {
            self.pi(&mut m, n, self.g(rec, n)?)?;
        }
        // rule rt_noise_blanker_byte: the whole byte moves, including its unnamed high nibble
        let (src, dst) = (self.dr.get(&r.nb.0)?.offset, self.cr.get(&r.nb.1)?.offset);
        m[dst] = rec[src];
        self.pi(&mut m, "ctcss", self.g(rec, "ctcss_enc")?)?;
        self.pi(&mut m, "dcs", self.g(rec, "dcs_low")?)?;
        // rule rt_clarifier: the two clarifier flags cross through unnamed bits of the radio record
        for (rt_f, img_f) in &r.clar {
            self.pi(&mut m, img_f, self.g(rec, rt_f)?)?;
        }
        // rule rt_name: the first radio_chars characters, each kept as its low byte, padded with spaces
        let fname = self.dr.get("name")?;
        let name = super::walker::utf16le_text(&rec[fname.offset..fname.offset + fname.size]);
        let io = self.cr.get("name")?.offset;
        let mut chars: Vec<char> = name.chars().take(r.name_chars).collect();
        chars.resize(r.name_chars, ' ');
        for (i, c) in chars.iter().enumerate() {
            m[io + 2 * i] = 0;
            m[io + 2 * i + 1] = (u32::from(*c) & 0xFF) as u8;
        }
        // rule rt_filter_record
        for e in &r.filter_map {
            for i in 0..e.size {
                let b = df[e.filter_offset + i];
                m[e.image_offset + i] = e.mask.map_or(b, |k| b & k);
            }
        }
        Ok(m)
    }

    /// 89-byte radio channel record -> (document record, filter record), the used flag set.
    #[allow(clippy::too_many_arguments)]
    pub fn image_to_rt(
        &self,
        m: &[u8],
        shifts: &[i64; 4],
        country: i64,
        skip: i64,
        group: i64,
        dr_size: usize,
        fr_size: usize,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let r = self.rules;
        let mut rec = vec![0u8; dr_size];
        let mut df = vec![0u8; fr_size];
        let rx = self.gi(m, "freq")?;
        let rpt_raw = self.gi(m, "rpt")?;
        let rpt_name = r
            .rpt_code
            .iter()
            .find(|(_, &v)| v == rpt_raw)
            .map(|(k, _)| k.as_str())
            .ok_or_else(|| Error::Document("radio record: unknown direction".into()))?;
        let (tx, off, rd) = r.derive_tx(
            rx,
            rpt_name,
            self.gi(m, "split")? != 0,
            self.gi(m, "freq_tx")?,
            shifts,
            country,
        );
        self.p(&mut rec, "used", 1)?;
        self.p(&mut rec, "mgrp", group)?;
        self.p(&mut rec, "att", self.gi(m, "att")?)?;
        self.p(&mut rec, "rx", rx)?;
        self.p(&mut rec, "tx", tx & 0xFFFF_FFFF)?;
        self.p(&mut rec, "offset", off)?;
        self.p(&mut rec, "direction", rd)?;
        let mode = r
            .img2rt_mode
            .get(&self.gi(m, "mode")?)
            .copied()
            .unwrap_or(r.mode_default.1);
        self.p(&mut rec, "mode", mode)?;
        let io = self.cr.get("name")?.offset;
        let name: String = (0..r.name_chars)
            .map(|i| char::from(m[io + 2 * i + 1]))
            .collect();
        let fname = self.dr.get("name")?;
        // Python's str.rstrip(): Unicode white space and the separators U+001C to U+001F
        let units: Vec<u8> = name
            .trim_end_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .take(fname.size)
            .collect();
        rec[fname.offset..fname.offset + units.len()].copy_from_slice(&units);
        let tone = r
            .img2rt_tone
            .get(&self.gi(m, "tone")?)
            .copied()
            .unwrap_or(r.tone_default.1);
        self.p(&mut rec, "tone_mode", tone)?;
        self.p(&mut rec, "ctcss_enc", self.gi(m, "ctcss")?)?;
        self.p(&mut rec, "dcs_low", self.gi(m, "dcs")?)?;
        self.p(&mut rec, "skip", skip)?;
        for n in [
            "ipo", "tuner", "sdx", "dnr", "digi_nar", "pkt_nar", "rtty_nar", "cw_nar", "ssb_nar",
            "dg_id_rx", "dg_id_tx",
        ] {
            self.p(&mut rec, n, self.gi(m, n)?)?;
        }
        for (rt_f, img_f) in &r.clar {
            self.p(&mut rec, rt_f, self.gi(m, img_f)?)?;
        }
        let (dst, src) = (self.dr.get(&r.nb.0)?.offset, self.cr.get(&r.nb.1)?.offset);
        rec[dst] = m[src];
        for e in &r.filter_map {
            for i in 0..e.size {
                let b = m[e.image_offset + i];
                df[e.filter_offset + i] = e.mask.map_or(b, |k| b & k);
            }
        }
        Ok((rec, df))
    }

    /// The enum used by field `name` of the document record, for callers that name values.
    pub fn plans(&self) -> &'static Plans {
        self.ix
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFTS: [i64; 4] = [100_000, 500_000, 600_000, 5_000_000];

    #[test]
    fn stored_shifts_outside_the_valid_range_become_the_factory_shift() {
        let r = rules().unwrap();
        assert_eq!(r.clamp_shifts(&SHIFTS), SHIFTS);
        assert_eq!(
            r.clamp_shifts(&[0, 100_000_001, 1, 700_000]),
            [100_000, 500_000, 1, 700_000]
        );
        assert_eq!(r.band_doc_keys().len(), 4);
    }

    #[test]
    fn radio_to_document_direction() {
        let r = rules().unwrap();
        // simplex, minus and plus use the band shift of the receive frequency
        assert_eq!(
            r.derive_tx(145_500_000, "SIMP", false, 0, &SHIFTS, 4),
            (145_500_000, 0, 0)
        );
        assert_eq!(
            r.derive_tx(145_600_000, "-", false, 0, &SHIFTS, 4),
            (145_000_000, 600_000, 1)
        );
        assert_eq!(
            r.derive_tx(433_500_000, "+", false, 0, &SHIFTS, 4),
            (438_500_000, 5_000_000, 2)
        );
        // the marker shift counts as no shift
        assert_eq!(
            r.derive_tx(29_000_000, "+", false, 0, &[1, 0, 0, 0], 4),
            (29_000_000, 0, 2)
        );
        // split carries the radio's own transmit word
        assert_eq!(
            r.derive_tx(145_500_000, "ARS", true, 147_000_000, &SHIFTS, 4),
            (147_000_000, 0, 5)
        );
        // ARS uses the country table: EU 145.700 MHz -> minus 600 kHz; outside the tables rx
        assert_eq!(
            r.derive_tx(145_700_000, "ARS", false, 0, &SHIFTS, 4),
            (145_100_000, 600_000, 6)
        );
        assert_eq!(
            r.derive_tx(7_100_000, "ARS", false, 0, &SHIFTS, 4),
            (7_100_000, 0, 6)
        );
    }

    #[test]
    fn document_to_radio_direction() {
        let r = rules().unwrap();
        let rd = |rx, tx, off, dir| r.radio_direction(rx, tx, off, dir, &SHIFTS, 4);
        assert_eq!(rd(145_500_000, 145_500_000, 0, 0), ("SIMP", false, 0));
        assert_eq!(rd(29_600_000, 29_500_000, 100_000, 1), ("-", false, 0));
        assert_eq!(rd(433_500_000, 438_500_000, 5_000_000, 4), ("+", false, 0));
        // an offset that is not the band shift: split, with the transmit word
        assert_eq!(
            rd(145_600_000, 145_000_000, 100_000, 1),
            ("ARS", true, 145_000_000)
        );
        // ars_degrade: an ARS entry with the wrong offset becomes minus/plus/simplex
        assert_eq!(rd(145_700_000, 145_100_000, 600_000, 6), ("ARS", false, 0));
        assert_eq!(
            rd(145_700_000, 145_200_000, 500_000, 6),
            ("ARS", true, 145_200_000)
        );
        assert_eq!(rd(145_700_000, 145_700_000, 500_000, 6), ("SIMP", false, 0));
        // ars_promote: minus with the ARS offset and direction becomes ARS
        assert_eq!(rd(145_700_000, 145_100_000, 600_000, 1), ("ARS", false, 0));
        // an unknown number is simplex
        assert_eq!(rd(145_500_000, 145_500_000, 0, 99), ("SIMP", false, 0));
    }

    #[test]
    fn five_mhz_and_vendor_keys_come_from_the_rules() {
        let r = rules().unwrap();
        assert_eq!(
            (
                r.five_mhz.0,
                r.five_mhz.1,
                r.five_mhz.2.as_str(),
                r.five_mhz.3
            ),
            (1099, 1113, "USB", 1500)
        );
        assert_eq!(
            r.vendor_flags.first().map(String::as_str),
            Some("show_alpha")
        );
        assert_eq!(
            r.vendor_key.get("dcs_rx_high").map(String::as_str),
            Some("dcs_rx_hi")
        );
        assert!(r.vendor_ints.contains(&"tx_power".to_owned()));
    }

    #[test]
    fn a_document_channel_converts_to_a_radio_record_and_back() {
        let c = conv().unwrap();
        let mut rec = vec![0u8; 295];
        c.p(&mut rec, "used", 1).unwrap();
        c.p(&mut rec, "rx", 29_600_000).unwrap();
        c.p(&mut rec, "tx", 29_500_000).unwrap();
        c.p(&mut rec, "offset", 100_000).unwrap();
        c.p(&mut rec, "direction", 1).unwrap();
        let fname = c.dr_field("name").unwrap();
        rec[fname.offset..fname.offset + 6].copy_from_slice(&[0x41, 0, 0x42, 0, 0x43, 0]);
        let m = c.rt_to_image(&rec, &[0u8; 44], &SHIFTS, 4, 89).unwrap();
        assert_eq!(&m[55..59], &29_600_000u32.to_be_bytes());
        let (back, df) = c.image_to_rt(&m, &SHIFTS, 4, 0, 0, 295, 44).unwrap();
        assert_eq!(c.g(&back, "rx").unwrap(), 29_600_000);
        assert_eq!(c.g(&back, "tx").unwrap(), 29_500_000);
        assert_eq!(c.g(&back, "direction").unwrap(), 1);
        assert_eq!(
            &back[fname.offset..fname.offset + 6],
            &[0x41, 0, 0x42, 0, 0x43, 0]
        );
        assert_eq!(df.len(), 44);
        assert!(c.g(&rec, "nope").is_err());
        assert!(c.plans().enum_code("ftx1.rpt_dir", "SIMP").is_some());
    }
}
