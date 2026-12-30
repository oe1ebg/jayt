//! Format `ft3185_wire`: the clone stream of the FT-3185 as saved in a file: the start frame, data frames and the end
//! frame. This is the file layer only: it reads and writes saved bytes and sends nothing.
//!
//! The frame table, the checksum, the address, the assembly and the letters of the document come from `params.wire` of
//! the format entry; the places of the length, the address and the data come from the fields of the data frame record
//! ([`Facts`]). The assembled image is read and written by [`super::ft3185_image`].
//!
//! Rules that live in code: the length byte counts the data bytes plus the bytes of the record before the data, a data
//! frame is the kind byte, those bytes and the checksum, and consecutive equal frames are grouped into runs
//! `{addr, length, count}`.

use serde_json::{json, Value};

use super::ft3185_image::{self as img};
use super::walker;
use crate::error::{Error, Result};
use crate::spec::{pack_spec, Spec};
use rigpack_codec::{Decoded, Detected, Parsed};

pub(crate) const FORMAT: &str = "ft3185_wire";
/// The region of the data and end frames.
pub(crate) const FRAMES: &str = "ft3185_wire.frames";

/// The place of a field in a data frame, counted from the byte after the kind byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub offset: usize,
    pub size: usize,
}

/// The facts of the stream, read from the spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Facts {
    pub start: Vec<u8>,
    pub end: Vec<u8>,
    /// The first byte of a data frame.
    pub marker: u8,
    /// The record of a data frame.
    pub record: String,
    pub length: Place,
    pub address: Place,
    pub data: Place,
    /// The largest data length of a frame that a build makes without a plan.
    pub max_data: usize,
    /// Bytes of the checksum at the end of a data frame.
    pub sum_width: usize,
    pub big_endian: bool,
    pub image_size: usize,
    pub fill: u8,
    /// `(offset, size)` of the image ranges a read sends, and of those it never sends.
    pub sent: Vec<(usize, usize)>,
    pub never_sent: Vec<(usize, usize)>,
    pub start_letter: String,
    pub end_letter: String,
}

fn bad(member: &str, what: &str) -> Error {
    Error::Spec(format!("{FORMAT}: `{member}` {what}"))
}

/// The member at `pointer` below `params.wire`; `member` names it in errors.
fn get<'a>(wire: &'a Value, pointer: &str, member: &str) -> Result<&'a Value> {
    wire.pointer(pointer)
        .ok_or_else(|| bad(member, "is missing"))
}

fn text<'a>(wire: &'a Value, pointer: &str, member: &str) -> Result<&'a str> {
    get(wire, pointer, member)?
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad(member, "is not a string"))
}

fn uint(wire: &Value, pointer: &str, member: &str) -> Result<usize> {
    get(wire, pointer, member)?
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| bad(member, "is not a number"))
}

fn hex(wire: &Value, pointer: &str, member: &str) -> Result<Vec<u8>> {
    walker::from_hex(text(wire, pointer, member)?)
        .filter(|b| !b.is_empty())
        .ok_or_else(|| bad(member, "is not hex"))
}

fn byte(wire: &Value, pointer: &str, member: &str) -> Result<u8> {
    match hex(wire, pointer, member)?.as_slice() {
        [one] => Ok(*one),
        _ => Err(bad(member, "is not one byte")),
    }
}

fn ranges(wire: &Value, key: &str, size: usize) -> Result<Vec<(usize, usize)>> {
    let member = format!("params.wire.assembly.{key}");
    let list = get(wire, &format!("/assembly/{key}"), &member)?
        .as_array()
        .ok_or_else(|| bad(&member, "is not a list"))?;
    list.iter()
        .map(|r| {
            let at = uint(r, "/offset", &member)?;
            let n = uint(r, "/size", &member)?;
            match at.checked_add(n) {
                Some(end) if end <= size => Ok((at, n)),
                _ => Err(bad(&member, "has a range outside the image")),
            }
        })
        .collect()
}

impl Facts {
    /// The facts of the stream of `spec`.
    pub fn load(spec: &Spec) -> Result<Facts> {
        let wire = spec
            .format(FORMAT)
            .and_then(|f| f.params.get("wire"))
            .ok_or_else(|| bad("params.wire", "is missing"))?;
        Facts::from_wire(wire, spec)
    }

