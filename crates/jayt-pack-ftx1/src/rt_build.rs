//! Build and import of the RT Systems FTX-1 document `ftx1_rt` (the inverse of the reader in [`super`]), ported from the
//! builder of the earlier core library onto the kit's codec.
//!
//! The file is built in three passes over one buffer.
//!
//! 1. Whatever needs no conversion: the `unknown_hex` ranges, the image-state marker, the header (rebuilt from its fields
//!    and the checksum rule, or the verbatim `rebuild.header_b64` while the header fields still say the same), the common
//!    data, and the settings (the menu items of the settings copy and of the image through [`crate::menu`], the `other.*`
//!    fields through the field codec).
//! 2. The conversion, with the repeater shifts of the settings just written: every channel of the document lists
//!    (`channels`, `pms`, `special.five_mhz`, `special.emg`, `home`) goes radio entry -> legacy entry -> document record
//!    plus filter record, with the RT-only values of `vendor.rtsystems.channels[]` / `home[]` applied on top (`rt`,
//!    `comment`, `residual`; `overrides` only while the `radio_digest` of the radio entry still matches).
//! 3. The image side: the image's own channels and bitmaps from `vendor.rtsystems.image`, the weather channels, the
//!    record areas (`band_stack`, `pmg`, `qmb`, `vfo`, `other.status_band_memory`) and the RT copies in `blocks_rs`.
//!
//! The stored copies (settings, `other.*` fields, the program's copies of the record areas) are written one by one from
//! the document and its vendor part; neither copy is overwritten with the other and no copy function of the kit is used.
//!
//! The pack has no template and no built-in defaults (rule `template_free`): a template, a document without a
//! `vendor.rtsystems` section, a document without a recorded country, and a document that lacks a part the builder
//! needs (the layout, the image state, the header, a menu item with neither its value nor its raw entry, the `other.*`
//! fields, `home`, the record areas, `image.home`, `blocks_rs.pmg` / `qmb` / `vfo`) are refused with an error that says
//! what is missing. The optional parts are not checked: without them the builder writes zero bytes (the common data
//! `vendor.rtsystems.common`, the VFO records of `vendor.rtsystems.vfo`, the `unknown_hex` ranges, the runs of unused
//! records, the fill of the image's extra area) or an empty list (`channels`, `pms`, `special.*`, `image.channels`: no
//! channel; unused image slots are 0xFF), and the RT-only values of `vendor.rtsystems.channels[]` / `home[]` are left
//! out.
//!
//! Without a template the fixed-size lists have no source: a document with no HOME, an empty or short HOME, or without
//! a whole PMG, QMB, VFO or band stack section is refused with a message that names it, and a document that has such a
//! section in part is built with one note for the section that names the missing entries (owner decisions of
//! 2026-12-30; see [`missing_entries`]).
//!
//! Rule `rt_filter_limits` clamps the contour and notch positions of the entries of a document; the import returns
//! its notes through `Format::import_with_notes` (kit finding K7, closed).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use base64::Engine;
use rigpack_codec::format::walker::{
    apply_unknown_hex, from_hex, get_path, get_path_mut, set_path, EncodeOptions,
};
use rigpack_codec::{Document, Error, Parsed, Result};
use serde_json::{json, Map, Value};

use super::{codec, decode_doc, object, radio_digest, residual, Geo, Reader, DR, FORMAT, FR, K};
use crate::image::{self, bits_of, derived_for_slots, DERIVED_PATH, MEM_CH_INFO};
use crate::menu;
use crate::normalise;
use crate::spec::pack_spec;

const RT: &str = "vendor.rtsystems";
/// Lists of the radio document whose entries are channels of the document records.
const DOC_LISTS: [&str; 4] = ["channels", "pms", "special.five_mhz", "special.emg"];

// ---------------------------------------------------------------------------------------------------- small helpers

fn bad(what: impl Into<String>) -> Error {
    Error::Document(what.into())
}

fn put(buf: &mut [u8], off: usize, bytes: &[u8]) -> Result<()> {
    buf.get_mut(off..off.saturating_add(bytes.len()))
        .ok_or_else(|| bad(format!("a record at offset {off} lies outside the file")))?
        .copy_from_slice(bytes);
    Ok(())
}

