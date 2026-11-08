//! Import (R9) of an RT Systems `.FTX1` document: the inverse of the export of [`super`].
//!
//! The file is built in three passes over one buffer.
//!
//! 1. Whatever needs no conversion: the `unknown_hex` ranges, the image-state marker, the header (rebuilt from its fields
//!    and the checksum rule, or the verbatim `rebuild.header_b64` while the header fields still say the same), the common
//!    data, and the settings (the menu items of the settings copy and of the image through [`crate::menu`], the `other.*`
//!    fields through the field codec).
//! 2. The conversion, with the repeater shifts of the settings just written: every channel of the document lists
//!    (`channels`, `pms`, `special.five_mhz`, `special.emg`, `home`) goes radio entry -> legacy entry (rules
//!    `rt_band_shifts`, `rt_direction`, ...) -> document record plus filter record, with the RT-only values of
//!    `vendor.rtsystems.channels[]` / `home[]` applied on top (`rt`, `comment`, `residual`; `overrides` only while the
//!    `radio_digest` of the radio entry still matches).
//! 3. The image side: the image's own channels and bitmaps from `vendor.rtsystems.image`, the weather channels, the
//!    record areas (`band_stack`, `pmg`, `qmb`, `vfo`, `other.status_band_memory`) and the RT copies in `blocks_rs`.
//!
//! Merge rules for a template (an RT file or a lossless document): the template supplies `rebuild`, and, when the
//! document has no `vendor.rtsystems` section at all (a document of another origin), the whole RT section, the
//! sections `settings`, `other`, `band_stack`, `pmg`, `qmb`, `vfo`, `memory_info` the document lacks, and the bytes of an
//! RT file for everything the document does not say. Rule `rt_filter_limits` clamps the contour and notch positions of a
//! document without that section. Rule `rt_country`: the country is the one named by the user, else the recorded one;
//! without either the import is refused (`missing-country`).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use base64::Engine;
use serde_json::{json, Map, Value};

use super::{object, Geo, Reader, DR, FORMAT, FR, K};
use crate::document::{ExportMode, ExportOptions};
use crate::error::{Error, Result};
use crate::format::walker::{
    self, decode_doc, encode_doc, encode_field, from_hex, get_path, residual, set_path, to_raw,
    EncodeOptions,
};
use crate::menu;
use crate::spec::spec;

const RT: &str = "vendor.rtsystems";
const INFO: &str = "ftx1.mem_ch_info";
/// Where the field codec looks for the bitmaps of MEM-CH INFO that are derived (the key is shared with ADMS-19).
const DERIVED_PATH: &str = "vendor.adms19.mem_ch_info.derived_bits";
/// Lists of the radio document whose entries are channels of the document records.
const DOC_LISTS: [&str; 4] = ["channels", "pms", "special.five_mhz", "special.emg"];
/// Keys of the document that a template supplies when the document lacks them.
const SECTIONS: [&str; 8] = [
    "layout",
    "settings",
    "other",
    "band_stack",
    "pmg",
    "qmb",
    "vfo",
    "memory_info",
];

// ---------------------------------------------------------------------------------------------------- small helpers

fn bad(what: impl Into<String>) -> Error {
    Error::Document(what.into())
}

fn put(buf: &mut [u8], off: usize, bytes: &[u8]) -> Result<()> {
    buf.get_mut(off..off + bytes.len())
        .ok_or_else(|| bad(format!("a record at offset {off} lies outside the file")))?
        .copy_from_slice(bytes);
    Ok(())
}

fn list<'a>(doc: &'a Value, path: &str) -> &'a [Value] {
    get_path(doc, path)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

fn entry<'a>(v: &'a Value, what: &str) -> Result<&'a Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| bad(format!("{what}: an entry must be an object")))
}

fn uint(v: &Value, key: &str, what: &str) -> Result<usize> {
    v.get(key)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| bad(format!("{what}: needs {key}")))
}

/// The runs `{first, count, record_hex}` of a vendor list as `(first, count, record)`.
fn runs(
    v: &Value,
    path: &str,
    first_key: &str,
    size: usize,
    limit: usize,
) -> Result<Vec<(usize, usize, Vec<u8>)>> {
    list(v, path)
        .iter()
        .map(|r| {
            let what = format!("{path} run");
            let rec = r
                .get("record_hex")
                .and_then(Value::as_str)
                .and_then(from_hex)
                .filter(|b| b.len() == size)
                .ok_or_else(|| bad(format!("{what}: record_hex must be {size} bytes of hex")))?;
            let (first, count) = (uint(r, first_key, &what)?, uint(r, "count", &what)?);
            if first.checked_add(count).is_none_or(|end| end > limit) {
                return Err(bad(format!(
                    "{what}: {first_key} {first} and count {count} reach beyond the last of {limit}"
                )));
            }
            Ok((first, count, rec))
        })
        .collect()
}

fn scatter(
    buf: &mut [u8],
    cells: impl Iterator<Item = (usize, usize)>,
    bytes: &[u8],
) -> Result<()> {
    let mut at = 0;
    for (off, n) in cells {
        let part = bytes
            .get(at..at + n)
            .ok_or_else(|| bad("a menu item has fewer bytes than cells"))?;
        put(buf, off, part)?;
        at += n;
    }
    Ok(())
}

/// Apply a delta made by `super::delta`: an object merges into the base, `null` removes a key, anything else replaces.
fn apply_delta(base: &mut Value, d: &Value) {
    let (Value::Object(b), Value::Object(dm)) = (base, d) else {
        return;
    };
    for (k, v) in dm {
        match v {
            Value::Null => {
                b.remove(k);
            }
            Value::Object(_) => match b.get_mut(k) {
                Some(bv) if bv.is_object() => apply_delta(bv, v),
                _ => {
                    b.insert(k.clone(), strip_nulls(v));
                }
            },
            _ => {
                b.insert(k.clone(), v.clone());
            }
        }
    }
}

fn strip_nulls(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(_, x)| !x.is_null())
                .map(|(k, x)| (k.clone(), strip_nulls(x)))
                .collect(),
        ),
        other => other.clone(),
    }
}

// ---------------------------------------------------------------------------------------------------- template

struct Template {
    doc: Option<Value>,
    file: Option<Vec<u8>>,
}

