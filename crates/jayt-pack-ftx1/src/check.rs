//! The check rules of the pack. The six rules of the ADMS-19 container (`adms_parse`, `adms_declared_length`,
//! `adms_library`, `adms_container_constants`, `adms_memory_usage`, `adms_end`) run first, in the core library's order;
//! then the rule of the image, on a bare image or on the image of a container at its offset in the file.
//!
//! The image rule is the kit's generic byte accounting on the image, with what the static regions cannot say
//! about an FTX-1 image, and the two consistency rules of the MEM-CH INFO bitmaps (`bitmap_padding`,
//! `bitmap_mag_unused`). Every finding takes its code, severity and `fatal` flag from the rule of `check.json` it
//! names; the pack removes no finding of the kit.
//!
//! The run-time regions say:
//!
//! - a memory slot that is not in use (its MEM-CH INFO `used` bit is clear) has no record to check;
//! - a placeholder record of `zero_range_nonzero.params.placeholder_records` has no record to check;
//! - the sub-records of a record have regions of their own, so that the undecoded ranges placed by field apply to them
//!   too.

use std::collections::BTreeSet;

use rigpack_codec::check::accounting::{account, spec_regions, Mount};
use rigpack_codec::{CheckRule, Ctx, Detected, Error, Finding, Result};
use serde_json::Value;

use crate::adms;
use crate::image::{self, CHANNEL, FORMAT, MEM_CH_INFO};
use crate::nrbf::{chain, read_stream, Stream, IMAGE, PREFIX, TRAILER};
use crate::spec::{Field, Region, Spec};

const INFO_REGION: &str = "mem_ch_info";

/// The rules of the pack, in the order they run.
pub(crate) fn rules() -> &'static [&'static dyn CheckRule] {
    &[
        &ContainerRule("adms_parse", "structure", adms_parse),
        &ContainerRule("adms_declared_length", "structure", adms_declared_length),
        &ContainerRule("adms_library", "unknown-version", adms_library),
        &ContainerRule(
            "adms_container_constants",
            "unknown-version",
            adms_container_constants,
        ),
        &ContainerRule("adms_memory_usage", "unknown-version", adms_memory_usage),
        &ContainerRule("adms_end", "structure", adms_end),
        &ImageRule,
        &crate::sd_check::SdRule,
        &crate::rt_check::RtRule,
        &crate::rt_check::CountryRule,
    ]
}

/// A defect of the pack (a rule that cannot read its spec) is reported, never dropped.
pub(crate) fn report(result: Result<Vec<Finding>>) -> Vec<Finding> {
    result.unwrap_or_else(|e| {
        vec![Finding::new(
            "structure",
            rigpack_codec::Severity::Error,
            "spec",
            None,
            FORMAT,
            e.to_string(),
        )]
    })
}

/// One rule of the ADMS-19 container: its key, its finding code and its test.
struct ContainerRule(&'static str, &'static str, fn(&Ctx) -> Result<Vec<Finding>>);

impl CheckRule for ContainerRule {
    fn key(&self) -> &'static str {
        self.0
    }

    fn code(&self) -> &'static str {
        self.1
    }

    fn formats(&self) -> &'static [&'static str] {
        &[adms::FORMAT]
    }

    fn run(&self, ctx: &Ctx) -> Vec<Finding> {
        report((self.2)(ctx))
    }
}