    /// The facts of the object `wire`, with the fields and the image layout of `spec`.
    pub fn from_wire(wire: &Value, spec: &Spec) -> Result<Facts> {
        let frames = get(wire, "/frames", "params.wire.frames")?
            .as_array()
            .ok_or_else(|| bad("params.wire.frames", "is not a list"))?;
        let frame = |key: &str| {
            frames
                .iter()
                .find(|f| f["key"] == key)
                .ok_or_else(|| bad(&format!("params.wire.frames[{key}]"), "is missing"))
        };
        let start = hex(
            frame("start")?,
            "/bytes_hex",
            "params.wire.frames[start].bytes_hex",
        )?;
        let end = hex(
            frame("end")?,
            "/bytes_hex",
            "params.wire.frames[end].bytes_hex",
        )?;
        let data = frame("data")?;
        let marker = byte(
            data,
            "/first_byte_hex",
            "params.wire.frames[data].first_byte_hex",
        )?;
        if end.first() == Some(&marker) {
            return Err(bad(
                "params.wire.frames[data].first_byte_hex",
                "is also the first byte of the end frame",
            ));
        }
        let record = text(data, "/record", "params.wire.frames[data].record")?;
        let place = |name: &str| {
            spec.field(&format!("{record}.{name}"))
                .map(|f| Place {
                    offset: f.offset,
                    size: f.size,
                })
                .ok_or_else(|| {
                    bad(
                        "params.wire.frames[data].record",
                        &format!("has no field {name}"),
                    )
                })
        };
        let (length, address, data_at) = (place("length")?, place("address")?, place("data")?);
        let fits = |p: Place| (1..=4).contains(&p.size) && p.offset + p.size <= data_at.offset;
        if !fits(length) || !fits(address) {
            return Err(bad(
                "params.wire.frames[data].record",
                "has a length or an address that does not end before the data",
            ));
        }
        if text(wire, "/checksum/kind", "params.wire.checksum.kind")? != "sum_mod_256" {
            return Err(bad("params.wire.checksum.kind", "is unknown"));
        }
        let sum_width = uint(wire, "/checksum/width", "params.wire.checksum.width")?;
        if sum_width != 1 {
            return Err(bad("params.wire.checksum.width", "is not 1"));
        }
        let big_endian = match text(
            wire,
            "/address/byte_order",
            "params.wire.address.byte_order",
        )? {
            "be" => true,
            "le" => false,
            _ => return Err(bad("params.wire.address.byte_order", "is unknown")),
        };
        if text(wire, "/address/is", "params.wire.address.is")? != "image_offset" {
            return Err(bad("params.wire.address.is", "is unknown"));
        }
        let member = "params.wire.assembly.target_format";
        let target = text(wire, "/assembly/target_format", member)?;
        if target != img::FORMAT {
            return Err(bad(member, "is not the image format"));
        }
        let member = "params.wire.assembly.image_size";
        let image_size = uint(wire, "/assembly/image_size", member)?;
        let layout = spec.format(target).and_then(|f| f.layouts.first());
        if layout.map(|l| l.size) != Some(image_size) {
            return Err(bad(member, "is not the size of the image layout"));
        }
        // every address of the image fits the address field
        if (image_size as u128) > 1u128 << (8 * address.size) {
            return Err(bad(member, "does not fit the address of a frame"));
        }
        let member = "params.wire.frames[data].max_data_bytes";
        let max_data = uint(data, "/max_data_bytes", member)?;
        let facts = Facts {
            start,
            end,
            marker,
            record: record.to_owned(),
            length,
            address,
            data: data_at,
            max_data,
            sum_width,
            big_endian,
            image_size,
            fill: byte(wire, "/assembly/fill_hex", "params.wire.assembly.fill_hex")?,
            sent: ranges(wire, "sent_ranges", image_size)?,
            never_sent: ranges(wire, "never_sent", image_size)?,
            start_letter: text(wire, "/document/start", "params.wire.document.start")?.to_owned(),
            end_letter: text(wire, "/document/end", "params.wire.document.end")?.to_owned(),
        };
        if max_data == 0 || max_data > facts.longest() {
            return Err(bad(member, "does not fit the length of a frame"));
        }
        Ok(facts)
    }

    /// The most data bytes a frame can carry: what the length field can count.
    pub fn longest(&self) -> usize {
        let max = (1u64 << (8 * self.length.size)) - 1;
        (max as usize).saturating_sub(self.data.offset)
    }

