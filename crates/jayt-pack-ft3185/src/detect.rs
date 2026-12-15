//! Content-based detection of the image format (never by file name). Every constant comes from the spec: the layout
//! sizes and the model code of the check rule. A deviation that `check` reports as a non-fatal finding is a note of
//! the detection, not a reason to refuse the file.

use rigpack_codec::Detected;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::spec::{pack_spec, Spec};

/// The format key of the pack.
pub const IMAGE: &str = "ft3185_image";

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
/// Looser identification of a damaged file, for `check`: the file is most likely meant to be an image when it starts
/// with the model code.
pub fn loose(format: &str, bytes: &[u8]) -> bool {
    format == IMAGE && model_code(pack_spec()).is_ok_and(|m| bytes.starts_with(m.as_bytes()))
}
