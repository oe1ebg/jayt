//! Format `ft3185_wire`: the clone stream of a read of the FT-3185 as saved in a file: the start frame, data frames
//! `54 L AH AL data ck` and the end frame. The frame table, the checksum and the assembly rules come from
//! `formats[ft3185_wire].wire` in `fields.json`: a data frame sets `image[a .. a + d]`, a frame beyond the image or an
//! overlap is an error, the stream is start, data frames, end in that order, and every checksum is the low byte of the
//! sum of the earlier bytes of the frame. The assembled image is exported like a bare image
//! ([`super::ft3185_image::image_doc`]) and the frame runs go to `vendor.wire`.
//!
//! Rules that live in code: the frame length rule (`L + 2` bytes, `L - 3` data bytes) and the grouping of consecutive
//! equal frames into runs `{addr, length, count}` (`wire.document` of the spec describes the form).

use serde_json::{json, Value};

use super::{ft3185_image, walker};
use crate::error::{Error, Result};
use crate::spec::spec;
use rigpack_codec::Detected;
use rigpack_codec::{Decoded, Parsed};

const FORMAT: &str = "ft3185_wire";
const FRAMES: &str = "ft3185_wire.frames";

/// The bytes of the frame `key` (`start`, `end`) from the spec.
fn fixed_frame(key: &str) -> Result<Vec<u8>> {
    let hex = spec()?
        .format(FORMAT)
        .and_then(|f| f.params["frames"].as_array())
        .and_then(|a| a.iter().find(|f| f["key"] == key))
        .and_then(|f| f["bytes_hex"].as_str())
        .ok_or_else(|| Error::Spec(format!("ft3185_wire: frame {key} has no bytes_hex")))?;
    walker::from_hex(hex).ok_or_else(|| Error::Spec(format!("ft3185_wire: bad hex of frame {key}")))
}

/// The first byte of the data frame (`first_byte_hex` of the `data` frame).
fn data_marker() -> Result<u8> {
    spec()?
        .format(FORMAT)
        .and_then(|f| f.params["frames"].as_array())
        .and_then(|a| a.iter().find(|f| f["key"] == "data"))
        .and_then(|f| f["first_byte_hex"].as_str())
        .and_then(|h| u8::from_str_radix(h, 16).ok())
        .ok_or_else(|| Error::Spec("ft3185_wire: data frame has no first_byte_hex".into()))
}

/// A run of consecutive data frames of the same length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub addr: usize,
    pub length: usize,
    pub count: usize,
}

/// The assembled image and the frame runs of a stream.
#[derive(Debug)]
pub struct Assembled {
    pub image: Vec<u8>,
    pub runs: Vec<Run>,
    pub frames: usize,
    pub data_bytes: usize,
}

