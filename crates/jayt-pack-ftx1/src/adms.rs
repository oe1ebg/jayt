//! Format `ftx1_adms`: the ADMS-19 `.FTX-1` file, a .NET BinaryFormatter stream around the FTX-1 radio image. The
//! grammar of the stream is in [`crate::nrbf`]; the image goes to the image code at its offset in the file, the facts
//! of the container and the comments dictionary become `vendor.adms19`. The rules are those of the core library's
//! module of the same name, without a template.
//!
//! What lives in code, not in the dictionary: the names of the members the document needs, the container kind label
//! and the text of the lossless `rebuild.note`.

use base64::Engine;
use rigpack_codec::format::walker::{get_path, set_path, sha256_hex};
use rigpack_codec::{Decoded, Detected, Error, Parsed, Result, Secrets};
use serde_json::{json, Map, Value};

use crate::image;
use crate::nrbf::{
    chain, comment_items, read_stream, write_prefix, write_trailer, Params, Stream, COMMENT_KEYS,
    IMAGE,
};
use crate::spec::pack_spec;

pub(crate) const FORMAT: &str = "ftx1_adms";
/// Container kind label of `vendor.adms19.container.kind`.
const KIND: &str = "NRBF (.NET BinaryFormatter)";
/// Text of `vendor.adms19.rebuild.note`.
const REBUILD_NOTE: &str = "raw container bytes around the image; reused verbatim by the builder while the container fields above are unchanged";

