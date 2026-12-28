//! The views of a parsed file for `dump` and `diff` (`Format::views`): the file itself, the radio image that a
//! container embeds (the region `<format>.image` or `<format>.image_<layout>`; its layout is the layout of the embedded
//! format with the same size).

use std::borrow::Cow;

use rigpack_codec::dump::View;
use rigpack_codec::{Error, Parsed, Result};

use crate::spec::pack_spec;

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
