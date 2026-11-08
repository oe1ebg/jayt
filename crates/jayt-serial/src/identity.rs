//! The one-line display of an identified radio: `FTX-1 (Optima) — firmware V01-10 — /dev/cu.X`.
//!
//! The model name is the `radio` of the protocol dictionary, the variant names and the form of the firmware version
//! are `identity` of it (no name is written in code). The input is the `details` of an identify run.

use serde_json::Value;

use crate::link::Radio;

fn document(radio: Radio) -> Option<&'static Value> {
    let spec = jayt_core::spec::spec().ok()?;
    Some(match radio {
        Radio::Ftx1 => &spec.protocol_ftx1,
        Radio::Ft3185 => &spec.protocol_ft3185,
    })
}

/// `V01-10` from `0110`, as the dictionary's `identity.version` says; `None` without a usable VE answer.
pub fn firmware_text(radio: Radio, details: &Value) -> Option<String> {
    let v = document(radio)?.pointer("/identity/version")?;
    let unit = v.get("unit")?.as_u64()?;
    let split = usize::try_from(v.get("major_digits")?.as_u64()?).ok()?;
    let template = v.get("display")?.as_str()?;
    let raw = details.pointer(&format!("/ve/{unit}"))?.as_str()?;
    if raw.len() <= split || !raw.is_ascii() {
        return None;
    }
    Some(
        template
            .replace("{major}", &raw[..split])
            .replace("{minor}", &raw[split..]),
    )
}

/// `FTX-1 (Optima)`: the model and the variant name. `None` unless the run got an ID answer.
pub fn model_text(radio: Radio, details: &Value) -> Option<String> {
    details.get("id").and_then(Value::as_str)?;
    let doc = document(radio)?;
    let model = doc.get("radio")?.as_str()?;
    let key = details
        .get("variant")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let name = doc
        .pointer("/identity/variants")
        .and_then(Value::as_array)
        .and_then(|vs| {
            vs.iter()
                .find(|v| v.get("key").and_then(Value::as_str) == Some(key))
        })
        .and_then(|v| v.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("variant unknown");
    Some(format!("{model} ({name})"))
}

/// `FTX-1 (Optima) — firmware V01-10 — PORT`; the firmware part is left out when VE0 gave no answer, the port part
/// when no port is given. `None` unless the run got an ID answer.
pub fn display_line(radio: Radio, details: &Value, port: Option<&str>) -> Option<String> {
    let mut parts = vec![model_text(radio, details)?];
    if let Some(f) = firmware_text(radio, details) {
        parts.push(format!("firmware {f}"));
    }
    if let Some(p) = port {
        parts.push(p.to_owned());
    }
    Some(parts.join(" — "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn details(variant: &str, ve0: Value) -> Value {
        json!({"id": "0840", "variant": variant, "ve": {"0": ve0, "4": null}})
    }

    #[test]
    fn each_variant_has_its_name_from_the_spec() {
        for (key, line) in [
            ("optima", "FTX-1 (Optima) — firmware V01-10 — P"),
            ("field", "FTX-1 (Field) — firmware V01-10 — P"),
            ("unknown", "FTX-1 (variant unknown) — firmware V01-10 — P"),
            (
                "something_new",
                "FTX-1 (variant unknown) — firmware V01-10 — P",
            ),
        ] {
            let d = details(key, json!("0110"));
            assert_eq!(
                display_line(Radio::Ftx1, &d, Some("P")).as_deref(),
                Some(line)
            );
        }
    }

    #[test]
    fn missing_parts_are_left_out() {
        let d = details("optima", Value::Null);
        assert_eq!(
            display_line(Radio::Ftx1, &d, None).as_deref(),
            Some("FTX-1 (Optima)")
        );
        let d = json!({"id": "0840", "ve": {"0": "01"}});
        assert_eq!(
            display_line(Radio::Ftx1, &d, None).as_deref(),
            Some("FTX-1 (variant unknown)"),
            "a version too short to split is not shown"
        );
        assert_eq!(
            firmware_text(Radio::Ftx1, &json!({"ve": {"0": "01é0"}})),
            None
        );
        assert_eq!(firmware_text(Radio::Ftx1, &json!({})), None);
    }

    #[test]
    fn no_id_no_line() {
        let d = json!({"id": null, "variant": "optima"});
        assert_eq!(display_line(Radio::Ftx1, &d, Some("P")), None);
        assert_eq!(model_text(Radio::Ftx1, &json!({})), None);
    }

    #[test]
    fn a_radio_without_identity_rules_still_gets_its_name() {
        // the FT-3185 dictionary has no identity section: the model name only, variant unknown, no firmware
        let d = json!({"id": "x"});
        assert_eq!(
            model_text(Radio::Ft3185, &d).as_deref(),
            Some("FT-3185 (variant unknown)")
        );
        assert_eq!(firmware_text(Radio::Ft3185, &d), None);
    }
}
