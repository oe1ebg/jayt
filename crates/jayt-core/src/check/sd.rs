//! Rules of the FTX-1 microSD files (`sd_*`): size, the nine-line banner, the CRC-32 of the obfuscated body, the body
//! header, the length field and prefix of a Menu file; then the generic rules on the de-obfuscated body, with file
//! offsets (576 plus the body offset).
//!
//! Every constant comes from the codec block of the format `ftx1_sd` and the assembly block of `ftx1_sd_body` in
//! `fields.json`.

use serde_json::Value;

use super::mount::{check_mount, Mount};
use super::view::View;
use super::{hex_bytes, CheckOptions, Ctx};
use crate::error::{Error, Result};

const REGION: &str = "ftx1_sd";
const BANNER: &str = "ftx1_sd.banner";

/// CRC-32 (IEEE 802.3, reflected, init and final xor 0xFFFFFFFF) of the parts in order. The parameters are those of
/// `codec.checksum`; this is the one place that carries them as code.
pub(crate) fn crc32(parts: &[&[u8]]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *t = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for part in parts {
        for &b in *part {
            crc = table[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
        }
    }
    !crc
}

fn spec_err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Spec(msg.into()))
}

fn num(v: &Value, what: &str) -> Result<usize> {
    v.as_u64()
        .map(|n| n as usize)
        .ok_or_else(|| Error::Spec(format!("ftx1_sd: {what} missing")))
}

fn le32(b: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))
}