/// The finding of `rule` when the stream does not parse and `of_image` says whether the failure is in the image.
fn parse_failure(ctx: &Ctx, rule: &str, of_image: bool) -> Result<Vec<Finding>> {
    match read_stream(ctx.bytes) {
        Err(Error::Parse { location, message }) if (location.region == IMAGE) == of_image => {
            Ok(ctx
                .finding(rule, Some(location.offset), &location.region, message)
                .into_iter()
                .collect())
        }
        Ok(_) | Err(Error::Parse { .. }) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn adms_parse(ctx: &Ctx) -> Result<Vec<Finding>> {
    parse_failure(ctx, "adms_parse", false)
}

/// The radio image is the one record whose length the stream declares.
fn adms_declared_length(ctx: &Ctx) -> Result<Vec<Finding>> {
    parse_failure(ctx, "adms_declared_length", true)
}

/// The findings of `test` on the parsed stream; a stream that does not parse has its own (fatal) rules.
fn on_stream(ctx: &Ctx, test: impl Fn(&Stream) -> Result<Vec<Finding>>) -> Result<Vec<Finding>> {
    match read_stream(ctx.bytes) {
        Ok(st) => test(&st),
        Err(_) => Ok(Vec::new()),
    }
}

fn adms_library(ctx: &Ctx) -> Result<Vec<Finding>> {
    on_stream(ctx, |st| {
        if adms::known_libraries().contains(&st.library.as_str()) {
            return Ok(Vec::new());
        }
        // the name, after its length prefix
        let at = chain(&[
            "ftx1_adms.prefix.library",
            "ftx1_adms.library_record.library_name",
        ])? + 1;
        let message = format!(
            "library name \"{}\" is not a known program version",
            st.library
        );
        let key = ctx.param_str("adms_library", "document_key").ok();
        Ok(ctx
            .finding("adms_library", Some(at), PREFIX, message)
            .map(|f| match key {
                Some(k) => f.with_path(format!("$.{k}")),
                None => f,
            })
            .into_iter()
            .collect())
    })
}

fn adms_container_constants(ctx: &Ctx) -> Result<Vec<Finding>> {
    const RULE: &str = "adms_container_constants";
    on_stream(ctx, |st| {
        let mut out = Vec::new();
        let want = ctx.param(RULE, "stream")?;
        for (name, short, field, got) in [
            ("root id", "root_id", "root_id", st.root_id),
            ("header id", "header_id", "header_id", st.header_id),
            ("major version", "major", "major_version", st.major),
            ("minor version", "minor", "minor_version", st.minor),
        ] {
            if want[short].as_i64() != Some(i64::from(got)) {
                let at = chain(&[
                    "ftx1_adms.prefix.stream_header",
                    &format!("ftx1_adms.stream_header.{field}"),
                ])?;
                out.extend(ctx.finding(
                    RULE,
                    Some(at),
                    PREFIX,
                    format!("stream {name} {got} is not the known value"),
                ));
            }
        }
        let known = |key: &str, got: &str| -> Result<bool> {
            Ok(ctx
                .param(RULE, key)?
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(got))))
        };
        if !known("root_class", &st.root_class)? {
            let at = chain(&[
                "ftx1_adms.prefix.root_class",
                "ftx1_adms.fobject_class.header",
                "ftx1_adms.class_header.class_name",
            ])? + 1;
            let message = format!("root class \"{}\" is not the known one", st.root_class);
            out.extend(ctx.finding(RULE, Some(at), PREFIX, message));
        }
        if !known("model_code", &st.model_code)? {
            let at = chain(&["ftx1_adms.prefix.model_code"])?;
            let message = format!("model code \"{}\" is not the known one", st.model_code);
            out.extend(ctx.finding(RULE, Some(at), PREFIX, message));
        }
        Ok(out)
    })
}

/// The `(name, size)` of the layout of the image of `len` bytes.
fn image_layout(spec: &Spec, len: usize) -> Option<(&str, usize)> {
    spec.format(FORMAT)?
        .layouts
        .iter()
        .find(|l| l.size == len)
        .map(|l| (l.name.as_str(), l.size))
}

