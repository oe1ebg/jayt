//! Check rules of the FTX-1 microSD files (`ftx1_sd`): the 11 `sd_*` rules in the order of the core library (size, the
//! nine-line banner, the CRC-32 of the obfuscated body, the body header, the length field and prefix of a Menu file);
//! then the generic rules on the de-obfuscated body, each at the file offset 576 plus the body offset.
//!
//! The generic rules of the body are `zero_range_nonzero` and `unknown_range_nonzero` (the ranges of `undecoded.json`
//! of the body, and those of the image regions that the body copies), `enum_member` and `field_range` (the fields that
//! carry an enum or a range), `outside_listed_nonzero` (record bits no field or listed range accounts for) and the
//! bitmap rules `bitmap_padding` and `bitmap_mag_unused` of MEM-CH INFO. Every finding takes its code, severity and
//! `fatal` flag from the rule of `check.json` it names; the pack removes no finding of the kit.
//!
//! Rules in code (named where used): which bitmap field is the `used` bitmap, how a channel slot finds its `used` flag
//! (the MEM-CH INFO bitmap of the body, with the slot numbering of the image region the channel region copies), and the
//! document path of a channel field.
//!
//! The rule `sd_prefix_model_word` needs the caller's radio image. A kit check gets only bytes, so the rule cannot run
//! (finding K6 of `openspec/notes.md`); nothing here passes an image through a side channel.

use std::collections::HashMap;
use std::sync::OnceLock;

use rigpack_codec::format::walker::{self, hex};
use rigpack_codec::{CheckRule, Ctx, Error, Finding, Result};

use crate::check::{placeholders, report};
use crate::image::{categories, section_path};
use crate::sd::{self, Codec, BODY, FORMAT};
use crate::spec::{pack_spec, Field, Region, Spec};

const BANNER: &str = "ftx1_sd.banner";
const CHANNEL: &str = "ftx1.channel_record";
const MEM_CH_INFO: &str = "ftx1.mem_ch_info";
const UNKNOWN_MSG: &str = "non-zero byte in an undecoded range whose content is not known";
const ZERO_MSG: &str = "non-zero byte in a range that is zero in every file seen";

/// The rule of the pack for `ftx1_sd` files.
pub(crate) struct SdRule;

impl CheckRule for SdRule {
    fn key(&self) -> &'static str {
        "ftx1_sd_rules"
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

/// The findings of a rule run.
struct Out<'a, 'c> {
    ctx: &'a Ctx<'c>,
    found: Vec<Finding>,
}

impl Out<'_, '_> {
    fn emit(
        &mut self,
        rule: &str,
        offset: Option<usize>,
        region: &str,
        message: impl Into<String>,
        path: Option<String>,
    ) {
        if let Some(f) = self.ctx.finding(rule, offset, region, message) {
            self.found.push(match path {
                Some(p) => f.with_path(p),
                None => f,
            });
        }
    }
}

fn le32(b: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))
}

fn check(ctx: &Ctx) -> Result<Vec<Finding>> {
    let mut out = Out {
        ctx,
        found: Vec::new(),
    };
    check_file(&mut out, ctx.bytes)?;
    Ok(out.found)
}

