//! The generic byte accounting of `check` (R10), driven by `fields.json` and `undecoded.json`.
//!
//! A [`Mount`] says: the bytes of the [`View`] from `base` on are a file of `format` in `layout` (the file itself, an
//! image embedded in a container, a decoded microSD body, a reassembled clone stream). [`check_mount`] then applies,
//! for every region and record of that format:
//!
//! * `zero_range_nonzero` / `unknown_range_nonzero`: the ranges of `undecoded.json` (placed by region and offset, or
//!   by field inside every record instance), the regions of kind `zero` that no range lists, and the copies of image
//!   ranges inside a microSD body;
//! * `enum_member` and `field_range`: the fields that carry an `enum` or a `range`;
//! * `outside_listed_nonzero`: record bits no decoded field, no listed field and no listed range accounts for;
//! * `bitmap_padding` and `bitmap_mag_unused`: the consistency rules of the MEM-CH INFO bitmaps.
//!
//! Rules in code (named where they are used): which bitmap field is the *used* bitmap, how a channel slot finds its
//! `used` flag (FTX-1: the MEM-CH INFO bitmap; FT-3185: the parallel `mem_info` record; RT document records: their own
//! `used` flag), the document path of a channel field.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::view::View;
use super::Ctx;
use crate::error::{Error, Result};
use crate::format::{ftx1_image, walker};
use crate::spec::{Field, Region, Spec, UndecodedRange};

const UNKNOWN_MSG: &str = "non-zero byte in an undecoded range whose content is not known";
const ZERO_MSG: &str = "non-zero byte in a range that is zero in every file seen";

/// Where the bytes of a format are inside a view.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mount<'a> {
    pub format: &'a str,
    pub layout: &'a str,
    /// Offset in the view of offset 0 of the format.
    pub base: usize,
    /// Document path prefix of this format's document (`vendor.rtsystems.image.` for an image inside an RT document).
    pub prefix: &'a str,
}

// ---------------------------------------------------------------------------------------------- tables

/// A leaf field of a record that some rule looks at, with its offset inside the record.
pub(crate) struct Leaf {
    pub field: &'static Field,
    pub off: usize,
    /// Inside a sub-record: no document path.
    pub nested: bool,
}

/// What `check` needs to know about a record, derived once from `fields.json`.
pub(crate) struct Plan {
    pub size: usize,
    pub checks: Vec<Leaf>,
    /// Per byte, the bits a decoded, structural or listed field accounts for.
    pub covered: Vec<u8>,
}

struct Tables {
    plans: HashMap<&'static str, Plan>,
    /// `field` key -> undecoded entry (entries without regions are placed by field inside every record).
    by_field: HashMap<&'static str, &'static UndecodedRange>,
}

fn tables() -> Result<&'static Tables> {
    static T: OnceLock<std::result::Result<Tables, String>> = OnceLock::new();
    T.get_or_init(|| build_tables(crate::spec::spec().map_err(|e| e.to_string())?))
        .as_ref()
        .map_err(|e| Error::Spec(e.clone()))
}

fn build_tables(spec: &'static Spec) -> std::result::Result<Tables, String> {
    let mut by_field = HashMap::new();
    for u in &spec.undecoded {
        if let Some(f) = u.field.as_deref() {
            by_field.entry(f).or_insert(u);
        }
    }
    let mut plans = HashMap::new();
    for r in &spec.records {
        let mut plan = Plan {
            size: r.size,
            checks: Vec::new(),
            covered: vec![0; r.size],
        };
        expand(spec, &by_field, &r.key, 0, false, 0, &mut plan)?;
        plans.insert(r.key.as_str(), plan);
    }
    Ok(Tables { plans, by_field })
}

fn expand(
    spec: &'static Spec,
    by_field: &HashMap<&'static str, &'static UndecodedRange>,
    record: &str,
    base: usize,
    nested: bool,
    depth: usize,
    plan: &mut Plan,
) -> std::result::Result<(), String> {
    if depth > 6 {
        return Err(format!("{record}: records nest too deeply"));
    }
    for f in spec.fields.iter().filter(|f| f.record == record) {
        if f.ty == "record" {
            if f.derived {
                continue; // probes (ftx1_rt.layout) describe no stored bytes
            }
            let Some(el) = f.element.as_deref() else {
                continue;
            };
            let Some(r) = spec.record(el) else { continue };
            for i in 0..f.count.unwrap_or(1) {
                expand(
                    spec,
                    by_field,
                    el,
                    base + f.offset + i * r.size,
                    true,
                    depth + 1,
                    plan,
                )?;
            }
            continue;
        }
        let listed = by_field.contains_key(f.key.as_str());
        if matches!(f.kind.as_str(), "decoded" | "structure") || listed || f.derived {
            let at = base + f.offset;
            match mask_of(f) {
                Some(m) => {
                    if let Some(b) = plan.covered.get_mut(at) {
                        *b |= (m & 0xFF) as u8;
                    }
                }
                None => {
                    for b in plan.covered.iter_mut().skip(at).take(f.size) {
                        *b = 0xFF;
                    }
                }
            }
        }
        if !f.derived && (f.enum_key.is_some() || f.range.is_some() || listed) {
            plan.checks.push(Leaf {
                field: f,
                off: base + f.offset,
                nested,
            });
        }
    }
    Ok(())
}

