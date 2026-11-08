//! Rules of the bare images: `ft3185_image_size`, `ft3185_image_model_code`, and the generic rules on an FT-3185
//! image or an FTX-1 image given as a file of its own.

use super::mount::{check_mount, Mount};
use super::view::View;
use super::Ctx;
use crate::error::{Error, Result};
use crate::format::ftx1_image;

/// Rule `ft3185_image_model_code`: the first six bytes of the image at `base` of the view are the model code.
pub(crate) fn model_code(ctx: &mut Ctx, view: &View, base: usize) -> Result<()> {
    let want = ctx.param_str("ft3185_image_model_code", "model_code")?;
    let spec = ctx.spec;
    let region = "ft3185_image.header";
    let r = spec
        .region(region)
        .ok_or_else(|| Error::Spec(format!("region {region} missing")))?;
    let f = spec
        .fields
        .iter()
        .find(|f| f.key == "ft3185.header.model_code")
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
            ctx.emit(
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

/// The FT-3185 image at `base` of `view`: model code and the generic rules.
pub(crate) fn check_embedded_image(
    ctx: &mut Ctx,
    view: &View,
    base: usize,
    prefix: &str,
) -> Result<()> {
    model_code(ctx, view, base)?;
    check_mount(
        ctx,
        view,
        &Mount {
            format: "ft3185_image",
            layout: "image",
            base,
            prefix,
        },
    )
}

/// A bare FT-3185 image.
pub(crate) fn check_image(ctx: &mut Ctx, bytes: &[u8]) -> Result<()> {
    let size = ctx
        .spec
        .format("ft3185_image")
        .and_then(|f| f.layouts.first())
        .map(|l| l.size)
        .ok_or_else(|| Error::Spec("format ft3185_image has no layout".into()))?;
    if bytes.len() != size {
        ctx.emit(
            "ft3185_image_size",
            Some(0),
            "ft3185_image",
            format!("the file has {} bytes, an image has {size}", bytes.len()),
            None,
        );
        return Ok(());
    }
    check_embedded_image(ctx, &View::file(bytes), 0, "")
}

/// A bare FTX-1 image: only the generic rules (the format has no rule of its own).
pub(crate) fn check_ftx1_image(ctx: &mut Ctx, bytes: &[u8]) -> Result<()> {
    let layout = ftx1_image::layout_of_len(bytes.len())?;
    check_mount(
        ctx,
        &View::file(bytes),
        &Mount {
            format: "ftx1_image",
            layout: &layout.name,
            base: 0,
            prefix: "",
        },
    )
}