/// Read a stream: checks the start and end frame, every length and checksum, that no frame leaves the image and
/// that no two frames overlap (the assembly rules of the spec). Bytes never sent stay zero.
pub fn assemble(bytes: &[u8]) -> Result<Assembled> {
    let (start, end, marker) = (fixed_frame("start")?, fixed_frame("end")?, data_marker()?);
    let size = ft3185_image::Geo::load()?.size;
    if !bytes.starts_with(&start) {
        return Err(Error::parse(
            0,
            FRAMES,
            "the stream does not start with the start frame",
        ));
    }
    let mut image = vec![0u8; size];
    let mut seen = vec![false; size];
    let mut runs: Vec<Run> = Vec::new();
    let (mut pos, mut frames, mut data_bytes) = (start.len(), 0usize, 0usize);
    while bytes.get(pos) == Some(&marker) {
        let l = usize::from(
            *bytes
                .get(pos + 1)
                .ok_or_else(|| Error::parse(pos, FRAMES, "the stream ends inside a data frame"))?,
        );
        if l < 3 {
            return Err(Error::parse(
                pos + 1,
                FRAMES,
                format!("frame length {l} is below 3"),
            ));
        }
        let n = l - 3;
        let frame = bytes
            .get(pos..pos + l + 2)
            .ok_or_else(|| Error::parse(pos, FRAMES, "the stream ends inside a data frame"))?;
        let sum = frame[..l + 1].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        if sum != frame[l + 1] {
            return Err(Error::parse(
                pos + l + 1,
                FRAMES,
                format!("checksum {:02x}, the frame sums to {sum:02x}", frame[l + 1]),
            ));
        }
        let addr = usize::from(frame[2]) << 8 | usize::from(frame[3]);
        if addr + n > size {
            return Err(Error::parse(
                pos,
                FRAMES,
                format!(
                    "the frame at {addr} with {n} data bytes reaches beyond the image ({size})"
                ),
            ));
        }
        if seen[addr..addr + n].iter().any(|&s| s) {
            return Err(Error::parse(
                pos,
                FRAMES,
                format!("the frame at {addr} overlaps an earlier frame"),
            ));
        }
        seen[addr..addr + n].fill(true);
        image[addr..addr + n].copy_from_slice(&frame[4..4 + n]);
        match runs.last_mut() {
            Some(r) if r.length == n && r.addr + n * r.count == addr => r.count += 1,
            _ => runs.push(Run {
                addr,
                length: n,
                count: 1,
            }),
        }
        frames += 1;
        data_bytes += n;
        pos += l + 2;
    }
    if bytes.get(pos..) != Some(end.as_slice()) {
        return Err(Error::parse(
            pos,
            FRAMES,
            "the data frames are not followed by the end frame and nothing else",
        ));
    }
    Ok(Assembled {
        image,
        runs,
        frames,
        data_bytes,
    })
}

/// Parse a file detected as `ft3185_wire`.
pub fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let a = assemble(bytes)?;
    let mut doc =
        ft3185_image::image_doc(&a.image, FORMAT, bytes.len(), &walker::sha256_hex(bytes))?;
    let frames: Vec<Value> = a
        .runs
        .iter()
        .map(|r| json!({"addr": r.addr, "length": r.length, "count": r.count}))
        .collect();
    // `wire.document`: start and end are the letters S and E
    walker::set_path(
        &mut doc,
        "vendor.wire",
        json!({"start": "S", "frames": frames, "end": "E"}),
    );
    let info = json!({
        "format": FORMAT, "radio": detected.radio, "model_code": doc["model_code"],
        "file_size": bytes.len(), "frames": a.frames, "data_bytes": a.data_bytes,
    });
    Ok(
        Parsed::new(detected.clone(), bytes.to_vec()).with_decoded(Decoded {
            plain: Value::Object(doc),
            lossless_extra: Vec::new(),
            info,
            secrets: rigpack_codec::Secrets::new(),
        }),
    )
}

// ---------------------------------------------------------------------------------------------- build (R9 import)

/// Merge rule of the import: the frame plan and the unused-slot runs come from the template when the document lacks
/// them.
const MERGED_FROM_TEMPLATE: [&str; 2] = ["vendor.wire", "vendor.image.unused_slot_records"];

/// One data frame: `54 L AH AL data[L-3] ck` (frame rule of the spec; the checksum is the low byte of the sum of the
/// earlier bytes).
fn data_frame(marker: u8, addr: usize, data: &[u8]) -> Vec<u8> {
    let mut f = vec![
        marker,
        (data.len() + 3) as u8,
        (addr >> 8) as u8,
        addr as u8,
    ];
    f.extend_from_slice(data);
    let ck = f.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    f.push(ck);
    f
}