/// The library names that the check rule `adms_library` knows.
pub(crate) fn known_libraries() -> Vec<&'static str> {
    pack_spec()
        .check_rule("adms_library")
        .and_then(|r| r.params.get("known"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// A container is detected by its library record: the name at its place starts with the assembly name of the first
/// known library. A file shorter than the smallest container is still one (a truncated one), and `check` ends on the
/// fatal rule `adms_declared_length`.
pub(crate) fn detect(bytes: &[u8]) -> Option<Detected> {
    let f = pack_spec().format(FORMAT)?;
    let layout = f.layouts.first()?;
    let known = known_libraries();
    let known = known.first()?;
    // the version part of the name is `check`'s business
    let assembly = known.split(',').next().unwrap_or(known);
    let at = chain(&[
        "ftx1_adms.prefix.library",
        "ftx1_adms.library_record.library_name",
    ])
    .ok()?;
    // NRBF string: 7-bit length prefix (one byte for names below 128 characters), then the text
    let &len = bytes.get(at)?;
    if len & 0x80 != 0 {
        return None;
    }
    let text = bytes.get(at + 1..at + 1 + usize::from(len))?;
    if !text.starts_with(assembly.as_bytes()) {
        return None;
    }
    let mut d = Detected::new(FORMAT, &layout.name, f.radio.clone(), bytes.len());
    d.pack = crate::PACK_ID.to_owned();
    if bytes.len() < layout.size {
        d.notes.push(format!(
            "{} bytes, the smallest container has {}",
            bytes.len(),
            layout.size
        ));
    }
    Some(d)
}

/// `{length, null_runs, text}` of one comments array, and the number of non-empty texts.
fn comments_doc(items: &[Option<String>]) -> (Value, usize) {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < items.len() {
        if items[i].is_none() {
            let start = i;
            while i < items.len() && items[i].is_none() {
                i += 1;
            }
            runs.push(json!([start, i - start]));
        } else {
            i += 1;
        }
    }
    let mut text = Map::new();
    for (i, t) in items.iter().enumerate() {
        if let Some(t) = t.as_ref().filter(|t| !t.is_empty()) {
            text.insert(i.to_string(), t.clone().into());
        }
    }
    let n = text.len();
    (
        json!({"length": items.len(), "null_runs": runs, "text": text}),
        n,
    )
}

/// `vendor.adms19.container`: the facts of the stream.
fn container_doc(st: &Stream, img_off: usize, img_len: usize) -> Value {
    json!({
        "kind": KIND,
        "stream": {"root_id": st.root_id, "header_id": st.header_id, "major": st.major, "minor": st.minor},
        "library": st.library,
        "root_class": st.root_class,
        "memory_usage": st.memory_usage,
        "comments_dictionary": {"version": st.dict_version, "hash_size": st.hash_size},
        "image_offset": img_off,
        "image_length": img_len,
    })
}

/// `vendor.adms19.comments` and the number of non-empty comment texts.
fn comments_section(st: &Stream, at: usize) -> Result<(Map<String, Value>, usize)> {
    let mut comments = Map::new();
    let mut non_empty = 0;
    for key in COMMENT_KEYS {
        let (d, n) = comments_doc(&comment_items(st, key, at)?);
        non_empty += n;
        comments.insert(key.into(), d);
    }
    Ok((comments, non_empty))
}

/// Parse a file detected as `ftx1_adms`.
pub(crate) fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let st = read_stream(bytes)?;
    let (img_off, img_len) = st
        .image
        .ok_or_else(|| Error::parse(bytes.len(), IMAGE, "the stream holds no radio image"))?;
    let img = image::document(&bytes[img_off..img_off + img_len], FORMAT, img_off)?;

    let mut doc = img.doc;
    doc.insert("radio".into(), detected.radio.clone().into());
    doc.insert("model_code".into(), st.model_code.clone().into());
    doc.insert("layout".into(), img.layout.clone().into());
    doc.insert(
        "source".into(),
        json!({"format": FORMAT, "file": {"size": bytes.len(), "sha256": sha256_hex(bytes)}}),
    );
    set_path(
        &mut doc,
        "vendor.adms19.container",
        container_doc(&st, img_off, img_len),
    );
    let (comments, non_empty) = comments_section(&st, img_off + img_len)?;
    set_path(&mut doc, "vendor.adms19.comments", Value::Object(comments));

    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let rebuild = json!({
        "nrbf_prefix_b64": b64(&bytes[..img_off]),
        "nrbf_trailer_b64": b64(&bytes[img_off + img_len..]),
        "note": REBUILD_NOTE,
    });
    let info = json!({
        "format": FORMAT, "radio": detected.radio, "layout": img.layout, "model_code": st.model_code,
        "file_size": bytes.len(), "image_offset": img_off, "image_length": img_len,
        "slots_used": img.slots, "home_count": img.home_count, "comments_non_empty": non_empty,
    });
    Ok(
        Parsed::new(detected.clone(), bytes.to_vec()).with_decoded(Decoded {
            plain: Value::Object(doc),
            lossless_extra: vec![("vendor.adms19.rebuild".into(), rebuild)],
            info,
            secrets: Secrets::new(),
        }),
    )
}

// ------------------------------------------------------------------------------------------------------- build

fn need<'a>(doc: &'a Value, path: &str) -> Result<&'a Value> {
    get_path(doc, path).ok_or_else(|| {
        Error::Document(format!(
            "the document has no {path} and no template supplies the container"
        ))
    })
}

fn need_int(doc: &Value, path: &str) -> Result<i64> {
    need(doc, path)?
        .as_i64()
        .ok_or_else(|| Error::Document(format!("{path} must be an integer")))
}

fn need_str<'a>(doc: &'a Value, path: &str) -> Result<&'a str> {
    need(doc, path)?
        .as_str()
        .ok_or_else(|| Error::Document(format!("{path} must be text")))
}

fn need_i32(doc: &Value, path: &str) -> Result<i32> {
    i32::try_from(need_int(doc, path)?)
        .map_err(|_| Error::Document(format!("{path} does not fit 32 bits")))
}

