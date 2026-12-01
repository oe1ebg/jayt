//! Content-based detection of the three formats (never by file name). Every constant comes from the spec: layout
//! sizes, the model code of the check rule, the markers and the header constants of the `layout_detection` rule and
//! the start frame of the clone stream. A deviation that `check` reports as a non-fatal finding is a note of the
//! detection, not a reason to refuse the file.

use rigpack_codec::Detected;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::spec::{pack_spec, Spec};

/// The format keys of the pack.
pub const IMAGE: &str = "ft3185_image";
/// The RT document.
pub const RT: &str = "ft3185_rt";
/// The clone stream.
pub const WIRE: &str = "ft3185_wire";

fn spec_err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Spec(msg.into()))
}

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

/// A parameter of the rule `ft3185_rt_layout_detection` by JSON pointer.
fn param<'a>(params: &'a Value, pointer: &str) -> Result<&'a Value> {
    params
        .pointer(pointer)
        .ok_or_else(|| Error::Spec(format!("ft3185_rt_layout_detection: {pointer} missing")))
}

fn uint(params: &Value, pointer: &str) -> Result<usize> {
    param(params, pointer)?
        .as_u64()
        .map(|n| n as usize)
        .ok_or_else(|| {
            Error::Spec(format!(
                "ft3185_rt_layout_detection: {pointer} is no number"
            ))
        })
}

fn text<'a>(params: &'a Value, pointer: &str) -> Result<&'a str> {
    param(params, pointer)?
        .as_str()
        .ok_or_else(|| Error::Spec(format!("ft3185_rt_layout_detection: {pointer} is no text")))
}

/// An RT document: its size and the leading header constants; the rest of the rule is findings of `check`.
pub fn rt(bytes: &[u8]) -> Result<Option<Detected>> {
    let spec = pack_spec();
    let rule = spec
        .normalisation_rule("ft3185_rt_layout_detection")
        .ok_or_else(|| {
            Error::Spec("normalisation rule ft3185_rt_layout_detection missing".into())
        })?;
    let p = &rule["params"];
    if bytes.len() != uint(p, "/size")? {
        return Ok(None);
    }
    let layout = spec
        .format(RT)
        .and_then(|f| f.layouts.iter().find(|l| l.size == bytes.len()))
        .ok_or_else(|| Error::Spec("ft3185_rt has no layout of the detected size".into()))?;
    let mut d = found(spec, RT, &layout.name, bytes.len())?;
    let (hs_at, hs_val) = (
        uint(p, "/header_size_byte/offset")?,
        uint(p, "/header_size_byte/value")?,
    );
    let (np_at, np_text) = (
        uint(p, "/name_prefix/offset")?,
        text(p, "/name_prefix/text")?,
    );
    if bytes.get(hs_at).map(|&b| b as usize) != Some(hs_val)
        || !bytes[np_at..].starts_with(np_text.as_bytes())
    {
        return Ok(None);
    }
    if text(p, "/checksum/kind")? != "sum mod 256" {
        return spec_err("ft3185_rt_layout_detection: checksum kind not understood");
    }
    let at = uint(p, "/checksum/offset")?;
    let covers = text(p, "/checksum/covers")?;
    let (a, b) = covers
        .split_once("..")
        .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
        .ok_or_else(|| Error::Spec(format!("checksum covers {covers:?} not understood")))?;
    let sum = bytes[a..=b].iter().fold(0u8, |s, &x| s.wrapping_add(x));
    if bytes[at] != sum {
        d.notes.push(format!(
            "header checksum at {at} is {:#04x}, expected {sum:#04x}",
            bytes[at]
        ));
    }
    let (v_at, v_max) = (
        uint(p, "/file_version_max/offset")?,
        uint(p, "/file_version_max/value")?,
    );
    if bytes[v_at] as usize > v_max {
        d.notes
            .push(format!("file version {} is above {v_max}", bytes[v_at]));
    }
    let m_at = uint(p, "/marker_offset")?;
    let m_len = spec
        .region(text(p, &format!("/marker_regions/{}", layout.name))?)
        .map(|r| r.size)
        .ok_or_else(|| Error::Spec("the marker region of the layout is missing".into()))?;
    let marker = bytes
        .get(m_at..m_at + m_len)
        .and_then(|b| std::str::from_utf8(b).ok())
        .filter(|m| {
            p["markers"]
                .as_array()
                .is_some_and(|l| l.iter().any(|x| x == m))
        });
    match marker {
        Some(m) => {
            d.attributes.insert("image_state".into(), m.to_owned());
        }
        None => d
            .notes
            .push(format!("no known image-state marker at {m_at}")),
    }
    Ok(Some(d))
}

