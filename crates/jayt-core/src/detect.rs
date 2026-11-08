//! Content-based format detection (never by file extension). Everything the detectors compare against comes from the
//! embedded spec: layout sizes (`fields.json` formats), the marker regions and constants of the `layout_detection`
//! rules (`normalisation.json`), the banner of the microSD codec, the start frame of the clone stream, the known
//! library name and model code of `check.json`. The only thing code decides is *which kind of test* a format key gets
//! ([`matcher_for`]); a format key with no entry there fails the unit test `every_format_key_is_known_to_detect`.
//!
//! Decisions where the spec has two readings are listed in [`Detected::notes`] and in the milestone report:
//! facts a rule lists as conditions of the *detection* but `check.json` reports as non-fatal findings are not used
//! to refuse a file; a deviation is returned as a note, and `check` reports it as a finding.

use serde::Serialize;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::spec::{spec, Format, Spec};

/// The result of a successful detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Detected {
    /// Format key of `fields.json` (`ftx1_rt`, `ft3185_image`, ...).
    pub format: String,
    /// Layout name within the format (`old`, `new`, `memlist`, `default`, ...).
    pub layout: String,
    /// `FTX-1` or `FT-3185`.
    pub radio: String,
    /// Size of the input in bytes.
    pub size: usize,
    /// RT documents: the image-state marker found (`READIMAGE`, `NEWIMAGE-`, `OLDIMAGE-`) when it is a known one.
    pub image_state: Option<String>,
    /// microSD files: the kind named by the banner (`MemList`, `Menu`).
    pub sd_kind: Option<String>,
    /// Deviations from the full detection rule that do not stop identification (reported by `check`).
    pub notes: Vec<String>,
}

/// The kind of test a format gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matcher {
    /// Exact size of a layout (and, with `model_code`, the model code at the start).
    ImageBySize { model_code: bool },
    /// The ADMS-19 NRBF container: size at least the layout size, library name at its place.
    NrbfContainer,
    /// A `layout_detection` rule of `normalisation.json` (markers at layout positions, or size and header).
    LayoutRule,
    /// The microSD banner.
    SdBanner,
    /// The start frame of the clone stream.
    StartFrame,
}

/// The kind of test for a format key; `None` for a key this core does not know (a spec addition to handle).
pub fn matcher_for(format_key: &str) -> Option<Matcher> {
    Some(match format_key {
        "ftx1_image" => Matcher::ImageBySize { model_code: false },
        "ft3185_image" => Matcher::ImageBySize { model_code: true },
        "ftx1_adms" => Matcher::NrbfContainer,
        "ftx1_rt" | "ft3185_rt" => Matcher::LayoutRule,
        "ftx1_sd" => Matcher::SdBanner,
        "ft3185_wire" => Matcher::StartFrame,
        _ => return None,
    })
}

type Outcome = std::result::Result<Detected, String>;

/// Detect the format of `data` by content.
///
/// Exactly one format must match; no match and more than one match are both errors. A match does not mean the file is
/// valid: run `check` for that.
pub fn detect(data: &[u8]) -> Result<Detected> {
    let spec = spec()?;
    let mut hits: Vec<Detected> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();
    for fmt in spec.formats.iter().filter(|f| f.file) {
        let matcher = matcher_for(&fmt.key).ok_or_else(|| {
            Error::Spec(format!("detect does not know the format key {}", fmt.key))
        })?;
        let outcome = match matcher {
            Matcher::ImageBySize { model_code } => by_size(spec, fmt, data, model_code)?,
            Matcher::NrbfContainer => nrbf_container(spec, fmt, data)?,
            Matcher::LayoutRule => layout_rule(spec, fmt, data)?,
            Matcher::SdBanner => sd_banner(fmt, data)?,
            Matcher::StartFrame => start_frame(fmt, data)?,
        };
        match outcome {
            Ok(d) => hits.push(d),
            Err(why) => reasons.push(format!("{}: {why}", fmt.key)),
        }
    }
    decide(data.len(), hits, &reasons)
}