fn adms_memory_usage(ctx: &Ctx) -> Result<Vec<Finding>> {
    on_stream(ctx, |st| {
        let len = st.image.map_or(0, |i| i.1);
        if st.memory_usage == len as u64 && image_layout(ctx.spec, len).is_some() {
            return Ok(Vec::new());
        }
        let at = chain(&["ftx1_adms.prefix.memory_usage"])?;
        let message = format!(
            "memory usage {} / array length {len} is not the size of a layout of {FORMAT}",
            st.memory_usage
        );
        Ok(ctx
            .finding("adms_memory_usage", Some(at), PREFIX, message)
            .into_iter()
            .collect())
    })
}

fn adms_end(ctx: &Ctx) -> Result<Vec<Finding>> {
    on_stream(ctx, |st| {
        if ctx.bytes.len() <= st.end {
            return Ok(Vec::new());
        }
        let message = format!(
            "{} bytes after the end of the stream",
            ctx.bytes.len() - st.end
        );
        Ok(ctx
            .finding("adms_end", Some(st.end), TRAILER, message)
            .into_iter()
            .collect())
    })
}

struct ImageRule;

impl CheckRule for ImageRule {
    fn key(&self) -> &'static str {
        "ftx1_image_accounting"
    }

    fn code(&self) -> &'static str {
        "structure"
    }

    fn formats(&self) -> &'static [&'static str] {
        &[FORMAT, adms::FORMAT]
    }

    fn run(&self, ctx: &Ctx) -> Vec<Finding> {
        let in_container = ctx.detected.is_some_and(|d| d.format == adms::FORMAT);
        report(if in_container {
            on_stream(ctx, |st| match st.image {
                Some((offset, len)) => check_at(ctx, offset, len),
                None => Ok(Vec::new()),
            })
        } else {
            check_at(ctx, 0, ctx.bytes.len())
        })
    }
}

/// Check the image of `len` bytes at `offset` of the file as a bare image, and give the findings file offsets.
pub(crate) fn check_at(ctx: &Ctx, offset: usize, len: usize) -> Result<Vec<Finding>> {
    let (Some(bytes), Some((layout, _))) = (
        ctx.bytes.get(offset..offset + len),
        image_layout(ctx.spec, len),
    ) else {
        return Ok(Vec::new());
    };
    // the kit names document paths only for the detected format: the image is checked as one
    let radio = ctx.spec.format(FORMAT).map(|f| f.radio.clone());
    let detected = Detected::new(FORMAT, layout, radio.unwrap_or_default(), len);
    let image_ctx = Ctx {
        spec: ctx.spec,
        codec: image::codec(),
        bytes,
        detected: Some(&detected),
        document: None,
        format: ctx.format,
    };
    let mut findings = check(&image_ctx, layout)?;
    for f in &mut findings {
        f.offset = f.offset.map(|at| at + offset);
    }
    Ok(findings)
}

/// A placeholder record: the record key, the byte offset in it and the bytes found there.
pub(crate) type Placeholder = (String, usize, Vec<u8>);

pub(crate) fn placeholders(ctx: &Ctx) -> Result<Vec<Placeholder>> {
    let list = ctx
        .spec
        .check_rule("zero_range_nonzero")
        .and_then(|r| r.params.get("placeholder_records"))
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Spec("zero_range_nonzero.placeholder_records missing".into()))?;
    list.iter()
        .map(|p| {
            let hex = p["hex"].as_str().unwrap_or_default();
            let bytes = rigpack_codec::format::walker::from_hex(hex)
                .ok_or_else(|| Error::Spec("a placeholder record is not hex".into()))?;
            let record = p["record"].as_str().unwrap_or_default().to_owned();
            Ok((record, p["offset"].as_u64().unwrap_or(0) as usize, bytes))
        })
        .collect()
}

/// The bit `i` of a bitmap (`lsb0`).
fn bit(b: &[u8], i: usize) -> bool {
    b.get(i / 8).is_some_and(|x| x & (1 << (i % 8)) != 0)
}

fn info_field<'a>(spec: &'a Spec, key: &str) -> Result<&'a Field> {
    spec.field(&format!("{MEM_CH_INFO}.{key}"))
        .ok_or_else(|| Error::Spec(format!("field {MEM_CH_INFO}.{key} missing")))
}