/// An optional list: absent or null is empty, anything else that is not an array is a document error.
fn list<'a>(doc: &'a Value, path: &str) -> Result<&'a [Value]> {
    match get_path(doc, path) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(a.as_slice()),
        Some(_) => Err(bad(format!("{path} must be a list"))),
    }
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
fn vendor_runs(
    v: &Value,
    path: &str,
    first_key: &str,
    size: usize,
    limit: usize,
) -> Result<Vec<(usize, usize, Vec<u8>)>> {
    list(v, path)?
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

// ---------------------------------------------------------------------------------------------------- rt_filter_limits

/// Rule `rt_filter_limits`: clamp the contour and notch positions of the entries of the lists to the values the RT
/// program lists; the notes say what changed. Every list, limit and text comes from the embedded spec.
pub(crate) fn clamp_limits(doc: &mut Value) -> Result<Vec<String>> {
    let p = normalise::params("rt_filter_limits")?;
    let text = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default();
    let mut changes: BTreeMap<(String, String, i64, i64), (usize, String)> = BTreeMap::new();
    let paths: Vec<&str> = p["lists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    for path in paths {
        let Some(Value::Array(entries)) = get_path_mut(doc, path) else {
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
#[cfg(test)]
pub(crate) fn filter_limit_notes(doc: &Value) -> Result<Vec<String>> {
    if get_path(doc, RT).is_some() {
        return Ok(Vec::new());
    }
    clamp_limits(&mut doc.clone())
}

// ---------------------------------------------------------------------------------------------------- entry points

// ---------------------------------------------------------------------------------------------------- template

struct Template {
    doc: Option<Value>,
    file: Option<Vec<u8>>,
}

impl Template {
    /// A lossless RT document or an RT file (rule `import_merge`, `template_kinds`); a file of another radio, another
    /// format or another size is a document error.
    fn read(bytes: Option<&[u8]>, country: i64) -> Result<Template> {
        let Some(bytes) = bytes else {
            return Ok(Template {
                doc: None,
                file: None,
            });
        };
        if let Some(doc) = rigpack_codec::yaml::sniff_document(bytes) {
            return Ok(Template {
                doc: Some(doc.map_err(crate::adms::template_error)?),
                file: None,
            });
        }
        let detected = crate::detect(bytes).map_err(crate::adms::template_error)?;
        if detected.format != FORMAT {
            return Err(bad(format!(
                "a {} file cannot be the template of an RT Systems FTX-1 import",
                detected.format
            )));
        }
        // the document of the template is made under the country of the import: the derived values of its entries (and
        // so the digests of the RT-only values) are those of that country
        let doc = crate::options::in_country(Some(country), || crate::parse(bytes))
            .map_err(crate::adms::template_error)?
            .export(rigpack_codec::ExportOptions {
                mode: rigpack_codec::ExportMode::Lossless,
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

/// Fill what the document lacks from the template document (the keys of rule `import_merge` for `ftx1_rt`, `source.
/// image_state`, and the keys of `vendor.rtsystems` as the rule says), and record the country.
fn merge(doc: &mut Value, tpl: &Template, country: i64, has_vendor: bool) -> Result<()> {
    let tdoc = tpl.doc.as_ref();
    if tdoc.is_none() && !has_vendor {
        return Err(bad(
            "the document has no vendor.rtsystems section: name an RT file or a lossless RT document as the template that supplies the container",
        ));
    }
    let m = doc
        .as_object_mut()
        .ok_or_else(|| bad("the document must be a JSON object"))?;
    if let Some(t) = tdoc {
        for key in crate::adms::rule_keys(FORMAT)? {
            if !m.contains_key(&key) {
                if let Some(v) = t.get(&key) {
                    m.insert(key.clone(), v.clone());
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

/// Build an RT Systems FTX-1 file from a radio document (the import of the format) with the notes of the builder.
///
/// `template` is the bytes of an RT file or of a lossless RT document: it supplies what the document lacks (rule
/// `import_merge`) and the bytes the document does not describe. A document without a `vendor.rtsystems` section is
/// clamped by rule `rt_filter_limits` first (the notes say what changed). `country` is the RadioCountry the user
/// names; it wins over the one the caller's document records (rule `rt_country`); the country of the template does not
/// count, and without any the import is refused.
pub(crate) fn import_noted(
    document: &Document,
    template: Option<&[u8]>,
    country: Option<i64>,
) -> Result<(Vec<u8>, Vec<String>)> {
    let mut doc = document.clone();
    let country = country
        .or_else(|| get_path(&doc, "vendor.rtsystems.conversion.radio_country").and_then(Value::as_i64))
        .ok_or_else(|| {
            bad("missing-country: the document does not record the RadioCountry of its conversion (vendor.rtsystems.conversion.radio_country); name it with the option country")
        })?;
    let tpl = Template::read(template, country)?;
    let has_vendor = get_path(&doc, RT).is_some();
    let mut notes = if has_vendor {
        Vec::new()
    } else {
        clamp_limits(&mut doc)?
    };
    // without a template nothing supplies the fixed-size lists: see `missing_entries`
    if template.is_none() {
        notes.extend(missing_entries(&doc)?);
    }
    merge(&mut doc, &tpl, country, has_vendor)?;
    let layout = doc
        .get("layout")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("the document names no layout"))?
        .to_owned();
    // the template file is the byte base only when its layout equals the document's
    let base = tpl
        .file
        .filter(|f| crate::detect(f).is_ok_and(|d| d.format == FORMAT && d.layout == layout));
    build_doc(&doc, &layout, base, country).map(|bytes| (bytes, notes))
}

/// The fixed-size lists of an RT document that an import without a template must find in the document, in sections:
/// the name of the section in a message, and its lists (table key of the spec, path in the document).
const FIXED_SECTIONS: [(&str, &[(&str, &str)]); 5] = [
    ("HOME", &[("ftx1.home", "home")]),
    ("PMG", &[("ftx1.pmg", "pmg")]),
    ("QMB", &[("ftx1.qmb", "qmb")]),
    ("VFO", &[("ftx1.vfo", "vfo")]),
    (
        "band stack",
        &[
            ("ftx1.band_stack.vfo_a", "band_stack.vfo_a"),
            ("ftx1.band_stack.vfo_b", "band_stack.vfo_b"),
        ],
    ),
];

/// The indexes `0..size` that no entry of the list at `path` of `doc` has (an entry without `index` has its position).
fn missing_indexes(doc: &Value, path: &str, size: usize) -> Result<Vec<usize>> {
    let mut present = BTreeSet::new();
    for (pos, e) in list(doc, path)?.iter().enumerate() {
        present.insert(
            e.get("index")
                .and_then(Value::as_u64)
                .map_or(pos, |n| n as usize),
        );
    }
    Ok((0..size).filter(|i| !present.contains(i)).collect())
}

/// An import without a template has nothing that supplies the fixed-size lists the document lacks. Whole HOME missing
/// or short, or a whole PMG, QMB, VFO or band stack section missing, is refused with a message that names it. When only
/// some entries of one of the other sections are missing the import goes on, and one note per section names them (the
/// builder writes zero bytes for them). The sizes are the `min_live` of the tables of the spec.
fn missing_entries(doc: &Value) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    for (section, lists) in FIXED_SECTIONS {
        let mut parts = Vec::new();
        let mut whole = false;
        for (key, path) in lists {
            let size = pack_spec()
                .table(key)
                .and_then(|t| t.min_live)
                .ok_or_else(|| bad(format!("the spec has no fixed size for the table {key}")))?;
            let missing = missing_indexes(doc, path, size)?;
            if missing.len() == size {
                whole = true;
            } else if !missing.is_empty() {
                let names: Vec<String> = missing.iter().map(ToString::to_string).collect();
                parts.push(format!("{path}: {}", names.join(", ")));
            }
            if section == "HOME" && !missing.is_empty() {
                return Err(bad(format!(
                    "HOME: the document lacks {} of the {size} HOME entries (index {}); an import without a template has no default for them: name an RT file or a lossless RT document as the template",
                    missing.len(),
                    missing
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
        }
        if whole {
            return Err(bad(format!(
                "{section}: the document has no {section} section (list {}); an import without a template has no default for it: name an RT file or a lossless RT document as the template",
                lists.iter().map(|(_, p)| *p).collect::<Vec<_>>().join(", ")
            )));
        }
        if !parts.is_empty() {
            notes.push(format!(
                "{section}: the document lacks entries ({}); the builder writes zero bytes for them",
                parts.join("; ")
            ));
        }
    }
    Ok(notes)
}

/// Build the file back from a parse: the lossless document of the parse goes through the builder, with the values of
/// the file as they are (no clamping).
pub(crate) fn build(parsed: &Parsed) -> Result<Vec<u8>> {
    let d = parsed
        .decoded()
        .ok_or(Error::Unsupported("build of this format"))?;
    let mut doc = d.plain.clone();
    for (path, value) in &d.lossless_extra {
        if let Some(m) = doc.as_object_mut() {
            set_path(m, path, value.clone());
        }
    }
    let country = get_path(&doc, "vendor.rtsystems.conversion.radio_country")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("the file records no RadioCountry"))?;
    let layout = doc
        .get("layout")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("the document names no layout"))?
        .to_owned();
    build_doc(&doc, &layout, None, country)
}

// ---------------------------------------------------------------------------------------------------- the builder

fn build_doc(doc: &Value, layout: &str, base: Option<Vec<u8>>, country: i64) -> Result<Vec<u8>> {
    let s = pack_spec();
    let vs =
        get_path(doc, RT).ok_or_else(|| bad("the document has no vendor.rtsystems section"))?;
    let known = s
        .format(FORMAT)
        .is_some_and(|f| f.layouts.iter().any(|l| l.name == layout));
    if !known {
        return Err(bad(format!("{layout:?} is not a layout of {FORMAT}")));
    }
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
    if total > g0.total.saturating_mul(4) {
        return Err(bad(format!(
            "container.total_size {total} is far above the {} bytes of layout {layout}",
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
        let f = u8::try_from(f).map_err(|_| {
            bad(format!(
                "container.image_extra_fill {f} is not a byte value (0 to 255)"
            ))
        })?;
        buf[g0.o_extra..g0.o_extra + g0.extra_size].fill(f);
    }
    apply_unknown_hex(&mut buf, vs.get("unknown_hex"), 0)?;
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
    codec().encode_record(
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
    codec().encode_record("ftx1_rt.header", doc, &mut h, 0, EncodeOptions::STRICT)?;
    let sum = h[..k.hdr - 1].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    h[k.hdr - 1] = sum;
    Ok(h)
}

/// The settings copy and the image copy: menu items (`settings.*`, `settings_raw`, `function_raw`, `settings_image`,
/// `fields_image`) and the `other.*` fields. Each copy is written from its own source; neither is taken from the other
/// unless the document says nothing about the image copy.
fn write_settings(doc: &Value, vs: &Value, rd: &Reader, buf: &mut [u8]) -> Result<()> {
    let g = &rd.g;
    for m in menu::items()? {
        let (rw, iw) = (m.rt_width(), m.stored_len());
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
        if copy.is_none() {
            return Err(bad(format!(
                "the document has no value for the menu item {}: neither the item nor its raw entry",
                m.doc_key
            )));
        }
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
        codec().encode_field(f, v, buf, *base)?;
        if let Some((fi, bi)) = im_loc.get(dk) {
            let name = rd.vendor_name(&f.key)?;
            let iv = vs
                .get("fields_image")
                .and_then(|o| o.get(&name))
                .unwrap_or(v);
            codec().encode_field(fi, iv, buf, *bi)?;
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
    let digest_ok =
        ve.get("radio_digest").and_then(Value::as_str) == Some(radio_digest(radio).as_str());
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
        let mut df = codec().encode_doc(FR, &d, Some(&dres))?;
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
    let c = rd.cv;
    let flag = |k: &str| i64::from(y.get(k).and_then(Value::as_bool).unwrap_or(false));
    let int = |k: &str| y.get(k).and_then(Value::as_i64).unwrap_or(0);
    let rt = y.get("rt").and_then(Value::as_object);
    let rt_int = |k: &str| rt.and_then(|m| m.get(k)).and_then(Value::as_i64);
    let raw_of = |field: &str, v: &Value| -> Result<i64> {
        let n = codec().to_raw(c.dr_field(field)?, v)?;
        i64::try_from(n).map_err(|_| bad(format!("{field}: {v} does not fit")))
    };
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
            c.p(rec, field, raw_of(field, v)?)?;
        }
    }
    if let Some(v) = rt.and_then(|m| m.get("ctcss_dec_hz")) {
        c.p(rec, "ctcss_dec", raw_of("ctcss_dec", v)?)?;
    }
    let dcs = match y.get("dcs") {
        Some(Value::String(s)) => {
            rd.s.enum_code("ftx1.dcs", s)
                .ok_or_else(|| bad(format!("dcs {s:?} is not in enum ftx1.dcs")))?
        }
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
            .find(|(c, i)| image::slot_label(&c.name, *i) == label)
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
    for (first, count, rec) in vendor_runs(vs, "unused_slot_records", "first_slot", k.dr, k.nslot)?
    {
        for slot in first..first + count {
            put(buf, g.slot_off(k, slot)?, &rec)?;
        }
    }
    for (first, count, rec) in
        vendor_runs(vs, "unused_filter_records", "first_index", k.fr, k.df_count)?
    {
        for i in first..first + count {
            put(buf, g.rs("df")? + i * k.fr, &rec)?;
        }
    }
    for (first, count, rec) in
        vendor_runs(vs, "unused_vfo_records", "first_index", k.dr, k.vfo_count)?
    {
        for i in first..first + count {
            put(buf, g.off("vfo")? + i * k.dr, &rec)?;
        }
    }

    // channels
    let by_slot: HashMap<usize, &Value> = list(vs, "channels")?
        .iter()
        .filter_map(|e| Some((e.get("slot")?.as_u64()? as usize, e)))
        .collect();
    for path in DOC_LISTS {
        for e in list(doc, path)? {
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
    let by_band: HashMap<&str, &Value> = list(vs, "home")?
        .iter()
        .filter_map(|e| Some((e.get("band")?.as_str()?, e)))
        .collect();
    for (pos, e) in list(doc, "home")?.iter().enumerate() {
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
    for e in list(vs, "vfo")? {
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
    let pmg = list(vs, "blocks_rs.pmg")?;
    for e in pmg {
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

/// Like [`put_entries`] for the list at `path` of `doc`. An entry the list lacks keeps the bytes the buffer has (the
/// template's, or zero).
fn put_all(
    rd: &Reader,
    buf: &mut [u8],
    doc: &Value,
    path: &str,
    off: usize,
    n: usize,
    what: &str,
) -> Result<()> {
    put_entries(rd, buf, list(doc, path)?, off, n, what)
}

fn bits(v: Option<&Value>) -> BTreeSet<usize> {
    bits_of(v.cloned())
}

fn write_image(doc: &Value, vs: &Value, rd: &Reader, buf: &mut [u8]) -> Result<()> {
    let (g, k) = (&rd.g, &rd.k);
    // channel slots of the image: blank, the listed runs, then the entries
    let blank = vec![0xFFu8; k.cr];
    for slot in 0..k.nimg {
        put(buf, g.img_slot_off(k, slot)?, &blank)?;
    }
    for (first, count, rec) in
        vendor_runs(vs, "image.unused_slot_records", "first_slot", k.cr, k.nimg)?
    {
        for slot in first..first + count {
            put(buf, g.img_slot_off(k, slot)?, &rec)?;
        }
    }
    let extra = |key: &str| bits(get_path(vs, &format!("image.mem_ch_info.extra_bits.{key}")));
    let (mut used, mut skip, mut mgrp) = (extra("used"), extra("scan_skip"), extra("mgrp"));
    let image_entries = list(vs, "image.channels")?
        .iter()
        .chain(list(doc, "special.wx")?);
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
    let derived = derived_for_slots(
        get_path(vs, "image.mem_ch_info.derived_bits"),
        get_path(vs, "image.mem_ch_info.extra_bits"),
        |s| s < k.nimg && used.contains(&s),
    )?;
    set_path(&mut info, DERIVED_PATH, derived);
    codec().encode_record(
        MEM_CH_INFO,
        &Value::Object(info),
        buf,
        at,
        EncodeOptions::KEEP,
    )?;
    // HOME of the image
    put_all(
        rd,
        buf,
        vs,
        "image.home",
        g.image("home")?,
        k.home_count,
        "image.home",
    )?;

    // the record areas of the image
    let bs = g.image("band_stack")?;
    for key in ["vfo_a", "vfo_b"] {
        let (off, n) = rd.counted(bs, &format!("ftx1.band_stack.{key}"))?;
        put_all(rd, buf, doc, &format!("band_stack.{key}"), off, n, key)?;
    }
    let (off, _) = rd.counted(g.image("pmg")?, "ftx1.pmg.channels")?;
    put_all(rd, buf, doc, "pmg", off, k.pmg_count, "pmg")?;
    let (off, _) = rd.counted(g.image("qmb")?, "ftx1.qmb.channels")?;
    put_all(rd, buf, doc, "qmb", off, k.qmb_count, "qmb")?;
    let (off, n) = rd.counted(g.image("vfo")?, "ftx1.vfo.work_channels")?;
    put_all(rd, buf, doc, "vfo", off, n, "vfo")?;
    let (off, n) = rd.counted(g.image_of_record("ftx1.status")?, "ftx1.status.band_memory")?;
    put_all(
        rd,
        buf,
        doc,
        "other.status_band_memory",
        off,
        n,
        "status_band_memory",
    )?;
    // the copies in the RadioSpecific structure
    put_all(
        rd,
        buf,
        vs,
        "blocks_rs.qmb",
        g.rs("qmb")?,
        k.qmb_count,
        "blocks_rs.qmb",
    )?;
    let (off, n) = rd.counted(g.rs("vfo")?, "ftx1.vfo.work_channels")?;
    put_all(rd, buf, vs, "blocks_rs.vfo", off, n, "blocks_rs.vfo")?;
    let (off, n) = rd.counted(g.rs("status")?, "ftx1.status.band_memory")?;
    put_all(
        rd,
        buf,
        vs,
        "blocks_rs.status_band_memory",
        off,
        n,
        "blocks_rs.status_band_memory",
    )?;
    Ok(())
}