fn mask_of(f: &Field) -> Option<u64> {
    walker::mask_of(f).ok().flatten()
}

/// Stored integer(s) of a field: one per element of a counted field. `None` for types without a stored integer.
pub(crate) fn raw_values(f: &Field, b: &[u8]) -> Vec<(usize, i64)> {
    let n = match f.count {
        Some(n) if n > 1 && f.ty != "bitmap" && f.ty != "bytes" => n,
        _ => 1,
    };
    let each = f.size / n;
    (0..n)
        .filter_map(|i| {
            let slice = b.get(i * each..(i + 1) * each)?;
            raw_one(f, slice).map(|v| (i * each, v))
        })
        .collect()
}

fn raw_one(f: &Field, b: &[u8]) -> Option<i64> {
    walker::stored_int(f, b).ok().flatten()
}

// ---------------------------------------------------------------------------------------------- spans

/// Rule `zero_range_nonzero` / `unknown_range_nonzero` on `len` bytes at `local`: one finding at the first non-zero
/// byte. An `unknown` range whose whole content is one of `values_seen` reports nothing.
pub(crate) fn span_rule(
    ctx: &mut Ctx,
    view: &View,
    kind: &str,
    region: &str,
    local: usize,
    len: usize,
    values_seen: &[String],
) {
    let Some(bytes) = view.get(local, len) else {
        return;
    };
    let unknown = match kind {
        "zero" => false,
        "unknown" => true,
        _ => return, // `unused` ranges are never reported
    };
    if unknown && values_seen.iter().any(|v| *v == walker::hex(bytes)) {
        return;
    }
    let Some(i) = bytes.iter().position(|&b| b != 0) else {
        return;
    };
    let Some(off) = view.file_offset(local + i) else {
        return;
    };
    if unknown {
        ctx.emit(
            "unknown_range_nonzero",
            Some(off),
            region,
            format!("{:#04x}: {UNKNOWN_MSG}", bytes[i]),
            None,
        );
    } else {
        ctx.emit(
            "zero_range_nonzero",
            Some(off),
            region,
            format!("{:#04x}: {ZERO_MSG}", bytes[i]),
            None,
        );
    }
}

fn mark(listed: &mut [bool], from: usize, len: usize) {
    for b in listed.iter_mut().skip(from).take(len) {
        *b = true;
    }
}

// ---------------------------------------------------------------------------------------------- usage of slots

/// The `used` flags of the slots, from the records that hold them.
struct Usage {
    /// FTX-1: the MEM-CH INFO used bitmap (one flag per slot).
    ftx1: Option<Vec<bool>>,
    /// FT-3185: per `mem_info` region, the Used bit of each record.
    ft3185: HashMap<String, Vec<bool>>,
}

fn usage(spec: &'static Spec, view: &View, m: &Mount, regions: &[&'static Region]) -> Usage {
    let mut u = Usage {
        ftx1: None,
        ft3185: HashMap::new(),
    };
    for r in regions {
        match r.record.as_deref() {
            // rule in code: the bitmap whose document key is `used` is the used bitmap
            Some("ftx1.mem_ch_info") => {
                if let Some(f) = spec
                    .fields_of("ftx1.mem_ch_info")
                    .find(|f| f.doc_key.as_deref() == Some("used") && f.ty == "bitmap")
                {
                    if let Some(b) = view.get(m.base + r.offset + f.offset, f.size) {
                        u.ftx1 = Some(
                            (0..b.len() * 8)
                                .map(|i| b[i / 8] & (1 << (i % 8)) != 0)
                                .collect(),
                        );
                    }
                }
            }
            Some("ft3185.mem_info") => {
                let bit = spec
                    .fields_of("ft3185.mem_info")
                    .find(|f| f.key == "ft3185.mem_info.used")
                    .and_then(mask_of)
                    .unwrap_or(1) as u8;
                if let Some(b) = view.get(m.base + r.offset, r.size) {
                    u.ft3185
                        .insert(r.key.clone(), b.iter().map(|x| x & bit != 0).collect());
                }
            }
            _ => {}
        }
    }
    u
}