impl Template {
    fn read(bytes: Option<&[u8]>, country: i64) -> Result<Template> {
        let Some(bytes) = bytes else {
            return Ok(Template {
                doc: None,
                file: None,
            });
        };
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
            let doc = serde_json::from_slice(bytes)
                .map_err(|e| bad(format!("the template is not a JSON document: {e}")))?;
            return Ok(Template {
                doc: Some(doc),
                file: None,
            });
        }
        let detected = crate::detect(bytes)?;
        if detected.format != FORMAT {
            return Err(bad(format!(
                "a {} file cannot be the template of an RT Systems FTX-1 import",
                detected.format
            )));
        }
        let doc = crate::parse(bytes)?.export(ExportOptions {
            mode: ExportMode::Lossless,
            country: Some(country),
        })?;
        Ok(Template {
            doc: Some(doc),
            file: Some(bytes.to_vec()),
        })
    }
}

fn ensure_object<'a>(m: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let v = m
        .entry(key.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    match v {
        Value::Object(o) => o,
        _ => unreachable!("just made an object"),
    }
}

/// Fill what the document lacks from the template document, and record the country.
fn merge(doc: &mut Value, tpl: &Template, country: i64, has_vendor: bool) -> Result<()> {
    let tdoc = tpl.doc.as_ref();
    if tdoc.is_none() && !has_vendor {
        return Err(Error::TemplateRequired(
            "the document has no vendor.rtsystems section: name an RT file or a lossless RT document as the template (--template) that supplies the container"
                .into(),
        ));
    }
    let m = doc
        .as_object_mut()
        .ok_or_else(|| bad("the document must be a JSON object"))?;
    if let Some(t) = tdoc {
        for key in SECTIONS {
            if !m.contains_key(key) {
                if let Some(v) = t.get(key) {
                    m.insert(key.to_owned(), v.clone());
                }
            }
        }
        if get_path(&Value::Object(m.clone()), "source.image_state").is_none() {
            if let Some(v) = get_path(t, "source.image_state") {
                set_path(m, "source.image_state", v.clone());
            }
        }
        let vs = ensure_object(ensure_object(m, "vendor"), "rtsystems");
        if let Some(tv) = get_path(t, RT).and_then(Value::as_object) {
            for (k, v) in tv {
                let wanted = if has_vendor {
                    k == "rebuild"
                } else {
                    k != "conversion"
                };
                if wanted && !vs.contains_key(k) {
                    vs.insert(k.clone(), v.clone());
                }
            }
        }
    }
    let vs = ensure_object(ensure_object(m, "vendor"), "rtsystems");
    ensure_object(vs, "conversion").insert("radio_country".into(), country.into());
    Ok(())
}

// ---------------------------------------------------------------------------------------------------- rt_filter_limits

/// Rule `rt_filter_limits`: clamp the contour and notch positions of the entries of the lists to the values the RT
/// program lists; the notes say what changed.
fn clamp_limits(doc: &mut Value) -> Result<Vec<String>> {
    let p = spec()?
        .normalisation_rule("rt_filter_limits")
        .and_then(|r| r.get("params"))
        .ok_or_else(|| Error::Spec("normalisation.json has no rule rt_filter_limits".into()))?;
    let text = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default();
    let mut changes: BTreeMap<(String, String, i64, i64), (usize, String)> = BTreeMap::new();
    let paths: Vec<&str> = p["lists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    for path in paths {
        let Some(Value::Array(entries)) = walker::get_path_mut(doc, path) else {
            continue;
        };
        for e in entries {
            let Some(Value::Object(modes)) = e.get_mut("modes") else {
                continue;
            };
            for (group, g) in modes.iter_mut() {
                for rule in p["values"].as_array().into_iter().flatten() {
                    let key = rule["key"].as_str().unwrap_or_default();
                    let (min, max) = (
                        rule["min"].as_i64().unwrap_or(i64::MIN),
                        rule["max"].as_i64().unwrap_or(i64::MAX),
                    );
                    let Some(old) = g.get(key).and_then(Value::as_i64) else {
                        continue;
                    };
                    if old == 0 && rule["zero_stays"].as_bool().unwrap_or(true) {
                        continue;
                    }
                    let new = old.clamp(min, max);
                    if new != old {
                        g[key] = new.into();
                        let unit = rule["unit"].as_str().unwrap_or_default().to_owned();
                        changes
                            .entry((group.clone(), key.to_owned(), old, new))
                            .or_insert((0, unit))
                            .0 += 1;
                    }
                }
            }
        }
    }
    let words: Vec<&str> = p["note_entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Ok(changes
        .into_iter()
        .map(|((group, key, old, new), (count, unit))| {
            text("note")
                .replace("{group}", &group)
                .replace("{key}", &key)
                .replace("{old}", &old.to_string())
                .replace("{new}", &new.to_string())
                .replace("{unit}", &unit)
                .replace("{program}", text("program"))
                .replace("{count}", &count.to_string())
                .replace(
                    "{entries}",
                    words
                        .get(usize::from(count != 1))
                        .copied()
                        .unwrap_or_default(),
                )
        })
        .collect())
}

/// The notes rule `rt_filter_limits` gives for building an RT file from `doc`: empty if the document has a
/// `vendor.rtsystems` section (the rule applies to a document without one).
pub fn filter_limit_notes(doc: &Value) -> Result<Vec<String>> {
    if get_path(doc, RT).is_some() {
        return Ok(Vec::new());
    }
    clamp_limits(&mut doc.clone())
}

// ---------------------------------------------------------------------------------------------------- entry point

/// Build an RT Systems FTX-1 file from a radio document (R9 import). See the module text for the merge rules.
pub fn import(document: &Value, template: Option<&[u8]>, country: Option<u32>) -> Result<Vec<u8>> {
    let mut doc = document.clone();
    let recorded =
        get_path(&doc, "vendor.rtsystems.conversion.radio_country").and_then(Value::as_i64);
    let country = country.map(i64::from).or(recorded).ok_or_else(|| {
        Error::MissingCountry(
            "the document does not record the RadioCountry of its conversion; name it (--country 1 to 6) before importing"
                .into(),
        )
    })?;
    let tpl = Template::read(template, country)?;
    let has_vendor = get_path(&doc, RT).is_some();
    if !has_vendor {
        clamp_limits(&mut doc)?;
    }
    merge(&mut doc, &tpl, country, has_vendor)?;
    let layout = doc
        .get("layout")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("the document names no layout"))?
        .to_owned();
    let base = tpl
        .file
        .filter(|f| crate::detect(f).is_ok_and(|d| d.format == FORMAT && d.layout == layout));
    build_doc(&doc, &layout, base, country)
}