/// Exactly one hit is a detection; none and several are errors.
fn decide(len: usize, mut hits: Vec<Detected>, reasons: &[String]) -> Result<Detected> {
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => Err(Error::UnknownFormat(format!(
            "{len} bytes match no format ({})",
            reasons.join("; ")
        ))),
        _ => Err(Error::UnknownFormat(format!(
            "{len} bytes match more than one format ({})",
            hits.iter()
                .map(|d| d.format.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn found(fmt: &Format, layout: &str, data: &[u8]) -> Detected {
    Detected {
        format: fmt.key.clone(),
        layout: layout.to_owned(),
        radio: fmt.radio.clone(),
        size: data.len(),
        image_state: None,
        sd_kind: None,
        notes: Vec::new(),
    }
}

// ---------------------------------------------------------------------------------------------- helpers on the spec

fn spec_err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Spec(msg.into()))
}

/// Absolute offset of a field reached through a region and a chain of record fields (each `field` key is looked up
/// in `fields.json`; the offsets are added).
fn offset_of(spec: &Spec, region_key: &str, field_keys: &[&str]) -> Result<usize> {
    let region = spec
        .region(region_key)
        .ok_or_else(|| Error::Spec(format!("region {region_key} missing")))?;
    let mut at = region.offset;
    for k in field_keys {
        let f = spec
            .fields
            .iter()
            .find(|f| f.key == *k)
            .ok_or_else(|| Error::Spec(format!("field {k} missing")))?;
        at += f.offset;
    }
    Ok(at)
}

fn field<'a>(spec: &'a Spec, key: &str) -> Result<&'a crate::spec::Field> {
    spec.fields
        .iter()
        .find(|f| f.key == key)
        .ok_or_else(|| Error::Spec(format!("field {key} missing")))
}

/// Decode a hex string of the spec.
pub(crate) fn hex_decode(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return spec_err(format!("odd hex string {s:?}"));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16)
                .map_err(|_| Error::Spec(format!("bad hex string {s:?}")))
        })
        .collect()
}

fn str_param<'a>(v: &'a Value, key: &str, what: &str) -> Result<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Spec(format!("{what}: `{key}` missing")))
}

fn uint_param(v: &Value, key: &str, what: &str) -> Result<usize> {
    v.get(key)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| Error::Spec(format!("{what}: `{key}` missing")))
}

// ---------------------------------------------------------------------------------------------- matchers

fn by_size(spec: &Spec, fmt: &Format, data: &[u8], model_code: bool) -> Result<Outcome> {
    let Some(layout) = fmt
        .layouts
        .iter()
        .find(|l| !l.variable && l.size == data.len())
    else {
        return Ok(Err(format!("no layout of {} bytes", data.len())));
    };
    let mut d = found(fmt, &layout.name, data);
    if model_code {
        let rule = spec
            .check_rule("ft3185_image_model_code")
            .ok_or_else(|| Error::Spec("check rule ft3185_image_model_code missing".into()))?;
        let want = str_param(&rule.params, "model_code", "ft3185_image_model_code")?;
        let region_key = format!("{}.header", fmt.key);
        let f = field(spec, "ft3185.header.model_code")?;
        let at = offset_of(spec, &region_key, &["ft3185.header.model_code"])?;
        let got = data.get(at..at + f.size).unwrap_or(&[]);
        if got != want.as_bytes() {
            // check.json: a non-fatal finding, so the file is still an FT-3185 image
            d.notes.push(format!("model code at {at} is not {want}"));
        }
    }
    Ok(Ok(d))
}