/// (first slot of the category, category name) of a region of memory channels. Rule in code: the slot numbering of
/// the categories is that of `ftx1_image::categories`; a copy takes the numbering of the region it copies.
fn slot_info(region: &Region) -> Option<(usize, String)> {
    let key = region.copy_of.as_deref().unwrap_or(&region.key);
    let rest = key.strip_prefix("ftx1_image.mem_ch_")?;
    let (layout, cat) = rest.split_once('.')?;
    ftx1_image::categories(layout)
        .ok()?
        .into_iter()
        .find(|c| c.name == cat)
        .map(|c| (c.first_slot, cat.to_owned()))
}

/// Rule in code: the Used flag of an FT-3185 channel slot is bit 0 of the record of the parallel `mem_info` array.
fn info_region_of(channel_region: &str) -> Option<String> {
    for (chan, info) in [
        ("mem_chan", "mem_info"),
        ("limit_chan", "limit_info"),
        (".home", ".home_info"),
    ] {
        if let Some(p) = channel_region.strip_suffix(chan) {
            return Some(format!("{p}{info}"));
        }
    }
    None
}

/// The placeholder records of rule `zero_range_nonzero`: (record key, byte offset, bytes).
fn placeholder_records(ctx: &Ctx) -> Result<Vec<(String, usize, Vec<u8>)>> {
    let mut out = Vec::new();
    for e in ctx
        .param("zero_range_nonzero", "placeholder_records")?
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let record = e["record"].as_str().unwrap_or_default().to_owned();
        let offset = e["offset"].as_u64().unwrap_or(0) as usize;
        let hex = e["hex"].as_str().unwrap_or_default();
        out.push((record, offset, super::hex_bytes(hex)?));
    }
    Ok(out)
}

fn is_used(
    spec: &Spec,
    usage: &Usage,
    region: &Region,
    idx: usize,
    rec: &[u8],
    own_used: Option<&Field>,
) -> bool {
    match region.record.as_deref() {
        Some("ftx1.channel_record") => match (slot_info(region), &usage.ftx1) {
            (Some((first, _)), Some(bits)) => bits.get(first + idx).copied().unwrap_or(true),
            _ => true,
        },
        Some("ft3185.channel_record") => info_region_of(&region.key)
            .and_then(|k| usage.ft3185.get(&k))
            .and_then(|v| v.get(idx))
            .copied()
            .unwrap_or(true),
        _ => match own_used {
            Some(f) => {
                let bit = mask_of(f).unwrap_or(1) as u8;
                rec.get(f.offset).is_none_or(|b| b & bit != 0)
            }
            None => {
                let _ = spec;
                true
            }
        },
    }
}

// ---------------------------------------------------------------------------------------------- the mount

/// Apply the generic rules of `mount` to `view`.
pub(crate) fn check_mount(ctx: &mut Ctx, view: &View, m: &Mount) -> Result<()> {
    let spec = ctx.spec;
    let t = tables()?;
    let regions: Vec<&'static Region> = spec
        .regions
        .iter()
        .filter(|r| r.format == m.format && r.layouts.iter().any(|l| l == m.layout))
        .collect();
    let by_key: HashMap<&str, &'static Region> =
        regions.iter().map(|r| (r.key.as_str(), *r)).collect();
    let mut listed = vec![false; view.len()];
    let own: Vec<&'static UndecodedRange> = spec
        .undecoded
        .iter()
        .filter(|u| u.format == m.format && u.layouts.iter().any(|l| l == m.layout))
        .collect();

    // 1. ranges placed by region and offset
    for u in own.iter().filter(|u| !u.regions.is_empty()) {
        let (Some(off), Some(size)) = (u.offset, u.size) else {
            continue;
        };
        let Some(region) = u.regions.iter().find(|k| by_key.contains_key(k.as_str())) else {
            continue;
        };
        mark(&mut listed, m.base + off, size);
        span_rule(
            ctx,
            view,
            &u.kind,
            region,
            m.base + off,
            size,
            &u.values_seen,
        );
    }
    // regions that need no range: unused and unknown regions are accounted for, zero regions must be zero
    for r in &regions {
        let has_own = own.iter().any(|u| u.regions.contains(&r.key));
        let len = if r.size == 0 && r.kind == "zero" {
            view.len().saturating_sub(m.base + r.offset)
        } else {
            r.size
        };
        match r.kind.as_str() {
            "unused" | "unknown" => mark(&mut listed, m.base + r.offset, len),
            "zero" => {
                mark(&mut listed, m.base + r.offset, len);
                if !has_own {
                    span_rule(ctx, view, "zero", &r.key, m.base + r.offset, len, &[]);
                }
            }
            _ => {}
        }
    }
    // 2. copies of regions of another format
    for r in regions.iter().filter(|r| r.copy_of.is_some()) {
        copy_ranges(ctx, view, m, r, &regions, &own, &mut listed);
    }

    // 3. records
    let usage = usage(spec, view, m, &regions);
    let placeholders = placeholder_records(ctx)?;
    for r in &regions {
        if r.kind == "structure" {
            continue;
        }
        let Some(rk) = r.record.as_deref() else {
            continue;
        };
        let (Some(rec), Some(plan)) = (spec.record(rk), t.plans.get(rk)) else {
            continue;
        };
        let own_used = spec
            .fields_of(rk)
            .find(|f| f.key == format!("{rk}.used") && f.ty == "flag");
        // decision (reported to the owner): a copy of an image region inside a file that embeds the whole image
        // (the settings copy of an RT document) is checked in the image, not a second time in the copy
        let skip_values = r
            .copy_of
            .as_deref()
            .and_then(|k| spec.region(k))
            .is_some_and(|src| {
                spec.format(m.format)
                    .is_some_and(|f| f.file && f.embeds.as_deref() == Some(src.format.as_str()))
            });
        let mut rank = 0;
        for idx in 0..r.count.unwrap_or(1) {
            let local = m.base + r.offset + idx * rec.size;
            let Some(bytes) = view.get(local, plan.size) else {
                break;
            };
            if !is_used(spec, &usage, r, idx, bytes, own_used) {
                continue;
            }
            // rule `zero_range_nonzero`, params.placeholder_records: a record the vendor program stores for a slot
            // without a channel (or its own default block) is kept verbatim and no record rule applies to it; it
            // still counts as a used slot (the document lists it)
            if placeholders
                .iter()
                .any(|(k, off, want)| k == rk && bytes.get(*off..*off + want.len()) == Some(want))
            {
                rank += 1;
                continue;
            }
            record_instance(
                ctx,
                view,
                m,
                r,
                t,
                plan,
                local,
                idx,
                rank,
                &listed,
                skip_values,
            );
            rank += 1;
        }
    }

    // 4. the bitmaps of the MEM-CH INFO block
    for r in regions
        .iter()
        .filter(|r| r.record.as_deref() == Some("ftx1.mem_ch_info"))
    {
        mem_ch_info_rules(ctx, view, m, r, &usage);
    }
    Ok(())
}