/// Build the file back from a parse: the lossless document of the parse goes through the same builder, no template.
pub(crate) fn build(parsed: &crate::document::Parsed) -> Result<Vec<u8>> {
    let doc = parsed.export(ExportOptions {
        mode: ExportMode::Lossless,
        country: None,
    })?;
    import(&doc, None, None)
}

// ---------------------------------------------------------------------------------------------------- the builder

fn build_doc(doc: &Value, layout: &str, base: Option<Vec<u8>>, country: i64) -> Result<Vec<u8>> {
    let s = spec()?;
    let vs =
        get_path(doc, RT).ok_or_else(|| bad("the document has no vendor.rtsystems section"))?;
    let g0 = Geo::new(s, layout)?;
    let total = vs
        .pointer("/container/total_size")
        .and_then(Value::as_u64)
        .map_or(g0.total, |n| n as usize);
    if total < g0.total {
        return Err(bad(format!(
            "container.total_size {total} is below the {} bytes of layout {layout}",
            g0.total
        )));
    }
    let mut buf = match base {
        Some(mut b) => {
            b.resize(total, 0);
            b
        }
        None => vec![0u8; total],
    };

    // pass 1: no conversion
    if let Some(f) = vs
        .pointer("/container/image_extra_fill")
        .and_then(Value::as_u64)
    {
        buf[g0.o_extra..g0.o_extra + g0.extra_size].fill(f as u8);
    }
    walker::apply_unknown_hex(&mut buf, vs.get("unknown_hex"), 0)?;
    let marker = get_path(doc, "source.image_state")
        .or_else(|| vs.pointer("/container/image_state"))
        .and_then(Value::as_str)
        .ok_or_else(|| bad("the document names no image state (source.image_state)"))?;
    if marker.len() != g0.marker_len || !marker.is_ascii() {
        return Err(bad(format!(
            "image state {marker:?} is not {} ASCII characters",
            g0.marker_len
        )));
    }
    put(&mut buf, g0.o_marker, marker.as_bytes())?;
    let snap0 = buf.clone();
    let rd0 = Reader::new(&snap0, layout, country)?;
    let hdr = header_bytes(doc, vs, &rd0.k)?;
    put(&mut buf, 0, &hdr)?;
    walker::encode_record(
        "ftx1_rt.common",
        doc,
        &mut buf,
        rd0.g.off("common")?,
        EncodeOptions::KEEP,
    )?;
    write_settings(doc, vs, &rd0, &mut buf)?;

    // pass 2 and 3: the conversion needs the repeater shifts of the settings just written
    let snap = buf.clone();
    let rd = Reader::new(&snap, layout, country)?;
    write_documents(doc, vs, &rd, &mut buf)?;
    write_image(doc, vs, &rd, &mut buf)?;
    Ok(buf)
}

/// The 94 header bytes: the verbatim `rebuild.header_b64` while the header fields still say what it says, else the
/// fields through the field codec and the checksum (rule `rt_header`: the sum of bytes 0 to 92 modulo 256).
fn header_bytes(doc: &Value, vs: &Value, k: &K) -> Result<Vec<u8>> {
    let fields = vs
        .get("header")
        .ok_or_else(|| bad(format!("the document has no {RT}.header")))?;
    if let Some(raw) = get_path(vs, "rebuild.header_b64")
        .and_then(Value::as_str)
        .and_then(|t| base64::engine::general_purpose::STANDARD.decode(t).ok())
        .filter(|r| r.len() == k.hdr)
    {
        let mut m = Map::new();
        decode_doc("ftx1_rt.header", &raw, 0, &mut m)?;
        if get_path(&Value::Object(m), "vendor.rtsystems.header") == Some(fields) {
            return Ok(raw);
        }
    }
    let mut h = vec![0u8; k.hdr];
    walker::encode_record("ftx1_rt.header", doc, &mut h, 0, EncodeOptions::STRICT)?;
    let sum = h[..k.hdr - 1].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    h[k.hdr - 1] = sum;
    Ok(h)
}

