//! Rules of the radio image: `ft3185_image_size`, `ft3185_image_model_code` and the byte accounting on the run-time
//! regions of [`super::regions`].

use rigpack_codec::check::accounting::Mount;
use rigpack_codec::check::view::View;

use super::{regions, Out};
use crate::error::{Error, Result};

/// Rule `ft3185_image_model_code`: the first six bytes of the image at `base` of the view are the model code.
pub(super) fn model_code(out: &mut Out, view: &View, base: usize) -> Result<()> {
    let want = out
        .ctx
        .param_str("ft3185_image_model_code", "model_code")?
        .to_owned();
    let spec = out.ctx.spec;
    let region = "ft3185_image.header";
    let r = spec
        .region(region)
        .ok_or_else(|| Error::Spec(format!("region {region} missing")))?;
    let f = spec
        .field("ft3185.header.model_code")
        .ok_or_else(|| Error::Spec("field ft3185.header.model_code missing".into()))?;
    let at = base + r.offset + f.offset;
    let Some(got) = view.get(at, f.size) else {
        return Ok(());
    };
    if got != want.as_bytes() {
        if let Some(off) = view.file_offset(at) {
            let shown = String::from_utf8_lossy(got)
                .trim_end_matches('\0')
                .to_owned();
            out.emit(
                "ft3185_image_model_code",
                Some(off),
                region,
                format!("model code \"{shown}\" is not {want}"),
                None,
            );
        }
    }
    Ok(())
}

/// The image at `base` of `view`: model code and the byte accounting. `prefix`: the document path of the image.
pub(super) fn embedded(out: &mut Out, view: &View, base: usize, prefix: &str) -> Result<()> {
    model_code(out, view, base)?;
    let mount = Mount {
        format: "ft3185_image",
        layout: "image",
        base,
    };
    let regions = regions::in_use(out.ctx.spec, &mount, view.data)?;
    let first = out.findings.len();
    out.account(view, &mount, &regions);
    regions::add_paths(
        out.ctx.spec,
        (base, prefix),
        &regions,
        &mut out.findings[first..],
    );
    Ok(())
}

/// A bare radio image.
pub(super) fn check(out: &mut Out, bytes: &[u8]) -> Result<()> {
    let size = out
        .ctx
        .spec
        .format("ft3185_image")
        .and_then(|f| f.layouts.first())
        .map(|l| l.size)
        .ok_or_else(|| Error::Spec("format ft3185_image has no layout".into()))?;
    if bytes.len() != size {
        out.emit(
            "ft3185_image_size",
            Some(0),
            "ft3185_image",
            format!("the file has {} bytes, an image has {size}", bytes.len()),
            None,
        );
        return Ok(());
    }
    embedded(out, &View::file(bytes), 0, "")
}