fn nrbf_container(spec: &Spec, fmt: &Format, data: &[u8]) -> Result<Outcome> {
    let Some(layout) = fmt.layouts.first() else {
        return spec_err(format!("{} has no layout", fmt.key));
    };
    // A file shorter than the smallest container is still an ADMS-19 container (a truncated one): `check` ends on the
    // fatal rule adms_declared_length. Identity is the library record at its place.
    let short = data.len() < layout.size;
    let rule = spec
        .check_rule("adms_library")
        .ok_or_else(|| Error::Spec("check rule adms_library missing".into()))?;
    let known = rule
        .params
        .get("known")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Spec("adms_library: `known` missing".into()))?;
    // The assembly name (text before the first comma) identifies the container; the version part is `check`'s business.
    let assembly = known.split(',').next().unwrap_or(known);
    let at = offset_of(
        spec,
        "ftx1_adms.prefix",
        &[
            "ftx1_adms.prefix.library",
            "ftx1_adms.library_record.library_name",
        ],
    )?;
    // NRBF string: 7-bit length prefix (one byte for names below 128 characters), then the text.
    let Some(&len) = data.get(at) else {
        return Ok(Err("too short for the library name".into()));
    };
    if len & 0x80 != 0 {
        return Ok(Err("library name length prefix not understood".into()));
    }
    let text = data.get(at + 1..at + 1 + len as usize).unwrap_or(&[]);
    if !text.starts_with(assembly.as_bytes()) {
        return Ok(Err(format!(
            "library record at {at} does not name {assembly}"
        )));
    }
    let mut d = found(fmt, &layout.name, data);
    if short {
        d.notes.push(format!(
            "{} bytes, the smallest container has {}",
            data.len(),
            layout.size
        ));
    }
    Ok(Ok(d))
}

fn layout_rule(spec: &Spec, fmt: &Format, data: &[u8]) -> Result<Outcome> {
    // The rule whose marker regions belong to this format.
    let mut chosen: Option<&Value> = None;
    for rule in spec.normalisation_rules_of_kind("layout_detection") {
        let regions = rule
            .get("params")
            .and_then(|p| p.get("marker_regions"))
            .and_then(Value::as_object);
        let belongs = regions
            .into_iter()
            .flat_map(|m| m.values())
            .filter_map(Value::as_str)
            .filter_map(|k| spec.region(k))
            .any(|r| r.format == fmt.key);
        if belongs {
            chosen = Some(rule);
            break;
        }
    }
    let Some(rule) = chosen else {
        return spec_err(format!("no layout_detection rule for {}", fmt.key));
    };
    let what = rule
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("layout_detection");
    let params = rule
        .get("params")
        .ok_or_else(|| Error::Spec(format!("{what}: params missing")))?;
    let markers: Vec<&str> = params
        .get("markers")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Spec(format!("{what}: markers missing")))?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let marker_regions = params
        .get("marker_regions")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::Spec(format!("{what}: marker_regions missing")))?;
    let marker_at = |at: usize, n: usize| -> Option<&str> {
        data.get(at..at + n)
            .and_then(|b| std::str::from_utf8(b).ok())
    };

    if params.get("size").is_some() {
        // Single-layout document with a header (FT-3185): size and the leading header constants identify it.
        let size = uint_param(params, "size", what)?;
        if data.len() != size {
            return Ok(Err(format!(
                "{} bytes, an RT document has {size}",
                data.len()
            )));
        }
        let layout = fmt.layouts.iter().find(|l| l.size == size).ok_or_else(|| {
            Error::Spec(format!("{what}: size {size} is no layout of {}", fmt.key))
        })?;
        let mut d = found(fmt, &layout.name, data);
        let hs = params
            .get("header_size_byte")
            .ok_or_else(|| Error::Spec(format!("{what}: header_size_byte missing")))?;
        let (hs_at, hs_val) = (
            uint_param(hs, "offset", what)?,
            uint_param(hs, "value", what)?,
        );
        if data.get(hs_at).map(|&b| b as usize) != Some(hs_val) {
            return Ok(Err(format!("byte {hs_at} is not {hs_val}")));
        }
        let np = params
            .get("name_prefix")
            .ok_or_else(|| Error::Spec(format!("{what}: name_prefix missing")))?;
        let (np_at, np_text) = (
            uint_param(np, "offset", what)?,
            str_param(np, "text", what)?,
        );
        if !data[np_at..].starts_with(np_text.as_bytes()) {
            return Ok(Err(format!(
                "bytes from {np_at} do not start with {np_text:?}"
            )));
        }
        // The rest of the rule: findings of `check`, not reasons to refuse the file.
        if let Some(cs) = params.get("checksum") {
            if str_param(cs, "kind", what)? != "sum mod 256" {
                return spec_err(format!("{what}: checksum kind not understood"));
            }
            let at = uint_param(cs, "offset", what)?;
            let covers = str_param(cs, "covers", what)?;
            let (a, b) = covers
                .split_once("..")
                .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
                .ok_or_else(|| {
                    Error::Spec(format!("{what}: checksum covers {covers:?} not understood"))
                })?;
            let sum = data[a..=b].iter().fold(0u8, |s, &x| s.wrapping_add(x));
            if data[at] != sum {
                d.notes.push(format!(
                    "header checksum at {at} is {:#04x}, expected {sum:#04x}",
                    data[at]
                ));
            }
        }
        if let Some(v) = params.get("file_version_max") {
            let (at, max) = (
                uint_param(v, "offset", what)?,
                uint_param(v, "value", what)?,
            );
            if data[at] as usize > max {
                d.notes
                    .push(format!("file version {} is above {max}", data[at]));
            }
        }
        let m_at = uint_param(params, "marker_offset", what)?;
        let m_len = params
            .get("marker_regions")
            .and_then(|r| r.get(&layout.name))
            .and_then(Value::as_str)
            .and_then(|k| spec.region(k))
            .map(|r| r.size)
            .ok_or_else(|| Error::Spec(format!("{what}: no marker region for {}", layout.name)))?;
        match marker_at(m_at, m_len).filter(|m| markers.contains(m)) {
            Some(m) => d.image_state = Some(m.to_owned()),
            None => d
                .notes
                .push(format!("no known image-state marker at {m_at}")),
        }
        return Ok(Ok(d));
    }

    // Marker rule (FTX-1 RT): a layout counts when its marker region holds a marker in a file at least as long as it.
    let mut hits: Vec<(&str, &str)> = Vec::new();
    for layout in &fmt.layouts {
        let Some(region_key) = marker_regions.get(&layout.name).and_then(Value::as_str) else {
            continue;
        };
        let region = spec
            .region(region_key)
            .ok_or_else(|| Error::Spec(format!("{what}: region {region_key} missing")))?;
        if data.len() < layout.size {
            continue;
        }
        if let Some(m) = marker_at(region.offset, region.size).filter(|m| markers.contains(m)) {
            hits.push((&layout.name, m));
        }
    }
    let pick = match hits.len() {
        0 => return Ok(Err("no image-state marker at a layout position".into())),
        1 => hits[0],
        _ => {
            // "new if the file has the size of the new layout, else old": the layout with the largest size that fits.
            let size_of = |n: &str| fmt.layout(n).map(|l| l.size).unwrap_or(0);
            *hits
                .iter()
                .filter(|(n, _)| size_of(n) <= data.len())
                .max_by_key(|(n, _)| size_of(n))
                .unwrap_or(&hits[0])
        }
    };
    let mut d = found(fmt, pick.0, data);
    d.image_state = Some(pick.1.to_owned());
    Ok(Ok(d))
}

