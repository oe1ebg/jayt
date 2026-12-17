//! Rules of the RT document: `ft3185_rt_layout`, `ft3185_rt_header_constants`, `ft3185_rt_header_checksum`,
//! `ft3185_rt_program_versions`, `ft3185_rt_struct_version`, `ft3185_rt_image_marker`, then the byte accounting on the
//! document, on its stored copies and on the image it embeds.
//!
//! Constants come from the rules `ft3185_rt_layout_detection` and `ft3185_rt_header` of `normalisation.json` and from
//! the `params` of the check rules; the places from `fields.json`.

use std::collections::BTreeMap;

use rigpack_codec::check::accounting::Mount;
use rigpack_codec::check::view::{OffMap, View};
use rigpack_codec::format::walker::stored_int;
use rigpack_spec::Field;
use serde_json::Value;

use super::{image, regions, Out};
use crate::error::{Error, Result};
use crate::format::walker::hex;

fn missing(what: impl std::fmt::Display) -> Error {
    Error::Spec(format!("{what} missing"))
}

fn text_of(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// The stored number of a field (of its first element).
fn int_of(f: &Field, b: &[u8]) -> Option<i64> {
    let each = f.size / f.count.unwrap_or(1).max(1);
    stored_int(f, b.get(..each)?)
        .ok()
        .flatten()
        .and_then(|v| i64::try_from(v).ok())
}

/// The sum of the bytes modulo 256.
fn sum8(b: &[u8]) -> u8 {
    b.iter().fold(0, |a, &x| a.wrapping_add(x))
}

/// Rules `ft3185_rt_header_constants` and `ft3185_rt_header_checksum`.
fn header(out: &mut Out, bytes: &[u8]) -> Result<()> {
    let spec = out.ctx.spec;
    let region = "ft3185_rt.header";
    let p = &spec
        .normalisation_rule("ft3185_rt_header")
        .ok_or_else(|| missing("normalisation rule ft3185_rt_header"))?["params"];
    for f in spec.record_fields(region) {
        let Some(b) = bytes.get(f.offset..f.offset + f.size) else {
            continue;
        };
        let name = f.key.rsplit('.').next().unwrap_or(&f.key);
        let differs = |want: Option<u64>| {
            want.is_some_and(|w| int_of(f, b).and_then(|v| u64::try_from(v).ok()) != Some(w))
        };
        let what = match name {
            "radio_name" | "radio_number" => p[name]
                .as_str()
                .is_some_and(|w| w != text_of(b))
                .then(|| format!("{name} \"{}\"", text_of(b))),
            "file_version" => differs(p["file_version"].as_u64()).then(|| "file version".into()),
            "header_size" => {
                differs(spec.record(region).map(|x| x.size as u64)).then(|| "header size".into())
            }
            _ => [
                ("_groups", "groups", "group count"),
                ("_offset", "offsets", "offset"),
                ("_count", "counts", "count"),
            ]
            .iter()
            .find_map(|(suffix, table, label)| {
                let section = name.strip_suffix(suffix)?;
                differs(p[*table][section].as_u64()).then(|| format!("{section} {label}"))
            }),
        };
        if let Some(what) = what {
            out.emit(
                "ft3185_rt_header_constants",
                Some(f.offset),
                region,
                format!("{what} is not the constant of every file"),
                None,
            );
        }
    }
    let cs = spec
        .field("ft3185_rt.header.checksum")
        .ok_or_else(|| missing("field ft3185_rt.header.checksum"))?;
    if let Some(&stored) = bytes.get(cs.offset) {
        if stored != sum8(&bytes[..cs.offset]) {
            out.emit(
                "ft3185_rt_header_checksum",
                Some(cs.offset),
                region,
                "the header checksum is not the sum of bytes 0 to 92",
                None,
            );
        }
    }
    Ok(())
}

/// Rules `ft3185_rt_program_versions` and `ft3185_rt_struct_version` on the common data.
fn common(out: &mut Out, bytes: &[u8]) -> Result<()> {
    let spec = out.ctx.spec;
    let region = "ft3185_rt.common";
    let base = spec
        .region(region)
        .map(|x| x.offset)
        .ok_or_else(|| missing(format!("region {region}")))?;
    let strings = |key: &str| -> Result<Vec<String>> {
        Ok(out
            .ctx
            .param("ft3185_rt_program_versions", key)?
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default())
    };
    let (known, zero_ok) = (strings("known")?, strings("zero_allowed")?);
    // the fields whose document key ends in `.version` and that have parts: major, minor, build
    let mut versions: BTreeMap<&str, Vec<(usize, &Field)>> = BTreeMap::new();
    for f in spec.record_fields(region) {
        if let (Some(k), Some(part)) = (f.doc_key.as_deref(), f.doc_part) {
            if k.ends_with(".version") {
                versions.entry(k).or_default().push((part, f));
            }
        }
    }
    for (key, mut parts) in versions {
        parts.sort_by_key(|(p, _)| *p);
        let mut text = Vec::new();
        for (_, f) in &parts {
            let Some(b) = bytes.get(base + f.offset..base + f.offset + f.size) else {
                return Ok(());
            };
            text.push(int_of(f, b).unwrap_or(0).to_string());
        }
        let version = text.join(".");
        let step = key.rsplit('.').nth(1).unwrap_or("");
        let ok =
            known.contains(&version) || (version == "0.0.0" && zero_ok.iter().any(|z| z == step));
        if !ok {
            out.emit(
                "ft3185_rt_program_versions",
                Some(base + parts[0].1.offset),
                region,
                format!("the program version {version} of `{step}` is not a known one"),
                Some(format!("$.{key}")),
            );
        }
    }
    let known: Vec<i64> = out
        .ctx
        .param("ft3185_rt_struct_version", "known")?
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    if let Some(f) = spec.field("ft3185_rt.common.struct_version") {
        if let Some(b) = bytes.get(base + f.offset..base + f.offset + f.size) {
            let v = int_of(f, b).unwrap_or(-1);
            if !known.contains(&v) {
                out.emit(
                    "ft3185_rt_struct_version",
                    Some(base + f.offset),
                    region,
                    format!("structure version {v} is not a known one"),
                    f.doc_key.as_deref().map(|k| format!("$.{k}")),
                );
            }
        }
    }
    Ok(())
}

/// Rule `ft3185_rt_image_marker`.
fn marker(out: &mut Out, bytes: &[u8], rule: &Value) -> Result<()> {
    let state = out
        .ctx
        .spec
        .region("ft3185_rt.image_state")
        .ok_or_else(|| missing("region ft3185_rt.image_state"))?;
    let found = bytes.get(state.offset..state.offset + state.size);
    let known = found
        .and_then(|b| std::str::from_utf8(b).ok())
        .is_some_and(|m| {
            rule["params"]["markers"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x == m))
        });
    if !known {
        let shown = found.map_or_else(String::new, |b| {
            std::str::from_utf8(b).map_or_else(|_| hex(b), str::to_owned)
        });
        out.emit(
            "ft3185_rt_image_marker",
            Some(state.offset),
            &state.key,
            format!("image-state marker \"{shown}\" is not a known one"),
            None,
        );
    }
    Ok(())
}

