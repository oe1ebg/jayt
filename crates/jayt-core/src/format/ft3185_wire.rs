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
use crate::detect::Detected;
use crate::document::{Decoded, Parsed};
use crate::error::{Error, Result};
use crate::spec::spec;

const FORMAT: &str = "ft3185_wire";
const FRAMES: &str = "ft3185_wire.frames";

/// The bytes of the frame `key` (`start`, `end`) from the spec.
fn fixed_frame(key: &str) -> Result<Vec<u8>> {
    let hex = spec()?
        .format(FORMAT)
        .and_then(|f| f.wire["frames"].as_array())
        .and_then(|a| a.iter().find(|f| f["key"] == key))
        .and_then(|f| f["bytes_hex"].as_str())
        .ok_or_else(|| Error::Spec(format!("ft3185_wire: frame {key} has no bytes_hex")))?;
    walker::from_hex(hex).ok_or_else(|| Error::Spec(format!("ft3185_wire: bad hex of frame {key}")))
}

/// The first byte of the data frame (`first_byte_hex` of the `data` frame).
fn data_marker() -> Result<u8> {
    spec()?
        .format(FORMAT)
        .and_then(|f| f.wire["frames"].as_array())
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
            shifts: None,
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
        .wire;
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
    ft3185_image::refuse_old_byte59_keys(doc)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_keys_are_the_ones_the_spec_lists() {
        assert_eq!(
            MERGED_FROM_TEMPLATE.to_vec(),
            crate::format::spec_template_keys("ft3185_wire")
        );
    }

    fn frame(addr: usize, data: &[u8]) -> Vec<u8> {
        let mut f = vec![0x54, data.len() as u8 + 3, (addr >> 8) as u8, addr as u8];
        f.extend_from_slice(data);
        let ck = f.iter().fold(0u8, |a, &b| a.wrapping_add(b));
        f.push(ck);
        f
    }

    fn stream(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut v = vec![0x53, 0x03, 0x00, 0x56];
        for f in frames {
            v.extend_from_slice(f);
        }
        v.extend_from_slice(&[0x45, 0x01, 0x46]);
        v
    }

    fn detected() -> Detected {
        Detected {
            format: FORMAT.into(),
            layout: "read_stream".into(),
            radio: "FT-3185".into(),
            size: 0,
            image_state: None,
            sd_kind: None,
            notes: vec![],
        }
    }

    #[test]
    fn frames_are_placed_by_address_and_grouped_into_runs() {
        let s = stream(&[
            frame(0, b"AH087N\0\0\0\0\0\0\0\0\0\0"),
            frame(48, &[1; 32]),
            frame(80, &[2; 32]),
            frame(112, &[3; 7]),
        ]);
        let a = assemble(&s).unwrap();
        assert_eq!(&a.image[..6], b"AH087N");
        assert_eq!(a.image[48], 1);
        assert_eq!(a.image[80], 2);
        assert_eq!(a.image[118], 3);
        assert_eq!(a.image[16], 0);
        assert_eq!(
            a.runs,
            vec![
                Run {
                    addr: 0,
                    length: 16,
                    count: 1
                },
                Run {
                    addr: 48,
                    length: 32,
                    count: 2
                },
                Run {
                    addr: 112,
                    length: 7,
                    count: 1
                }
            ]
        );
        assert_eq!((a.frames, a.data_bytes), (4, 87));
    }

    #[test]
    fn the_default_plan_cuts_the_sent_ranges_into_frames_of_32_bytes() {
        let p = plan(&json!({})).unwrap();
        assert_eq!(p[0], (0, 16));
        assert_eq!(p[1], (48, 32));
        assert_eq!(p.last(), Some(&(6352, 4)));
        assert_eq!(p.len(), 199);
        assert_eq!(p.iter().map(|x| x.1).sum::<usize>(), 6356 - 32);
    }

    #[test]
    fn a_stream_is_built_from_the_image_and_the_plan_and_read_back() {
        let mut image = vec![0u8; 6356];
        image[..6].copy_from_slice(b"AH087N");
        image[100] = 9;
        let doc = json!({"vendor": {"wire": {"start": "S", "frames": [
            {"addr": 0, "length": 16, "count": 1},
            {"addr": 48, "length": 100, "count": 63},
            {"addr": 6348, "length": 8, "count": 1}
        ], "end": "E"}}});
        let s = super::stream(&doc, &image).unwrap();
        let a = assemble(&s).unwrap();
        assert_eq!(a.image, image);
        assert_eq!(a.frames, 65);
        // the same stream without a plan in the document has the default frames
        let d = super::stream(&json!({}), &image).unwrap();
        assert_eq!(assemble(&d).unwrap().image, image);
        assert_eq!(d.len(), 4 + 199 * 5 + (6356 - 32) + 3);
    }

    #[test]
    fn a_plan_that_does_not_fit_the_image_is_a_document_error() {
        let image = vec![0u8; 6356];
        let with_plan = |frames: Value| json!({"vendor": {"wire": {"frames": frames}}});
        for bad in [
            json!([{"addr": 6350, "length": 20, "count": 1}]),
            json!([{"addr": 0, "length": 16, "count": 2}, {"addr": 8, "length": 16, "count": 1}]),
            json!([{"addr": 0, "length": 0, "count": 1}]),
            json!([{"addr": 0, "length": 253, "count": 1}]),
            json!([{"addr": 0, "length": 16}]),
            json!(7),
        ] {
            assert!(
                super::stream(&with_plan(bad.clone()), &image).is_err(),
                "{bad}"
            );
        }
        assert!(super::stream(
            &json!({"vendor": {"wire": {"start": "X", "frames": []}}}),
            &image
        )
        .is_err());
        assert!(super::stream(
            &json!({"vendor": {"wire": {"end": 1, "frames": []}}}),
            &image
        )
        .is_err());
        // image bytes no frame carries must be zero
        let mut image = image;
        image[20] = 1;
        let e = super::stream(&json!({}), &image).unwrap_err();
        assert!(e.to_string().contains("image byte 20"), "{e}");
    }

    #[test]
    fn a_damaged_stream_is_refused_with_an_offset() {
        let good = stream(&[frame(0, &[0; 16])]);
        assert!(assemble(&good).is_ok());
        let mut bad = good.clone();
        bad[20] ^= 1; // checksum byte of the frame
        assert_eq!(assemble(&bad).unwrap_err().location().unwrap().offset, 24);
        // beyond the image
        assert!(assemble(&stream(&[frame(6350, &[0; 16])])).is_err());
        // overlap
        assert!(assemble(&stream(&[frame(0, &[0; 16]), frame(8, &[0; 16])])).is_err());
        // missing end, trailing bytes, bad start, short length, truncation
        assert!(assemble(&good[..good.len() - 1]).is_err());
        let mut tail = good.clone();
        tail.push(0);
        assert!(assemble(&tail).is_err());
        assert!(assemble(&good[1..]).is_err());
        let mut short = vec![0x53, 0x03, 0x00, 0x56, 0x54, 0x02];
        short.extend_from_slice(&[0x45, 0x01, 0x46]);
        assert!(assemble(&short).is_err());
        for cut in 4..good.len() - 3 {
            assert!(assemble(&good[..cut]).is_err(), "{cut}");
        }
    }

    #[test]
    fn the_document_has_the_image_and_the_wire_runs() {
        let mut data = vec![0u8; 16];
        data[..6].copy_from_slice(b"AH087N");
        let s = stream(&[frame(0, &data)]);
        let p = parse(&detected(), &s).unwrap();
        let doc = &p.decoded().unwrap().plain;
        assert_eq!(doc["source"]["format"], json!("ft3185_wire"));
        assert_eq!(doc["source"]["file"]["size"], json!(s.len()));
        assert_eq!(
            doc["vendor"]["wire"],
            json!({"start": "S", "frames": [{"addr": 0, "length": 16, "count": 1}], "end": "E"})
        );
        assert_eq!(p.info().unwrap()["frames"], json!(1));
        assert!(parse(&detected(), &s[..5]).is_err());
    }
}