    /// The number in the field at `place` of the frame that starts at `frame[0]` with its kind byte.
    pub fn number(&self, frame: &[u8], place: Place) -> usize {
        let b = frame
            .get(1 + place.offset..1 + place.offset + place.size)
            .unwrap_or_default();
        let add = |n: usize, &x: &u8| n << 8 | usize::from(x);
        if self.big_endian {
            b.iter().fold(0, add)
        } else {
            b.iter().rev().fold(0, add)
        }
    }

    fn put(&self, frame: &mut [u8], place: Place, value: usize) {
        for i in 0..place.size {
            let shift = if self.big_endian {
                place.size - 1 - i
            } else {
                i
            };
            frame[1 + place.offset + i] = (value >> (8 * shift)) as u8;
        }
    }

    /// The size of the whole data frame whose length field says `length`.
    pub fn frame_size(&self, length: usize) -> usize {
        1 + length + self.sum_width
    }

    /// One data frame.
    pub fn data_frame(&self, addr: usize, data: &[u8]) -> Vec<u8> {
        let mut f = vec![0u8; 1 + self.data.offset];
        f[0] = self.marker;
        self.put(&mut f, self.length, self.data.offset + data.len());
        self.put(&mut f, self.address, addr);
        f.extend_from_slice(data);
        f.push(sum(&f));
        f
    }
}

/// The checksum: the low byte of the sum of `bytes`.
pub(crate) fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b))
}

/// A run of consecutive data frames of the same length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub addr: usize,
    pub length: usize,
    pub count: usize,
}

/// The assembled image and the frame runs of a stream.
#[derive(Debug)]
pub(crate) struct Assembled {
    pub image: Vec<u8>,
    pub runs: Vec<Run>,
    pub frames: usize,
    pub data_bytes: usize,
}

fn parse_error(at: usize, what: impl Into<String>) -> Error {
    Error::parse(at, FRAMES, what)
}