pub(crate) fn check(ctx: &mut Ctx, bytes: &[u8], options: &CheckOptions) -> Result<()> {
    let spec = ctx.spec;
    let fmt = spec
        .format("ftx1_sd")
        .ok_or_else(|| Error::Spec("format ftx1_sd missing".into()))?;
    let codec = &fmt.codec;
    let b = &codec["banner"];
    let (lines, width) = (
        num(&b["lines"], "banner.lines")?,
        num(&b["line_width"], "banner.line_width")?,
    );
    let end = hex_bytes(b["line_end_hex"].as_str().unwrap_or(""))?;
    let fill = hex_bytes(b["fill_hex"].as_str().unwrap_or(""))?;
    let fill = fill.first().copied().unwrap_or(b' ');
    let step = width + end.len();
    let banner_size = lines * step;
    let size = fmt
        .layouts
        .first()
        .map(|l| l.size)
        .ok_or_else(|| Error::Spec("ftx1_sd has no layout".into()))?;

    // sd_size
    if bytes.len() != size {
        ctx.emit(
            "sd_size",
            Some(0),
            REGION,
            format!("the file has {} bytes, an SD file has {size}", bytes.len()),
            None,
        );
        return Ok(());
    }

    // sd_banner_blank: lines 1 to 8 are the fill byte up to the width and then the line end
    'blank: for i in 0..lines - 1 {
        let line = &bytes[i * step..(i + 1) * step];
        for (j, &x) in line.iter().enumerate() {
            let want = if j < width { fill } else { end[j - width] };
            if x != want {
                ctx.emit(
                    "sd_banner_blank",
                    Some(i * step + j),
                    BANNER,
                    format!("byte {x:#04x} in a blank banner line"),
                    None,
                );
                break 'blank;
            }
        }
    }

    // line 9: three words
    let l9 = (lines - 1) * step;
    let line = &bytes[l9..l9 + step];
    let shape = |ctx: &mut Ctx, why: &str| {
        ctx.emit("sd_banner_shape", Some(l9), BANNER, why.to_owned(), None);
    };
    if !line.ends_with(&end) {
        shape(ctx, "banner line 9 does not end with CR LF");
        return Ok(());
    }
    let raw_text = String::from_utf8_lossy(&line[..width]).into_owned();
    // words and their positions
    let mut words: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for w in raw_text.split(|c: char| c.is_ascii_whitespace()) {
        if !w.is_empty() {
            words.push((at, w));
        }
        at += w.len() + 1;
    }
    let well_formed = words.len() == 3
        && words[1].1.bytes().all(|c| c.is_ascii_digit())
        && words[2].1.bytes().all(|c| c.is_ascii_hexdigit())
        && raw_text.is_ascii();
    if !well_formed {
        shape(ctx, "banner line 9 is not <name> <version> <checksum>");
        return Ok(());
    }
    let (name_off, ver_off, crc_off) = (l9 + words[0].0, l9 + words[1].0, l9 + words[2].0);
    let name = words[0].1;

    // sd_banner_name
    let kinds = codec["kinds"].as_array().cloned().unwrap_or_default();
    let Some(kind) = kinds
        .iter()
        .find(|k| k["banner_name"].as_str() == Some(name))
    else {
        ctx.emit(
            "sd_banner_name",
            Some(name_off),
            BANNER,
            format!("the banner name \"{name}\" is not a known kind"),
            None,
        );
        return Ok(());
    };

    // sd_banner_version, sd_banner_spacing
    let version = words[1].1.parse::<u64>().ok();
    let known_version = num(&codec["version"]["value"], "version.value")? as u64;
    if version != Some(known_version) {
        ctx.emit(
            "sd_banner_version",
            Some(ver_off),
            BANNER,
            format!("the banner version {} is not a known one", words[1].1),
            None,
        );
    }
    let stored_crc = u32::from_str_radix(words[2].1, 16).ok();
    let template = b["template"]
        .as_str()
        .unwrap_or("{name}  {version}  {checksum}");
    let mut canonical = template
        .replace("{name}", name)
        .replace(
            "{version}",
            &version.map_or_else(String::new, |v| v.to_string()),
        )
        .replace(
            "{checksum}",
            &stored_crc.map_or_else(String::new, |c| format!("{c:08X}")),
        )
        .into_bytes();
    canonical.resize(width, fill);
    canonical.extend_from_slice(&end);
    if canonical != line {
        ctx.emit(
            "sd_banner_spacing",
            Some(l9),
            BANNER,
            "banner line 9 is not the canonical line",
            None,
        );
    }

    // sd_crc: CRC-32 of the obfuscated body followed by the appended bytes
    let body = &bytes[banner_size..];
    let appended = hex_bytes(codec["checksum"]["appended_hex"].as_str().unwrap_or(""))?;
    if stored_crc != Some(crc32(&[body, &appended])) {
        ctx.emit(
            "sd_crc",
            Some(crc_off),
            BANNER,
            "the banner checksum is not the CRC-32 of the body",
            None,
        );
    }

    // the plain body
    let key = hex_bytes(codec["obfuscation"]["key_hex"].as_str().unwrap_or(""))?;
    if key.is_empty() {
        return spec_err("ftx1_sd: obfuscation key missing");
    }
    let plain: Vec<u8> = body
        .iter()
        .enumerate()
        .map(|(i, &c)| c.wrapping_sub(key[i % key.len()]))
        .collect();

    // body header: type word and version word
    let hdr = spec
        .region("ftx1_sd_body.header")
        .ok_or_else(|| Error::Spec("region ftx1_sd_body.header missing".into()))?;
    let hf = |k: &str| {
        spec.fields
            .iter()
            .find(|f| f.key == format!("ftx1_sd_body.header.{k}"))
            .map(|f| hdr.offset + f.offset)
            .ok_or_else(|| Error::Spec(format!("field ftx1_sd_body.header.{k} missing")))
    };
    let (type_at, version_at) = (hf("body_type")?, hf("version")?);
    let body_type = le32(plain.get(type_at..).unwrap_or(&[]));
    let banner_type = kind["body_type"].as_u64();

    // sd_kind: the radio compares the type word with the list being loaded; the name is the part that disagrees
    if body_type.map(u64::from) != banner_type {
        ctx.emit(
            "sd_kind",
            Some(name_off),
            BANNER,
            format!(
                "the banner names {name}, the body type word says {}",
                body_type.map_or_else(|| "nothing".into(), |t| t.to_string())
            ),
            None,
        );
    }
    // sd_body_version
    let body_version = le32(plain.get(version_at..).unwrap_or(&[]));
    if body_version.map(u64::from) != Some(known_version) {
        ctx.emit(
            "sd_body_version",
            Some(banner_size + version_at),
            &hdr.key,
            format!(
                "the body version {} is not a known one",
                body_version.map_or_else(|| "?".into(), |v| v.to_string())
            ),
            None,
        );
    }

    // the layout the body is read as: by its own type word when that names a kind, else by the banner
    let layout_name = |k: &Value| k["layout"].as_str().map(str::to_owned);
    let layout = body_type
        .and_then(|t| {
            kinds
                .iter()
                .find(|k| k["body_type"].as_u64() == Some(u64::from(t)))
        })
        .and_then(layout_name)
        .or_else(|| layout_name(kind))
        .unwrap_or_else(|| "memlist".into());

    let view = View::shifted(&plain, banner_size);
    check_mount(
        ctx,
        &view,
        &Mount {
            format: "ftx1_sd_body",
            layout: &layout,
            base: 0,
            prefix: "",
        },
    )?;
    if layout == "menu" {
        menu_rules(ctx, &plain, banner_size, options)?;
    }
    Ok(())
}

