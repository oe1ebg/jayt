//! The run-time regions that the pack gives to the kit's byte accounting. They say three things about the FT-3185
//! image that the static regions cannot:
//!
//! - a memory slot that is not in use has no record to check. The `used` flag of a channel record is in the parallel
//!   array of flag bytes (`mem_chan` and `mem_info`, `limit_chan` and `limit_info`, `home` and `home_info`); a flag
//!   byte that says "not used" is itself not checked;
//! - the channel records inside the PMG block have regions of their own (below the block), so that the undecoded
//!   ranges that are placed by field apply to them too;
//! - a finding about a memory channel names its field in the document, so that two fields of one byte give two
//!   findings.

use rigpack_codec::check::accounting::{spec_regions, Mount};
use rigpack_codec::check::view::Seg;
use rigpack_codec::Finding;
use rigpack_spec::{Region, Spec};

use crate::error::{Error, Result};

const CHANNEL: &str = "ft3185.channel_record";
const FLAGS: &str = "ft3185.mem_info";
const USED: &str = "ft3185.mem_info.used";
const MEMORIES: &str = "ft3185_image.mem_chan";

/// The region of the flag bytes of the channel records of `region`; `None` for a record that is always in use.
fn flag_region(region: &str) -> Option<&'static str> {
    match region {
        "ft3185_image.mem_chan" => Some("ft3185_image.mem_info"),
        "ft3185_image.limit_chan" => Some("ft3185_image.limit_info"),
        "ft3185_image.home" => Some("ft3185_image.home_info"),
        _ => None,
    }
}

/// The regions of the mount for the image `bytes` (the bytes of the file the mount is in).
pub(super) fn in_use(spec: &Spec, mount: &Mount, bytes: &[u8]) -> Result<Vec<Region>> {
    let used = spec
        .field(USED)
        .and_then(|f| rigpack_spec::mask_of(f).ok().flatten())
        .ok_or_else(|| Error::Spec(format!("field {USED} has no mask")))?;
    let fixed = spec_regions(spec, mount);
    // the flag byte at `at` of the mount; a byte that is not there counts as in use
    let is_used = |at: usize| {
        bytes
            .get(mount.base + at)
            .is_none_or(|b| u64::from(*b) & used != 0)
    };
    let mut out = Vec::new();
    for r in &fixed {
        let flags = flag_region(&r.key).and_then(|k| fixed.iter().find(|x| x.key == k));
        let own = r.record.as_deref() == Some(FLAGS);
        let Some(record) = r.record.as_deref().and_then(|k| spec.record(k)) else {
            out.push(r.clone());
            continue;
        };
        if own || (record.key == CHANNEL && flags.is_some()) {
            // one region per record: a record that is not in use has no record layout
            for i in 0..r.count.unwrap_or(1) {
                let mut one = r.clone();
                one.offset = r.offset + i * record.size;
                one.size = record.size;
                one.count = Some(1);
                let flag = flags.map_or(one.offset, |x| x.offset + i);
                if !is_used(flag) {
                    one.record = None;
                }
                out.push(one);
            }
            continue;
        }
        out.push(r.clone());
        // the values of the sub-records are checked once, through the parent region
        push_elements(spec, r, &mut out);
    }
    Ok(out)
}

/// The `used` flag of an RT document record.
const DR: &str = "ft3185_rt.document_record";
const DR_USED: &str = "ft3185_rt.document_record.used";
/// The regions of the RT document that hold a stored copy of a part of the image.
pub(super) const COPIES: [(&str, &str); 2] = [
    ("ft3185_rt.rs_set_mode", "ft3185_image.set_mode"),
    ("ft3185_rt.rs_pmg_image", "ft3185_image.pmg"),
];

