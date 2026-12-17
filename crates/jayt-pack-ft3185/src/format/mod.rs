//! One module per format of the pack. Each decodes and encodes its container and hands the regions to the kit's
//! generic walker (see [`walker`], the thin layer between the modules and the kit's `Codec`).

pub mod ft3185_image;
pub mod walker;