/// The bytes of a frame of the clone stream by its key (`bytes_hex` of the frame table).
fn frame_hex(spec: &Spec, key: &str) -> Result<Vec<u8>> {
    let frames = spec
        .format(WIRE)
        .and_then(|f| f.params.get("frames"))
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Spec("ft3185_wire: wire.frames missing".into()))?;
    let frame = frames
        .iter()
        .find(|f| f.get("key").and_then(Value::as_str) == Some(key))
        .ok_or_else(|| Error::Spec(format!("ft3185_wire: {key} frame missing")))?;
    let text = str_param(frame, "bytes_hex", "ft3185_wire frame")?;
    rigpack_codec::format::walker::from_hex(text)
        .ok_or_else(|| Error::Spec(format!("ft3185_wire: bad hex {text:?}")))
}

/// The start frame of the clone stream, given as the frame table and the minimum size.
pub fn wire(bytes: &[u8]) -> Result<Option<Detected>> {
    let spec = pack_spec();
    let fmt = spec
        .format(WIRE)
        .ok_or_else(|| Error::Spec("format ft3185_wire missing".into()))?;
    let start = frame_hex(spec, "start")?;
    let Some(layout) = fmt.layouts.first() else {
        return spec_err("ft3185_wire has no layout");
    };
    if bytes.len() < layout.size || !bytes.starts_with(&start) {
        return Ok(None);
    }
    Ok(Some(found(spec, WIRE, &layout.name, bytes.len())?))
}

/// Looser identification of a damaged file, for `check`: the one format a file is most likely meant to be.
pub fn loose(format: &str, bytes: &[u8]) -> bool {
    let spec = pack_spec();
    match format {
        RT => loose_rt(spec, bytes),
        IMAGE => model_code(spec).is_ok_and(|m| bytes.starts_with(m.as_bytes())),
        WIRE => wire_hits(spec, bytes).is_some_and(|(hit, total)| total >= 3 && hit + 1 >= total),
        _ => false,
    }
}

fn loose_rt(spec: &Spec, data: &[u8]) -> bool {
    let Some(rule) = spec.normalisation_rule("ft3185_rt_layout_detection") else {
        return false;
    };
    let p = &rule["params"];
    let by_size = p["size"].as_u64().map(|n| n as usize) == Some(data.len());
    let hs = p["header_size_byte"]["offset"].as_u64().map(|n| n as usize);
    let hv = p["header_size_byte"]["value"].as_u64();
    let np = p["name_prefix"]["offset"].as_u64().map(|n| n as usize);
    let nt = p["name_prefix"]["text"].as_str();
    let by_header = match (hs, hv, np, nt) {
        (Some(hs), Some(hv), Some(np), Some(nt)) => {
            data.get(hs).map(|&b| u64::from(b)) == Some(hv)
                && data.get(np..).is_some_and(|d| d.starts_with(nt.as_bytes()))
        }
        _ => false,
    };
    by_size || by_header
}

fn wire_hits(spec: &Spec, data: &[u8]) -> Option<(usize, usize)> {
    let rules = spec
        .format(WIRE)?
        .detect
        .as_ref()?
        .get("rules")?
        .as_array()?;
    let (mut hit, mut total) = (0, 0);
    for r in rules {
        if r.get("kind").and_then(Value::as_str) != Some("bytes_at") {
            continue;
        }
        let want = rigpack_codec::format::walker::from_hex(r.get("hex")?.as_str()?)?;
        let off = r.get("offset")?.as_u64()? as usize;
        let from_end = r.get("from_end").and_then(Value::as_bool).unwrap_or(false);
        let at = if from_end {
            data.len().checked_sub(off)
        } else {
            Some(off)
        };
        total += 1;
        if at.and_then(|a| data.get(a..a + want.len())) == Some(want.as_slice()) {
            hit += 1;
        }
    }
    Some((hit, total))
}
