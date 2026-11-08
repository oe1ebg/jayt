//! Rules of the RT Systems documents: `rt_layout`, `rt_header_*`, `rt_program_versions`, `rt_struct_version` for the
//! FTX-1 and their `ft3185_rt_*` counterparts, then the generic rules on the document and on the image it embeds.
//!
//! Constants come from the rules `rt_layout_detection`, `rt_header`, `ft3185_rt_layout_detection` and
//! `ft3185_rt_header` of `normalisation.json` and from the `params` of the check rules; the places from `fields.json`.

use std::collections::BTreeMap;

use serde_json::Value;

use super::mount::{check_mount, raw_values, Mount};
use super::view::View;
use super::{marker_list, sum8, Ctx};
use crate::error::{Error, Result};
use crate::format::walker::hex;
use crate::spec::Field;

fn spec_err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Spec(msg.into()))
}

/// Which rules a document family reports with.
struct Rules {
    fmt: &'static str,
    /// Rule of `normalisation.json` with the header constants.
    header: &'static str,
    constants: &'static str,
    checksum: &'static str,
    versions: &'static str,
    struct_version: &'static str,
    /// The header holds the offsets and counts of the sections as constants (FT-3185), or they are compared with the
    /// regions of the layout and reported as a `structure` finding (FTX-1).
    constants_include_layout: bool,
}

const FTX1: Rules = Rules {
    fmt: "ftx1_rt",
    header: "rt_header",
    constants: "rt_header_constants",
    checksum: "rt_header_checksum",
    versions: "rt_program_versions",
    struct_version: "rt_struct_version",
    constants_include_layout: false,
};

const FT3185: Rules = Rules {
    fmt: "ft3185_rt",
    header: "ft3185_rt_header",
    constants: "ft3185_rt_header_constants",
    checksum: "ft3185_rt_header_checksum",
    versions: "ft3185_rt_program_versions",
    struct_version: "ft3185_rt_struct_version",
    constants_include_layout: true,
};

