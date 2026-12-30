//! Check rules of the RT Systems documents of the FTX-1 (`ftx1_rt`): the container rules `rt_layout`,
//! `rt_header_constants`, `rt_header_checksum`, `rt_program_versions` and `rt_struct_version`, then the generic rules
//! on the document (the mount rules of the pack, the ones the microSD body uses), then the image rules of the pack on
//! the embedded image at its offset in the file. When `rt_layout` reports, it is the only finding.
//!
//! Constants come from the rules `rt_layout_detection` and `rt_header` of `normalisation.json` and from the `params`
//! of the check rules; the places from `fields.json`. Every finding takes its code, severity and `fatal` flag from the
//! rule of `check.json` it names; the pack removes no finding of the kit. The rule `rt_country_recorded` judges a
//! document, not a file: `CountryRule` runs it in the kit's check of a radio document.

use std::collections::BTreeMap;

use rigpack_codec::check::sum8;
use rigpack_codec::format::walker::stored_int;
use rigpack_codec::{CheckInput, CheckRule, Ctx, Error, Finding, Result, Severity};
use serde_json::Value;

use crate::check::{check_at, report};
use crate::rt::{self, FORMAT};
use crate::sd_check::check_file_bytes;
use crate::spec::Field;

/// The path prefix of a document finding of the embedded image.
const IMAGE_PATH: &str = "$.vendor.rtsystems.image.";

/// The rule of the pack for `ftx1_rt` files.
pub(crate) struct RtRule;

impl CheckRule for RtRule {
    fn key(&self) -> &'static str {
        "ftx1_rt_rules"
    }

    fn code(&self) -> &'static str {
        "structure"
    }

    fn formats(&self) -> &'static [&'static str] {
        &[FORMAT]
    }

    fn run(&self, ctx: &Ctx) -> Vec<Finding> {
        report(check(ctx))
    }
}

/// Rule `rt_country_recorded` (code `missing-country`): a radio document with a `vendor.rtsystems` section records the
/// RadioCountry of its conversion (the `recorded_in` key of rule `rt_country`).
pub(crate) struct CountryRule;

impl CheckRule for CountryRule {
    fn key(&self) -> &'static str {
        "rt_country_recorded"
    }

    fn code(&self) -> &'static str {
        "missing-country"
    }

    fn input(&self) -> CheckInput {
        CheckInput::Document
    }

    fn formats(&self) -> &'static [&'static str] {
        &[FORMAT]
    }

    fn run(&self, ctx: &Ctx) -> Vec<Finding> {
        let Some(doc) = ctx.document else {
            return Vec::new();
        };
        let recorded_in = ctx
            .spec
            .normalisation_rule("rt_country")
            .and_then(|r| r["params"]["recorded_in"].as_str())
            .unwrap_or("vendor.rtsystems.conversion.radio_country");
        let has = |path: &str| {
            path.split('.')
                .try_fold(doc, |cur, part| cur.get(part))
                .is_some_and(|v| !v.is_null())
        };
        if has("vendor.rtsystems") && !has(recorded_in) {
            return vec![Finding::new(
                "missing-country",
                Severity::Warning,
                "rt_country_recorded",
                None,
                FORMAT,
                "the document does not record the RadioCountry used for the conversion; name it before importing",
            )
            .with_path(format!("$.{recorded_in}"))];
        }
        Vec::new()
    }
}

