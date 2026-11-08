//! One module per format of `fields.json`. Each decodes and encodes its container and hands the regions to
//! [`walker`], the generic spec-driven decoder/encoder (ADR 0013). The modules are filled in by M1 builders; until then
//! their entry points return [`crate::Error::Unsupported`].

pub mod ft3185_image;
pub mod ft3185_rt;
pub mod ft3185_wire;
pub mod ftx1_adms;
pub mod ftx1_image;
pub mod ftx1_rt;
pub mod ftx1_rt_codec;
pub mod ftx1_rt_conv;
pub mod ftx1_rt_menu;
pub mod ftx1_sd;
pub mod walker;

use crate::detect::Detected;
use crate::document::Parsed;
use crate::error::{Error, Result};

/// Parse a detected file with the module of its format.
pub fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    match detected.format.as_str() {
        "ftx1_adms" => ftx1_adms::parse(detected, bytes),
        "ftx1_image" => ftx1_image::parse(detected, bytes),
        "ftx1_rt" => ftx1_rt::parse(detected, bytes),
        "ftx1_sd" => ftx1_sd::parse(detected, bytes),
        "ft3185_image" => ft3185_image::parse(detected, bytes),
        "ft3185_rt" => ft3185_rt::parse(detected, bytes),
        "ft3185_wire" => ft3185_wire::parse(detected, bytes),
        other => Err(Error::Spec(format!("no parser for format {other}"))),
    }
}