fn sd_banner(fmt: &Format, data: &[u8]) -> Result<Outcome> {
    let banner = fmt
        .codec
        .get("banner")
        .ok_or_else(|| Error::Spec("ftx1_sd: codec.banner missing".into()))?;
    let lines = uint_param(banner, "lines", "ftx1_sd banner")?;
    let width = uint_param(banner, "line_width", "ftx1_sd banner")?;
    let end = hex_decode(str_param(banner, "line_end_hex", "ftx1_sd banner")?)?;
    let kinds = fmt
        .codec
        .get("kinds")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Spec("ftx1_sd: codec.kinds missing".into()))?;
    let Some(layout) = fmt
        .layouts
        .iter()
        .find(|l| !l.variable && l.size == data.len())
    else {
        return Ok(Err(format!(
            "{} bytes, not the size of a microSD file",
            data.len()
        )));
    };
    let line_len = width + end.len();
    let start = (lines - 1) * line_len;
    let Some(line) = data.get(start..start + line_len) else {
        return Ok(Err("too short for the banner".into()));
    };
    if !line.ends_with(&end) {
        return Ok(Err("banner line 9 does not end with CR LF".into()));
    }
    let Ok(text) = std::str::from_utf8(&line[..width]) else {
        return Ok(Err("banner line 9 is not text".into()));
    };
    if !text.is_ascii() {
        return Ok(Err("banner line 9 is not ASCII".into()));
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() != 3
        || words[1].is_empty()
        || !words[1].bytes().all(|b| b.is_ascii_digit())
        || words[2].is_empty()
        || !words[2].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Ok(Err(
            "banner line 9 is not <name> <version> <checksum>".into()
        ));
    }
    let Some(kind) = kinds
        .iter()
        .find(|k| k.get("banner_name").and_then(Value::as_str) == Some(words[0]))
    else {
        return Ok(Err(format!("banner name {:?} is no known kind", words[0])));
    };
    let layout_name = kind
        .get("layout")
        .and_then(Value::as_str)
        .filter(|n| fmt.layout(n).is_some())
        .unwrap_or(&layout.name);
    let mut d = found(fmt, layout_name, data);
    d.sd_kind = Some(words[0].to_owned());
    Ok(Ok(d))
}

