//! The views of a parsed file for `dump` and `diff` (`Format::views`): the file itself, the radio image that a
//! container embeds (the region `<format>.image` or `<format>.image_<layout>`; its layout is the layout of the embedded
//! format with the same size).
//!
//! The pack's spec differs from the shared one in two regions of an RT file: the embedded image region is `structure`
//! (the kit's loader finds the embedded part by it) and the 112-byte set-mode copy is split into one region per image
//! region. The dump of the earlier core library shows the image as `decoded` and the copy as one region, so the file
//! view of an RT file carries its own region list (`View::regions`).

use std::borrow::Cow;

use rigpack_codec::dump::View;
use rigpack_codec::{Error, Parsed, Result};

use crate::spec::{pack_spec, Region, Spec};

/// The format that embeds the image and holds the set-mode copy.
const RT_FORMAT: &str = "ft3185_rt";

/// The regions of the spec for `format` and `layout`, with the kind `decoded` for the region `image` that holds the
/// embedded radio image, and the set-mode copy as one region again (the first part keeps the key and the record).
fn file_regions(s: &Spec, format: &str, layout: &str, image: &str) -> Result<Vec<Region>> {
    let (from, size) = crate::format::ft3185_rt::set_mode_block()?;
    let mut out = Vec::new();
    for r in s
        .regions
        .iter()
        .filter(|r| r.format == format && r.layouts.iter().any(|l| l == layout))
    {
        let mut r = r.clone();
        if r.key == image {
            r.kind = "decoded".into();
        }
        if r.offset == from {
            r.size = size;
        } else if r.offset > from && r.offset < from + size {
            continue;
        }
        out.push(r);
    }
    Ok(out)
}

/// The views of `parsed`, the file first.
pub(crate) fn views(parsed: &Parsed) -> Result<Vec<View<'_>>> {
    let s = pack_spec();
    let d = parsed.detected();
    let bytes = parsed.bytes();
    let mut out = vec![View {
        format: d.format.clone(),
        layout: d.layout.clone(),
        bytes: Cow::Borrowed(bytes),
        base: 0,
        replaces: None,
        note: None,
        derived: false,
        regions: None,
    }];
    let fmt = s
        .format(&d.format)
        .ok_or_else(|| Error::Spec(format!("unknown format {}", d.format)))?;
    if let Some(emb) = fmt.embeds.as_deref().and_then(|e| s.format(e)) {
        let plain = format!("{}.image", d.format);
        let layouted = format!("{plain}_{}", d.layout);
        let container = s
            .regions
            .iter()
            .find(|r| (r.key == plain || r.key == layouted) && r.layouts.contains(&d.layout));
        if let Some(c) = container {
            let (start, end) = (c.offset, c.offset + c.size);
            if d.format == RT_FORMAT {
                out[0].regions = Some(file_regions(s, &d.format, &d.layout, &c.key)?);
            }
            if let (Some(img), Some(l)) = (
                bytes.get(start..end),
                emb.layouts.iter().find(|l| l.size == c.size),
            ) {
                out.push(View {
                    format: emb.key.clone(),
                    layout: l.name.clone(),
                    bytes: Cow::Borrowed(img),
                    base: start,
                    replaces: Some(c.key.clone()),
                    note: Some(format!("offsets within the embedded {} image", emb.key)),
                    derived: false,
                    regions: None,
                });
            }
        }
    }
    Ok(out)
}