/// Read a stream: the start and end frame, every length and checksum, no frame beyond the image and no two frames on
/// one byte. A byte that no frame carries has the fill byte.
pub(crate) fn assemble(f: &Facts, bytes: &[u8]) -> Result<Assembled> {
    if !bytes.starts_with(&f.start) {
        return Err(parse_error(
            0,
            "the stream does not start with the start frame",
        ));
    }
    let size = f.image_size;
    let mut image = vec![f.fill; size];
    let mut seen = vec![false; size];
    let mut runs: Vec<Run> = Vec::new();
    let (mut pos, mut frames, mut data_bytes) = (f.start.len(), 0usize, 0usize);
    while bytes.get(pos) == Some(&f.marker) {
        let rest = &bytes[pos..];
        if rest.len() < 1 + f.length.offset + f.length.size {
            return Err(parse_error(pos, "the stream ends inside a data frame"));
        }
        let l = f.number(rest, f.length);
        if l < f.data.offset {
            return Err(parse_error(
                pos + 1 + f.length.offset,
                format!("frame length {l} is below {}", f.data.offset),
            ));
        }
        let total = f.frame_size(l);
        let frame = rest
            .get(..total)
            .ok_or_else(|| parse_error(pos, "the stream ends inside a data frame"))?;
        let at = total - f.sum_width;
        let want = sum(&frame[..at]);
        if want != frame[at] {
            return Err(parse_error(
                pos + at,
                format!("checksum {:02x}, the frame sums to {want:02x}", frame[at]),
            ));
        }
        let addr = f.number(frame, f.address);
        let n = l - f.data.offset;
        if addr.checked_add(n).is_none_or(|end| end > size) {
            return Err(parse_error(
                pos,
                format!(
                    "the frame at {addr} with {n} data bytes reaches beyond the image ({size})"
                ),
            ));
        }
        if seen[addr..addr + n].iter().any(|&s| s) {
            return Err(parse_error(
                pos,
                format!("the frame at {addr} overlaps an earlier frame"),
            ));
        }
        seen[addr..addr + n].fill(true);
        image[addr..addr + n].copy_from_slice(&frame[1 + f.data.offset..at]);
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
        pos += total;
    }
    if bytes.get(pos..) != Some(f.end.as_slice()) {
        return Err(parse_error(
            pos,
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
pub(crate) fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let f = Facts::load(pack_spec())?;
    let a = assemble(&f, bytes)?;
    let mut doc = img::image_doc(&a.image, FORMAT, bytes.len(), &walker::sha256_hex(bytes))?;
    let frames: Vec<Value> = a
        .runs
        .iter()
        .map(|r| json!({"addr": r.addr, "length": r.length, "count": r.count}))
        .collect();
    walker::set_path(
        &mut doc,
        "vendor.wire",
        json!({"start": f.start_letter, "frames": frames, "end": f.end_letter}),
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

/// The clone stream of `image`: the start frame, the data frames of the plan of `doc`, the end frame. The plan is the
/// runs of `vendor.wire.frames`, else the sent ranges cut into frames of the largest default data length. A plan must
/// not leave the image or overlap itself; a byte that no frame carries must be the fill byte.
fn stream(f: &Facts, doc: &Value, image: &[u8]) -> Result<Vec<u8>> {
    let mut sent = vec![false; image.len()];
    let mut out = f.start.clone();
    let mut push = |addr: usize, n: usize| -> Result<()> {
        let end = addr.checked_add(n).filter(|&e| e <= image.len());
        let Some(end) = end else {
            return Err(Error::Document(format!(
                "the frame at {addr} with {n} data bytes reaches beyond the image ({})",
                image.len()
            )));
        };
        if sent[addr..end].iter().any(|&s| s) {
            return Err(Error::Document(format!(
                "the frame at {addr} overlaps an earlier frame"
            )));
        }
        sent[addr..end].fill(true);
        out.extend(f.data_frame(addr, &image[addr..end]));
        Ok(())
    };
    if let Some(w) = walker::get_path(doc, "vendor.wire") {
        for (key, letter) in [("start", &f.start_letter), ("end", &f.end_letter)] {
            if let Some(v) = w.get(key) {
                if v.as_str() != Some(letter.as_str()) {
                    return Err(Error::Document(format!(
                        "vendor.wire.{key} must be {letter:?}, the document has {v}"
                    )));
                }
            }
        }
        let runs = w
            .get("frames")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::Document("vendor.wire.frames must be a list of runs".into()))?;
        for (i, r) in runs.iter().enumerate() {
            let number = |k: &str| {
                r.get(k)
                    .and_then(Value::as_u64)
                    .ok_or_else(|| Error::Document(format!("vendor.wire.frames[{i}] has no {k}")))
            };
            let (addr, length, count) = (number("addr")?, number("length")?, number("count")?);
            if length == 0 || length > f.longest() as u64 {
                return Err(Error::Document(format!(
                    "vendor.wire.frames[{i}]: length {length} is outside 1..={}",
                    f.longest()
                )));
            }
            // the whole run is inside the image, so neither the addresses nor the number of frames can grow
            let end = length.checked_mul(count).and_then(|n| n.checked_add(addr));
            if end.is_none_or(|end| end > image.len() as u64) {
                return Err(Error::Document(format!(
                    "vendor.wire.frames[{i}]: the run reaches beyond the image ({})",
                    image.len()
                )));
            }
            for k in 0..count {
                push((addr + k * length) as usize, length as usize)?;
            }
        }
    } else {
        for &(at, size) in &f.sent {
            for addr in (at..at + size).step_by(f.max_data) {
                push(addr, f.max_data.min(at + size - addr))?;
            }
        }
    }
    if let Some(i) = (0..image.len()).find(|&i| !sent[i] && image[i] != f.fill) {
        return Err(Error::Document(format!(
            "image byte {i} is not the fill byte but no frame carries it"
        )));
    }
    out.extend_from_slice(&f.end);
    Ok(out)
}

/// Merge rule of the import: the frame plan and the unused-slot runs come from the template when the document lacks
/// them.
const MERGED_FROM_TEMPLATE: [&str; 2] = ["vendor.wire", "vendor.image.unused_slot_records"];

/// Import to a clone stream: the image of the document in the frames of its plan, merged with the template (a stream or
/// an image file) for what the document lacks.
pub(crate) fn import(doc: &Value, template: Option<&[u8]>) -> Result<Vec<u8>> {
    img::refuse_old_byte59_keys(doc)?;
    let tpl = template.map(img::template_of).transpose()?;
    let merged = img::merge_template(doc, tpl.as_ref(), &MERGED_FROM_TEMPLATE);
    let f = Facts::load(pack_spec())?;
    let image = img::encode(
        &merged,
        tpl.as_ref().and_then(|t| t.image.as_deref()),
        false,
    )?;
    stream(&f, &merged, &image)
}

/// Build the file back from a parse: the lossless document goes through the encoder of an import.
pub(crate) fn build(parsed: &Parsed) -> Result<Vec<u8>> {
    let d = parsed
        .decoded()
        .ok_or(Error::Unsupported("build of this format"))?;
    import(&d.plain, None)
}

#[cfg(test)]
#[path = "ft3185_wire_tests.rs"]
pub(crate) mod tests;