/// The items of one comments array from its document form `{length, null_runs, text}`.
fn items_of(c: &Value, key: &str) -> Result<Vec<Option<String>>> {
    let bad = |m: &str| Error::Document(format!("vendor.adms19.comments.{key}: {m}"));
    let len = c
        .get("length")
        .and_then(Value::as_u64)
        .ok_or_else(|| bad("no length"))? as usize;
    let mut items: Vec<Option<String>> = vec![Some(String::new()); len];
    for run in c
        .get("null_runs")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        let (Some(start), Some(n)) = (
            run.get(0).and_then(Value::as_u64),
            run.get(1).and_then(Value::as_u64),
        ) else {
            return Err(bad("a null run is [start, count]"));
        };
        let (start, n) = (start as usize, n as usize);
        items
            .get_mut(start..start.saturating_add(n))
            .ok_or_else(|| bad("a null run is outside the array"))?
            .fill(None);
    }
    if let Some(text) = c.get("text").and_then(Value::as_object) {
        for (k, v) in text {
            let idx: usize = k.parse().map_err(|_| bad("text keys are item numbers"))?;
            let t = v.as_str().ok_or_else(|| bad("a comment must be text"))?;
            match items.get_mut(idx) {
                Some(slot @ Some(_)) => *slot = Some(t.to_owned()),
                Some(None) => return Err(bad("a comment is set on a null item")),
                None => return Err(bad("a comment is outside the array")),
            }
        }
    }
    Ok(items)
}

/// The container bytes of a document around an image of `image_len` bytes: `(prefix, trailer)`. The raw bytes of
/// `vendor.adms19.rebuild` are reused verbatim while they still describe the document; otherwise the container is
/// written from the facts of `vendor.adms19.container`, `vendor.adms19.comments` and `model_code`.
fn container_bytes(doc: &Value, image_len: usize) -> Result<(Vec<u8>, Vec<u8>)> {
    if let Some(r) = get_path(doc, "vendor.adms19.rebuild") {
        let decode = |k: &str| {
            r.get(k)
                .and_then(Value::as_str)
                .and_then(|t| base64::engine::general_purpose::STANDARD.decode(t).ok())
        };
        if let (Some(prefix), Some(trailer)) =
            (decode("nrbf_prefix_b64"), decode("nrbf_trailer_b64"))
        {
            if describes(doc, &prefix, &trailer, image_len) {
                return Ok((prefix, trailer));
            }
        }
    }
    let p = Params {
        root_id: need_i32(doc, "vendor.adms19.container.stream.root_id")?,
        header_id: need_i32(doc, "vendor.adms19.container.stream.header_id")?,
        major: need_i32(doc, "vendor.adms19.container.stream.major")?,
        minor: need_i32(doc, "vendor.adms19.container.stream.minor")?,
        library: need_str(doc, "vendor.adms19.container.library")?,
        root_class: need_str(doc, "vendor.adms19.container.root_class")?,
        model_code: doc
            .get("model_code")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Document("the document has no model_code".into()))?,
        memory_usage: u32::try_from(need_int(doc, "vendor.adms19.container.memory_usage")?)
            .map_err(|_| Error::Document("memory_usage does not fit 32 bits".into()))?,
        version: need_i32(doc, "vendor.adms19.container.comments_dictionary.version")?,
        hash_size: need_i32(doc, "vendor.adms19.container.comments_dictionary.hash_size")?,
    };
    let mut comments = [Vec::new(), Vec::new()];
    for (slot, key) in comments.iter_mut().zip(COMMENT_KEYS) {
        *slot = items_of(need(doc, &format!("vendor.adms19.comments.{key}"))?, key)?;
    }
    Ok((write_prefix(&p, image_len)?, write_trailer(&p, &comments)))
}

/// Whether the raw container bytes `prefix`/`trailer` still describe `doc`: the container facts, the model code and
/// the comments that parsing them gives equal the document's (`image_offset` and `image_length` are derived and not
/// compared).
fn describes(doc: &Value, prefix: &[u8], trailer: &[u8], image_len: usize) -> bool {
    let mut probe = prefix.to_vec();
    probe.resize(prefix.len() + image_len, 0);
    probe.extend(trailer);
    let Ok(st) = read_stream(&probe) else {
        return false;
    };
    // bytes after MessageEnd (a file with trailing bytes) stay in the raw trailer, `check` reports them
    if st.image != Some((prefix.len(), image_len)) || st.end > probe.len() {
        return false;
    }
    let Ok((comments, _)) = comments_section(&st, probe.len()) else {
        return false;
    };
    let strip = |mut v: Value| {
        if let Some(m) = v.as_object_mut() {
            m.remove("image_offset");
            m.remove("image_length");
        }
        v
    };
    let want = |p: &str| get_path(doc, p).cloned();
    want("vendor.adms19.container").map(strip)
        == Some(strip(container_doc(&st, prefix.len(), image_len)))
        && want("vendor.adms19.comments") == Some(Value::Object(comments))
        && doc.get("model_code").and_then(Value::as_str) == Some(st.model_code.as_str())
}

