//! Build side of `ftx1_sd` (R9 import and build): a radio document to a microSD MEM LIST or MENU file, the inverse of
//! [`super::parse`]. The assembly rules are data (`ftx1_sd_body` `assembly`, the regions with `copy_of`, the `ftx1_sd`
//! `codec`); what lives in code is named where used.
//!
//! * [`import`] builds from a document (plus an optional template): the length field of a MENU file is **always** the
//!   required value `00 00 10 63` (docs/SAFETY.md "microSD MENU files"); when the source held another value the
//!   builder says so in a note.
//! * [`build`] re-encodes a parse: the lossless document of the file goes through the same encoder and every value of
//!   the file is kept, the length field and the prefix included (a parse followed by a build never repairs, rule of
//!   `sd_menu_length_field`).
//! * The banner is always the canonical one; the reader stays lenient.

use super::*;
use crate::document::ExportMode;

#[cfg(test)]
#[path = "build_tests.rs"]
mod tests;

/// A built file and the notes of the builder (things it changed or defaulted that the caller should know).
#[derive(Debug, Clone)]
pub struct Built {
    pub bytes: Vec<u8>,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Build from a document: the safe values win (canonical length field).
    Import,
    /// Re-encode a parse: the values of the file are kept.
    Rebuild,
}

/// What a template supplies: its lossless document, its radio image, its plain body (an SD file) and its kind.
struct Tpl {
    doc: Option<Value>,
    image: Option<Vec<u8>>,
    plain: Option<Vec<u8>>,
    layout: Option<String>,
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

fn template_of(codec: &Codec, s: &'static Spec, bytes: &[u8]) -> Result<Tpl> {
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
        let doc: Value = serde_json::from_slice(bytes)
            .map_err(|e| doc_err(format!("the template is not a JSON document: {e}")))?;
        let layout = kind_layout_of_doc(&doc).map(str::to_owned);
        return Ok(Tpl {
            doc: Some(doc),
            image: None,
            plain: None,
            layout,
        });
    }
    if crate::detect(bytes)?.format == FORMAT {
        let parsed = crate::parse(bytes)?;
        let doc = parsed.export(crate::ExportOptions {
            mode: ExportMode::Lossless,
            country: None,
        })?;
        let layout = kind_layout_of_doc(&doc)
            .ok_or_else(|| doc_err("the template file has no vendor.sd_* section"))?;
        let plain = codec.decrypt(&bytes[codec.banner_size..]);
        let image = image_from_body(s, layout, &plain)?;
        return Ok(Tpl {
            doc: Some(doc),
            image: Some(image),
            plain: Some(plain),
            layout: Some(layout.to_owned()),
        });
    }
    let t = super::super::ftx1_adms::template_of(bytes)?;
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
        .or_else(|| {
            let has = |k: &str| doc.get(k).is_some();
            if has("settings") || has("qmb") {
                Some("menu".into())
            } else if has("channels") || has("home") || has("pmg") {
                Some("memlist".into())
            } else {
                None
            }
        })
        .ok_or_else(|| {
            doc_err("the document does not say whether it is a MEM LIST or a MENU file")
        })?;
    codec
        .kinds
        .iter()
        .find(|k| k.layout == layout)
        .ok_or_else(|| Error::Spec(format!("{FORMAT}: no kind {layout}")))
}

/// Keys of `vendor.sd_*` that a template of the same kind supplies when the document lacks them (merge rule of the
/// SD import, SPEC R9 "template").
const MERGED: [&str; 8] = [
    "container",
    "prefix_hex",
    "tail",
    "pad",
    "mem_ch_info",
    "unused_slot_records",
    "settings_raw",
    "function_raw",
];

fn merge(doc: &Value, vk: &str, tpl: Option<&Tpl>) -> Value {
    let mut merged = doc.clone();
    if let (Some(t), Some(m)) = (tpl.and_then(|t| t.doc.as_ref()), merged.as_object_mut()) {
        for key in MERGED {
            let path = format!("vendor.{vk}.{key}");
            if walker::get_path(doc, &path).is_none() {
                if let Some(v) = walker::get_path(t, &path) {
                    walker::set_path(m, &path, v.clone());
                }
            }
        }
    }
    merged
}