/// The findings of the image `ctx.bytes`, in the layout `layout`.
fn check(ctx: &Ctx, layout: &str) -> Result<Vec<Finding>> {
    let spec = ctx.spec;
    let mount = Mount {
        format: FORMAT,
        layout,
        base: 0,
    };
    let info = image::region(INFO_REGION)?;
    let used_field = info_field(spec, "used")?;
    let used = ctx
        .bytes
        .get(info.offset + used_field.offset..info.offset + used_field.offset + used_field.size)
        .ok_or_else(|| Error::parse(info.offset, &info.key, "image ends before the region"))?;
    let cats = image::categories(layout)?;
    let regions = run_time_regions(ctx, &mount, used, &cats)?;
    let mut out = account(ctx, &mount, &regions);
    add_paths(spec, ctx.bytes, used, &cats, &regions, &mut out);
    bitmap_rules(ctx, info, used, &cats, &mut out)?;
    Ok(out)
}

/// The regions of the image `ctx.bytes` for the byte accounting (see the module docs).
fn run_time_regions(
    ctx: &Ctx,
    mount: &Mount,
    used: &[u8],
    cats: &[image::Category],
) -> Result<Vec<Region>> {
    let spec = ctx.spec;
    let placeholders = placeholders(ctx)?;
    let mut out = Vec::new();
    for r in spec_regions(spec, mount) {
        let Some(record) = r.record.as_deref().and_then(|k| spec.record(k)) else {
            out.push(r);
            continue;
        };
        let cat = cats.iter().find(|c| c.offset == r.offset);
        if record.key != CHANNEL {
            out.push(r.clone());
            push_elements(spec, &r, &mut out);
            continue;
        }
        // one region per record: a record that is not in use has no record layout
        for i in 0..r.count.unwrap_or(1) {
            let mut one = r.clone();
            one.offset = r.offset + i * record.size;
            one.size = record.size;
            one.count = Some(1);
            let bytes = ctx.bytes.get(one.offset..one.offset + one.size);
            let unused = cat.is_some_and(|c| !bit(used, c.first_slot + i));
            let placeholder = placeholders.iter().any(|(k, at, want)| {
                *k == record.key
                    && bytes.and_then(|b| b.get(*at..*at + want.len())) == Some(want.as_slice())
            });
            if unused || placeholder {
                one.record = None;
                out.push(one);
            } else {
                out.push(one.clone());
                push_elements(spec, &one, &mut out);
            }
        }
    }
    Ok(out)
}

/// Child regions for the sub-records of the record of `r`, so that the ranges placed by field apply to them too.
fn push_elements(spec: &Spec, r: &Region, out: &mut Vec<Region>) {
    let Some(record) = r.record.as_deref() else {
        return;
    };
    for f in spec.record_fields(record) {
        let Some(element) = f.element.as_deref().and_then(|k| spec.record(k)) else {
            continue;
        };
        for n in 0..r.count.unwrap_or(1) {
            let stride = spec.record(record).map_or(0, |x| x.size);
            for i in 0..f.count.unwrap_or(1) {
                let mut child = r.clone();
                child.parent = Some(r.key.clone());
                // neither `decoded` nor `structure`: the values are not checked here
                child.kind = "unknown".into();
                child.offset = r.offset + n * stride + f.offset + i * element.size;
                child.size = element.size;
                child.count = None;
                child.record = Some(element.key.clone());
                out.push(child.clone());
                push_elements(spec, &child, out);
            }
        }
    }
}