fn check_file(out: &mut Out, bytes: &[u8]) -> Result<()> {
    let spec = out.ctx.spec;
    let c = Codec::load()?;
    let (lines, width, step) = (c.lines, c.width, c.step());
    let (end, fill) = (c.line_end.clone(), c.fill);
    let banner_size = lines * step;
    let size = spec
        .format(FORMAT)
        .and_then(|f| f.layouts.first())
        .map(|l| l.size)
        .ok_or_else(|| Error::Spec("ftx1_sd has no layout".into()))?;

    // sd_size
    if bytes.len() != size {
        out.emit(
            "sd_size",
            Some(0),
            FORMAT,
            format!("the file has {} bytes, an SD file has {size}", bytes.len()),
            None,
        );
        return Ok(());
    }

    // sd_banner_blank: lines 1 to 8 are the fill byte up to the width and then the line end
    'blank: for i in 0..lines - 1 {
        let line = &bytes[i * step..(i + 1) * step];
        for (j, &x) in line.iter().enumerate() {
            let want = if j < width { fill } else { end[j - width] };
            if x != want {
                out.emit(
                    "sd_banner_blank",
                    Some(i * step + j),
                    BANNER,
                    format!("byte {x:#04x} in a blank banner line"),
                    None,
                );
                break 'blank;
            }
        }
    }

    // line 9: three words
    let l9 = (lines - 1) * step;
    let line = &bytes[l9..l9 + step];
    if !line.ends_with(&end) {
        out.emit(
            "sd_banner_shape",
            Some(l9),
            BANNER,
            "banner line 9 does not end with CR LF",
            None,
        );
        return Ok(());
    }
    let raw_text = String::from_utf8_lossy(&line[..width]).into_owned();
    // words and their positions
    let mut words: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for w in raw_text.split(|c: char| c.is_ascii_whitespace()) {
        if !w.is_empty() {
            words.push((at, w));
        }
        at += w.len() + 1;
    }
    let well_formed = words.len() == 3
        && words[1].1.bytes().all(|c| c.is_ascii_digit())
        && words[2].1.bytes().all(|c| c.is_ascii_hexdigit())
        && raw_text.is_ascii();
    if !well_formed {
        out.emit(
            "sd_banner_shape",
            Some(l9),
            BANNER,
            "banner line 9 is not <name> <version> <checksum>",
            None,
        );
        return Ok(());
    }
    let (name_off, ver_off, crc_off) = (l9 + words[0].0, l9 + words[1].0, l9 + words[2].0);
    let name = words[0].1;

    // sd_banner_name
    let Some(kind) = c.kind_by_name(name) else {
        out.emit(
            "sd_banner_name",
            Some(name_off),
            BANNER,
            format!("the banner name \"{name}\" is not a known kind"),
            None,
        );
        return Ok(());
    };

    // sd_banner_version, sd_banner_spacing
    let version = words[1].1.parse::<u64>().ok();
    let known_version = u64::from(c.version);
    if version != Some(known_version) {
        out.emit(
            "sd_banner_version",
            Some(ver_off),
            BANNER,
            format!("the banner version {} is not a known one", words[1].1),
            None,
        );
    }
    let stored_crc = u32::from_str_radix(words[2].1, 16).ok();
    let mut canonical = c
        .template()
        .replace("{name}", name)
        .replace(
            "{version}",
            &version.map_or_else(String::new, |v| v.to_string()),
        )
        .replace(
            "{checksum}",
            &stored_crc.map_or_else(String::new, |c| format!("{c:08X}")),
        )
        .into_bytes();
    canonical.resize(width, fill);
    canonical.extend_from_slice(&end);
    if canonical != line {
        out.emit(
            "sd_banner_spacing",
            Some(l9),
            BANNER,
            "banner line 9 is not the canonical line",
            None,
        );
    }

    // sd_crc: the codec's checksum of the obfuscated body (the one the builder writes)
    let body = &bytes[banner_size..];
    if stored_crc != Some(c.body_checksum(body)) {
        out.emit(
            "sd_crc",
            Some(crc_off),
            BANNER,
            "the banner checksum is not the CRC-32 of the body",
            None,
        );
    }

    // the plain body
    let plain = c.decrypt(body);

    // body header: type word and version word
    let hdr = sd::region(&format!("{BODY}.header"))?;
    let hf = |k: &str| -> Result<usize> {
        Ok(hdr.offset + sd::field_of(&format!("{BODY}.header.{k}"))?.offset)
    };
    let (type_at, version_at) = (hf("body_type")?, hf("version")?);
    let body_type = le32(plain.get(type_at..).unwrap_or(&[]));

    // sd_kind: the radio compares the type word with the list being loaded; the name is the part that disagrees
    if body_type != Some(kind.body_type) {
        out.emit(
            "sd_kind",
            Some(name_off),
            BANNER,
            format!(
                "the banner names {name}, the body type word says {}",
                body_type.map_or_else(|| "nothing".into(), |t| t.to_string())
            ),
            None,
        );
    }
    // sd_body_version
    let body_version = le32(plain.get(version_at..).unwrap_or(&[]));
    if body_version.map(u64::from) != Some(known_version) {
        out.emit(
            "sd_body_version",
            Some(banner_size + version_at),
            &hdr.key,
            format!(
                "the body version {} is not a known one",
                body_version.map_or_else(|| "?".into(), |v| v.to_string())
            ),
            None,
        );
    }

    // the layout the body is read as: by its own type word when that names a kind, else by the banner
    let layout = body_type
        .and_then(|t| c.kinds.iter().find(|k| k.body_type == t))
        .map_or_else(|| kind.layout.clone(), |k| k.layout.clone());

    mount(out, &plain, (BODY, &layout), banner_size)?;
    if layout == "menu" {
        menu_rules(out, spec, &plain, banner_size)?;
    }
    Ok(())
}