/// The regions of the RT document for the byte accounting:
///
/// - one region per document record, without a record layout when its `used` flag is clear;
/// - no record for a region of kind `structure` (the header rules of the pack check those values);
/// - no record for the stored copies and the rest of the set-mode block: the copies are accounted in [`copies`], and
///   the values of the image are checked in the image.
pub(crate) fn document(spec: &Spec, mount: &Mount, bytes: &[u8]) -> Result<Vec<Region>> {
    let used = spec
        .field(DR_USED)
        .and_then(|f| {
            rigpack_spec::mask_of(f)
                .ok()
                .flatten()
                .map(|m| (f.offset, m))
        })
        .ok_or_else(|| Error::Spec(format!("field {DR_USED} has no mask")))?;
    let block = copy_of_set_mode(spec)?;
    let mut out = Vec::new();
    for mut r in spec_regions(spec, mount) {
        if r.record.as_deref() == Some(DR) {
            let size = spec
                .record(DR)
                .map(|x| x.size)
                .ok_or_else(|| Error::Spec(format!("record {DR} missing")))?;
            for i in 0..r.count.unwrap_or(1) {
                let mut one = r.clone();
                one.offset = r.offset + i * size;
                one.size = size;
                one.count = Some(1);
                if bytes
                    .get(mount.base + one.offset + used.0)
                    .is_some_and(|b| u64::from(*b) & used.1 == 0)
                {
                    one.record = None;
                }
                out.push(one);
            }
            continue;
        }
        let copy = block.contains(&r.offset) || COPIES.iter().any(|(k, _)| *k == r.key);
        if r.kind == "structure" || copy {
            r.record = None;
            r.kind = if copy { "unknown".into() } else { r.kind };
        }
        out.push(r);
    }
    Ok(out)
}

/// The bytes of the set-mode block in the RT document: from `rs_set_mode` up to the PMG image copy.
fn copy_of_set_mode(spec: &Spec) -> Result<std::ops::Range<usize>> {
    let at = |key: &str| {
        spec.region(key)
            .map(|r| r.offset)
            .ok_or_else(|| Error::Spec(format!("region {key} missing")))
    };
    Ok(at("ft3185_rt.rs_set_mode")?..at("ft3185_rt.rs_pmg_image")?)
}

/// The stored copies of the RT document as an image: a buffer of image size that holds each copy at the place of its
/// original, the regions of that image (the copies under their own keys, the rest without content rules) and the map
/// of its offsets to the offsets of the file. The ranges that the image places by field apply to the copies this way.
pub(super) fn copies(spec: &Spec, bytes: &[u8]) -> Result<(Vec<u8>, Vec<Seg>, Vec<Region>)> {
    let size = spec
        .format("ft3185_image")
        .and_then(|f| f.layouts.first())
        .map(|l| l.size)
        .ok_or_else(|| Error::Spec("format ft3185_image has no layout".into()))?;
    let mount = Mount {
        format: "ft3185_image",
        layout: "image",
        base: 0,
    };
    let mut image = vec![0u8; size];
    let (mut segs, mut placed) = (Vec::new(), Vec::new());
    for (copy, original) in COPIES {
        let missing = |k: &str| Error::Spec(format!("region {k} missing"));
        let c = spec.region(copy).ok_or_else(|| missing(copy))?;
        let o = spec.region(original).ok_or_else(|| missing(original))?;
        let from = bytes.get(c.offset..c.offset + c.size);
        let to = image.get_mut(o.offset..o.offset + o.size);
        let (Some(from), Some(to)) = (from, to) else {
            return Err(Error::Spec(format!("region {copy} does not fit")));
        };
        if from.len() != to.len() {
            return Err(Error::Spec(format!("region {copy} has another size")));
        }
        to.copy_from_slice(from);
        segs.push(Seg {
            local: o.offset,
            len: o.size,
            file: c.offset,
        });
        placed.push((original, copy));
    }
    let mut regions = Vec::new();
    for r in spec_regions(spec, &mount) {
        match placed.iter().find(|(original, _)| *original == r.key) {
            Some((_, copy)) => {
                let mut one = r.clone();
                one.key = (*copy).to_owned();
                // the values are checked in the embedded image, not a second time in the copy
                one.kind = "unknown".into();
                regions.push(one.clone());
                push_elements(spec, &one, &mut regions);
            }
            None => {
                let mut filler = r.clone();
                filler.key = format!("filler.{}", r.key);
                filler.kind = "unused".into();
                filler.record = None;
                regions.push(filler);
            }
        }
    }
    Ok((image, segs, regions))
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
        for i in 0..f.count.unwrap_or(1) {
            let mut child = r.clone();
            child.parent = Some(r.key.clone());
            // neither `decoded` nor `structure`: the values are not checked here
            child.kind = "unknown".into();
            child.offset = r.offset + f.offset + i * element.size;
            child.size = element.size;
            child.count = None;
            child.record = Some(element.key.clone());
            out.push(child);
        }
    }
}