fn text_of(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

fn int_of(f: &Field, b: &[u8]) -> Option<i64> {
    stored_int(f, b)
        .ok()
        .flatten()
        .and_then(|v| i64::try_from(v).ok())
}

/// The layout by rule `rt_layout_detection`: the layout whose marker region holds a marker in a file at least as long
/// as the layout; the larger layout wins when both do. The error is the message of `rt_layout`.
fn layout_of(bytes: &[u8]) -> Result<std::result::Result<String, String>> {
    let mut hits = rt::marker_layouts(bytes, true)?;
    hits.sort();
    if let Some((_, name, _)) = hits.pop() {
        return Ok(Ok(name));
    }
    let short = rt::marker_layouts(bytes, false)?;
    Ok(Err(match short.first() {
        Some((n, _, _)) => format!(
            "no layout matches: the file has {} bytes, the layout of its marker needs {n}",
            bytes.len()
        ),
        None => format!(
            "no layout matches: no image-state marker at a layout position in {} bytes",
            bytes.len()
        ),
    }))
}

fn check(ctx: &Ctx) -> Result<Vec<Finding>> {
    let bytes = ctx.bytes;
    let layout = match layout_of(bytes)? {
        Ok(l) => l,
        Err(msg) => {
            return Ok(ctx
                .finding("rt_layout", Some(0), FORMAT, msg)
                .into_iter()
                .collect());
        }
    };
    let mut out = Vec::new();
    header(ctx, &mut out)?;
    common(ctx, &mut out)?;
    out.extend(check_file_bytes(ctx, FORMAT, &layout)?);
    // the embedded radio image; rule in code: it is the region `image_<layout>` of the document
    let spec = ctx.spec;
    let image = spec
        .region(&format!("{FORMAT}.image_{layout}"))
        .ok_or_else(|| Error::Spec(format!("region {FORMAT}.image_{layout} missing")))?;
    let size = spec
        .format("ftx1_image")
        .and_then(|f| f.layout(&layout))
        .map(|l| l.size)
        .ok_or_else(|| Error::Spec(format!("ftx1_image has no layout {layout}")))?;
    for mut f in check_at(ctx, image.offset, size)? {
        f.path = f
            .path
            .take()
            .map(|p| format!("{IMAGE_PATH}{}", p.strip_prefix("$.").unwrap_or(&p)));
        out.push(f);
    }
    Ok(out)
}

/// Rules `rt_header_constants` and `rt_header_checksum`.
fn header(ctx: &Ctx, out: &mut Vec<Finding>) -> Result<()> {
    let (spec, bytes) = (ctx.spec, ctx.bytes);
    let rec = format!("{FORMAT}.header");
    let p = ctx
        .spec
        .normalisation_rule("rt_header")
        .and_then(|r| r.get("params"))
        .ok_or_else(|| Error::Spec("normalisation rule rt_header missing".into()))?;
    let mut expected_table: Vec<(usize, u64, u64)> = Vec::new(); // (offset, want, got)
    for f in spec.fields_of(&rec) {
        let Some(b) = bytes.get(f.offset..f.offset + f.size) else {
            continue;
        };
        let name = f.key.rsplit('.').next().unwrap_or(&f.key);
        let mut mismatch = |what: &str| {
            out.extend(ctx.finding(
                "rt_header_constants",
                Some(f.offset),
                &rec,
                format!("{what} is not the constant of every file"),
            ));
        };
        match name {
            "radio_name" | "radio_number" => {
                if p[name].as_str().is_some_and(|w| w != text_of(b)) {
                    mismatch(&format!("{name} \"{}\"", text_of(b)));
                }
            }
            "file_version" => {
                if p["file_version"]
                    .as_i64()
                    .is_some_and(|w| Some(w) != int_of(f, b))
                {
                    mismatch("file version");
                }
            }
            _ => {
                if let Some(sec) = name.strip_suffix("_groups") {
                    if p["groups"][sec]
                        .as_i64()
                        .is_some_and(|w| Some(w) != int_of(f, b))
                    {
                        mismatch(&format!("{sec} group count"));
                    }
                } else if let Some(sec) = name.strip_suffix("_offset") {
                    let got = int_of(f, b).unwrap_or(-1) as u64;
                    if let Some(reg) = spec.region(&format!("{FORMAT}.{sec}")) {
                        expected_table.push((f.offset, reg.offset as u64, got));
                    }
                } else if let Some(sec) = name.strip_suffix("_count") {
                    let got = int_of(f, b).unwrap_or(-1) as u64;
                    if let Some(reg) = spec.region(&format!("{FORMAT}.{sec}")) {
                        let groups = p["groups"][sec].as_u64().unwrap_or(1).max(1);
                        let want = reg.count.unwrap_or(1) as u64 / groups;
                        expected_table.push((f.offset, want, got));
                    }
                }
            }
        }
    }
    // the checksum: sum of bytes 0 to 92 modulo 256
    if let Some(cs) = spec.field(&format!("{rec}.checksum")) {
        if let Some(&stored) = bytes.get(cs.offset) {
            if stored != sum8(&bytes[..cs.offset]) {
                out.extend(ctx.finding(
                    "rt_header_checksum",
                    Some(cs.offset),
                    &rec,
                    "the header checksum is not the sum of bytes 0 to 92",
                ));
            }
        }
    }
    // the section table of the header must be that of the regions of the layout (rule rt_header_checksum)
    if let Some(&(off, ..)) = expected_table
        .iter()
        .filter(|(_, want, got)| want != got)
        .min_by_key(|(off, ..)| *off)
    {
        out.extend(ctx.finding(
            "rt_header_checksum",
            Some(off),
            &rec,
            "the section table of the header disagrees with the regions of the layout",
        ));
    }
    Ok(())
}

/// Rules `rt_program_versions` and `rt_struct_version` on the common data.
fn common(ctx: &Ctx, out: &mut Vec<Finding>) -> Result<()> {
    let (spec, bytes) = (ctx.spec, ctx.bytes);
    let region = format!("{FORMAT}.common");
    let base = spec
        .region(&region)
        .map(|x| x.offset)
        .ok_or_else(|| Error::Spec(format!("region {region} missing")))?;
    let list = |rule: &str, key: &str| -> Result<Vec<&str>> {
        Ok(ctx
            .param(rule, key)?
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default())
    };
    let known = list("rt_program_versions", "known")?;
    let zero_ok = list("rt_program_versions", "zero_allowed")?;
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
            out.extend(
                ctx.finding(
                    "rt_program_versions",
                    Some(base + parts[0].1.offset),
                    &region,
                    format!("the program version {version} of `{step}` is not a known one"),
                )
                .map(|f| f.with_path(format!("$.{key}"))),
            );
        }
    }
    let known_struct: Vec<i64> = ctx
        .param("rt_struct_version", "known")?
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    if let Some(f) = spec.field(&format!("{region}.struct_version")) {
        if let Some(b) = bytes.get(base + f.offset..base + f.offset + f.size) {
            let v = int_of(f, b).unwrap_or(-1);
            if !known_struct.contains(&v) {
                let finding = ctx.finding(
                    "rt_struct_version",
                    Some(base + f.offset),
                    &region,
                    format!("structure version {v} is not a known one"),
                );
                out.extend(finding.map(|fd| match f.doc_key.as_deref() {
                    Some(k) => fd.with_path(format!("$.{k}")),
                    None => fd,
                }));
            }
        }
    }
    Ok(())
}