/// What a template file supplies to an import: its lossless document (the vendor-only parts) and its radio image (the
/// bytes the document does not list).
pub(crate) struct Template {
    pub doc: Option<Value>,
    pub image: Option<Vec<u8>>,
}

/// A refusal of the template: not a file of the FTX-1 pack, or not a kind the import accepts.
pub(crate) fn template_error(e: impl std::fmt::Display) -> Error {
    Error::Document(format!("the template: {e}"))
}

/// Read a template: a lossless radio document, an ADMS-19 file, or a bare FTX-1 image (rule `import_merge`,
/// `template_kinds`). A file of another radio, another format or another size is a document error.
pub(crate) fn template_of(bytes: &[u8]) -> Result<Template> {
    if let Some(doc) = rigpack_codec::yaml::sniff_document(bytes) {
        return Ok(Template {
            doc: Some(doc.map_err(template_error)?),
            image: None,
        });
    }
    let detected = crate::detect(bytes).map_err(template_error)?;
    match detected.format.as_str() {
        FORMAT => {
            let doc = crate::parse(bytes).map_err(template_error)?.export(
                rigpack_codec::ExportOptions {
                    mode: rigpack_codec::ExportMode::Lossless,
                },
            )?;
            let (off, len) = read_stream(bytes)?
                .image
                .ok_or_else(|| Error::parse(bytes.len(), IMAGE, "the stream holds no image"))?;
            Ok(Template {
                doc: Some(doc),
                image: Some(bytes[off..off + len].to_vec()),
            })
        }
        image::FORMAT => Ok(Template {
            doc: None,
            image: Some(bytes.to_vec()),
        }),
        other => Err(Error::Document(format!(
            "a {other} file cannot be the template of an FTX-1 import"
        ))),
    }
}

/// The keys that rule `import_merge` lists for `format` (`template_keys`).
pub(crate) fn rule_keys(format: &str) -> Result<Vec<String>> {
    let keys = &crate::normalise::params("import_merge")?["template_keys"];
    // the image import shares the merge of the ADMS-19 import
    let entry = match keys.get(format) {
        Some(Value::Array(_)) => &keys[format],
        _ => &keys[FORMAT],
    };
    entry
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .ok_or_else(|| Error::Spec(format!("import_merge has no template_keys for {format}")))
}

/// The document with the keys of rule `import_merge` it lacks filled in from the template document: a key the document
/// has is never replaced.
pub(crate) fn merge_template(doc: &Value, tpl: Option<&Template>) -> Result<Value> {
    let mut merged = doc.clone();
    if let (Some(t), Some(m)) = (tpl.and_then(|t| t.doc.as_ref()), merged.as_object_mut()) {
        for key in rule_keys(FORMAT)? {
            if get_path(doc, &key).is_none() {
                if let Some(v) = get_path(t, &key) {
                    set_path(m, &key, v.clone());
                }
            }
        }
    }
    Ok(merged)
}

/// Build an ADMS-19 file from a radio document (R9 import): the image from the image code, the container from
/// [`container_bytes`]. `template` is the bytes of a template file or document (keys the document lacks and image
/// bytes it does not list come from it).
pub(crate) fn encode(doc: &Value, template: Option<&[u8]>) -> Result<Vec<u8>> {
    let tpl = template.map(template_of).transpose()?;
    let merged = merge_template(doc, tpl.as_ref())?;
    let image = image::encode(&merged, tpl.as_ref().and_then(|t| t.image.as_deref()))?;
    build_file(&merged, &image)
}

/// The file bytes of a complete document and its image.
pub(crate) fn build_file(doc: &Value, image: &[u8]) -> Result<Vec<u8>> {
    let (mut out, trailer) = container_bytes(doc, image.len())?;
    out.extend_from_slice(image);
    out.extend(trailer);
    Ok(out)
}