/// The settings copy and the image copy: menu items (`settings.*`, `settings_raw`, `function_raw`, `settings_image`,
/// `fields_image`) and the `other.*` fields.
fn write_settings(doc: &Value, vs: &Value, rd: &Reader, buf: &mut [u8]) -> Result<()> {
    let g = &rd.g;
    for m in menu::ftx1_items()? {
        let (rw, iw) = (m.rt_width(), m.cells.iter().map(|c| c.size).sum::<usize>());
        let copy = match get_path(doc, m.doc_key).filter(|v| !v.is_null()) {
            Some(v) => Some(m.encode_width(v, rw)?),
            None => {
                let (sect, key) = if m.function {
                    (
                        "function_raw",
                        m.doc_key
                            .strip_prefix("settings.function.")
                            .unwrap_or(m.doc_key),
                    )
                } else {
                    ("settings_raw", m.key)
                };
                vs.get(sect)
                    .and_then(|o| o.get(key))
                    .map(|l| m.legacy_bytes(l, rw))
                    .transpose()?
            }
        };
        let over = if m.function {
            let field = m.cells.first().map_or("", |c| c.field);
            let name = rd.vendor_name(field)?;
            vs.get("fields_image").and_then(|o| o.get(&name))
        } else {
            vs.get("settings_image").and_then(|o| o.get(m.key))
        };
        let image = match over {
            Some(l) => Some(m.legacy_bytes(l, iw)?),
            None => copy.clone(),
        };
        if let Some(b) = copy {
            scatter(buf, m.rt_cells.iter().map(|&(o, n)| (g.o_rs + o, n)), &b)?;
        }
        if let Some(b) = image {
            scatter(
                buf,
                m.cells.iter().map(|c| (g.o_img + c.offset, c.size)),
                &b,
            )?;
        }
    }
    let (rs_loc, im_loc) = (rd.locate_other(true)?, rd.locate_other(false)?);
    for (dk, (f, base)) in &rs_loc {
        let Some(v) = get_path(doc, dk) else {
            continue;
        };
        encode_field(f, v, buf, *base)?;
        if let Some((fi, bi)) = im_loc.get(dk) {
            let name = rd.vendor_name(&f.key)?;
            let iv = vs
                .get("fields_image")
                .and_then(|o| o.get(&name))
                .unwrap_or(v);
            encode_field(fi, iv, buf, *bi)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------- legacy entries

/// The legacy entry `inv` (what the conversion of the radio entry gives) with the vendor entry applied.
fn apply_vendor(
    inv: Map<String, Value>,
    ve: Option<&Value>,
    radio: &Map<String, Value>,
) -> Map<String, Value> {
    let mut y = Value::Object(inv);
    let Some(ve) = ve else {
        return object(y);
    };
    let digest_ok = ve.get("radio_digest").and_then(Value::as_str)
        == Some(walker::radio_digest(radio).as_str());
    let mut ov = if digest_ok {
        object(ve.get("overrides").cloned().unwrap_or(Value::Null))
    } else {
        Map::new()
    };
    let ov_rt = ov.remove("rt");
    let mut d = ov;
    let mut rt = object(ve.get("rt").cloned().unwrap_or(Value::Null));
    if let Some(Value::Object(o)) = &ov_rt {
        rt.extend(o.clone());
    }
    if let Some(c) = ve.get("comment") {
        rt.insert("comment".into(), c.clone());
    }
    if matches!(ov_rt, Some(Value::Null)) {
        if let Value::Object(m) = &mut y {
            m.remove("rt");
        }
    }
    if !rt.is_empty() {
        d.insert("rt".into(), Value::Object(rt));
    }
    for (k, v) in object(ve.get("residual").cloned().unwrap_or(Value::Null)) {
        d.insert(k, v);
    }
    apply_delta(&mut y, &Value::Object(d));
    object(y)
}

fn decode_map(record: &str, b: &[u8]) -> Result<Map<String, Value>> {
    let mut m = Map::new();
    decode_doc(record, b, 0, &mut m)?;
    Ok(m)
}

/// Document record (295 bytes) and, if `with_df`, filter record (44 bytes) from a legacy entry: the inverse of
/// `Reader::legacy`. `record_hex` / `df_hex` win while the keys still decode to the same entry; otherwise the entry's
/// keys are rebuilt and only the bits no field names are taken from the verbatim record.
fn record_from(
    rd: &Reader,
    y: &Map<String, Value>,
    with_df: bool,
) -> Result<(Vec<u8>, Option<Vec<u8>>)> {
    let k = &rd.k;
    let hex_of = |key: &str, len: usize| -> Result<Option<Vec<u8>>> {
        y.get(key)
            .and_then(Value::as_str)
            .map(|h| {
                from_hex(h)
                    .filter(|b| b.len() == len)
                    .ok_or_else(|| bad(format!("{key} must be {len} bytes of hex")))
            })
            .transpose()
    };
    let base = hex_of("record_hex", k.dr)?;
    let res = match &base {
        Some(b) => residual(DR, b)?,
        None => hex_of("unknown_hex", k.dr)?.unwrap_or_else(|| vec![0; k.dr]),
    };
    let mut rec = vec![0u8; k.dr];
    fill_record(rd, y, &mut rec)?;
    for (b, r) in rec.iter_mut().zip(&res) {
        *b |= r;
    }
    if let Some(b) = base {
        if rd.legacy(&rec, None, false)? == rd.legacy(&b, None, false)? {
            rec = b;
        }
    }
    let df = if with_df {
        let base = hex_of("df_hex", k.fr)?;
        let dres = match &base {
            Some(b) => residual(FR, b)?,
            None => {
                let mut r = hex_of("df_unknown_hex", 42)?.unwrap_or_else(|| vec![0; 42]);
                r.resize(k.fr, 0);
                r
            }
        };
        let clar = y
            .get("rt")
            .and_then(|r| r.get("df_clar_raw"))
            .cloned()
            .unwrap_or_else(|| 0.into());
        let d = json!({
            "modes": y.get("modes").cloned().unwrap_or(Value::Null),
            "rt": {"df_clar_raw": clar},
        });
        let mut df = encode_doc(FR, &d, Some(&dres))?;
        if let Some(b) = base {
            if decode_map(FR, &df)? == decode_map(FR, &b)? {
                df = b;
            }
        }
        Some(df)
    } else {
        None
    };
    Ok((rec, df))
}

/// The named fields of a document record from a legacy entry.
fn fill_record(rd: &Reader, y: &Map<String, Value>, rec: &mut [u8]) -> Result<()> {
    let (c, ix) = (rd.cv, rd.ix);
    let flag = |k: &str| i64::from(y.get(k).and_then(Value::as_bool).unwrap_or(false));
    let int = |k: &str| y.get(k).and_then(Value::as_i64).unwrap_or(0);
    let rt = y.get("rt").and_then(Value::as_object);
    let rt_int = |k: &str| rt.and_then(|m| m.get(k)).and_then(Value::as_i64);
    c.p(
        rec,
        "used",
        i64::from(y.get("used").and_then(Value::as_bool).unwrap_or(true)),
    )?;
    c.p(rec, "mgrp", flag("mgrp"))?;
    c.p(
        rec,
        "skip",
        rt_int("skip_raw").unwrap_or_else(|| flag("scan_skip")),
    )?;
    for (field, key) in [
        ("rx", "freq_hz"),
        ("tx", "tx_freq_hz"),
        ("rpt_freq", "rpt_freq_raw"),
        ("dg_id_rx", "dg_id_rx"),
        ("dg_id_tx", "dg_id_tx"),
        ("dnr", "dnr"),
        ("nb", "nb"),
    ] {
        c.p(rec, field, int(key))?;
    }
    for n in ["att", "sdx", "tuner"] {
        c.p(rec, n, flag(n))?;
    }
    for (field, key) in [
        ("mode", "mode"),
        ("direction", "rpt"),
        ("tone_mode", "tone"),
        ("ipo", "ipo"),
        ("ctcss_enc", "ctcss_hz"),
    ] {
        if let Some(v) = y.get(key) {
            c.p(rec, field, to_raw(c.dr_field(field)?, v)?)?;
        }
    }
    if let Some(v) = rt.and_then(|m| m.get("ctcss_dec_hz")) {
        c.p(rec, "ctcss_dec", to_raw(c.dr_field("ctcss_dec")?, v)?)?;
    }
    let dcs = match y.get("dcs") {
        Some(Value::String(s)) => ix
            .enum_code("ftx1.dcs", s)
            .ok_or_else(|| bad(format!("dcs {s:?} is not in enum ftx1.dcs")))?,
        Some(v) => v.as_i64().unwrap_or(0),
        None => 0,
    };
    c.p(rec, "dcs_low", dcs & 0xFF)?;
    c.p(rec, "dcs_high", dcs >> 8)?;
    let narrow = y.get("narrow");
    for (key, field) in [
        ("ssb", "ssb_nar"),
        ("cw", "cw_nar"),
        ("rtty", "rtty_nar"),
        ("data", "pkt_nar"),
        ("digi", "digi_nar"),
    ] {
        let on = narrow
            .and_then(|n| n.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        c.p(rec, field, i64::from(on))?;
    }
    for k in &rd.rules.vendor_flags {
        let on = rt.and_then(|m| m.get(k)).and_then(Value::as_bool) == Some(true);
        c.p(rec, k, i64::from(on))?;
    }
    for k in &rd.rules.vendor_ints {
        let key = rd.rules.vendor_key.get(k).unwrap_or(k);
        c.p(rec, k, rt_int(key).unwrap_or(0))?;
    }
    let text = |rec: &mut [u8], field: &str, t: &str| -> Result<()> {
        let f = c.dr_field(field)?;
        let mut b: Vec<u8> = t.encode_utf16().flat_map(u16::to_le_bytes).collect();
        if b.len() > f.size {
            return Err(bad(format!(
                "{field} {t:?} is longer than {} characters",
                f.size / 2
            )));
        }
        b.resize(f.size, 0);
        rec[f.offset..f.offset + f.size].copy_from_slice(&b);
        Ok(())
    };
    text(
        rec,
        "name",
        y.get("name").and_then(Value::as_str).unwrap_or_default(),
    )?;
    text(
        rec,
        "comment",
        rt.and_then(|m| m.get("comment"))
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------- document side

/// The slot an entry of a channel list describes: its `slot`, else the position its `number` label names.
fn entry_slot(g: &Geo, e: &Map<String, Value>, limit: usize) -> Result<usize> {
    let slot = if let Some(n) = e.get("slot").and_then(Value::as_u64) {
        n as usize
    } else if let Some(label) = e.get("number").and_then(Value::as_str) {
        g.cats
            .iter()
            .flat_map(|c| (0..c.count).map(move |i| (c, i)))
            .find(|(c, i)| crate::format::ftx1_image::slot_label(&c.name, *i) == label)
            .map(|(c, i)| c.first_slot + i)
            .ok_or_else(|| bad(format!("no slot is labelled {label:?}")))?
    } else {
        return Err(bad("an entry needs a slot or a number"));
    };
    if slot >= limit {
        return Err(bad(format!("slot {slot} is outside the 0..{limit} slots")));
    }
    Ok(slot)
}

/// The document records, their filter records, the VFO records, the programmer's PMG records and the lists of
/// the settings copy that are radio entries.
fn write_documents(doc: &Value, vs: &Value, rd: &Reader, buf: &mut [u8]) -> Result<()> {
    let (g, k) = (&rd.g, &rd.k);
    // blank first, then what the document says
    let zero = vec![0u8; k.dr];
    for slot in 0..k.nslot {
        put(buf, g.slot_off(k, slot)?, &zero)?;
    }
    let fzero = vec![0u8; k.fr];
    for i in 0..k.df_count {
        put(buf, g.rs("df")? + i * k.fr, &fzero)?;
    }
    for i in 0..k.vfo_count {
        put(buf, g.off("vfo")? + i * k.dr, &zero)?;
    }
    for (first, count, rec) in runs(vs, "unused_slot_records", "first_slot", k.dr, k.nslot)? {
        for slot in first..first + count {
            put(buf, g.slot_off(k, slot)?, &rec)?;
        }
    }
    for (first, count, rec) in runs(vs, "unused_filter_records", "first_index", k.fr, k.df_count)? {
        for i in first..first + count {
            put(buf, g.rs("df")? + i * k.fr, &rec)?;
        }
    }
    for (first, count, rec) in runs(vs, "unused_vfo_records", "first_index", k.dr, k.vfo_count)? {
        for i in first..first + count {
            put(buf, g.off("vfo")? + i * k.dr, &rec)?;
        }
    }

    // channels
    let by_slot: HashMap<usize, &Value> = list(vs, "channels")
        .iter()
        .filter_map(|e| Some((e.get("slot")?.as_u64()? as usize, e)))
        .collect();
    for path in DOC_LISTS {
        for e in list(doc, path) {
            let r = entry(e, path)?;
            let slot = entry_slot(g, r, k.nslot)?;
            let inv = rd.to_rt(r, Some(slot), false)?;
            let y = apply_vendor(inv, by_slot.get(&slot).copied(), r);
            let with_df = slot < k.df_home;
            let (rec, df) = record_from(rd, &y, with_df)?;
            put(buf, g.slot_off(k, slot)?, &rec)?;
            if let Some(df) = df {
                put(buf, g.rs("df")? + slot * k.fr, &df)?;
            }
        }
    }
    // HOME
    let by_band: HashMap<&str, &Value> = list(vs, "home")
        .iter()
        .filter_map(|e| Some((e.get("band")?.as_str()?, e)))
        .collect();
    for (pos, e) in list(doc, "home").iter().enumerate() {
        let r = entry(e, "home")?;
        let idx = r
            .get("index")
            .and_then(Value::as_u64)
            .map_or(pos, |n| n as usize);
        if idx >= k.home_count {
            return Err(bad(format!(
                "home entry {idx} is outside the {} entries",
                k.home_count
            )));
        }
        let band = r.get("band").and_then(Value::as_str).unwrap_or_default();
        let inv = rd.to_rt(r, None, true)?;
        let y = apply_vendor(inv, by_band.get(band).copied(), r);
        let (rec, df) = record_from(rd, &y, true)?;
        put(buf, g.off("home")? + idx * k.dr, &rec)?;
        if let Some(df) = df {
            put(buf, g.rs("df")? + (k.df_home + idx) * k.fr, &df)?;
        }
    }
    // the VFO records
    for e in list(vs, "vfo") {
        let y = entry(e, "vfo")?;
        let i = uint(e, "index", "vfo")?;
        if i >= k.vfo_count {
            return Err(bad(format!(
                "vfo entry {i} is outside the {} entries",
                k.vfo_count
            )));
        }
        put(buf, g.off("vfo")? + i * k.dr, &record_from(rd, y, false)?.0)?;
    }
    // the programmer's own PMG records
    for e in list(vs, "blocks_rs.pmg") {
        let y = entry(e, "blocks_rs.pmg")?;
        let i = uint(e, "index", "blocks_rs.pmg")?;
        if i >= k.pmg_count {
            return Err(bad(format!(
                "pmg entry {i} is outside the {} entries",
                k.pmg_count
            )));
        }
        let (rec, df) = record_from(rd, y, true)?;
        put(buf, g.rs("pmg")? + i * k.dr, &rec)?;
        if let Some(df) = df {
            put(buf, g.rs("pmg_df")? + i * k.fr, &df)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------- image side

/// Radio entries (89 bytes) of a list into the counted block that starts at `off`.
fn put_entries(
    rd: &Reader,
    buf: &mut [u8],
    entries: &[Value],
    off: usize,
    n: usize,
    what: &str,
) -> Result<()> {
    for (pos, e) in entries.iter().enumerate() {
        let r = entry(e, what)?;
        let i = r
            .get("index")
            .and_then(Value::as_u64)
            .map_or(pos, |n| n as usize);
        if i >= n {
            return Err(bad(format!("{what}: entry {i} is outside the {n} entries")));
        }
        put(buf, off + i * rd.k.cr, &rd.radio_record(r)?)?;
    }
    Ok(())
}

fn bits(v: Option<&Value>) -> BTreeSet<usize> {
    crate::format::ftx1_image::bits_of(v.cloned())
}

fn write_image(doc: &Value, vs: &Value, rd: &Reader, buf: &mut [u8]) -> Result<()> {
    let (g, k) = (&rd.g, &rd.k);
    // channel slots of the image: blank, the listed runs, then the entries
    let blank = vec![0xFFu8; k.cr];
    for slot in 0..k.nimg {
        put(buf, g.img_slot_off(k, slot)?, &blank)?;
    }
    for (first, count, rec) in runs(vs, "image.unused_slot_records", "first_slot", k.cr, k.nimg)? {
        for slot in first..first + count {
            put(buf, g.img_slot_off(k, slot)?, &rec)?;
        }
    }
    let extra = |key: &str| bits(get_path(vs, &format!("image.mem_ch_info.extra_bits.{key}")));
    let (mut used, mut skip, mut mgrp) = (extra("used"), extra("scan_skip"), extra("mgrp"));
    let image_entries = list(vs, "image.channels")
        .iter()
        .chain(list(doc, "special.wx"));
    for e in image_entries {
        let r = entry(e, "image channel")?;
        let slot = entry_slot(g, r, k.nimg)?;
        put(buf, g.img_slot_off(k, slot)?, &rd.radio_record(r)?)?;
        let on = |key: &str, default: bool| r.get(key).and_then(Value::as_bool).unwrap_or(default);
        if on("used", true) {
            used.insert(slot);
        }
        if on("scan_skip", false) {
            skip.insert(slot);
        }
        if on("mgrp", false) {
            mgrp.insert(slot);
        }
    }
    let as_list = |s: &BTreeSet<usize>| Value::Array(s.iter().map(|&b| Value::from(b)).collect());
    let mut info = Map::new();
    info.insert("used".into(), as_list(&used));
    info.insert("scan_skip".into(), as_list(&skip));
    info.insert("mgrp".into(), as_list(&mgrp));
    if let Some(m) = doc.get("memory_info") {
        info.insert("memory_info".into(), m.clone());
    }
    // rule derived_bitmaps_follow_slots: a slot without a channel has no bit in a derived bitmap
    let at = g.image("mem_ch_info")?;
    let derived = {
        let record = buf
            .get(at..)
            .ok_or_else(|| Error::Document("the image ends before MEM-CH INFO".into()))?;
        crate::format::ftx1_image::derived_for_slots(
            record,
            walker::At::new(at, "ftx1_rt.image.mem_ch_info"),
            get_path(vs, "image.mem_ch_info.derived_bits"),
            get_path(vs, "image.mem_ch_info.extra_bits"),
            |s| s < k.nimg && used.contains(&s),
        )?
    };
    set_path(&mut info, DERIVED_PATH, derived);
    walker::encode_record(INFO, &Value::Object(info), buf, at, EncodeOptions::KEEP)?;
    // HOME of the image
    put_entries(
        rd,
        buf,
        list(vs, "image.home"),
        g.image("home")?,
        k.home_count,
        "image.home",
    )?;

    // the record areas of the image
    let bs = g.image("band_stack")?;
    for key in ["vfo_a", "vfo_b"] {
        let (off, n) = rd.counted(bs, &format!("ftx1.band_stack.{key}"))?;
        put_entries(
            rd,
            buf,
            list(doc, &format!("band_stack.{key}")),
            off,
            n,
            key,
        )?;
    }
    let (off, _) = rd.counted(g.image("pmg")?, "ftx1.pmg.channels")?;
    put_entries(rd, buf, list(doc, "pmg"), off, k.pmg_count, "pmg")?;
    let (off, _) = rd.counted(g.image("qmb")?, "ftx1.qmb.channels")?;
    put_entries(rd, buf, list(doc, "qmb"), off, k.qmb_count, "qmb")?;
    let (off, n) = rd.counted(g.image("vfo")?, "ftx1.vfo.work_channels")?;
    put_entries(rd, buf, list(doc, "vfo"), off, n, "vfo")?;
    let (off, n) = rd.counted(g.image_of_record("ftx1.status")?, "ftx1.status.band_memory")?;
    put_entries(
        rd,
        buf,
        list(doc, "other.status_band_memory"),
        off,
        n,
        "status_band_memory",
    )?;
    // the copies in the RadioSpecific structure
    put_entries(
        rd,
        buf,
        list(vs, "blocks_rs.qmb"),
        g.rs("qmb")?,
        k.qmb_count,
        "blocks_rs.qmb",
    )?;
    let (off, n) = rd.counted(g.rs("vfo")?, "ftx1.vfo.work_channels")?;
    put_entries(rd, buf, list(vs, "blocks_rs.vfo"), off, n, "blocks_rs.vfo")?;
    let (off, n) = rd.counted(g.rs("status")?, "ftx1.status.band_memory")?;
    put_entries(
        rd,
        buf,
        list(vs, "blocks_rs.status_band_memory"),
        off,
        n,
        "blocks_rs.status_band_memory",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_keys_are_the_ones_the_spec_lists() {
        assert_eq!(
            SECTIONS.to_vec(),
            crate::format::spec_template_keys("ftx1_rt")
        );
    }
    use crate::format::ftx1_image;

    /// A blank document of the layout: marker and 0xFF image slots, everything else zero.
    fn blank(layout: &str) -> Vec<u8> {
        let g = Geo::new(spec().unwrap(), layout).unwrap();
        let mut b = vec![0u8; g.total];
        b[g.o_marker..g.o_marker + g.marker_len].copy_from_slice(b"READIMAGE");
        for c in ftx1_image::categories(layout).unwrap() {
            let a = g.o_img + c.offset;
            b[a..a + c.count * 89].fill(0xFF);
        }
        b
    }

    fn export_of(bytes: &[u8], mode: ExportMode) -> Value {
        crate::parse(bytes)
            .unwrap()
            .export(ExportOptions {
                mode,
                country: Some(4),
            })
            .unwrap()
    }

    fn lossless(bytes: &[u8]) -> Value {
        export_of(bytes, ExportMode::Lossless)
    }

    #[test]
    fn derived_bits_of_the_image_follow_its_slots() {
        // rule derived_bitmaps_follow_slots: no image slot has a channel, so only the extra bits survive
        let bytes = blank("new");
        let mut doc = lossless(&bytes);
        doc["vendor"]["rtsystems"]["image"]["mem_ch_info"] = json!({
            "derived_bits": {"mag_all": [3, 5], "mag_vhf": [3]},
            "extra_bits": {"mag_all": [7]},
        });
        let built = import(&doc, None, None).unwrap();
        let back = lossless(&built);
        let info = &back["vendor"]["rtsystems"]["image"]["mem_ch_info"];
        assert_eq!(info["derived_bits"]["mag_all"], json!([]));
        assert_eq!(info["derived_bits"]["mag_vhf"], json!([]));
        assert_eq!(info["extra_bits"]["mag_all"], json!([7]));
        // the stale bit is kept by a rebuild and by an import of the document, with the file as template or without
        assert!(crate::parse(&built).unwrap().build().unwrap() == built);
        assert!(import(&back, Some(&built), None).unwrap() == built);
        assert!(import(&back, None, None).unwrap() == built);
    }

    #[test]
    fn blank_documents_of_both_layouts_round_trip() {
        for layout in ["old", "new"] {
            let bytes = blank(layout);
            let doc = lossless(&bytes);
            assert!(import(&doc, None, None).unwrap() == bytes, "{layout}");
            assert!(crate::parse(&bytes).unwrap().build().unwrap() == bytes);
            // a plain document, with the file as template and without
            let plain = export_of(&bytes, ExportMode::Plain);
            assert!(import(&plain, Some(&bytes), None).unwrap() == bytes);
            assert!(import(&plain, None, None).unwrap() == bytes);
        }
    }

    #[test]
    fn the_country_comes_from_the_user_else_the_document_else_the_import_is_refused() {
        let bytes = blank("new");
        let mut doc = lossless(&bytes);
        doc["vendor"]["rtsystems"]["conversion"] = Value::Null;
        assert!(matches!(
            import(&doc, None, None),
            Err(Error::MissingCountry(m)) if m.contains("RadioCountry")
        ));
        assert!(import(&doc, None, Some(1)).unwrap() == bytes);
        // the user's country wins over the recorded one
        assert!(import(&lossless(&bytes), None, Some(2)).is_ok());
    }

    #[test]
    fn a_header_that_changed_is_rebuilt_with_its_checksum() {
        let bytes = blank("new");
        let mut doc = lossless(&bytes);
        doc["vendor"]["rtsystems"]["header"]["radio_name"] = json!("Yaesu FTX-X");
        let out = import(&doc, None, None).unwrap();
        assert_eq!(&out[1..12], b"Yaesu FTX-X");
        let sum = out[..93].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(out[93], sum);
        // a damaged rebuild.header_b64 is ignored, a missing header is refused
        let mut doc = lossless(&bytes);
        doc["vendor"]["rtsystems"]["rebuild"]["header_b64"] = json!("!!not base64!!");
        assert!(import(&doc, None, None).unwrap() == bytes);
        doc["vendor"]["rtsystems"]
            .as_object_mut()
            .unwrap()
            .remove("header");
        assert!(import(&doc, None, None).is_err());
    }

    #[test]
    fn document_errors_name_what_is_wrong() {
        let bytes = blank("new");
        let base = lossless(&bytes);
        let broken = |f: &dyn Fn(&mut Value)| {
            let mut d = base.clone();
            f(&mut d);
            import(&d, None, None).unwrap_err().to_string()
        };
        assert!(broken(&|d| d["layout"] = Value::Null).contains("no layout"));
        assert!(broken(&|d| d["layout"] = json!("nope")).contains("layout"));
        assert!(broken(&|d| d["source"]["image_state"] = json!("SHORT")).contains("9 ASCII"));
        assert!(
            broken(&|d| d["vendor"]["rtsystems"]["container"]["total_size"] = json!(10))
                .contains("total_size")
        );
        assert!(broken(&|d| d["vendor"]["rtsystems"]["unknown_hex"] =
            json!([{"offset": 559_459, "length": 5, "zero": true}]))
        .contains("outside the file"));
        assert!(broken(&|d| d["vendor"]["rtsystems"]["unknown_hex"] =
            json!([{"offset": 0, "length": 2, "unknown_hex": "00"}]))
        .contains("exactly length"));
        // a non-list unknown_hex is refused like in every other builder
        assert!(
            broken(&|d| d["vendor"]["rtsystems"]["unknown_hex"] = json!(5))
                .contains("must be a list")
        );
        // runs that reach beyond the last slot / index of their kind are refused, not folded onto the last record
        for (path, first_key) in [
            ("unused_slot_records", "first_slot"),
            ("unused_filter_records", "first_index"),
            ("unused_vfo_records", "first_index"),
            ("image.unused_slot_records", "first_slot"),
        ] {
            let mut keys = path.split('.');
            let (a, b) = (keys.next().unwrap(), keys.next());
            let run = |v: &Value| match b {
                Some(b) => v["vendor"]["rtsystems"][a][b][0].clone(),
                None => v["vendor"]["rtsystems"][a][0].clone(),
            };
            let record_hex = run(&base)["record_hex"].clone();
            assert!(record_hex.is_string(), "{path}: the blank file lists a run");
            let msg = broken(&|d| {
                let r = json!({first_key: 0, "count": 5000, "record_hex": record_hex});
                match b {
                    Some(b) => d["vendor"]["rtsystems"][a][b] = json!([r]),
                    None => d["vendor"]["rtsystems"][a] = json!([r]),
                }
            });
            assert!(msg.contains("beyond"), "{path}: {msg}");
        }
        assert!(
            broken(&|d| d["vendor"]["rtsystems"]["unused_slot_records"] =
                json!([{"first_slot": 0, "count": 1, "record_hex": "00"}]))
            .contains("record_hex")
        );
        assert!(
            broken(&|d| d["vendor"]["rtsystems"]["unused_slot_records"] =
                json!([{"count": 1, "record_hex": "00"}]))
            .contains("record_hex")
        );
        assert!(broken(&|d| d["channels"] = json!([5])).contains("an entry must be an object"));
        assert!(broken(&|d| d["channels"] = json!([{"used": true}])).contains("slot or a number"));
        assert!(broken(&|d| d["channels"] = json!([{"slot": 5000}])).contains("outside"));
        assert!(broken(&|d| d["channels"] = json!([{"number": "no such"}])).contains("no slot"));
        assert!(broken(&|d| d["home"][0]["index"] = json!(9)).contains("home entry 9"));
        assert!(broken(&|d| d["pmg"][0]["index"] = json!(9)).contains("pmg: entry 9"));
        assert!(
            broken(&|d| d["vendor"]["rtsystems"]["vfo"] = json!([{"index": 99}]))
                .contains("vfo entry 99")
        );
        assert!(
            broken(&|d| d["vendor"]["rtsystems"]["blocks_rs"]["pmg"] = json!([{"index": 99}]))
                .contains("pmg entry 99")
        );
    }

    #[test]
    fn a_template_must_be_json_or_an_rt_file() {
        let bytes = blank("new");
        let doc = lossless(&bytes);
        assert!(import(&doc, Some(b"{ not json"), None).is_err());
        assert!(import(&doc, Some(&[0u8; 7]), None).is_err());
        let image = vec![0u8; 129_011];
        assert!(import(&doc, Some(&image), None).is_err());
        // a template of the other layout supplies the document sections but not the bytes
        let old = blank("old");
        let plain = export_of(&bytes, ExportMode::Plain);
        assert!(import(&plain, Some(&old), None).is_ok());
        // the document must be an object
        assert!(import(&json!([1]), Some(&bytes), Some(4)).is_err());
    }

    #[test]
    fn a_document_without_the_vendor_section_is_merged_with_the_template_and_clamped() {
        let bytes = blank("new");
        let mut doc = lossless(&bytes);
        doc.as_object_mut().unwrap().remove("vendor");
        doc.as_object_mut().unwrap().remove("source");
        doc.as_object_mut().unwrap().remove("settings");
        let tpl = serde_json::to_vec(&lossless(&bytes)).unwrap();
        assert!(import(&doc, Some(&tpl), Some(4)).unwrap() == bytes);
        // the contour position below the lowest the RT program lists is raised (rule rt_filter_limits)
        let mut c = doc.clone();
        c["channels"] = json!([
            {"modes": {"SSB": {"cont_hz": 10, "notch_hz": 5000}, "CW": {"cont_hz": 0, "notch_hz": 10}}},
            {"modes": {"SSB": {"cont_hz": 10, "notch_hz": 3200}}}
        ]);
        let notes = filter_limit_notes(&c).unwrap();
        assert_eq!(
            notes,
            vec![
                "SSB cont_hz 10 Hz is outside the list of RT, written as 50 Hz (2 entries)",
                "SSB notch_hz 5000 Hz is outside the list of RT, written as 3200 Hz (1 entry)",
            ]
        );
        // a document with the section has no notes
        assert!(filter_limit_notes(&lossless(&bytes)).unwrap().is_empty());
    }

    #[test]
    fn deltas_merge_remove_and_replace() {
        let mut y = json!({"a": 1, "b": {"c": 1, "d": 2}, "gone": 3, "x": 5});
        apply_delta(
            &mut y,
            &json!({"b": {"c": 2, "e": {"f": null, "g": 1}}, "gone": null, "x": {"n": null, "m": 1}, "new": [1]}),
        );
        assert_eq!(
            y,
            json!({"a": 1, "b": {"c": 2, "d": 2, "e": {"g": 1}}, "x": {"m": 1}, "new": [1]})
        );
        let mut s = json!(3);
        apply_delta(&mut s, &json!({"a": 1}));
        assert_eq!(s, json!(3));
    }

    #[test]
    fn vendor_entries_apply_rt_values_comment_residual_and_matching_overrides() {
        let radio = object(json!({"slot": 1, "freq_hz": 1}));
        let digest = walker::radio_digest(&radio);
        let inv =
            object(json!({"name": "A", "rpt": "SIMP", "rt": {"tx_power": 1}, "unknown_hex": "01"}));
        let ve = json!({
            "slot": 1,
            "rt": {"bank": 255, "tx_power": null},
            "comment": "hi",
            "residual": {"unknown_hex": null},
            "radio_digest": digest,
            "overrides": {"rpt": "-", "rt": {"offset": 7}},
        });
        let y = apply_vendor(inv.clone(), Some(&ve), &radio);
        assert_eq!(
            Value::Object(y),
            json!({"name": "A", "rpt": "-", "rt": {"bank": 255, "offset": 7, "comment": "hi"}})
        );
        // a stale digest drops the overrides, the RT-only values stay
        let stale = object(json!({"slot": 1, "freq_hz": 2}));
        let y = apply_vendor(inv.clone(), Some(&ve), &stale);
        assert_eq!(y["rpt"], json!("SIMP"));
        assert_eq!(y["rt"], json!({"bank": 255, "comment": "hi"}));
        // an override that removes the whole rt object
        let ve = json!({"radio_digest": digest, "overrides": {"rt": null}});
        assert!(!apply_vendor(inv.clone(), Some(&ve), &radio).contains_key("rt"));
        // no vendor entry: the conversion stands
        assert_eq!(apply_vendor(inv.clone(), None, &radio), inv);
    }
}