fn assembly(s: &'static Spec, path: &str) -> Result<&'static Value> {
    s.format(BODY)
        .map(|f| &f.assembly)
        .and_then(|a| a.pointer(path))
        .ok_or_else(|| Error::Spec(format!("{BODY}.assembly{path} missing")))
}

fn assembly_hex(s: &'static Spec, path: &str) -> Result<Vec<u8>> {
    assembly(s, path)?
        .as_str()
        .and_then(walker::from_hex)
        .ok_or_else(|| Error::Spec(format!("{BODY}.assembly{path} is not hex")))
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

/// Copy every region of `layout` that has `copy_of` from the image into the plain body.
fn copy_blocks(s: &'static Spec, layout: &str, image: &[u8], body: &mut [u8]) -> Result<()> {
    for r in copies(s, layout) {
        let src = region(s, r.copy_of.as_deref().unwrap_or_default())?;
        let from = image
            .get(src.offset..src.offset + r.size)
            .ok_or_else(|| Error::Spec(format!("{}: copy does not fit the image", r.key)))?;
        body.get_mut(r.offset..r.offset + r.size)
            .ok_or_else(|| Error::parse(r.offset, &r.key, "the body ends inside the region"))?
            .copy_from_slice(from);
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------- image

fn image_size(s: &'static Spec) -> Result<usize> {
    Ok(s.format(IMAGE)
        .and_then(|f| f.layout(IMAGE_LAYOUT))
        .ok_or_else(|| Error::Spec(format!("{IMAGE} has no layout {IMAGE_LAYOUT}")))?
        .size)
}

/// Write the `unknown_hex` ranges of the document into the image (the inverse of the listing of the parse).
fn apply_unknown(doc: &Value, image: &mut [u8]) -> Result<()> {
    let Some(list) = doc.get("unknown_hex") else {
        return Ok(());
    };
    let list = list
        .as_array()
        .ok_or_else(|| doc_err("unknown_hex must be a list"))?;
    for (i, e) in list.iter().enumerate() {
        let at = |what: &str| doc_err(format!("unknown_hex[{i}]: {what}"));
        let off = e
            .get("offset")
            .and_then(Value::as_u64)
            .ok_or_else(|| at("no offset"))? as usize;
        let len = e
            .get("length")
            .and_then(Value::as_u64)
            .ok_or_else(|| at("no length"))? as usize;
        let dst = image
            .get_mut(off..off.saturating_add(len))
            .ok_or_else(|| at("the range is outside the image"))?;
        if e.get("zero").and_then(Value::as_bool) == Some(true) {
            dst.fill(0);
        } else {
            let bytes = e
                .get("unknown_hex")
                .and_then(Value::as_str)
                .and_then(walker::from_hex)
                .filter(|b| b.len() == len)
                .ok_or_else(|| at("needs zero or unknown_hex of exactly length bytes"))?;
            dst.copy_from_slice(&bytes);
        }
    }
    Ok(())
}

/// One list of channel records inside a block (PMG of a MEM LIST, QMB of a MENU): the inverse of the lists of
/// `memlist_sections` / `menu_sections`. Entries are matched by `index` (else by position); without a template all
/// must be there.
fn encode_list(
    s: &'static Spec,
    doc: &Value,
    path: &str,
    region_key: &str,
    list_key: &str,
    image: &mut [u8],
    strict: bool,
) -> Result<()> {
    let reg = region(s, region_key)?;
    let list = field_of(s, list_key)?;
    let rec = s.record(CHANNEL).map_or(89, |r| r.size);
    let known = ftx1_image_keys()?;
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
                super::super::ftx1_image::check_entry_keys(e, &known, "")?;
                super::super::ftx1_image::encode_entry(e, dst, strict)?;
            }
            None if strict => return Err(doc_err(format!("{path} has no entry {i}"))),
            None => {}
        }
    }
    Ok(())
}

fn ftx1_image_keys() -> Result<BTreeSet<String>> {
    super::super::ftx1_image::entry_keys()
}

/// The fields outside the menu and the channel lists that the copied blocks hold (document keys below `other.`): the
/// inverse of [`other_section`].
fn encode_other(
    s: &'static Spec,
    layout: &str,
    doc: &Value,
    image: &mut [u8],
    strict: bool,
) -> Result<()> {
    let plans = walker::plans()?;
    for r in copies(s, layout) {
        let Some(rk) = r.record.as_deref().filter(|_| r.count.is_none()) else {
            continue;
        };
        let io = region(s, r.copy_of.as_deref().unwrap_or_default())?.offset;
        for f in plans.fields(rk) {
            let Some(key) = f.doc_key.as_deref().filter(|k| k.starts_with("other.")) else {
                continue;
            };
            if f.kind != "decoded" || f.ty == "record" {
                continue;
            }
            match walker::get_path(doc, key) {
                Some(v) => walker::encode_field(f, v, image, io)?,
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
    let items = menu::ftx1_items()?;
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

fn memlist_image(s: &'static Spec, doc: &Value, base: Option<&[u8]>) -> Result<Vec<u8>> {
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
    let mut image = super::super::ftx1_image::encode(&shim, base)?;
    let strict = base.is_none();
    encode_list(
        s,
        doc,
        "pmg",
        &format!("{IMAGE}.pmg"),
        "ftx1.pmg.channels",
        &mut image,
        strict,
    )?;
    encode_other(s, "memlist", doc, &mut image, strict)?;
    Ok(image)
}

fn menu_image(s: &'static Spec, doc: &Value, base: Option<&[u8]>) -> Result<Vec<u8>> {
    let size = image_size(s)?;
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
    apply_unknown(doc, &mut image)?;
    encode_list(
        s,
        doc,
        "qmb",
        &format!("{IMAGE}.qmb"),
        "ftx1.qmb.channels",
        &mut image,
        strict,
    )?;
    encode_other(s, "menu", doc, &mut image, strict)?;
    encode_settings(doc, "sd_menu", &mut image, strict)?;
    Ok(image)
}

// -------------------------------------------------------------------------------------------------- body

fn put_header(s: &'static Spec, body: &mut [u8], key: &str, value: &[u8]) -> Result<()> {
    let f = field_of(s, &format!("{BODY}.header.{key}"))?;
    let h = region(s, &format!("{BODY}.header"))?;
    let at = h.offset + f.offset;
    body.get_mut(at..at + f.size)
        .filter(|d| d.len() == value.len())
        .ok_or_else(|| Error::Spec(format!("{BODY}.header.{key}: size mismatch")))?
        .copy_from_slice(value);
    Ok(())
}

/// The plain body of a file of `kind` from the merged document and the image.
#[allow(clippy::too_many_arguments)]
fn assemble(
    s: &'static Spec,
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
    put_header(s, &mut body, "body_type", &kind.body_type.to_le_bytes())?;
    let version = walker::get_path(doc, &format!("vendor.{vk}.container.version"))
        .and_then(Value::as_u64)
        .map_or(Ok(codec.version), u32::try_from)
        .map_err(|_| doc_err("container.version is out of range"))?;
    put_header(s, &mut body, "version", &version.to_le_bytes())?;
    let reserved = hex_of(doc, &format!("vendor.{vk}.container.reserved_hex"), 8)?
        .unwrap_or(assembly_hex(s, "/header/reserved_hex")?);
    put_header(s, &mut body, "reserved", &reserved)?;
    copy_blocks(s, &kind.layout, image, &mut body)?;

    let slot = |key: &str| region(s, &format!("{BODY}.{key}"));
    if kind.layout == "memlist" {
        let pad = slot("pad")?;
        let bytes = match walker::get_path(doc, "vendor.sd_memlist.pad") {
            Some(v) => bytes_of_sd(v, pad.size, "vendor.sd_memlist.pad")?,
            None => assembly_hex(s, "/memlist/pad_fill_hex")?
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
    let word_at = assembly(s, "/menu/prefix/model_word_image_offset")?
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
            let f = assembly_hex(s, "/menu/prefix/fallback_hex")?;
            notes.push(format!(
                "no model word available: the prefix is the fallback {}",
                walker::hex(&f)
            ));
            f
        }
    };
    body[prefix.offset..prefix.offset + prefix.size].copy_from_slice(&chosen);

    let lf = slot("length_field")?;
    let required = assembly_hex(s, "/menu/length_field/value_hex")?;
    let written = match mode {
        Mode::Rebuild => hex_of(doc, "vendor.sd_menu.length_field_hex", lf.size)?
            .unwrap_or_else(|| required.clone()),
        Mode::Import => {
            // the value the source held: the document's, else the template file's, else the template image's
            let add = region(s, &format!("{BODY}.add"))?;
            let img_add = region(s, &format!("{IMAGE}.add"))?;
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
                        copy_blocks(s, "memlist", b, &mut m).map(|_| m).ok()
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

fn compose(doc: &Value, template: Option<&[u8]>, mode: Mode) -> Result<Built> {
    let s = spec()?;
    let codec = Codec::load(s)?;
    if let Some(r) = doc.get("radio").and_then(Value::as_str) {
        if r != "FTX-1" {
            return Err(doc_err(format!(
                "a {FORMAT} file is for the FTX-1, the document is for {r}"
            )));
        }
    }
    let tpl = template.map(|t| template_of(&codec, s, t)).transpose()?;
    let kind = kind_of(&codec, doc, tpl.as_ref())?.clone();
    let vk = format!("sd_{}", kind.layout);
    let same_kind = tpl.as_ref().and_then(|t| t.layout.as_deref()) == Some(kind.layout.as_str());
    let merged = merge(
        doc,
        &vk,
        tpl.as_ref().filter(|_| same_kind && mode == Mode::Import),
    );
    let base = tpl.as_ref().and_then(|t| t.image.as_deref());
    let image = if kind.layout == "memlist" {
        memlist_image(s, &merged, base)?
    } else {
        menu_image(s, &merged, base)?
    };
    let mut notes = Vec::new();
    let plain = assemble(
        s,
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

/// Build a microSD file from a radio document (R9 import) with the notes of the builder. `template` is the bytes of a
/// template file (SD, ADMS-19, bare image) or a lossless document.
pub fn import_noted(doc: &Value, template: Option<&[u8]>) -> Result<Built> {
    compose(doc, template, Mode::Import)
}

/// Build a microSD file from a radio document (R9 import).
pub fn import(doc: &Value, template: Option<&[u8]>) -> Result<Vec<u8>> {
    import_noted(doc, template).map(|b| b.bytes)
}

/// Build the file back from a parse (R8: parse then build is byte-identical): the lossless document of the parse goes
/// through the same encoder, keeping the file's length field and prefix.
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
