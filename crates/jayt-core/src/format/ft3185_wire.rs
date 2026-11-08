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

#[cfg(test)]
mod tests {
    use super::*;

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
