//! Rules of the FT-3185 clone stream (`ft3185_wire_*`): the frame grammar of `ft3185_wire.ksy`, the per-frame checksum,
//! the placement of the frames in the 6,356-byte image, coverage and the end frame. The reassembled image then goes
//! through the generic rules, reporting the offsets of the bytes inside their frames.
//!
//! Constants come from `fields.json` `ft3185_wire.wire` (frames, checksum, assembly).

use serde_json::Value;

use super::mount::{check_mount, raw_values, Mount};
use super::view::{OffMap, Seg, View};
use super::{hex_bytes, sum8, Ctx};
use crate::error::{Error, Result};

const FRAMES: &str = "ft3185_wire.frames";
const START: &str = "ft3185_wire.start";

fn frame_def<'a>(wire: &'a Value, key: &str) -> Result<&'a Value> {
    wire["frames"]
        .as_array()
        .and_then(|a| a.iter().find(|f| f["key"] == key))
        .ok_or_else(|| Error::Spec(format!("ft3185_wire: frame {key} missing")))
}

fn ranges(wire: &Value, key: &str) -> Vec<(usize, usize)> {
    wire["assembly"][key]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    Some((r["offset"].as_u64()? as usize, r["size"].as_u64()? as usize))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn check(ctx: &mut Ctx, bytes: &[u8]) -> Result<()> {
    let spec = ctx.spec;
    let wire = &spec
        .format("ft3185_wire")
        .ok_or_else(|| Error::Spec("format ft3185_wire missing".into()))?
        .wire;
    let start = hex_bytes(
        frame_def(wire, "start")?["bytes_hex"]
            .as_str()
            .unwrap_or(""),
    )?;
    let end = hex_bytes(frame_def(wire, "end")?["bytes_hex"].as_str().unwrap_or(""))?;
    let data_kind = hex_bytes(
        frame_def(wire, "data")?["first_byte_hex"]
            .as_str()
            .unwrap_or(""),
    )?;
    let end_kind = end.first().copied().unwrap_or(0x45);
    let data_kind = data_kind.first().copied().unwrap_or(0x54);
    let image_size = wire["assembly"]["image_size"]
        .as_u64()
        .ok_or_else(|| Error::Spec("ft3185_wire: assembly.image_size missing".into()))?
        as usize;
    let never_sent = ranges(wire, "never_sent");
    let sent = ranges(wire, "sent_ranges");

    if !bytes.starts_with(&start) {
        ctx.emit(
            "ft3185_wire_start",
            Some(0),
            START,
            "the stream does not begin with the start frame 53 03 00 56",
            None,
        );
        return Ok(());
    }

    let mut image = vec![0u8; image_size];
    let mut got = vec![false; image_size];
    let mut segs: Vec<Seg> = Vec::new();
    let mut pos = start.len();
    let mut end_at: Option<usize> = None;
    let data_fields: Vec<_> = spec
        .fields_of("ft3185_wire.data_frame")
        .filter(|f| f.range.is_some() && !f.derived)
        .collect();
    while pos < bytes.len() {
        let kind = bytes[pos];
        if kind == data_kind {
            let Some(&l) = bytes.get(pos + 1) else {
                ctx.emit(
                    "ft3185_wire_parse",
                    Some(pos),
                    FRAMES,
                    format!("the frame at {pos} runs beyond the end of the file"),
                    None,
                );
                return Ok(());
            };
            let total = usize::from(l) + 2;
            if l < 3 || pos + total > bytes.len() {
                let why = if l < 3 {
                    format!("the frame at {pos} has length {l}, below 3")
                } else {
                    format!("the frame at {pos} runs beyond the end of the file")
                };
                ctx.emit("ft3185_wire_parse", Some(pos), FRAMES, why, None);
                return Ok(());
            }
            let frame = &bytes[pos..pos + total];
            if sum8(&frame[..total - 1]) != frame[total - 1] {
                ctx.emit(
                    "ft3185_wire_frame_checksum",
                    Some(pos + total - 1),
                    FRAMES,
                    "the frame checksum is not the sum of the earlier bytes",
                    None,
                );
            }
            // ranges of the fields after the kind byte (length, address)
            for f in &data_fields {
                let at = 1 + f.offset;
                let Some(b) = frame.get(at..at + f.size) else {
                    continue;
                };
                for (_, raw) in raw_values(f, b) {
                    let (lo, hi) = (
                        f.range.as_ref().and_then(|r| r["min"].as_i64()),
                        f.range.as_ref().and_then(|r| r["max"].as_i64()),
                    );
                    if lo.is_some_and(|lo| raw < lo) || hi.is_some_and(|hi| raw > hi) {
                        ctx.emit(
                            "field_range",
                            Some(pos + at),
                            FRAMES,
                            format!("{} {raw} is outside its range", f.key),
                            None,
                        );
                    }
                }
            }
            let addr = usize::from(frame[2]) << 8 | usize::from(frame[3]);
            let d = usize::from(l) - 3;
            if addr + d > image_size {
                ctx.emit(
                    "ft3185_wire_frame_range",
                    Some(pos),
                    FRAMES,
                    format!(
                        "the frame at address {addr} reaches beyond the image ({} > {image_size})",
                        addr + d
                    ),
                    None,
                );
            } else {
                if never_sent
                    .iter()
                    .any(|&(o, s)| addr < o + s && o < addr + d)
                {
                    ctx.emit(
                        "ft3185_wire_never_sent",
                        Some(pos),
                        FRAMES,
                        format!("the frame at address {addr} covers image bytes that the radio never sends"),
                        None,
                    );
                }
                if got[addr..addr + d].iter().any(|&g| g) {
                    ctx.emit(
                        "ft3185_wire_overlap",
                        Some(pos),
                        FRAMES,
                        format!("the frame at address {addr} repeats image bytes already received"),
                        None,
                    );
                } else {
                    image[addr..addr + d].copy_from_slice(&frame[4..4 + d]);
                    got[addr..addr + d].fill(true);
                    segs.push(Seg {
                        local: addr,
                        len: d,
                        file: pos + 4,
                    });
                }
            }
            pos += total;
        } else if kind == end_kind {
            end_at = Some(pos);
            let stop = (pos + end.len()).min(bytes.len());
            if bytes.get(pos..pos + end.len()) != Some(end.as_slice()) {
                ctx.emit(
                    "ft3185_wire_end",
                    Some(pos),
                    FRAMES,
                    "the end frame is not 45 01 46",
                    None,
                );
            }
            if stop < bytes.len() {
                ctx.emit(
                    "ft3185_wire_trailing",
                    Some(stop),
                    FRAMES,
                    format!("{} bytes after the end frame", bytes.len() - stop),
                    None,
                );
            }
            break;
        } else {
            ctx.emit(
                "ft3185_wire_parse",
                Some(pos),
                FRAMES,
                format!("byte {kind:#04x} is not a frame kind"),
                None,
            );
            return Ok(());
        }
    }
    let judged_at = match end_at {
        Some(p) => p,
        None => {
            ctx.emit(
                "ft3185_wire_end",
                Some(bytes.len()),
                FRAMES,
                "the stream has no end frame",
                None,
            );
            bytes.len()
        }
    };

    // coverage: every byte of the sent ranges must have arrived
    let missing = sent
        .iter()
        .flat_map(|&(o, s)| o..(o + s).min(image_size))
        .find(|&i| !got[i]);
    if let Some(first) = missing {
        let last = (first..image_size)
            .take_while(|&i| !got[i] && sent.iter().any(|&(o, s)| i >= o && i < o + s))
            .last()
            .unwrap_or(first);
        ctx.emit(
            "ft3185_wire_coverage",
            Some(judged_at),
            FRAMES,
            format!("image bytes {first} to {last} were not received"),
            None,
        );
    }

    // the reassembled image through the generic rules
    let view = View {
        data: &image,
        map: OffMap::Segs(segs),
    };
    super::ft3185::model_code(ctx, &view, 0)?;
    check_mount(
        ctx,
        &view,
        &Mount {
            format: "ft3185_image",
            layout: "image",
            base: 0,
            prefix: "",
        },
    )
}