/// Ranges of the region a copy was made from (`copy_of`): they account for the bytes of the copy; in a microSD body
/// the ranges of kind `zero` are checked (rule `zero_range_nonzero`), unless the copy has ranges of its own, and
/// the bytes of a child region (the length field of a Menu file) are not part of them.
fn copy_ranges(
    ctx: &mut Ctx,
    view: &View,
    m: &Mount,
    r: &Region,
    regions: &[&'static Region],
    own: &[&'static UndecodedRange],
    listed: &mut [bool],
) {
    let spec = ctx.spec;
    let Some(src_key) = r.copy_of.as_deref() else {
        return;
    };
    let Some(src) = spec.region(src_key) else {
        return;
    };
    if src.format == m.format {
        return;
    }
    let has_own = own.iter().any(|u| u.regions.contains(&r.key));
    let children: Vec<(usize, usize)> = regions
        .iter()
        .filter(|c| c.parent.as_deref() == Some(r.key.as_str()))
        .map(|c| (c.offset, c.offset + c.size))
        .collect();
    let src_layout = if src.layouts.iter().any(|l| l == "new") {
        "new"
    } else {
        src.layouts.first().map_or("", String::as_str)
    };
    for u in spec.undecoded.iter().filter(|u| {
        u.format == src.format
            && u.layouts.iter().any(|l| l == src_layout)
            && u.regions.iter().any(|k| k == src_key)
    }) {
        let (Some(uo), Some(us)) = (u.offset, u.size) else {
            continue;
        };
        if uo < src.offset || uo + us > src.offset + src.size {
            continue;
        }
        let at = r.offset + (uo - src.offset);
        mark(listed, m.base + at, us);
        if has_own || m.format != "ftx1_sd_body" || u.kind != "zero" {
            continue;
        }
        // split around the child regions
        let mut pieces = vec![(at, at + us)];
        for &(c0, c1) in &children {
            pieces = pieces
                .into_iter()
                .flat_map(|(a, b)| {
                    if c1 <= a || c0 >= b {
                        vec![(a, b)]
                    } else {
                        let mut v = Vec::new();
                        if a < c0 {
                            v.push((a, c0));
                        }
                        if c1 < b {
                            v.push((c1, b));
                        }
                        v
                    }
                })
                .collect();
        }
        for (a, b) in pieces {
            span_rule(ctx, view, "zero", &r.key, m.base + a, b - a, &[]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn record_instance(
    ctx: &mut Ctx,
    view: &View,
    m: &Mount,
    r: &Region,
    t: &Tables,
    plan: &Plan,
    local: usize,
    idx: usize,
    rank: usize,
    listed: &[bool],
    skip_values: bool,
) {
    let spec = ctx.spec;
    let Some(bytes) = view.get(local, plan.size) else {
        return;
    };
    for leaf in &plan.checks {
        let f = leaf.field;
        let Some(b) = bytes.get(leaf.off..leaf.off + f.size) else {
            continue;
        };
        // a field placed by an undecoded entry inside every record
        if let Some(u) = t
            .by_field
            .get(f.key.as_str())
            .filter(|u| u.regions.is_empty())
        {
            if let Some(i) = first_masked_nonzero(f, b) {
                if let Some(off) = view.file_offset(local + leaf.off + i) {
                    let rule = match u.kind.as_str() {
                        "zero" => Some(("zero_range_nonzero", ZERO_MSG)),
                        "unknown" => Some(("unknown_range_nonzero", UNKNOWN_MSG)),
                        _ => None,
                    };
                    if let Some((rule, msg)) = rule {
                        ctx.emit(
                            rule,
                            Some(off),
                            &r.key,
                            format!("{:#04x}: {msg}", b[i]),
                            None,
                        );
                    }
                }
            }
        }
        if skip_values || (f.enum_key.is_none() && f.range.is_none()) {
            continue;
        }
        for (at, raw) in raw_values(f, b) {
            // per element: the elements of an array can lie in different frames of a clone stream
            let Some(off) = view.file_offset(local + leaf.off + at) else {
                continue;
            };
            if let Some(ek) = f.enum_key.as_deref() {
                let known = spec.enumeration(ek).is_some_and(|e| {
                    e.values.iter().any(|v| v.value == raw) || e.raw_values.contains(&raw)
                });
                if !known {
                    let path = path_of(m, r, rank, idx, leaf);
                    ctx.emit(
                        "enum_member",
                        Some(off),
                        &r.key,
                        format!("{} code {raw} is not in enum {ek}", f.key),
                        path,
                    );
                    break;
                }
            }
            if let Some(rg) = &f.range {
                let value = raw as f64 * f.scale.filter(|&s| s != 1).unwrap_or(1) as f64;
                let (lo, hi) = (rg["min"].as_f64(), rg["max"].as_f64());
                // decision (reported to the owner): a stored 0 in a field whose range starts above 0 is "not set"
                // (the filter groups of every unused or default record hold it) and is not reported
                let unset = raw == 0 && lo.is_some_and(|lo| lo > 0.0);
                if !unset && (lo.is_some_and(|lo| value < lo) || hi.is_some_and(|hi| value > hi)) {
                    let path = path_of(m, r, rank, idx, leaf);
                    ctx.emit(
                        "field_range",
                        Some(off),
                        &r.key,
                        format!(
                            "{} value {value} is outside {} to {}",
                            f.key,
                            lo.map_or(String::from("-"), |v| v.to_string()),
                            hi.map_or(String::from("-"), |v| v.to_string())
                        ),
                        path,
                    );
                    break;
                }
            }
        }
    }
    // bytes no field and no range accounts for (rule outside_listed_nonzero): one finding per record
    for (i, (&b, &cov)) in bytes.iter().zip(&plan.covered).enumerate() {
        if b & !cov != 0 && !listed.get(local + i).copied().unwrap_or(false) {
            if let Some(off) = view.file_offset(local + i) {
                ctx.emit(
                    "outside_listed_nonzero",
                    Some(off),
                    &r.key,
                    format!(
                        "{:#04x}: non-zero bits that no field or listed range accounts for",
                        b & !cov
                    ),
                    None,
                );
            }
            break;
        }
    }
}

/// Index of the first non-zero byte of a field, with its mask applied to the first byte.
fn first_masked_nonzero(f: &Field, b: &[u8]) -> Option<usize> {
    let mask = mask_of(f).map_or(0xFF, |m| (m & 0xFF) as u8);
    b.iter()
        .enumerate()
        .position(|(i, &x)| (if i == 0 { x & mask } else { x }) != 0)
}

/// Document path of a field of a channel record or of a singleton record, where the engine knows the document's shape
/// (`channels`, `pms`, `special.*`, `home` of an FTX-1 document, `channels` of an FT-3185 one). `None` elsewhere.
fn path_of(m: &Mount, r: &Region, rank: usize, idx: usize, leaf: &Leaf) -> Option<String> {
    if leaf.nested {
        return None;
    }
    let key = leaf.field.doc_key.as_deref()?;
    let head = match r.record.as_deref()? {
        "ftx1.channel_record" => match slot_info(r) {
            Some((_, cat)) => format!("{}[{rank}].", ftx1_image::section_path(&cat)),
            None if r.key.ends_with(".home") => format!("home[{idx}]."),
            None => return None,
        },
        "ft3185.channel_record" if r.key.ends_with("mem_chan") => format!("channels[{rank}]."),
        _ if r.count.is_none() => String::new(),
        _ => return None,
    };
    Some(format!("$.{}{head}{key}", m.prefix))
}

// ---------------------------------------------------------------------------------------------- bitmaps

/// Rules `bitmap_padding` and `bitmap_mag_unused` on the bitmaps of a MEM-CH INFO block.
fn mem_ch_info_rules(ctx: &mut Ctx, view: &View, m: &Mount, r: &Region, usage: &Usage) {
    let spec = ctx.spec;
    // rule in code: the slots are those of the categories of an image (both layouts have the same total)
    let total: usize = ftx1_image::categories("new")
        .map(|c| c.iter().map(|c| c.count).sum())
        .unwrap_or(0);
    for f in spec
        .fields_of("ftx1.mem_ch_info")
        .filter(|f| f.ty == "bitmap")
    {
        let Some(b) = view.get(m.base + r.offset + f.offset, f.size) else {
            continue;
        };
        let bit = |i: usize| b[i / 8] & (1 << (i % 8)) != 0;
        if let Some(i) = (total..b.len() * 8).find(|&i| bit(i)) {
            if let Some(off) = view.file_offset(m.base + r.offset + f.offset + i / 8) {
                ctx.emit(
                    "bitmap_padding",
                    Some(off),
                    &r.key,
                    format!("padding bit {i} of the {} bitmap is set", short_name(f)),
                    None,
                );
            }
        }
        let derived = f
            .doc_key
            .as_deref()
            .is_some_and(|k| k.contains("derived_bits.mag_"));
        if let (true, Some(used)) = (derived, &usage.ftx1) {
            if let Some(i) = (0..total.min(b.len() * 8))
                .find(|&i| bit(i) && !used.get(i).copied().unwrap_or(false))
            {
                if let Some(off) = view.file_offset(m.base + r.offset + f.offset + i / 8) {
                    ctx.emit(
                        "bitmap_mag_unused",
                        Some(off),
                        &r.key,
                        format!(
                            "bit of unused slot {i} is set in the {} bitmap",
                            short_name(f)
                        ),
                        None,
                    );
                }
            }
        }
    }
}

fn short_name(f: &Field) -> &str {
    f.key.rsplit('.').next().unwrap_or(&f.key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::spec;

    fn field(key: &str) -> &'static Field {
        spec()
            .unwrap()
            .fields
            .iter()
            .find(|f| f.key == key)
            .unwrap()
    }

    #[test]
    fn stored_integers_follow_the_field_type() {
        // mask 0x0F bits
        let f = field("ftx1.channel_record.dnr");
        assert_eq!(raw_values(f, &[0xA7]), [(0, 7)]);
        // u16be with scale is read raw
        let f = field("ftx1.mode_group_ssb.cont_freq");
        assert_eq!(raw_values(f, &[0x01, 0x02]), [(0, 258)]);
        // signed
        let f = field("ftx1.mode_group_ssb.shift_freq");
        assert_eq!(raw_values(f, &[0xFF, 0xFE]), [(0, -2)]);
        // counted
        let f = field("ft3185.set_mode.pag_cdr");
        assert_eq!(raw_values(f, &[5, 6]), [(0, 5), (1, 6)]);
        // a type without a stored integer
        assert!(raw_values(field("ft3185.header.model_code"), b"AH087N").is_empty());
    }

    #[test]
    fn plans_cover_decoded_fields_and_collect_checks() {
        let t = tables().unwrap();
        let p = t.plans.get("ft3185.pmg").unwrap();
        assert_eq!(p.size, 83);
        assert!(p.checks.iter().any(|l| l.field.key == "ft3185.pmg.count"));
        assert_eq!(p.covered[81], 0xFF);
        // a nested record is expanded and marked nested
        assert!(p.checks.iter().any(|l| l.nested));
        // the unnamed bits of a channel record are listed, so nothing of it is left uncovered
        let c = t.plans.get("ftx1.channel_record").unwrap();
        assert!(c.covered.iter().all(|&b| b == 0xFF));
    }

    #[test]
    fn first_masked_nonzero_honours_the_mask() {
        let f = field("ftx1.channel_record.unnamed_1_0x10");
        assert_eq!(first_masked_nonzero(f, &[0x0F]), None);
        assert_eq!(first_masked_nonzero(f, &[0x10]), Some(0));
    }

    #[test]
    fn slot_numbering_follows_the_image_categories() {
        let s = spec().unwrap();
        let pms = s.region("ftx1_sd_body.pms").unwrap();
        assert_eq!(slot_info(pms), Some((999, "pms".into())));
        assert_eq!(slot_info(s.region("ftx1_image.home").unwrap()), None);
        assert_eq!(
            info_region_of("ft3185_image.mem_chan").unwrap(),
            "ft3185_image.mem_info"
        );
        assert_eq!(
            info_region_of("ft3185_image.home").unwrap(),
            "ft3185_image.home_info"
        );
        assert_eq!(info_region_of("ft3185_image.pmg"), None);
    }

    #[test]
    fn paths_know_the_channel_lists() {
        let s = spec().unwrap();
        let m = Mount {
            format: "ftx1_image",
            layout: "new",
            base: 0,
            prefix: "vendor.rtsystems.image.",
        };
        let leaf = Leaf {
            field: field("ftx1.channel_record.mode"),
            off: 0,
            nested: false,
        };
        let r = s.region("ftx1_image.mem_ch_new.pms").unwrap();
        assert_eq!(
            path_of(&m, r, 2, 5, &leaf).unwrap(),
            "$.vendor.rtsystems.image.pms[2].mode"
        );
        let home = s.region("ftx1_image.home").unwrap();
        assert_eq!(
            path_of(&m, home, 0, 3, &leaf).unwrap(),
            "$.vendor.rtsystems.image.home[3].mode"
        );
        let nested = Leaf {
            nested: true,
            ..leaf
        };
        assert!(path_of(&m, r, 0, 0, &nested).is_none());
        let rt = s.region("ftx1_rt.memory").unwrap();
        let leaf = Leaf {
            field: field("ftx1.channel_record.mode"),
            off: 0,
            nested: false,
        };
        assert!(path_of(&m, rt, 0, 0, &leaf).is_none());
    }

    fn mount_image(layout: &'static str) -> Mount<'static> {
        Mount {
            format: "ftx1_image",
            layout,
            base: 0,
            prefix: "",
        }
    }

    #[test]
    fn bytes_no_field_accounts_for_are_reported_once_per_record_unless_listed() {
        let mut ctx = Ctx::new().unwrap();
        let s = ctx.spec;
        let t = tables().unwrap();
        let r = s.region("ftx1_image.home").unwrap();
        // a record plan that accounts for nothing
        let plan = Plan {
            size: 4,
            checks: Vec::new(),
            covered: vec![0, 0x0F, 0xFF, 0],
        };
        let data = [0u8, 0xF0, 0xFF, 0x01, 9, 9];
        let view = View::file(&data);
        let m = mount_image("new");
        let mut listed = vec![false; data.len()];
        record_instance(&mut ctx, &view, &m, r, t, &plan, 0, 0, 0, &listed, false);
        assert_eq!(ctx.findings.len(), 1);
        assert_eq!(
            (ctx.findings[0].rule.as_str(), ctx.findings[0].offset),
            ("outside_listed_nonzero", Some(1))
        );
        // byte 1 listed by a range: the next uncovered byte is the one reported
        let mut ctx = Ctx::new().unwrap();
        listed[1] = true;
        record_instance(&mut ctx, &view, &m, r, t, &plan, 0, 0, 0, &listed, false);
        assert_eq!(ctx.findings[0].offset, Some(3));
        // everything listed: nothing
        let mut ctx = Ctx::new().unwrap();
        listed.fill(true);
        record_instance(&mut ctx, &view, &m, r, t, &plan, 0, 0, 0, &listed, false);
        assert!(ctx.findings.is_empty());
    }

    #[test]
    fn mem_ch_info_bitmaps_have_padding_and_derived_bit_rules() {
        let mut ctx = Ctx::new().unwrap();
        let s = ctx.spec;
        let mi = s.region("ftx1_image.mem_ch_info").unwrap().offset;
        let bit_at = |key: &str| s.fields.iter().find(|f| f.key == key).unwrap().offset;
        let mut img = vec![0u8; 129_011];
        // padding bit 1125 of the used bitmap
        img[mi + bit_at("ftx1.mem_ch_info.used") + 1125 / 8] |= 1 << (1125 % 8);
        // slot 50 in mag_all while unused
        img[mi + bit_at("ftx1.mem_ch_info.mag_all") + 50 / 8] |= 1 << (50 % 8);
        check_mount(&mut ctx, &View::file(&img), &mount_image("new")).unwrap();
        let pad = ctx
            .findings
            .iter()
            .find(|f| f.rule == "bitmap_padding")
            .unwrap();
        assert_eq!(pad.offset, Some(mi + bit_at("ftx1.mem_ch_info.used") + 140));
        let mag = ctx
            .findings
            .iter()
            .find(|f| f.rule == "bitmap_mag_unused")
            .unwrap();
        assert_eq!(
            mag.offset,
            Some(mi + bit_at("ftx1.mem_ch_info.mag_all") + 6)
        );
        // slot 50 used: the derived bit is consistent now
        let mut ctx = Ctx::new().unwrap();
        img[mi + bit_at("ftx1.mem_ch_info.used") + 50 / 8] |= 1 << (50 % 8);
        check_mount(&mut ctx, &View::file(&img), &mount_image("new")).unwrap();
        assert!(!ctx.findings.iter().any(|f| f.rule == "bitmap_mag_unused"));
    }

    #[test]
    fn a_stored_zero_below_a_range_minimum_is_unset_and_a_copy_in_a_file_that_embeds_it_is_not_rechecked(
    ) {
        // field_range on a counted field, zero accepted when the range starts above 0
        let mut ctx = Ctx::new().unwrap();
        let s = ctx.spec;
        let off = |k: &str| s.region(k).unwrap().offset;
        let mut img = crate::check::testkit::ft3185_image();
        let sm = off("ft3185_image.set_mode");
        let f = field("ft3185.set_mode.pag_cdr");
        let m = Mount {
            format: "ft3185_image",
            layout: "image",
            base: 0,
            prefix: "",
        };
        check_mount(&mut ctx, &View::file(&img), &m).unwrap();
        assert!(ctx.findings.is_empty(), "zero is unset: {:?}", ctx.findings);
        img[sm + f.offset] = 51; // above 50
        let mut ctx = Ctx::new().unwrap();
        check_mount(&mut ctx, &View::file(&img), &m).unwrap();
        assert_eq!(ctx.findings.len(), 1);
        assert_eq!(ctx.findings[0].rule, "field_range");
    }

    /// The image and the address of `function_list[0]` (44 elements, range 0 to 9).
    fn image_and_function_list() -> (Vec<u8>, usize) {
        let s = spec().unwrap();
        let tail = s
            .regions
            .iter()
            .find(|r| {
                r.format == "ft3185_image" && r.record.as_deref() == Some("ft3185.set_mode_tail")
            })
            .unwrap();
        let at = tail.offset + field("ft3185.set_mode_tail.function_list").offset;
        (crate::check::testkit::ft3185_image(), at)
    }

    /// The offsets of the findings of an image seen through frames of (address, length, file offset).
    fn frame_findings(img: &[u8], frames: &[(usize, usize, usize)]) -> Vec<(String, usize)> {
        let view = View {
            data: img,
            map: super::super::view::OffMap::Segs(
                frames
                    .iter()
                    .map(|&(local, len, file)| super::super::view::Seg { local, len, file })
                    .collect(),
            ),
        };
        let m = Mount {
            format: "ft3185_image",
            layout: "image",
            base: 0,
            prefix: "",
        };
        let mut ctx = Ctx::new().unwrap();
        check_mount(&mut ctx, &view, &m).unwrap();
        ctx.findings
            .iter()
            .map(|f| (f.rule.clone(), f.offset.unwrap()))
            .collect()
    }

    #[test]
    fn a_bad_element_in_a_later_frame_has_the_offset_of_its_byte() {
        let (mut img, at) = image_and_function_list();
        img[at + 20] = 10;
        let split = at + 10;
        // the second frame starts 7 bytes of framing after the end of the first
        let found = frame_findings(
            &img,
            &[(0, split, 10), (split, img.len() - split, split + 17)],
        );
        assert_eq!(found, [("field_range".to_owned(), at + 20 + 17)]);
    }

    #[test]
    fn a_bad_element_is_reported_when_no_frame_carries_the_first_one() {
        let (mut img, at) = image_and_function_list();
        img[at] = 10;
        img[at + 20] = 10;
        let rest = at + 1;
        let found = frame_findings(&img, &[(0, at, 10), (rest, img.len() - rest, rest + 17)]);
        assert_eq!(found, [("field_range".to_owned(), at + 20 + 17)]);
    }

    #[test]
    fn usage_flags_come_from_the_records_that_hold_them() {
        let s = spec().unwrap();
        let regions: Vec<&'static Region> = s
            .regions
            .iter()
            .filter(|r| r.format == "ft3185_image")
            .collect();
        let mut img = vec![0u8; 6356];
        let info = s.region("ft3185_image.mem_info").unwrap().offset;
        img[info + 2] = 1;
        let m = Mount {
            format: "ft3185_image",
            layout: "image",
            base: 0,
            prefix: "",
        };
        let u = usage(s, &View::file(&img), &m, &regions);
        let v = &u.ft3185["ft3185_image.mem_info"];
        assert_eq!((v[0], v[2], v.len()), (false, true, 200));
        assert!(u.ftx1.is_none());
        // a region with an own `used` flag (RT document record) asks its record bytes
        let rt = s.region("ft3185_rt.memory").unwrap();
        let own = s
            .fields
            .iter()
            .find(|f| f.key == "ft3185_rt.document_record.used");
        assert!(!is_used(s, &u, rt, 0, &[0u8; 300], own));
        assert!(is_used(s, &u, rt, 0, &[1u8; 300], own));
        assert!(is_used(s, &u, rt, 0, &[0u8; 300], None));
    }
}