pub(super) fn check(out: &mut Out, bytes: &[u8]) -> Result<()> {
    let spec = out.ctx.spec;
    let rule = spec
        .normalisation_rule("ft3185_rt_layout_detection")
        .ok_or_else(|| missing("normalisation rule ft3185_rt_layout_detection"))?;
    let size = rule["params"]["size"]
        .as_u64()
        .ok_or_else(|| missing("ft3185_rt_layout_detection: size"))? as usize;
    if bytes.len() != size {
        out.emit(
            "ft3185_rt_layout",
            Some(0),
            "ft3185_rt",
            format!(
                "the file has {} bytes, an RT document has {size}",
                bytes.len()
            ),
            None,
        );
        return Ok(());
    }
    header(out, bytes)?;
    common(out, bytes)?;
    marker(out, bytes, rule)?;

    let file = View::file(bytes);
    let mount = Mount {
        format: "ft3185_rt",
        layout: "default",
        base: 0,
    };
    let document = regions::document(spec, &mount, bytes)?;
    out.account(&file, &mount, &document);

    let (stored, segs, copies) = regions::copies(spec, bytes)?;
    let view = View {
        data: &stored,
        map: OffMap::Segs(segs),
    };
    let as_image = Mount {
        format: "ft3185_image",
        layout: "image",
        base: 0,
    };
    out.account(&view, &as_image, &copies);

    let slot = spec
        .region("ft3185_rt.image")
        .ok_or_else(|| missing("region ft3185_rt.image"))?;
    image::embedded(out, &file, slot.offset, "vendor.rtsystems.image.")
}