/// Rules `sd_menu_length_field` and `sd_prefix_model_word` on the decoded body of a Menu file.
fn menu_rules(ctx: &mut Ctx, body: &[u8], shift: usize, options: &CheckOptions) -> Result<()> {
    let spec = ctx.spec;
    let asm = &spec
        .format("ftx1_sd_body")
        .ok_or_else(|| Error::Spec("format ftx1_sd_body missing".into()))?
        .assembly["menu"];
    let rule = spec
        .check_rule("sd_menu_length_field")
        .ok_or_else(|| Error::Spec("rule sd_menu_length_field missing".into()))?;
    let required = hex_bytes(rule.params["required_hex"].as_str().unwrap_or(""))?;
    let region = spec
        .region("ftx1_sd_body.length_field")
        .ok_or_else(|| Error::Spec("region ftx1_sd_body.length_field missing".into()))?;
    if body.get(region.offset..region.offset + required.len()) != Some(required.as_slice()) {
        let at_older = asm["length_field"]["positions"]
            .as_array()
            .into_iter()
            .flatten()
            .skip(1)
            .find(|p| {
                p["body_offset"]
                    .as_u64()
                    .map(|o| o as usize)
                    .is_some_and(|o| body.get(o..o + required.len()) == Some(required.as_slice()))
            })
            .and_then(|p| p["firmware"].as_str());
        let have = body
            .get(region.offset..region.offset + required.len())
            .map_or_else(String::new, crate::format::walker::hex);
        let mut msg = format!(
            "the length field is {have}, not {}: MENU LOAD would apply only part of the menu",
            rule.params["required_hex"].as_str().unwrap_or("")
        );
        if let Some(fw) = at_older {
            msg.push_str(&format!(
                "; {} stands at the position of firmware {fw}",
                rule.params["required_hex"].as_str().unwrap_or("")
            ));
        }
        ctx.emit(
            "sd_menu_length_field",
            Some(shift + region.offset),
            &region.key,
            msg,
            None,
        );
    }

    // sd_prefix_model_word: only with a radio image to compare with
    if let Some(image) = options.image {
        let prefix = &asm["prefix"];
        let at = prefix["model_word_image_offset"]
            .as_u64()
            .map(|n| n as usize);
        let region = prefix["region"].as_str().and_then(|k| spec.region(k));
        if let (Some(at), Some(region)) = (at, region) {
            if let Some(&[a, b]) = image
                .get(at..at + 2)
                .and_then(|s| <&[u8; 2]>::try_from(s).ok())
            {
                let none = (a == 0 && b == 0) || (a == 0xFF && b == 0xFF);
                // file order: image byte 0x10A first, then image byte 0x109
                let want = [b, a];
                if !none && body.get(region.offset..region.offset + 2) != Some(&want[..]) {
                    ctx.emit(
                        "sd_prefix_model_word",
                        Some(shift + region.offset),
                        &region.key,
                        "the prefix is not the model word of the image",
                        None,
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_is_the_ieee_crc() {
        assert_eq!(crc32(&[b"123456789"]), 0xCBF4_3926);
        assert_eq!(crc32(&[b"1234", b"56789"]), 0xCBF4_3926);
        assert_eq!(crc32(&[]), 0);
    }

    #[test]
    fn le32_reads_four_bytes() {
        assert_eq!(le32(&[1, 0, 0, 0, 9]), Some(1));
        assert_eq!(le32(&[1, 0]), None);
    }
}
