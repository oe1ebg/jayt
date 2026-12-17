//! The check rule of the pack: the kit's generic byte accounting on the image, with what the static regions cannot say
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
use rigpack_codec::{CheckRule, Ctx, Error, Finding, Result};
use serde_json::Value;

use crate::image::{self, CHANNEL, FORMAT, MEM_CH_INFO};
use crate::spec::{Field, Region, Spec};

const INFO_REGION: &str = "mem_ch_info";

/// The rules of the pack.
pub(crate) fn rules() -> &'static [&'static dyn CheckRule] {
    &[&ImageRule]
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
        &[FORMAT]
    }

    fn run(&self, ctx: &Ctx) -> Vec<Finding> {
        // a defect of the pack (a rule that cannot read its spec) is reported, never dropped
        check(ctx).unwrap_or_else(|e| {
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
}

/// A placeholder record: the record key, the byte offset in it and the bytes found there.
type Placeholder = (String, usize, Vec<u8>);

fn placeholders(ctx: &Ctx) -> Result<Vec<Placeholder>> {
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

fn check(ctx: &Ctx) -> Result<Vec<Finding>> {
    let spec = ctx.spec;
    let Some(layout) = spec
        .format(FORMAT)
        .and_then(|f| f.layouts.iter().find(|l| l.size == ctx.bytes.len()))
    else {
        return Ok(Vec::new());
    };
    let mount = Mount {
        format: FORMAT,
        layout: &layout.name,
        base: 0,
    };
    let info = image::region(INFO_REGION)?;
    let used_field = info_field(spec, "used")?;
    let used = ctx
        .bytes
        .get(info.offset + used_field.offset..info.offset + used_field.offset + used_field.size)
        .ok_or_else(|| Error::parse(info.offset, &info.key, "image ends before the region"))?;
    let cats = image::categories(&layout.name)?;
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