fn text_of(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

fn int_of(f: &Field, b: &[u8]) -> Option<i64> {
    raw_values(f, b).first().map(|&(_, v)| v)
}

/// Rules `*_header_constants` and `*_header_checksum`.
fn header(ctx: &mut Ctx, bytes: &[u8], r: &Rules, layout: Option<&str>) -> Result<()> {
    let spec = ctx.spec;
    let region = format!("{}.header", r.fmt);
    let rec = format!("{}.header", r.fmt);
    let Some(norm) = spec.normalisation_rule(r.header) else {
        return spec_err(format!("normalisation rule {} missing", r.header));
    };
    let p = &norm["params"];
    let mut expected_table: Vec<(usize, usize, u64, u64)> = Vec::new(); // (offset, size, want, got)
    for f in spec.fields_of(&rec) {
        let Some(b) = bytes.get(f.offset..f.offset + f.size) else {
            continue;
        };
        let name = f.key.rsplit('.').next().unwrap_or(&f.key);
        let mismatch = |ctx: &mut Ctx, what: &str| {
            ctx.emit(
                r.constants,
                Some(f.offset),
                &region,
                format!("{what} is not the constant of every file"),
                None,
            );
        };
        match name {
            "radio_name" | "radio_number" => {
                if p[name].as_str().is_some_and(|w| w != text_of(b)) {
                    mismatch(ctx, &format!("{name} \"{}\"", text_of(b)));
                }
            }
            "file_version" => {
                if p["file_version"]
                    .as_i64()
                    .is_some_and(|w| Some(w) != int_of(f, b))
                {
                    mismatch(ctx, "file version");
                }
            }
            "header_size" if r.constants_include_layout => {
                let want = spec.record(&rec).map(|x| x.size as i64);
                if want.is_some() && want != int_of(f, b) {
                    mismatch(ctx, "header size");
                }
            }
            _ => {
                if let Some(sec) = name.strip_suffix("_groups") {
                    if p["groups"][sec]
                        .as_i64()
                        .is_some_and(|w| Some(w) != int_of(f, b))
                    {
                        mismatch(ctx, &format!("{sec} group count"));
                    }
                } else if let Some(sec) = name.strip_suffix("_offset") {
                    let got = int_of(f, b).unwrap_or(-1) as u64;
                    if r.constants_include_layout {
                        if p["offsets"][sec].as_u64().is_some_and(|w| w != got) {
                            mismatch(ctx, &format!("{sec} offset"));
                        }
                    } else if let Some(reg) = spec.region(&format!("{}.{sec}", r.fmt)) {
                        expected_table.push((f.offset, f.size, reg.offset as u64, got));
                    }
                } else if let Some(sec) = name.strip_suffix("_count") {
                    let got = int_of(f, b).unwrap_or(-1) as u64;
                    if r.constants_include_layout {
                        if p["counts"][sec].as_u64().is_some_and(|w| w != got) {
                            mismatch(ctx, &format!("{sec} count"));
                        }
                    } else if let Some(reg) = spec.region(&format!("{}.{sec}", r.fmt)) {
                        let groups = p["groups"][sec].as_u64().unwrap_or(1).max(1);
                        let want = reg.count.unwrap_or(1) as u64 / groups;
                        expected_table.push((f.offset, f.size, want, got));
                    }
                }
            }
        }
    }
    let _ = layout;

    // the checksum: sum of bytes 0 to 92 modulo 256
    if let Some(cs) = spec
        .fields
        .iter()
        .find(|f| f.key == format!("{rec}.checksum"))
    {
        if let Some(&stored) = bytes.get(cs.offset) {
            if stored != sum8(&bytes[..cs.offset]) {
                ctx.emit(
                    r.checksum,
                    Some(cs.offset),
                    &region,
                    "the header checksum is not the sum of bytes 0 to 92",
                    None,
                );
            }
        }
    }
    // FTX-1: the section table of the header must be that of the regions of the layout (rule rt_header_checksum)
    if let Some(&(off, ..)) = expected_table
        .iter()
        .filter(|(_, _, want, got)| want != got)
        .min_by_key(|(off, ..)| *off)
    {
        ctx.emit(
            r.checksum,
            Some(off),
            &region,
            "the section table of the header disagrees with the regions of the layout",
            None,
        );
    }
    Ok(())
}

/// Rules `*_program_versions` and `*_struct_version` on the common data.
fn common(ctx: &mut Ctx, bytes: &[u8], r: &Rules) -> Result<()> {
    let spec = ctx.spec;
    let region = format!("{}.common", r.fmt);
    let base = spec
        .region(&region)
        .map(|x| x.offset)
        .ok_or_else(|| Error::Spec(format!("region {region} missing")))?;
    let known: Vec<&str> = ctx
        .param(r.versions, "known")?
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let zero_ok: Vec<&str> = ctx
        .param(r.versions, "zero_allowed")?
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    // the fields whose document key ends in `.version` and that have parts: major, minor, build
    let mut versions: BTreeMap<&str, Vec<(usize, &Field)>> = BTreeMap::new();
    for f in spec.fields_of(&region) {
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
            known.contains(&version.as_str()) || (version == "0.0.0" && zero_ok.contains(&step));
        if !ok {
            ctx.emit(
                r.versions,
                Some(base + parts[0].1.offset),
                &region,
                format!("the program version {version} of `{step}` is not a known one"),
                Some(format!("$.{key}")),
            );
        }
    }
    let known_struct: Vec<i64> = ctx
        .param(r.struct_version, "known")?
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    if let Some(f) = spec
        .fields
        .iter()
        .find(|f| f.key == format!("{region}.struct_version"))
    {
        if let Some(b) = bytes.get(base + f.offset..base + f.offset + f.size) {
            let v = int_of(f, b).unwrap_or(-1);
            if !known_struct.contains(&v) {
                ctx.emit(
                    r.struct_version,
                    Some(base + f.offset),
                    &region,
                    format!("structure version {v} is not a known one"),
                    f.doc_key.as_deref().map(|k| format!("$.{k}")),
                );
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------- FTX-1

/// The layout of an FTX-1 RT document by rule `rt_layout_detection`: the layout whose marker region holds a marker in
/// a file at least as long as the layout; the larger layout wins when both do. Also the sizes of the layouts that have
/// the marker but do not fit, for the message.
fn ftx1_layout(ctx: &Ctx, bytes: &[u8]) -> Result<std::result::Result<String, String>> {
    let spec = ctx.spec;
    let Some(rule) = spec.normalisation_rule("rt_layout_detection") else {
        return spec_err("normalisation rule rt_layout_detection missing");
    };
    let markers = marker_list(rule);
    let regions = rule["params"]["marker_regions"]
        .as_object()
        .ok_or_else(|| Error::Spec("rt_layout_detection: marker_regions missing".into()))?;
    let fmt = spec
        .format("ftx1_rt")
        .ok_or_else(|| Error::Spec("format ftx1_rt missing".into()))?;
    let mut hits: Vec<(usize, String)> = Vec::new();
    let mut short: Vec<usize> = Vec::new();
    for l in &fmt.layouts {
        let Some(reg) = regions
            .get(&l.name)
            .and_then(Value::as_str)
            .and_then(|k| spec.region(k))
        else {
            continue;
        };
        let has = bytes
            .get(reg.offset..reg.offset + reg.size)
            .and_then(|b| std::str::from_utf8(b).ok())
            .is_some_and(|m| markers.contains(&m));
        if has && bytes.len() >= l.size {
            hits.push((l.size, l.name.clone()));
        } else if has {
            short.push(l.size);
        }
    }
    hits.sort();
    Ok(match hits.pop() {
        Some((_, name)) => Ok(name),
        None => Err(match short.first() {
            Some(n) => format!(
                "no layout matches: the file has {} bytes, the layout of its marker needs {n}",
                bytes.len()
            ),
            None => format!(
                "no layout matches: no image-state marker at a layout position in {} bytes",
                bytes.len()
            ),
        }),
    })
}

pub(crate) fn check_ftx1(ctx: &mut Ctx, bytes: &[u8]) -> Result<()> {
    let layout = match ftx1_layout(ctx, bytes)? {
        Ok(l) => l,
        Err(msg) => {
            ctx.emit("rt_layout", Some(0), "ftx1_rt", msg, None);
            return Ok(());
        }
    };
    header(ctx, bytes, &FTX1, Some(&layout))?;
    common(ctx, bytes, &FTX1)?;
    let view = View::file(bytes);
    check_mount(
        ctx,
        &view,
        &Mount {
            format: "ftx1_rt",
            layout: &layout,
            base: 0,
            prefix: "",
        },
    )?;
    // the embedded radio image; rule in code: it is the region `image_<layout>` of the document
    let image = ctx
        .spec
        .region(&format!("ftx1_rt.image_{layout}"))
        .ok_or_else(|| Error::Spec(format!("region ftx1_rt.image_{layout} missing")))?;
    check_mount(
        ctx,
        &view,
        &Mount {
            format: "ftx1_image",
            layout: &layout,
            base: image.offset,
            prefix: "vendor.rtsystems.image.",
        },
    )
}

// ---------------------------------------------------------------------------------------------- FT-3185

pub(crate) fn check_ft3185(ctx: &mut Ctx, bytes: &[u8]) -> Result<()> {
    let spec = ctx.spec;
    let Some(rule) = spec.normalisation_rule("ft3185_rt_layout_detection") else {
        return spec_err("normalisation rule ft3185_rt_layout_detection missing");
    };
    let size = rule["params"]["size"]
        .as_u64()
        .ok_or_else(|| Error::Spec("ft3185_rt_layout_detection: size missing".into()))?
        as usize;
    if bytes.len() != size {
        ctx.emit(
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
    header(ctx, bytes, &FT3185, None)?;
    common(ctx, bytes, &FT3185)?;

    // the image-state marker (rule ft3185_rt_image_marker)
    let state = spec
        .region("ft3185_rt.image_state")
        .ok_or_else(|| Error::Spec("region ft3185_rt.image_state missing".into()))?;
    let markers = marker_list(rule);
    let found = bytes.get(state.offset..state.offset + state.size);
    let known = found
        .and_then(|b| std::str::from_utf8(b).ok())
        .is_some_and(|m| markers.contains(&m));
    if !known {
        let shown = found.map_or_else(String::new, |b| {
            std::str::from_utf8(b).map_or_else(|_| hex(b), str::to_owned)
        });
        ctx.emit(
            "ft3185_rt_image_marker",
            Some(state.offset),
            &state.key,
            format!("image-state marker \"{shown}\" is not a known one"),
            None,
        );
    }

    let view = View::file(bytes);
    check_mount(
        ctx,
        &view,
        &Mount {
            format: "ft3185_rt",
            layout: "default",
            base: 0,
            prefix: "",
        },
    )?;
    let image = spec
        .region("ft3185_rt.image")
        .ok_or_else(|| Error::Spec("region ft3185_rt.image missing".into()))?;
    super::ft3185::check_embedded_image(ctx, &view, image.offset, "vendor.rtsystems.image.")
}
