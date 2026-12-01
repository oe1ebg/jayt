//! Rules of the RT document: `ft3185_rt_layout`, `ft3185_rt_header_*`, `ft3185_rt_program_versions`,
//! `ft3185_rt_struct_version`, `ft3185_rt_image_marker`, then the byte accounting of the document and of the image it
//! embeds.
//!
//! Constants come from the rules `ft3185_rt_layout_detection` and `ft3185_rt_header` of `normalisation.json` and from
//! the `params` of the check rules; the places from `fields.json`.

use std::collections::BTreeMap;

use crate::spec::Field;
use rigpack_codec::check::accounting::Mount;
use rigpack_codec::check::view::View;
use rigpack_codec::format::walker::hex;
use serde_json::Value;

use super::{image, raw_values, sum8, Out};
use crate::error::{Error, Result};

const HEADER: &str = "ft3185_rt.header";

fn text_of(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

fn int_of(f: &Field, b: &[u8]) -> Option<i64> {
    raw_values(f, b).first().map(|&(_, v)| v)
}

/// Rules `ft3185_rt_header_constants` and `ft3185_rt_header_checksum`.
fn header(out: &mut Out, bytes: &[u8]) -> Result<()> {
    let spec = out.ctx.spec;
    let norm = spec
        .normalisation_rule("ft3185_rt_header")
        .ok_or_else(|| Error::Spec("normalisation rule ft3185_rt_header missing".into()))?;
    let p = &norm["params"];
    for f in spec.fields_of(HEADER) {
        let Some(b) = bytes.get(f.offset..f.offset + f.size) else {
            continue;
        };
        let name = f.key.rsplit('.').next().unwrap_or(&f.key);
        let mismatch = |out: &mut Out, what: &str| {
            out.emit(
                "ft3185_rt_header_constants",
                Some(f.offset),
                HEADER,
                format!("{what} is not the constant of every file"),
                None,
            );
        };
        let got = int_of(f, b);
        match name {
            "radio_name" | "radio_number" => {
                if p[name].as_str().is_some_and(|w| w != text_of(b)) {
                    mismatch(out, &format!("{name} \"{}\"", text_of(b)));
                }
            }
            "file_version" => {
                if p["file_version"].as_i64().is_some_and(|w| Some(w) != got) {
                    mismatch(out, "file version");
                }
            }
            "header_size" => {
                let want = spec.record(HEADER).map(|x| x.size as i64);
                if want.is_some() && want != got {
                    mismatch(out, "header size");
                }
            }
            _ => {
                if let Some(sec) = name.strip_suffix("_groups") {
                    if p["groups"][sec].as_i64().is_some_and(|w| Some(w) != got) {
                        mismatch(out, &format!("{sec} group count"));
                    }
                } else if let Some(sec) = name.strip_suffix("_offset") {
                    let got = got.unwrap_or(-1) as u64;
                    if p["offsets"][sec].as_u64().is_some_and(|w| w != got) {
                        mismatch(out, &format!("{sec} offset"));
                    }
                } else if let Some(sec) = name.strip_suffix("_count") {
                    let got = got.unwrap_or(-1) as u64;
                    if p["counts"][sec].as_u64().is_some_and(|w| w != got) {
                        mismatch(out, &format!("{sec} count"));
                    }
                }
            }
        }
    }
    // the checksum: sum of bytes 0 to 92 modulo 256
    if let Some(cs) = spec.field("ft3185_rt.header.checksum") {
        if let Some(&stored) = bytes.get(cs.offset) {
            if stored != sum8(&bytes[..cs.offset]) {
                out.emit(
                    "ft3185_rt_header_checksum",
                    Some(cs.offset),
                    HEADER,
                    "the header checksum is not the sum of bytes 0 to 92",
                    None,
                );
            }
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
        .ok_or_else(|| Error::Spec(format!("region {region} missing")))?;
    let strings = |rule: &str, key: &str| -> Result<Vec<String>> {
        Ok(out
            .ctx
            .param(rule, key)?
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    };
    let known = strings("ft3185_rt_program_versions", "known")?;
    let zero_ok = strings("ft3185_rt_program_versions", "zero_allowed")?;
    let known_struct: Vec<i64> = out
        .ctx
        .param("ft3185_rt_struct_version", "known")?
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    // the fields whose document key ends in `.version` and that have parts: major, minor, build
    let mut versions: BTreeMap<&str, Vec<(usize, &Field)>> = BTreeMap::new();
    for f in spec.fields_of(region) {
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
        if !(known.contains(&version) || (version == "0.0.0" && zero_ok.iter().any(|z| z == step)))
        {
            out.emit(
                "ft3185_rt_program_versions",
                Some(base + parts[0].1.offset),
                region,
                format!("the program version {version} of `{step}` is not a known one"),
                Some(format!("$.{key}")),
            );
        }
    }
    if let Some(f) = spec.field("ft3185_rt.common.struct_version") {
        if let Some(b) = bytes.get(base + f.offset..base + f.offset + f.size) {
            let v = int_of(f, b).unwrap_or(-1);
            if !known_struct.contains(&v) {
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

/// An RT document.
pub(super) fn check(out: &mut Out, bytes: &[u8]) -> Result<()> {
    let spec = out.ctx.spec;
    let rule = spec
        .normalisation_rule("ft3185_rt_layout_detection")
        .ok_or_else(|| {
            Error::Spec("normalisation rule ft3185_rt_layout_detection missing".into())
        })?;
    let size = rule["params"]["size"]
        .as_u64()
        .ok_or_else(|| Error::Spec("ft3185_rt_layout_detection: size missing".into()))?
        as usize;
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

    // the image-state marker (rule ft3185_rt_image_marker)
    let state = spec
        .region("ft3185_rt.image_state")
        .ok_or_else(|| Error::Spec("region ft3185_rt.image_state missing".into()))?;
    let markers: Vec<&str> = rule["params"]["markers"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let found = bytes.get(state.offset..state.offset + state.size);
    let known = found
        .and_then(|b| std::str::from_utf8(b).ok())
        .is_some_and(|m| markers.contains(&m));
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

    let view = View::file(bytes);
    out.account(
        &view,
        &Mount {
            format: "ft3185_rt",
            layout: "default",
            base: 0,
        },
    );
    let image_region = spec
        .region("ft3185_rt.image")
        .ok_or_else(|| Error::Spec("region ft3185_rt.image missing".into()))?;
    image::embedded(out, &view, image_region.offset)
}