/// The frame plan of a document as `(addr, length)` pairs: the runs of `vendor.wire.frames`, else the `sent_ranges` of
/// the spec cut into frames of `max_data_bytes` (the last of a range shorter).
fn plan(doc: &Value) -> Result<Vec<(usize, usize)>> {
    if let Some(w) = walker::get_path(doc, "vendor.wire") {
        for (k, letter) in [("start", "S"), ("end", "E")] {
            if let Some(v) = w.get(k) {
                if v != letter {
                    return Err(Error::Document(format!(
                        "vendor.wire.{k} must be {letter:?}, the document has {v}"
                    )));
                }
            }
        }
        let runs = w
            .get("frames")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::Document("vendor.wire.frames must be a list of runs".into()))?;
        let mut out = Vec::new();
        for (i, r) in runs.iter().enumerate() {
            let n = |k: &str| {
                r.get(k)
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .ok_or_else(|| Error::Document(format!("vendor.wire.frames[{i}] has no {k}")))
            };
            let (addr, length, count) = (n("addr")?, n("length")?, n("count")?);
            if !(1..=252).contains(&length) {
                return Err(Error::Document(format!(
                    "vendor.wire.frames[{i}]: length {length} is outside 1..=252"
                )));
            }
            for k in 0..count {
                out.push((addr + k * length, length));
            }
        }
        return Ok(out);
    }
    let wire = &spec()?
        .format(FORMAT)
        .ok_or_else(|| Error::Spec("ft3185_wire is not a format".into()))?
        .params;
    let max = wire["frames"]
        .as_array()
        .and_then(|a| a.iter().find(|f| f["key"] == "data"))
        .and_then(|f| f["max_data_bytes"].as_u64())
        .ok_or_else(|| Error::Spec("ft3185_wire: data frame has no max_data_bytes".into()))?
        as usize;
    let ranges = wire["assembly"]["sent_ranges"]
        .as_array()
        .ok_or_else(|| Error::Spec("ft3185_wire: assembly has no sent_ranges".into()))?;
    let mut out = Vec::new();
    for r in ranges {
        let (Some(o), Some(sz)) = (r["offset"].as_u64(), r["size"].as_u64()) else {
            return Err(Error::Spec(
                "ft3185_wire: a sent range needs offset and size".into(),
            ));
        };
        let (mut a, end) = (o as usize, (o + sz) as usize);
        while a < end {
            let n = max.min(end - a);
            out.push((a, n));
            a += n;
        }
    }
    Ok(out)
}

/// The clone stream of `image`: start frame, the data frames of the plan of `doc`, end frame. A plan must not leave the
/// image or overlap itself; image bytes outside the plan are not sent, so they must be zero (what [`assemble`] gives).
fn stream(doc: &Value, image: &[u8]) -> Result<Vec<u8>> {
    let (start, end, marker) = (fixed_frame("start")?, fixed_frame("end")?, data_marker()?);
    let mut sent = vec![false; image.len()];
    let mut out = start;
    for (addr, n) in plan(doc)? {
        if addr + n > image.len() {
            return Err(Error::Document(format!(
                "the frame at {addr} with {n} data bytes reaches beyond the image ({})",
                image.len()
            )));
        }
        if sent[addr..addr + n].iter().any(|&s| s) {
            return Err(Error::Document(format!(
                "the frame at {addr} overlaps an earlier frame"
            )));
        }
        sent[addr..addr + n].fill(true);
        out.extend(data_frame(marker, addr, &image[addr..addr + n]));
    }
    if let Some(i) = (0..image.len()).find(|&i| !sent[i] && image[i] != 0) {
        return Err(Error::Document(format!(
            "image byte {i} is not zero but no frame carries it"
        )));
    }
    out.extend(end);
    Ok(out)
}

/// Import to a clone stream (R9): the image of the document ([`ft3185_image::encode`]) in the frames of its plan.
pub fn import(doc: &Value, template: Option<&[u8]>) -> Result<Vec<u8>> {
    let tpl = template.map(ft3185_image::template_of).transpose()?;
    let merged = ft3185_image::merge_template(doc, tpl.as_ref(), &MERGED_FROM_TEMPLATE);
    let image = ft3185_image::encode(
        &merged,
        tpl.as_ref().and_then(|t| t.image.as_deref()),
        false,
    )?;
    stream(&merged, &image)
}

/// Build the file back from a parse (R8): the document goes through the encoder of an import, with no template.
pub(crate) fn build(parsed: &Parsed) -> Result<Vec<u8>> {
    let d = parsed
        .decoded()
        .ok_or(Error::Unsupported("build of this format"))?;
    let image = ft3185_image::encode(&d.plain, None, false)?;
    stream(&d.plain, &image)
}