/// Give each `value` finding of a field its document path, so that two fields of one byte give two findings, as in the
/// core library. A field is found by the offset and by what the message names (the field key, or the enum).
fn add_paths(
    spec: &Spec,
    bytes: &[u8],
    used: &[u8],
    cats: &[image::Category],
    regions: &[Region],
    findings: &mut [Finding],
) {
    let mut taken = BTreeSet::new();
    for f in findings.iter_mut() {
        let (Some(at), "value", None) = (f.offset, f.code.as_str(), f.path.as_ref()) else {
            continue;
        };
        for r in regions.iter().filter(|r| r.key == f.region) {
            // a sub-record has no path, as in the core library: its record is not the one of its spec region
            if spec.region(&r.key).and_then(|x| x.record.as_ref()) != r.record.as_ref() {
                continue;
            }
            let Some(record) = r.record.as_deref().and_then(|k| spec.record(k)) else {
                continue;
            };
            let Some(i) = at
                .checked_sub(r.offset)
                .map(|d| d / record.size.max(1))
                .filter(|&i| i < r.count.unwrap_or(1))
            else {
                continue;
            };
            let start = r.offset + i * record.size;
            let head = if record.key != CHANNEL {
                if r.count.is_some() {
                    continue;
                }
                String::new()
            } else if let Some(c) = cats
                .iter()
                .find(|c| (c.offset..c.offset + c.count * record.size).contains(&start))
            {
                let slot = (start - c.offset) / record.size;
                if bytes.len() <= at {
                    continue;
                }
                let rank = (0..slot).filter(|&s| bit(used, c.first_slot + s)).count();
                format!("{}[{rank}].", image::section_path(&c.name))
            } else if r.key.ends_with(".home") {
                let base = spec.region(&f.region).map_or(r.offset, |x| x.offset);
                format!("home[{}].", (start - base) / record.size)
            } else {
                continue;
            };
            let message = f.message.clone();
            let named = |x: &&Field| {
                message.starts_with(&format!("{}: ", x.key))
                    || x.enum_key
                        .as_ref()
                        .is_some_and(|e| message.ends_with(&format!(" is not in enum {e}")))
            };
            let field = spec.record_fields(&record.key).into_iter().find(|x| {
                (start + x.offset..start + x.offset + x.size).contains(&at)
                    && named(x)
                    && !taken.contains(&(at, x.key.clone()))
            });
            if let Some((field, key)) = field.and_then(|x| Some((x, x.doc_key.as_ref()?))) {
                taken.insert((at, field.key.clone()));
                f.path = Some(format!("$.{head}{key}"));
                break;
            }
        }
    }
}

/// Rules `bitmap_padding` (a bit beyond the slots is set) and `bitmap_mag_unused` (a derived bitmap has a bit of a
/// slot that is not in use): one finding per bitmap, at the byte of the first such bit.
fn bitmap_rules(
    ctx: &Ctx,
    info: &Region,
    used: &[u8],
    cats: &[image::Category],
    out: &mut Vec<Finding>,
) -> Result<()> {
    let total: usize = cats.iter().map(|c| c.count).sum();
    let mag = image::mag_keys()?;
    for f in ctx
        .spec
        .record_fields(MEM_CH_INFO)
        .into_iter()
        .filter(|f| f.ty == "bitmap")
    {
        let at = info.offset + f.offset;
        let Some(b) = ctx.bytes.get(at..at + f.size) else {
            continue;
        };
        let name = f.key.rsplit('.').next().unwrap_or(&f.key);
        let mut emit = |rule: &str, i: usize, message: String| {
            out.extend(ctx.finding(rule, Some(at + i / 8), &info.key, message));
        };
        if let Some(i) = (total..b.len() * 8).find(|&i| bit(b, i)) {
            emit(
                "bitmap_padding",
                i,
                format!("padding bit {i} of the {name} bitmap is set"),
            );
        }
        if mag.iter().any(|k| k == name) {
            if let Some(i) = (0..total).find(|&i| bit(b, i) && !bit(used, i)) {
                emit(
                    "bitmap_mag_unused",
                    i,
                    format!("bit of unused slot {i} is set in the {name} bitmap"),
                );
            }
        }
    }
    Ok(())
}