fn start_frame(fmt: &Format, data: &[u8]) -> Result<Outcome> {
    let frames = fmt
        .wire
        .get("frames")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Spec("ft3185_wire: wire.frames missing".into()))?;
    let start = frames
        .iter()
        .find(|f| f.get("key").and_then(Value::as_str) == Some("start"))
        .ok_or_else(|| Error::Spec("ft3185_wire: start frame missing".into()))?;
    let bytes = hex_decode(str_param(start, "bytes_hex", "ft3185_wire start frame")?)?;
    let Some(layout) = fmt.layouts.first() else {
        return spec_err("ft3185_wire has no layout");
    };
    if data.len() < layout.size {
        return Ok(Err(format!(
            "{} bytes, the shortest stream has {}",
            data.len(),
            layout.size
        )));
    }
    if !data.starts_with(&bytes) {
        return Ok(Err("does not start with the start frame".into()));
    }
    Ok(Ok(found(fmt, &layout.name, data)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_key_is_known_to_detect() {
        let s = spec().unwrap();
        for f in &s.formats {
            assert!(
                !f.file || matcher_for(&f.key).is_some(),
                "detect has no test for format {}",
                f.key
            );
        }
        let not_files: Vec<&str> = s
            .formats
            .iter()
            .filter(|f| !f.file)
            .map(|f| f.key.as_str())
            .collect();
        assert_eq!(not_files, ["ftx1_sd_body", "cat_block_frame"]);
        assert!(matcher_for("unknown_format").is_none());
    }

    #[test]
    fn matcher_keys_exist_in_the_spec() {
        let s = spec().unwrap();
        for key in [
            "ftx1_image",
            "ft3185_image",
            "ftx1_adms",
            "ftx1_rt",
            "ft3185_rt",
            "ftx1_sd",
            "ft3185_wire",
            "ftx1_sd_body",
            "cat_block_frame",
        ] {
            assert!(s.format(key).is_some(), "{key}");
        }
    }

    /// A zero file of `n` bytes with `put` applied.
    fn synth(n: usize, put: &[(usize, &[u8])]) -> Vec<u8> {
        let mut v = vec![0u8; n];
        for (at, b) in put {
            v[*at..*at + b.len()].copy_from_slice(b);
        }
        v
    }

    #[test]
    fn empty_and_tiny_inputs_are_unknown() {
        for n in [0usize, 1, 3, 10] {
            assert!(
                matches!(detect(&vec![0u8; n]), Err(Error::UnknownFormat(_))),
                "{n}"
            );
        }
    }

    #[test]
    fn ftx1_image_by_size() {
        let s = spec().unwrap();
        for l in &s.format("ftx1_image").unwrap().layouts {
            let d = detect(&vec![0u8; l.size]).unwrap();
            assert_eq!(
                (d.format.as_str(), d.layout.as_str()),
                ("ftx1_image", l.name.as_str())
            );
            assert_eq!(d.radio, "FTX-1");
        }
    }

    #[test]
    fn ft3185_image_model_code_is_a_note() {
        let n = 6356;
        let d = detect(&synth(n, &[(0, b"AH087N")])).unwrap();
        assert_eq!(d.format, "ft3185_image");
        assert!(d.notes.is_empty());
        // another model code is a finding of `check`, not a reason to refuse the file
        for v in [vec![0u8; n], synth(n, &[(0, b"AH087M")])] {
            let d = detect(&v).unwrap();
            assert_eq!(d.format, "ft3185_image");
            assert_eq!(d.notes.len(), 1);
        }
        assert!(detect(&synth(n + 1, &[(0, b"AH087N")])).is_err());
    }

    #[test]
    fn ft3185_wire_by_start_frame() {
        let d = detect(&[0x53, 0x03, 0x00, 0x56, 0x45, 0x01, 0x46]).unwrap();
        assert_eq!(
            (d.format.as_str(), d.layout.as_str()),
            ("ft3185_wire", "read_stream")
        );
        assert!(detect(&[0x53, 0x03, 0x00, 0x57, 0x45, 0x01, 0x46]).is_err());
        assert!(detect(&[0x53, 0x03, 0x00, 0x56]).is_err());
    }

    #[test]
    fn ftx1_rt_layout_by_marker_not_size() {
        let s = spec().unwrap();
        let old = s.region("ftx1_rt.image_state_old").unwrap().offset;
        let new = s.region("ftx1_rt.image_state_new").unwrap().offset;
        let old_size = s.format("ftx1_rt").unwrap().layout("old").unwrap().size;
        let new_size = s.format("ftx1_rt").unwrap().layout("new").unwrap().size;
        // old marker in a file of the new size (a re-saved old document)
        let d = detect(&synth(new_size, &[(old, b"READIMAGE")])).unwrap();
        assert_eq!((d.format.as_str(), d.layout.as_str()), ("ftx1_rt", "old"));
        assert_eq!(d.image_state.as_deref(), Some("READIMAGE"));
        // new marker
        let d = detect(&synth(new_size, &[(new, b"NEWIMAGE-")])).unwrap();
        assert_eq!(d.layout, "new");
        // both markers: the size decides
        let both = synth(new_size, &[(old, b"READIMAGE"), (new, b"READIMAGE")]);
        assert_eq!(detect(&both).unwrap().layout, "new");
        // the marker of a layout counts only in a file at least as long as the layout
        assert!(detect(&synth(old_size - 1, &[(old, b"OLDIMAGE-")])).is_err());
        assert_eq!(
            detect(&synth(old_size, &[(old, b"OLDIMAGE-")]))
                .unwrap()
                .layout,
            "old"
        );
        // an unknown marker
        assert!(detect(&synth(new_size, &[(new, b"WRONGWORD")])).is_err());
    }

    fn ft3185_rt() -> Vec<u8> {
        let mut v = synth(
            74113,
            &[
                (0, &[94]),
                (1, b"Yaesu FT-3185"),
                (37, &[5]),
                (67748, b"READIMAGE"),
            ],
        );
        let sum = v[..93].iter().fold(0u8, |s, &b| s.wrapping_add(b));
        v[93] = sum;
        v
    }

    #[test]
    fn ft3185_rt_identity_and_notes() {
        let d = detect(&ft3185_rt()).unwrap();
        assert_eq!(
            (d.format.as_str(), d.layout.as_str()),
            ("ft3185_rt", "default")
        );
        assert_eq!(d.image_state.as_deref(), Some("READIMAGE"));
        assert!(d.notes.is_empty());
        // wrong checksum, newer file version, unknown marker: identified, with notes
        let mut v = ft3185_rt();
        v[93] ^= 1;
        v[37] = 9;
        v[67748..67757].copy_from_slice(b"WHATEVER!");
        let d = detect(&v).unwrap();
        assert_eq!(d.notes.len(), 3, "{:?}", d.notes);
        assert!(d.image_state.is_none());
        // wrong size, header byte or name: refused
        assert!(detect(&ft3185_rt()[..74112]).is_err());
        let mut v = ft3185_rt();
        v[0] = 95;
        assert!(detect(&v).is_err());
        let mut v = ft3185_rt();
        v[1] = b'X';
        assert!(detect(&v).is_err());
    }

    fn sd_file(name: &str) -> Vec<u8> {
        let mut v = Vec::new();
        for _ in 0..8 {
            v.extend_from_slice(&[b' '; 62]);
            v.extend_from_slice(b"\r\n");
        }
        let line = format!("{name}  80  0123ABCD");
        v.extend_from_slice(line.as_bytes());
        v.resize(v.len() + 62 - line.len(), b' ');
        v.extend_from_slice(b"\r\n");
        v.resize(101592, 0);
        v
    }

    #[test]
    fn sd_kinds_and_refusals() {
        let d = detect(&sd_file("MemList")).unwrap();
        assert_eq!(
            (d.format.as_str(), d.layout.as_str(), d.sd_kind.as_deref()),
            ("ftx1_sd", "memlist", Some("MemList"))
        );
        assert_eq!(detect(&sd_file("Menu")).unwrap().layout, "menu");
        assert!(detect(&sd_file("Other")).is_err());
        assert!(detect(&sd_file("MemList")[..101591]).is_err());
        // a line 9 that does not end in CR LF, is not ASCII, or has the wrong word shapes
        let mut v = sd_file("MemList");
        v[574] = b'x';
        assert!(detect(&v).is_err());
        let mut v = sd_file("MemList");
        v[520] = 0xC3;
        v[521] = 0xA9;
        assert!(detect(&v).is_err());
        let mut v = sd_file("MemList");
        v[512..574].fill(b' ');
        v[512..519].copy_from_slice(b"MemList");
        assert!(detect(&v).is_err());
        let mut v = sd_file("MemList");
        v[512..574].fill(b' ');
        v[512..530].copy_from_slice(b"MemList  8x  0123A");
        assert!(detect(&v).is_err());
        let mut v = sd_file("MemList");
        v[512..574].fill(b' ');
        v[512..530].copy_from_slice(b"MemList  80  XYZ  ");
        assert!(detect(&v).is_err());
        let mut v = sd_file("MemList");
        v[512] = 0xFF;
        assert!(detect(&v).is_err());
    }

    fn adms() -> Vec<u8> {
        let s = spec().unwrap();
        let min = s.format("ftx1_adms").unwrap().layouts[0].size;
        let name = b"ADMS19, Version=1.0.1.0, Culture=neutral, PublicKeyToken=null";
        let mut v = vec![0u8; min];
        v[22] = name.len() as u8;
        v[23..23 + name.len()].copy_from_slice(name);
        v
    }

    #[test]
    fn adms_container() {
        let d = detect(&adms()).unwrap();
        assert_eq!(
            (d.format.as_str(), d.layout.as_str()),
            ("ftx1_adms", "adms19")
        );
        // grows with comments
        let mut v = adms();
        v.extend_from_slice(&[0; 100]);
        assert_eq!(detect(&v).unwrap().format, "ftx1_adms");
        // another version string still identifies it (check reports the version)
        let mut v = adms();
        v[23 + 17] = b'2';
        assert_eq!(detect(&v).unwrap().format, "ftx1_adms");
        // truncated (a note), too short for the library name, other assembly, odd length prefix
        assert_eq!(detect(&adms()[..136968]).unwrap().notes.len(), 1);
        assert!(detect(&adms()[..50]).is_err());
        let mut v = adms();
        v[23] = b'X';
        assert!(detect(&v).is_err());
        let mut v = adms();
        v[22] = 0x80 | 61;
        assert!(detect(&v).is_err());
    }

    #[test]
    fn hex_decode_rules() {
        assert_eq!(hex_decode("00ff").unwrap(), vec![0, 255]);
        assert!(hex_decode("0").is_err());
        assert!(hex_decode("zz").is_err());
    }

    #[test]
    fn none_and_several_hits_are_errors() {
        let e = detect(&[1, 2, 3]).unwrap_err().to_string();
        assert!(e.contains("match no format"), "{e}");
        let s = spec().unwrap();
        let hit = |k: &str| found(s.format(k).unwrap(), "x", &[]);
        let e = decide(0, vec![hit("ftx1_rt"), hit("ft3185_rt")], &[])
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("more than one format (ftx1_rt, ft3185_rt)"),
            "{e}"
        );
        assert_eq!(
            decide(0, vec![hit("ftx1_rt")], &[]).unwrap().format,
            "ftx1_rt"
        );
    }
}