/// Rule `sd_menu_length_field` on the decoded body of a Menu file. The rule `sd_prefix_model_word` is not run: it needs
/// the radio image of the caller, which a kit check does not get (finding K6).
fn menu_rules(out: &mut Out, spec: &Spec, body: &[u8], shift: usize) -> Result<()> {
    let asm = sd::assembly("/menu")?;
    let rule = spec
        .check_rule("sd_menu_length_field")
        .ok_or_else(|| Error::Spec("rule sd_menu_length_field missing".into()))?;
    let required_hex = rule.params["required_hex"].as_str().unwrap_or("");
    let required = walker::from_hex(required_hex)
        .ok_or_else(|| Error::Spec("sd_menu_length_field.required_hex is not hex".into()))?;
    let region = sd::region("ftx1_sd_body.length_field")?;
    if body.get(region.offset..region.offset + required.len()) != Some(required.as_slice()) {
        let at_older = asm["length_field"]["positions"]
            .as_array()
            .into_iter()
            .flatten()
            .skip(1)
            .find(|p| {
                p["body_offset"]
                    .as_u64()
                    .map(|o| o as usize)
                    .is_some_and(|o| body.get(o..o + required.len()) == Some(required.as_slice()))
            })
            .and_then(|p| p["firmware"].as_str());
        let have = body
            .get(region.offset..region.offset + required.len())
            .map_or_else(String::new, hex);
        let mut msg = format!(
            "the length field is {have}, not {required_hex}: MENU LOAD would apply only part of the menu"
        );
        if let Some(fw) = at_older {
            msg.push_str(&format!(
                "; {required_hex} stands at the position of firmware {fw}"
            ));
        }
        out.emit(
            "sd_menu_length_field",
            Some(shift + region.offset),
            &region.key,
            msg,
            None,
        );
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------- tables

/// A leaf field of a record that some rule looks at, with its offset inside the record.
struct Leaf {
    field: &'static Field,
    off: usize,
    /// Inside a sub-record: no document path.
    nested: bool,
}

/// What the generic rules need to know about a record, derived once from the spec.
struct Plan {
    size: usize,
    checks: Vec<Leaf>,
    /// Per byte, the bits a decoded, structural or listed field accounts for.
    covered: Vec<u8>,
}

struct Tables {
    plans: HashMap<&'static str, Plan>,
    /// `field` key -> undecoded entry (entries without regions are placed by field inside every record).
    by_field: HashMap<&'static str, &'static rigpack_spec::UndecodedRange>,
}

fn tables() -> Result<&'static Tables> {
    static T: OnceLock<std::result::Result<Tables, String>> = OnceLock::new();
    T.get_or_init(|| build_tables(pack_spec()))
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
    by_field: &HashMap<&'static str, &'static rigpack_spec::UndecodedRange>,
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
                continue;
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
    rigpack_spec::mask_of(f).ok().flatten()
}

/// Stored integer(s) of a field: one per element of a counted field. `None` for types without a stored integer.
fn raw_values(f: &Field, b: &[u8]) -> Vec<(usize, i64)> {
    let n = match f.count {
        Some(n) if n > 1 && f.ty != "bitmap" && f.ty != "bytes" => n,
        _ => 1,
    };
    let each = f.size / n;
    (0..n)
        .filter_map(|i| {
            let slice = b.get(i * each..(i + 1) * each)?;
            let v = walker::stored_int(f, slice).ok().flatten()?;
            Some((i * each, i64::try_from(v).ok()?))
        })
        .collect()
}

// -------------------------------------------------------------------------------------------------- spans

/// Rule `zero_range_nonzero` / `unknown_range_nonzero` on `len` bytes at `local` of the body: one finding at the first
/// non-zero byte. An `unknown` range whose whole content is one of `values_seen` reports nothing.
fn span_rule(
    out: &mut Out,
    body: &[u8],
    shift: usize,
    (kind, region): (&str, &str),
    (local, len): (usize, usize),
    values_seen: &[String],
) {
    let Some(bytes) = body.get(local..local + len) else {
        return;
    };
    let unknown = match kind {
        "zero" => false,
        "unknown" => true,
        _ => return, // `unused` ranges are never reported
    };
    if unknown && values_seen.iter().any(|v| *v == hex(bytes)) {
        return;
    }
    let Some(i) = bytes.iter().position(|&b| b != 0) else {
        return;
    };
    let off = Some(shift + local + i);
    if unknown {
        out.emit(
            "unknown_range_nonzero",
            off,
            region,
            format!("{:#04x}: {UNKNOWN_MSG}", bytes[i]),
            None,
        );
    } else {
        out.emit(
            "zero_range_nonzero",
            off,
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

// ---------------------------------------------------------------------------------------- usage of slots

/// (first slot of the category, category name) of a region of memory channels of the body. Rule in code: the slot
/// numbering of the categories is that of `image::categories`; a copy takes the numbering of the region it copies.
fn slot_info(region: &Region) -> Option<(usize, String)> {
    let key = sd::copy_of(&region.key).map_or(region.key.as_str(), |o| o.key.as_str());
    let rest = key.strip_prefix("ftx1_image.mem_ch_")?;
    let (layout, cat) = rest.split_once('.')?;
    categories(layout)
        .ok()?
        .into_iter()
        .find(|c| c.name == cat)
        .map(|c| (c.first_slot, cat.to_owned()))
}

/// The `used` flags of the slots, from the MEM-CH INFO block of the body. Rule in code: the bitmap whose document key
/// is `used` is the used bitmap.
fn usage(spec: &'static Spec, body: &[u8], regions: &[&'static Region]) -> Option<Vec<bool>> {
    let mut found = None;
    for r in regions {
        if r.record.as_deref() != Some(MEM_CH_INFO) {
            continue;
        }
        let f = spec
            .fields_of(MEM_CH_INFO)
            .find(|f| f.doc_key.as_deref() == Some("used") && f.ty == "bitmap")?;
        if let Some(b) = body.get(r.offset + f.offset..r.offset + f.offset + f.size) {
            found = Some(
                (0..b.len() * 8)
                    .map(|i| b[i / 8] & (1 << (i % 8)) != 0)
                    .collect(),
            );
        }
    }
    found
}

fn is_used(
    used: &Option<Vec<bool>>,
    region: &Region,
    idx: usize,
    rec: &[u8],
    own_used: Option<&Field>,
) -> bool {
    match region.record.as_deref() {
        Some(CHANNEL) => match (slot_info(region), used) {
            (Some((first, _)), Some(bits)) => bits.get(first + idx).copied().unwrap_or(true),
            _ => true,
        },
        _ => match own_used {
            Some(f) => {
                let bit = mask_of(f).unwrap_or(1) as u8;
                rec.get(f.offset).is_none_or(|b| b & bit != 0)
            }
            None => true,
        },
    }
}

// ---------------------------------------------------------------------------------------------- the mount

/// The generic rules on the bytes of a whole file of `format` in `layout` (the RT document), offsets as in the file.
pub(crate) fn check_file_bytes(ctx: &Ctx, format: &str, layout: &str) -> Result<Vec<Finding>> {
    let mut out = Out {
        ctx,
        found: Vec::new(),
    };
    mount(&mut out, ctx.bytes, (format, layout), 0)?;
    Ok(out.found)
}

/// Apply the generic rules to the bytes `body` of `format` in `layout` (the plain body of a microSD file, or a whole
/// file); file offsets are body offsets plus `shift`.
fn mount(out: &mut Out, body: &[u8], (format, layout): (&str, &str), shift: usize) -> Result<()> {
    let spec = pack_spec();
    let t = tables()?;
    let regions: Vec<&'static Region> = spec
        .regions
        .iter()
        .filter(|r| r.format == format && r.layouts.iter().any(|l| l == layout))
        .collect();
    let mut listed = vec![false; body.len()];
    let own: Vec<_> = spec
        .undecoded
        .iter()
        .filter(|u| u.format == format && u.layouts.iter().any(|l| l == layout))
        .collect();

    // 1. ranges placed by region and offset
    for u in own.iter().filter(|u| !u.regions.is_empty()) {
        let (Some(off), Some(size)) = (u.offset, u.size) else {
            continue;
        };
        let Some(region) = u
            .regions
            .iter()
            .find(|k| regions.iter().any(|r| r.key == **k))
        else {
            continue;
        };
        mark(&mut listed, off, size);
        span_rule(
            out,
            body,
            shift,
            (&u.kind, region),
            (off, size),
            &u.values_seen,
        );
    }
    // regions that need no range: unused and unknown regions are accounted for, zero regions must be zero
    for r in &regions {
        let has_own = own.iter().any(|u| u.regions.contains(&r.key));
        let len = if r.size == 0 && r.kind == "zero" {
            body.len().saturating_sub(r.offset)
        } else {
            r.size
        };
        match r.kind.as_str() {
            "unused" | "unknown" => mark(&mut listed, r.offset, len),
            "zero" => {
                mark(&mut listed, r.offset, len);
                if !has_own {
                    span_rule(out, body, shift, ("zero", &r.key), (r.offset, len), &[]);
                }
            }
            _ => {}
        }
    }
    // 2. copies of regions of the image: the ranges of the copied region account for the bytes of the copy
    let copies = sd::copy_pairs_of(format, layout)?;
    for &(r, src) in &copies {
        copy_ranges(out, body, shift, (r, src), &regions, &own, &mut listed);
    }

    // 3. records
    let used = usage(spec, body, &regions);
    let placeholders = placeholders(out.ctx)?;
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
        // a copy of an image region inside a file that embeds the whole image (the settings copy of an RT document)
        // is checked in the image, not a second time in the copy
        let skip_values = copies.iter().any(|(c, src)| {
            c.key == r.key
                && spec
                    .format(format)
                    .is_some_and(|f| f.file && f.embeds.as_deref() == Some(src.format.as_str()))
        });
        let mut rank = 0;
        for idx in 0..r.count.unwrap_or(1) {
            let local = r.offset + idx * rec.size;
            let Some(bytes) = body.get(local..local + plan.size) else {
                break;
            };
            if !is_used(&used, r, idx, bytes, own_used) {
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
                out,
                (body, shift),
                (r, t, plan),
                (local, idx, rank),
                (&listed, skip_values),
            );
            rank += 1;
        }
    }

    // 4. the bitmaps of the MEM-CH INFO block
    for r in regions
        .iter()
        .filter(|r| r.record.as_deref() == Some(MEM_CH_INFO))
    {
        mem_ch_info_rules(out, body, shift, r, &used);
    }
    Ok(())
}

/// Ranges of the region a copy was made from: they account for the bytes of the copy; the ranges of kind `zero` are
/// checked (rule `zero_range_nonzero`), unless the copy has ranges of its own, and the bytes of a child region (the
/// length field of a Menu file) are not part of them.
fn copy_ranges(
    out: &mut Out,
    body: &[u8],
    shift: usize,
    (r, src): (&Region, &Region),
    regions: &[&'static Region],
    own: &[&'static rigpack_spec::UndecodedRange],
    listed: &mut [bool],
) {
    let spec = out.ctx.spec;
    if src.format == r.format {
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
            && u.regions.contains(&src.key)
    }) {
        let (Some(uo), Some(us)) = (u.offset, u.size) else {
            continue;
        };
        if uo < src.offset || uo + us > src.offset + src.size {
            continue;
        }
        let at = r.offset + (uo - src.offset);
        mark(listed, at, us);
        // only a microSD body has its copied zero ranges checked
        if has_own || r.format != BODY || u.kind != "zero" {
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
            span_rule(out, body, shift, ("zero", &r.key), (a, b - a), &[]);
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
/// (`channels`, `pms`, `special.*`, `home` of an FTX-1 document). `None` elsewhere.
fn path_of(r: &Region, rank: usize, idx: usize, leaf: &Leaf) -> Option<String> {
    if leaf.nested {
        return None;
    }
    let key = leaf.field.doc_key.as_deref()?;
    let head = match r.record.as_deref()? {
        CHANNEL => match slot_info(r) {
            Some((_, cat)) => format!("{}[{rank}].", section_path(&cat)),
            None if r.key.ends_with(".home") => format!("home[{idx}]."),
            None => return None,
        },
        _ if r.count.is_none() => String::new(),
        _ => return None,
    };
    Some(format!("$.{head}{key}"))
}

fn record_instance(
    out: &mut Out,
    (body, shift): (&[u8], usize),
    (r, t, plan): (&Region, &Tables, &Plan),
    (local, idx, rank): (usize, usize, usize),
    (listed, skip_values): (&[bool], bool),
) {
    let spec = out.ctx.spec;
    let Some(bytes) = body.get(local..local + plan.size) else {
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
                let off = Some(shift + local + leaf.off + i);
                let rule = match u.kind.as_str() {
                    "zero" => Some(("zero_range_nonzero", ZERO_MSG)),
                    "unknown" => Some(("unknown_range_nonzero", UNKNOWN_MSG)),
                    _ => None,
                };
                if let Some((rule, msg)) = rule {
                    out.emit(rule, off, &r.key, format!("{:#04x}: {msg}", b[i]), None);
                }
            }
        }
        if skip_values || (f.enum_key.is_none() && f.range.is_none()) {
            continue;
        }
        for (at, raw) in raw_values(f, b) {
            // per element
            let off = Some(shift + local + leaf.off + at);
            if let Some(ek) = f.enum_key.as_deref() {
                let known = spec.enumeration(ek).is_some_and(|e| {
                    e.values.iter().any(|v| v.value == raw) || e.raw_values.contains(&raw)
                });
                if !known {
                    let path = path_of(r, rank, idx, leaf);
                    out.emit(
                        "enum_member",
                        off,
                        &r.key,
                        format!("{} code {raw} is not in enum {ek}", f.key),
                        path,
                    );
                    break;
                }
            }
            if let Some(rg) = &f.range {
                let scale = match f.scale {
                    Some(rigpack_spec::Scale::Int(n)) if n != 1 => n as f64,
                    _ => 1.0,
                };
                let value = raw as f64 * scale;
                let (lo, hi) = (rg["min"].as_f64(), rg["max"].as_f64());
                // a stored 0 in a field whose range starts above 0 is "not set" (the filter groups of every unused or
                // default record hold it) and is not reported
                let unset = raw == 0 && lo.is_some_and(|lo| lo > 0.0);
                if !unset && (lo.is_some_and(|lo| value < lo) || hi.is_some_and(|hi| value > hi)) {
                    let path = path_of(r, rank, idx, leaf);
                    out.emit(
                        "field_range",
                        off,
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
            out.emit(
                "outside_listed_nonzero",
                Some(shift + local + i),
                &r.key,
                format!(
                    "{:#04x}: non-zero bits that no field or listed range accounts for",
                    b & !cov
                ),
                None,
            );
            break;
        }
    }
}

/// Rules `bitmap_padding` and `bitmap_mag_unused` on the bitmaps of a MEM-CH INFO block.
fn mem_ch_info_rules(
    out: &mut Out,
    body: &[u8],
    shift: usize,
    r: &Region,
    used: &Option<Vec<bool>>,
) {
    let spec = out.ctx.spec;
    // rule in code: the slots are those of the categories of an image (both layouts have the same total)
    let total: usize = categories("new")
        .map(|c| c.iter().map(|c| c.count).sum())
        .unwrap_or(0);
    for f in spec.fields_of(MEM_CH_INFO).filter(|f| f.ty == "bitmap") {
        let Some(b) = body.get(r.offset + f.offset..r.offset + f.offset + f.size) else {
            continue;
        };
        let bit = |i: usize| b[i / 8] & (1 << (i % 8)) != 0;
        let name = f.key.rsplit('.').next().unwrap_or(&f.key);
        if let Some(i) = (total..b.len() * 8).find(|&i| bit(i)) {
            out.emit(
                "bitmap_padding",
                Some(shift + r.offset + f.offset + i / 8),
                &r.key,
                format!("padding bit {i} of the {name} bitmap is set"),
                None,
            );
        }
        let derived = f
            .doc_key
            .as_deref()
            .is_some_and(|k| k.contains("derived_bits.mag_"));
        if let (true, Some(used)) = (derived, used) {
            if let Some(i) = (0..total.min(b.len() * 8))
                .find(|&i| bit(i) && !used.get(i).copied().unwrap_or(false))
            {
                out.emit(
                    "bitmap_mag_unused",
                    Some(shift + r.offset + f.offset + i / 8),
                    &r.key,
                    format!("bit of unused slot {i} is set in the {name} bitmap"),
                    None,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `record_instance` on made-up bytes with a plan that accounts for the bits in `covered`.
    fn run(data: &[u8], covered: Vec<u8>, listed: &[bool]) -> Vec<Finding> {
        let spec = pack_spec();
        let ctx = Ctx {
            spec,
            codec: crate::image::codec(),
            bytes: &[],
            detected: None,
            document: None,
            format: None,
        };
        let mut out = Out {
            ctx: &ctx,
            found: Vec::new(),
        };
        let r = spec
            .regions
            .iter()
            .find(|r| r.format == BODY)
            .expect("a body region");
        let plan = Plan {
            size: 4,
            checks: Vec::new(),
            covered,
        };
        record_instance(
            &mut out,
            (data, 0),
            (r, tables().unwrap(), &plan),
            (0, 0, 0),
            (listed, false),
        );
        out.found
    }

    #[test]
    fn bits_no_field_accounts_for_are_reported_once_per_record_unless_listed() {
        let data = [0u8, 0xF0, 0xFF, 0x01, 9, 9];
        let covered = vec![0, 0x0F, 0xFF, 0];
        let mut listed = vec![false; data.len()];
        let found = run(&data, covered.clone(), &listed);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].rule.as_str(), found[0].offset),
            ("outside_listed_nonzero", Some(1))
        );
        // byte 1 listed by a range: the next uncovered byte is the one reported
        listed[1] = true;
        assert_eq!(run(&data, covered.clone(), &listed)[0].offset, Some(3));
        // everything listed: nothing
        listed.fill(true);
        assert!(run(&data, covered, &listed).is_empty());
    }
}
