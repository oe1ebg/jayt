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
        for f in spec.record_fields(&record.key) {
            let Some(element) = f.element.as_deref().and_then(|k| spec.record(k)) else {
                continue;
            };
            for i in 0..f.count.unwrap_or(1) {
                let mut child = r.clone();
                child.parent = Some(r.key.clone());
                // neither `decoded` nor `structure`: the values are checked once, through the parent region
                child.kind = "unknown".into();
                child.offset = r.offset + f.offset + i * element.size;
                child.size = element.size;
                child.count = None;
                child.record = Some(element.key.clone());
                out.push(child);
            }
        }
    }
    Ok(out)
}

/// Give each value finding of a memory channel its document path (`$.channels[<n>].<key>`, `n` counting the slots in
/// use), from the field that its message names (the enum, or the field key).
pub(super) fn add_paths(spec: &Spec, regions: &[Region], findings: &mut [Finding]) {
    let memories: Vec<&Region> = regions
        .iter()
        .filter(|r| r.key == MEMORIES && r.record.is_some())
        .collect();
    for f in findings.iter_mut() {
        if f.region != MEMORIES || f.code != "value" {
            continue;
        }
        let Some((offset, (rank, region))) = f.offset.and_then(|o| {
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
            f.path = Some(format!("$.channels[{rank}].{key}"));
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
