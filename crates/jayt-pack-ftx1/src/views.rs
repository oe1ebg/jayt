//! The views of a parsed file for `dump` and `diff` (`Format::views`): the file itself, the radio image that a
//! container embeds (the region `<format>.image` or `<format>.image_<layout>`; its layout is the layout of the embedded
//! format with the same size), and, for a microSD file, the de-obfuscated body.
//!
//! The pack's spec makes the embedded image region of an RT file `structure` (the kit checks the image as a format of
//! its own); the dump of the earlier core library shows it as `decoded`. The file view of an RT file therefore carries
//! its own region list, the one of the spec with that kind (`View::regions`).

use std::borrow::Cow;

use rigpack_codec::dump::View;
use rigpack_codec::{Error, Parsed, Result};

use crate::sd;
use crate::spec::{pack_spec, Region, Spec};

/// The format whose image regions the pack makes `structure`.
const RT_FORMAT: &str = "ftx1_rt";

/// The regions of the spec for `format` and `layout`, with the kind `decoded` for the region `image` that holds the
/// embedded radio image.
fn file_regions(s: &Spec, format: &str, layout: &str, image: &str) -> Vec<Region> {
    s.regions
        .iter()
        .filter(|r| r.format == format && r.layouts.iter().any(|l| l == layout))
        .cloned()
        .map(|mut r| {
            if r.key == image {
                r.kind = "decoded".into();
            }
            r
        })
        .collect()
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
                out[0].regions = Some(file_regions(s, &d.format, &d.layout, &c.key));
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
    if d.format == sd::FORMAT {
        let codec = sd::Codec::load()?;
        if let Some(enc) = bytes.get(codec.banner_size..) {
            out.push(View {
                format: "ftx1_sd_body".into(),
                layout: d.layout.clone(),
                bytes: Cow::Owned(codec.decrypt(enc)),
                base: 0,
                replaces: Some("ftx1_sd.body".into()),
                note: Some("de-obfuscated body; offsets within the body, not the file".into()),
                derived: true,
                regions: None,
            });
        }
    }
    Ok(out)
}
