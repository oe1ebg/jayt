//! Rules of the ADMS-19 container (`.FTX-1`): `adms_parse`, `adms_declared_length`, `adms_end`, `adms_library`,
//! `adms_container_constants`, `adms_memory_usage`; then the generic rules on the embedded radio image.
//!
//! The NRBF grammar lives in `format::ftx1_adms` (the `.ksy` is its authority); the places of the fields come from
//! `fields.json` (the prefix is a fixed template), the known values from the `params` of the rules.

use serde_json::Value;

use super::mount::{check_mount, Mount};
use super::view::View;
use super::Ctx;
use crate::error::{Error, Result};
use crate::format::ftx1_adms::{read_stream, IMAGE};
use crate::format::ftx1_image;
use crate::spec::Spec;

const PREFIX: &str = "ftx1_adms.prefix";
const TRAILER: &str = "ftx1_adms.trailer";

/// Offset in the prefix of the field reached by a chain of record fields (the offsets add up).
pub(crate) fn chain(spec: &Spec, keys: &[&str]) -> Result<usize> {
    let mut at = spec
        .region(PREFIX)
        .ok_or_else(|| Error::Spec(format!("region {PREFIX} missing")))?
        .offset;
    for k in keys {
        at += spec
            .fields
            .iter()
            .find(|f| f.key == *k)
            .ok_or_else(|| Error::Spec(format!("field {k} missing")))?
            .offset;
    }
    Ok(at)
}

pub(crate) fn check(ctx: &mut Ctx, bytes: &[u8]) -> Result<()> {
    let spec = ctx.spec;
    let st = match read_stream(bytes) {
        Ok(st) => st,
        Err(Error::Parse { location, message }) => {
            // the radio image is the one record whose length the stream declares
            let rule = if location.region == IMAGE {
                "adms_declared_length"
            } else {
                "adms_parse"
            };
            ctx.emit(rule, Some(location.offset), &location.region, message, None);
            return Ok(());
        }
        Err(e) => return Err(e),
    };

    // adms_library
    let lib_at = chain(
        spec,
        &[
            "ftx1_adms.prefix.library",
            "ftx1_adms.library_record.library_name",
        ],
    )? + 1;
    let known = ctx
        .param("adms_library", "known")?
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    if !known.contains(&st.library.as_str()) {
        let path = ctx
            .param_str("adms_library", "document_key")
            .ok()
            .map(|k| format!("$.{k}"));
        ctx.emit(
            "adms_library",
            Some(lib_at),
            PREFIX,
            format!(
                "library name \"{}\" is not a known program version",
                st.library
            ),
            path,
        );
    }

    // adms_container_constants
    let p = ctx.param("adms_container_constants", "stream")?;
    let want = |k: &str| p[k].as_i64();
    for (name, key, got) in [
        (
            "root id",
            "ftx1_adms.stream_header.root_id",
            i64::from(st.root_id),
        ),
        (
            "header id",
            "ftx1_adms.stream_header.header_id",
            i64::from(st.header_id),
        ),
        (
            "major version",
            "ftx1_adms.stream_header.major_version",
            i64::from(st.major),
        ),
        (
            "minor version",
            "ftx1_adms.stream_header.minor_version",
            i64::from(st.minor),
        ),
    ] {
        let field = key.rsplit('.').next().unwrap_or(key);
        let short = match field {
            "major_version" => "major",
            "minor_version" => "minor",
            other => other,
        };
        if want(short) != Some(got) {
            let at = chain(spec, &["ftx1_adms.prefix.stream_header", key])?;
            ctx.emit(
                "adms_container_constants",
                Some(at),
                PREFIX,
                format!("stream {name} {got} is not the known value"),
                None,
            );
        }
    }
    let list = |k: &str| -> Result<Vec<&'static str>> {
        Ok(ctx
            .param("adms_container_constants", k)?
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default())
    };
    let (classes, models) = (list("root_class")?, list("model_code")?);
    if !classes.contains(&st.root_class.as_str()) {
        let at = chain(
            spec,
            &[
                "ftx1_adms.prefix.root_class",
                "ftx1_adms.fobject_class.header",
                "ftx1_adms.class_header.class_name",
            ],
        )? + 1;
        ctx.emit(
            "adms_container_constants",
            Some(at),
            PREFIX,
            format!("root class \"{}\" is not the known one", st.root_class),
            None,
        );
    }
    if !models.contains(&st.model_code.as_str()) {
        let at = chain(spec, &["ftx1_adms.prefix.model_code"])?;
        ctx.emit(
            "adms_container_constants",
            Some(at),
            PREFIX,
            format!("model code \"{}\" is not the known one", st.model_code),
            None,
        );
    }

    // the image: its length, adms_memory_usage, and the generic rules on it
    let (img_off, img_len) = st.image.unwrap_or((0, 0));
    let layout = ftx1_image::layout_of_len(img_len).ok();
    if st.memory_usage != img_len as u64 || layout.is_none() {
        let at = chain(spec, &["ftx1_adms.prefix.memory_usage"])?;
        ctx.emit(
            "adms_memory_usage",
            Some(at),
            PREFIX,
            format!(
                "memory usage {} / array length {img_len} is not the size of a layout of ftx1_image",
                st.memory_usage
            ),
            None,
        );
    }
    if let Some(l) = layout {
        let view = View::file(bytes);
        let m = Mount {
            format: "ftx1_image",
            layout: &l.name,
            base: img_off,
            prefix: "",
        };
        check_mount(ctx, &view, &m)?;
    }

    // adms_end
    if bytes.len() > st.end {
        ctx.emit(
            "adms_end",
            Some(st.end),
            TRAILER,
            format!("{} bytes after the end of the stream", bytes.len() - st.end),
            None,
        );
    }
    Ok(())
}
