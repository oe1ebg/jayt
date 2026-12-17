//! Rules of the clone stream (`ft3185_wire_*`): the frame grammar, the checksum of each frame, the place of the frames
//! in the image, coverage and the end frame. The assembled image then goes through the rules of the radio image, and
//! every finding has the file offset of its byte inside its frame.

use rigpack_codec::check::accounting::Mount;
use rigpack_codec::check::view::{OffMap, Seg, View};

use super::{image, regions, Out};
use crate::error::Result;
use crate::format::ft3185_wire::{sum, Facts, FRAMES};

const START: &str = "ft3185_wire.start";

pub(super) fn check(out: &mut Out, bytes: &[u8]) -> Result<()> {
    let spec = out.ctx.spec;
    let f = Facts::load(spec)?;
    if !bytes.starts_with(&f.start) {
        out.emit(
            "ft3185_wire_start",
            Some(0),
            START,
            "the stream does not begin with the start frame",
            None,
        );
        return Ok(());
    }

    let size = f.image_size;
    let mut img = vec![f.fill; size];
    let mut got = vec![false; size];
    let mut segs: Vec<Seg> = Vec::new();
    let mut pos = f.start.len();
    let mut end_at = None;
    let ranged: Vec<_> = spec
        .fields_of(&f.record)
        .filter(|x| x.range.is_some() && !x.derived)
        .collect();
    while pos < bytes.len() {
        let rest = &bytes[pos..];
        if rest[0] == f.marker {
            let have_length = rest.len() >= 1 + f.length.offset + f.length.size;
            let l = f.number(rest, f.length);
            let why = if !have_length {
                Some(format!(
                    "the frame at {pos} runs beyond the end of the file"
                ))
            } else if l < f.data.offset {
                Some(format!(
                    "the frame at {pos} has length {l}, below {}",
                    f.data.offset
                ))
            } else if f.frame_size(l) > rest.len() {
                Some(format!(
                    "the frame at {pos} runs beyond the end of the file"
                ))
            } else {
                None
            };
            if let Some(why) = why {
                out.emit("ft3185_wire_parse", Some(pos), FRAMES, why, None);
                return Ok(());
            }
            let frame = &rest[..f.frame_size(l)];
            let at = frame.len() - f.sum_width;
            if sum(&frame[..at]) != frame[at] {
                out.emit(
                    "ft3185_wire_frame_checksum",
                    Some(pos + at),
                    FRAMES,
                    "the frame checksum is not the sum of the earlier bytes",
                    None,
                );
            }
            // the ranges of the fields after the kind byte (length, address)
            for x in &ranged {
                let place = crate::format::ft3185_wire::Place {
                    offset: x.offset,
                    size: x.size,
                };
                if 1 + place.offset + place.size > frame.len() {
                    continue;
                }
                let raw = f.number(frame, place) as i64;
                let bound = |k: &str| x.range.as_ref().and_then(|r| r[k].as_i64());
                if bound("min").is_some_and(|lo| raw < lo)
                    || bound("max").is_some_and(|hi| raw > hi)
                {
                    out.emit(
                        "field_range",
                        Some(pos + 1 + x.offset),
                        FRAMES,
                        format!("{} {raw} is outside its range", x.key),
                        None,
                    );
                }
            }
            let addr = f.number(frame, f.address);
            let d = l - f.data.offset;
            if addr.saturating_add(d) > size {
                out.emit(
                    "ft3185_wire_frame_range",
                    Some(pos),
                    FRAMES,
                    format!("the frame at address {addr} reaches beyond the image of {size} bytes"),
                    None,
                );
            } else {
                if f.never_sent
                    .iter()
                    .any(|&(o, s)| addr < o + s && o < addr + d)
                {
                    out.emit(
                        "ft3185_wire_never_sent",
                        Some(pos),
                        FRAMES,
                        format!("the frame at address {addr} covers image bytes that the radio never sends"),
                        None,
                    );
                }
                if got[addr..addr + d].iter().any(|&g| g) {
                    out.emit(
                        "ft3185_wire_overlap",
                        Some(pos),
                        FRAMES,
                        format!("the frame at address {addr} repeats image bytes already received"),
                        None,
                    );
                } else {
                    img[addr..addr + d].copy_from_slice(&frame[1 + f.data.offset..at]);
                    got[addr..addr + d].fill(true);
                    segs.push(Seg {
                        local: addr,
                        len: d,
                        file: pos + 1 + f.data.offset,
                    });
                }
            }
            pos += frame.len();
        } else if f.end.first() == Some(&rest[0]) {
            end_at = Some(pos);
            if !rest.starts_with(&f.end) {
                out.emit(
                    "ft3185_wire_end",
                    Some(pos),
                    FRAMES,
                    "the end frame is not the one of the spec",
                    None,
                );
            }
            let stop = (pos + f.end.len()).min(bytes.len());
            if stop < bytes.len() {
                out.emit(
                    "ft3185_wire_trailing",
                    Some(stop),
                    FRAMES,
                    format!("{} bytes after the end frame", bytes.len() - stop),
                    None,
                );
            }
            break;
        } else {
            out.emit(
                "ft3185_wire_parse",
                Some(pos),
                FRAMES,
                format!("byte {:#04x} is not a frame kind", rest[0]),
                None,
            );
            return Ok(());
        }
    }
    let judged_at = end_at.unwrap_or(bytes.len());
    if end_at.is_none() {
        out.emit(
            "ft3185_wire_end",
            Some(bytes.len()),
            FRAMES,
            "the stream has no end frame",
            None,
        );
    }

    // coverage: every byte of the sent ranges has arrived
    let is_sent = |i: usize| f.sent.iter().any(|&(o, s)| i >= o && i < o + s);
    let first = (0..size).find(|&i| is_sent(i) && !got[i]);
    if let Some(first) = first {
        let last = (first..size)
            .take_while(|&i| !got[i] && is_sent(i))
            .last()
            .unwrap_or(first);
        out.emit(
            "ft3185_wire_coverage",
            Some(judged_at),
            FRAMES,
            format!("image bytes {first} to {last} were not received"),
            None,
        );
    }

    assembled(
        out,
        &View {
            data: &img,
            map: OffMap::Segs(segs),
        },
    )
}

/// The rules of the radio image on the assembled image of `view`. The accounting and the document paths work on image
/// offsets; a finding then moves to the place of its byte in the file, and one at a byte that no frame carried is
/// dropped.
fn assembled(out: &mut Out, view: &View) -> Result<()> {
    image::model_code(out, view, 0)?;
    let mount = Mount {
        format: "ft3185_image",
        layout: "image",
        base: 0,
    };
    let regions = regions::in_use(out.ctx.spec, &mount, view.data)?;
    let first = out.findings.len();
    out.account(&View::file(view.data), &mount, &regions);
    regions::add_paths(out.ctx.spec, (0, ""), &regions, &mut out.findings[first..]);
    for mut finding in out.findings.split_off(first) {
        if let Some(local) = finding.offset {
            let Some(at) = view.file_offset(local) else {
                continue;
            };
            finding.offset = Some(at);
        }
        out.findings.push(finding);
    }
    Ok(())
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