/// Give each value finding of a memory channel its document path (`$.channels[<n>].<key>`, `n` counting the slots in
/// use), from the field that its message names (the enum, or the field key).
pub(super) fn add_paths(
    spec: &Spec,
    (base, prefix): (usize, &str),
    regions: &[Region],
    findings: &mut [Finding],
) {
    let memories: Vec<&Region> = regions
        .iter()
        .filter(|r| r.key == MEMORIES && r.record.is_some())
        .collect();
    for f in findings.iter_mut() {
        if f.region != MEMORIES || f.code != "value" {
            continue;
        }
        let local = f.offset.and_then(|o| o.checked_sub(base));
        let Some((offset, (rank, region))) = local.and_then(|o| {
            let found = memories
                .iter()
                .enumerate()
                .find(|(_, r)| (r.offset..r.offset + r.size).contains(&o))?;
            Some((o, found))
        }) else {
            continue;
        };
        let at = offset - region.offset;
        let field = spec.record_fields(CHANNEL).into_iter().find(|x| {
            x.offset == at
                && (f.message.starts_with(&format!("{}: ", x.key))
                    || x.enum_key
                        .as_ref()
                        .is_some_and(|e| f.message.ends_with(&format!("enum {e}"))))
        });
        if let Some(key) = field.and_then(|x| x.doc_key.as_deref()) {
            f.path = Some(format!("$.{prefix}channels[{rank}].{key}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{ft3185_spec, FT3185};
    use rigpack_codec::Kit;

    static KIT: Kit = Kit::new(&[&FT3185]);

    fn region(key: &str) -> usize {
        ft3185_spec().region(key).unwrap().offset
    }

    fn blank() -> Vec<u8> {
        let size = ft3185_spec().format("ft3185_image").unwrap().layouts[0].size;
        let mut b = vec![0u8; size];
        b[..6].copy_from_slice(b"AH087N");
        // the two pairs whose range starts above 0, so that the blank image has no finding
        for key in ["pag_cdr", "pag_cdt"] {
            let f = ft3185_spec()
                .field(&format!("ft3185.set_mode.{key}"))
                .unwrap();
            let at = region("ft3185_image.set_mode") + f.offset;
            b[at..at + 2].copy_from_slice(&[1, 1]);
        }
        b
    }

    /// `(code, offset, path)` of the findings of `bytes`.
    fn findings(bytes: &[u8]) -> Vec<(String, usize, Option<String>)> {
        KIT.check(bytes)
            .unwrap()
            .findings
            .into_iter()
            .map(|f| (f.code, f.offset.unwrap(), f.path))
            .collect()
    }

    #[test]
    fn a_slot_that_is_not_in_use_is_not_checked() {
        let mut b = blank();
        for key in ["home", "limit_chan"] {
            b[region(&format!("ft3185_image.{key}"))] = 0xFF;
        }
        b[region("ft3185_image.mem_chan") + 3] = 0xFF;
        b[region("ft3185_image.mem_info")] = 0x80;
        b[region("ft3185_image.limit_info")] = 0x80;
        assert_eq!(findings(&b), []);
        // in use: the flag byte and the record are checked
        b[region("ft3185_image.mem_info")] = 0x81;
        let found = findings(&b);
        assert!(found.iter().any(|f| f.1 == region("ft3185_image.mem_info")));
        assert!(found
            .iter()
            .any(|f| f.1 == region("ft3185_image.mem_chan") + 3));
        assert!(!found.iter().any(|f| f.1 == region("ft3185_image.home")));
    }

    #[test]
    fn the_records_of_the_pmg_block_have_the_ranges_placed_by_field() {
        let mut b = blank();
        let at = region("ft3185_image.pmg") + 16;
        b[at] = 0x11;
        let codes: Vec<String> = findings(&b)
            .into_iter()
            .filter(|f| f.1 == at)
            .map(|f| f.0)
            .collect();
        assert_eq!(codes, ["known-undecoded", "unknown-bytes"]);
    }

    #[test]
    fn two_fields_of_a_memory_byte_give_two_findings() {
        let mut b = blank();
        b[region("ft3185_image.mem_info") + 1] = 0x01;
        let at = region("ft3185_image.mem_chan") + 16 + 3;
        b[at] = 0xFF;
        let paths: Vec<String> = findings(&b)
            .into_iter()
            .filter(|f| f.0 == "value" && f.1 == at)
            .filter_map(|f| f.2)
            .collect();
        assert_eq!(paths, ["$.channels[0].tx_power", "$.channels[0].tone"]);
    }
}
