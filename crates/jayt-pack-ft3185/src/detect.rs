//! Content-based detection of the formats of the pack (never by file name). Every constant comes from the spec: the
//! layout sizes, the rule `ft3185_rt_layout_detection` and the model code of the check rule. A deviation that `check` reports as a non-fatal finding is a note of
//! the detection, not a reason to refuse the file.

use rigpack_codec::Detected;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::spec::{pack_spec, Spec};

/// The format keys of the pack.
pub const IMAGE: &str = "ft3185_image";
pub const RT: &str = "ft3185_rt";
/// The rule of `normalisation.json` that identifies an RT document.
const RT_RULE: &str = "ft3185_rt_layout_detection";

fn found(spec: &Spec, format: &str, layout: &str, size: usize) -> Result<Detected> {
    let radio = spec
        .format(format)
        .map(|f| f.radio.clone())
        .ok_or_else(|| Error::Spec(format!("format {format} missing")))?;
    Ok(Detected::new(format, layout, radio, size))
}

fn str_param<'a>(v: &'a Value, key: &str, what: &str) -> Result<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Spec(format!("{what}: `{key}` missing")))
}

/// The model code of the radio image (rule `ft3185_image_model_code`).
pub fn model_code(spec: &Spec) -> Result<&str> {
    let rule = spec
        .check_rule("ft3185_image_model_code")
        .ok_or_else(|| Error::Spec("check rule ft3185_image_model_code missing".into()))?;
    str_param(&rule.params, "model_code", "ft3185_image_model_code")
}

/// Offset of a field of a record that a region holds (the offsets are added).
fn offset_of(spec: &Spec, region_key: &str, field_key: &str) -> Result<(usize, usize)> {
    let region = spec
        .region(region_key)
        .ok_or_else(|| Error::Spec(format!("region {region_key} missing")))?;
    let f = spec
        .field(field_key)
        .ok_or_else(|| Error::Spec(format!("field {field_key} missing")))?;
    Ok((region.offset + f.offset, f.size))
}

/// A bare radio image: the size of its layout; a wrong model code is a note.
pub fn image(bytes: &[u8]) -> Result<Option<Detected>> {
    let spec = pack_spec();
    let fmt = spec
        .format(IMAGE)
        .ok_or_else(|| Error::Spec("format ft3185_image missing".into()))?;
    let Some(layout) = fmt
        .layouts
        .iter()
        .find(|l| !l.variable && l.size == bytes.len())
    else {
        return Ok(None);
    };
    let mut d = found(spec, IMAGE, &layout.name, bytes.len())?;
    let want = model_code(spec)?;
    let (at, size) = offset_of(spec, "ft3185_image.header", "ft3185.header.model_code")?;
    let got = bytes.get(at..at + size).unwrap_or(&[]);
    if got != want.as_bytes() {
        d.notes.push(format!("model code at {at} is not {want}"));
    }
    Ok(Some(d))
}
fn rt_params(spec: &Spec) -> Result<&Value> {
    spec.normalisation_rule(RT_RULE)
        .and_then(|r| r.get("params"))
        .ok_or_else(|| Error::Spec(format!("{RT_RULE}: params missing")))
}

fn uint_param(v: &Value, path: &str) -> Result<usize> {
    v.pointer(path)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| Error::Spec(format!("{RT_RULE}: `{path}` missing")))
}

fn header_start(params: &Value, bytes: &[u8]) -> Result<bool> {
    let at = uint_param(params, "/header_size_byte/offset")?;
    let value = uint_param(params, "/header_size_byte/value")?;
    let np = uint_param(params, "/name_prefix/offset")?;
    let text = str_param(
        params.get("name_prefix").unwrap_or(&Value::Null),
        "text",
        RT_RULE,
    )?;
    Ok(bytes.get(at).map(|&b| usize::from(b)) == Some(value)
        && bytes
            .get(np..)
            .is_some_and(|d| d.starts_with(text.as_bytes())))
}

/// An RT document: the size of its layout and the leading header constants. The checksum, the file version and the
/// image-state marker are notes.
pub fn rt(bytes: &[u8]) -> Result<Option<Detected>> {
    let spec = pack_spec();
    let p = rt_params(spec)?;
    let size = uint_param(p, "/size")?;
    if bytes.len() != size || !header_start(p, bytes)? {
        return Ok(None);
    }
    let layout = spec
        .format(RT)
        .and_then(|f| f.layouts.iter().find(|l| l.size == size))
        .ok_or_else(|| Error::Spec(format!("{RT_RULE}: size {size} is no layout of {RT}")))?;
    let mut d = found(spec, RT, &layout.name, size)?;
    let at = uint_param(p, "/checksum/offset")?;
    let covers = str_param(&p["checksum"], "covers", RT_RULE)?;
    let (from, to) = covers
        .split_once("..")
        .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
        .ok_or_else(|| Error::Spec(format!("{RT_RULE}: checksum covers not understood")))?;
    let sum = bytes
        .get(from..=to)
        .unwrap_or_default()
        .iter()
        .fold(0u8, |s, &x| s.wrapping_add(x));
    if bytes.get(at) != Some(&sum) {
        d.notes.push(format!("header checksum at {at} is wrong"));
    }
    let v_at = uint_param(p, "/file_version_max/offset")?;
    let max = uint_param(p, "/file_version_max/value")?;
    if bytes.get(v_at).is_some_and(|&b| usize::from(b) > max) {
        d.notes.push(format!("file version is above {max}"));
    }
    let m_at = uint_param(p, "/marker_offset")?;
    let m_len = p["marker_regions"][&layout.name]
        .as_str()
        .and_then(|k| spec.region(k))
        .map(|r| r.size)
        .ok_or_else(|| Error::Spec(format!("{RT_RULE}: no marker region")))?;
    let known = bytes
        .get(m_at..m_at + m_len)
        .and_then(|b| std::str::from_utf8(b).ok())
        .is_some_and(|m| {
            p["markers"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x == m))
        });
    if !known {
        d.notes
            .push(format!("no known image-state marker at {m_at}"));
    }
    Ok(Some(d))
}

/// Looser identification of a damaged file, for `check`: an RT document has the size of its layout or the leading
/// header constants; an image starts with the model code (and is no damaged RT document).
pub fn loose(format: &str, bytes: &[u8]) -> bool {
    match format {
        RT => loose_rt(bytes),
        IMAGE => {
            !loose_rt(bytes)
                && model_code(pack_spec()).is_ok_and(|m| bytes.starts_with(m.as_bytes()))
        }
        _ => false,
    }
}

fn loose_rt(bytes: &[u8]) -> bool {
    let Ok(p) = rt_params(pack_spec()) else {
        return false;
    };
    uint_param(p, "/size").is_ok_and(|n| n == bytes.len())
        || header_start(p, bytes).is_ok_and(|x| x)
}
