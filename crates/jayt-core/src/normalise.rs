//! Normalisation (R9): the rules of `normalisation.json` that code evaluates. Today: the derivation of `tx_hz` and
//! `tx_derived_by` (rule `tx_derivation`, with the ARS tables of `countries` and the band shifts of `rt_band_shifts`).
//! Nearest-value rules for import follow with the import module.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{Map, Value};

use crate::error::{Error, Result};
use crate::format::walker::get_path_mut;
use crate::spec::spec;

#[derive(Debug)]
struct Band {
    low: i64,
    high: i64,
    factory_shift: i64,
    menu_item: String,
}

#[derive(Debug)]
struct Country {
    label: String,
    /// (low Hz, high Hz, offset Hz, direction is minus)
    ars: Vec<(i64, i64, i64, bool)>,
}

#[derive(Debug)]
struct Rules {
    bands: Vec<Band>,
    none_marker: i64,
    countries: HashMap<i64, Country>,
    fallback_country: i64,
    without_record: i64,
    applies_to: Vec<String>,
}

/// An integer of `normalisation.json`, or a spec error naming `what`.
pub(crate) fn int(v: &Value, what: &str) -> Result<i64> {
    v.as_i64()
        .ok_or_else(|| Error::Spec(format!("normalisation.json: {what} is not an integer")))
}

fn rules() -> Result<&'static Rules> {
    static RULES: OnceLock<std::result::Result<Rules, String>> = OnceLock::new();
    RULES
        .get_or_init(|| load_rules().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| Error::Spec(e.clone()))
}

fn load_rules() -> Result<Rules> {
    let s = spec()?;
    let param = |rule: &str| -> Result<&Value> {
        s.normalisation_rule(rule)
            .and_then(|r| r.get("params"))
            .ok_or_else(|| Error::Spec(format!("normalisation.json: no rule {rule}")))
    };
    let shifts = param("rt_band_shifts")?;
    let mut bands = Vec::new();
    for b in shifts["bands"].as_array().into_iter().flatten() {
        bands.push(Band {
            low: int(&b["low_hz"], "low_hz")?,
            high: int(&b["high_hz"], "high_hz")?,
            factory_shift: int(&b["factory_shift_hz"], "factory_shift_hz")?,
            menu_item: b["menu_item"].as_str().unwrap_or_default().to_owned(),
        });
    }
    let mut countries = HashMap::new();
    for c in s.normalisation["countries"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let mut ars = Vec::new();
        for e in c["ars"].as_array().into_iter().flatten() {
            ars.push((
                int(&e["low_hz"], "low_hz")?,
                int(&e["high_hz"], "high_hz")?,
                int(&e["offset_hz"], "offset_hz")?,
                e["direction"] == "minus",
            ));
        }
        let label = c["label"]
            .as_str()
            .or_else(|| c["name"].as_str())
            .unwrap_or_default()
            .to_owned();
        countries.insert(int(&c["number"], "number")?, Country { label, ars });
    }
    let tx = param("tx_derivation")?;
    Ok(Rules {
        bands,
        none_marker: int(&shifts["none_marker_hz"], "none_marker_hz")?,
        countries,
        fallback_country: int(&param("rt_country")?["fallback"], "fallback")?,
        without_record: int(&tx["country_sources"]["without_record"], "without_record")?,
        applies_to: tx["applies_to"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
    })
}

/// The RadioCountry an ADMS-19 export uses when the user names none (`country_sources.without_record`).
pub fn default_country() -> Result<i64> {
    Ok(rules()?.without_record)
}

/// The RadioCountry number the user names: a number of `countries` or its name (`US`, `UK`, ...; case ignored).
pub fn country_by_name(name: &str) -> Result<i64> {
    let r = rules()?;
    if let Ok(n) = name.trim().parse::<i64>() {
        if r.countries.contains_key(&n) {
            return Ok(n);
        }
    }
    r.countries
        .iter()
        .find(|(_, c)| c.label.eq_ignore_ascii_case(name.trim()))
        .map(|(n, _)| *n)
        .ok_or_else(|| {
            let mut known: Vec<_> = r
                .countries
                .iter()
                .map(|(n, c)| format!("{} ({n})", c.label))
                .collect();
            known.sort();
            Error::Document(format!(
                "unknown RadioCountry {name:?}; known: {}",
                known.join(", ")
            ))
        })
}

/// The four stored RPT SHIFT settings of a radio image in Hz, in the order of the bands of `rt_band_shifts` (the cells
/// of the menu items, big endian, times the item's `mul` or `unit_scale` kHz). `None` when all four are 0: the file
/// does not carry the menu block and the factory shifts apply.
pub fn band_shifts_of_image(image: &[u8]) -> Result<Option<[i64; 4]>> {
    let r = rules()?;
    let items = spec()?.menu_ftx1["items"]
        .as_array()
        .ok_or_else(|| Error::Spec("menu_ftx1.json: no items".into()))?;
    if r.bands.len() != 4 {
        return Err(Error::Spec("rt_band_shifts must list four bands".into()));
    }
    let mut out = [0i64; 4];
    for (slot, band) in out.iter_mut().zip(&r.bands) {
        let item = items
            .iter()
            .find(|i| i["key"] == band.menu_item.as_str())
            .ok_or_else(|| Error::Spec(format!("menu item {} not found", band.menu_item)))?;
        let st = &item["storage"]["image"];
        let mut raw: i64 = 0;
        for c in st["cells"].as_array().into_iter().flatten() {
            let (off, size) = (
                int(&c["offset"], "offset")? as usize,
                int(&c["size"], "size")? as usize,
            );
            let cell = image.get(off..off + size).ok_or_else(|| {
                Error::parse(
                    off,
                    "ftx1_image",
                    format!("menu item {} lies beyond the image", band.menu_item),
                )
            })?;
            raw = cell.iter().fold(raw, |a, &b| (a << 8) | i64::from(b));
        }
        let mul = st["transform"]["mul"]
            .as_i64()
            .or_else(|| item["value"]["unit_scale"].as_i64())
            .unwrap_or(1);
        *slot = raw * mul * 1000;
    }
    Ok(out.iter().any(|&v| v != 0).then_some(out))
}

fn band_offset(r: &Rules, shifts: &[i64; 4], rx: i64) -> i64 {
    let off = r
        .bands
        .iter()
        .zip(shifts)
        .find(|(b, _)| b.low <= rx && rx <= b.high)
        .map_or(0, |(_, &s)| s);
    if off == r.none_marker {
        0
    } else {
        off
    }
}

/// `(offset, direction is minus)` of the ARS table of `country` at `rx`; a country outside the tables uses the
/// fallback table. `None` when the table has no range for `rx`.
fn ars(r: &Rules, country: i64, rx: i64) -> Option<(i64, bool)> {
    let table = r
        .countries
        .get(&country)
        .or_else(|| r.countries.get(&r.fallback_country))?;
    table
        .ars
        .iter()
        .find(|(lo, hi, _, _)| *lo <= rx && rx <= *hi)
        .map(|&(_, _, off, minus)| (off, minus))
}

/// Add `tx_hz` and `tx_derived_by` to a channel entry by the rule `tx_derivation`; nothing when the entry has no
/// receive frequency. `shifts`: the stored band shifts (`None`: factory shifts, tag `band-shift:factory`).
pub fn add_tx(
    entry: &mut Map<String, Value>,
    shifts: Option<&[i64; 4]>,
    country: i64,
) -> Result<()> {
    let r = rules()?;
    let rx = entry.get("freq_hz").and_then(Value::as_i64).unwrap_or(0);
    if rx == 0 {
        return Ok(());
    }
    let (shifts, tag) = match shifts {
        Some(s) => (*s, "band-shift"),
        None => {
            let mut f = [0i64; 4];
            for (slot, b) in f.iter_mut().zip(&r.bands) {
                *slot = b.factory_shift;
            }
            (f, "band-shift:factory")
        }
    };
    let rpt = entry.get("rpt").cloned().unwrap_or(Value::Null);
    let (tx, by) = if entry.get("split").and_then(Value::as_bool) == Some(true) {
        (
            entry.get("tx_freq_hz").and_then(Value::as_i64).unwrap_or(0),
            "split".to_owned(),
        )
    } else if rpt == "SIMP" {
        (rx, "simplex".to_owned())
    } else if rpt == "-" || rpt == "+" {
        let off = band_offset(r, &shifts, rx);
        (if rpt == "-" { rx - off } else { rx + off }, tag.to_owned())
    } else {
        match ars(r, country, rx) {
            Some((off, minus)) if off != 0 => {
                let label = r
                    .countries
                    .get(&country)
                    .map_or_else(|| country.to_string(), |c| c.label.clone());
                (
                    if minus { rx - off } else { rx + off },
                    format!("ars:{label}"),
                )
            }
            _ => (rx, "ambiguous".to_owned()),
        }
    };
    entry.insert("tx_hz".into(), tx.into());
    entry.insert("tx_derived_by".into(), by.into());
    Ok(())
}

/// Apply [`add_tx`] to every entry of the lists the rule names (`applies_to`: dotted paths of `doc`).
pub fn apply_tx(doc: &mut Value, shifts: Option<&[i64; 4]>, country: i64) -> Result<()> {
    for path in &rules()?.applies_to {
        if let Some(Value::Array(list)) = get_path_mut(doc, path) {
            for e in list {
                if let Value::Object(m) = e {
                    add_tx(m, shifts, country)?;
                }
            }
        }
    }
    Ok(())
}

/// Bring the derived values of an entry of `list` (a dotted list name of `doc`) in step with the entry after an edit:
/// `tx_hz`/`tx_derived_by` (rule `tx_derivation`, `after_edit`) and, in a document of an RT Systems FT-3185 file,
/// `step_change` (rule `ft3185_rt_channel_fields`, row `step_change`, see `format::ft3185_rt::step_change`).
/// FT-3185: always recomputed from the entry (`params.ft3185`).
/// FTX-1: recomputed with the shifts and the country the document records (`vendor.rtsystems.conversion`), else the
/// two keys are removed, since the document alone does not say which table the next export applies. A list that the
/// rule does not name is left alone.
pub fn refresh_derived(doc: &Value, list: &str, entry: &mut Map<String, Value>) -> Result<()> {
    if doc.get("radio").and_then(Value::as_str) == Some("FT-3185") {
        let named = spec()?
            .normalisation_rule("tx_derivation")
            .and_then(|r| r.pointer("/params/ft3185/applies_to"))
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(list)));
        if !named {
            return Ok(());
        }
        if doc.pointer("/source/format").and_then(Value::as_str) == Some("ft3185_rt") {
            let freq = entry.get("freq_hz").and_then(Value::as_i64);
            let step = entry.get("step").and_then(Value::as_str);
            if let (Some(f), Some(st)) = (freq, step) {
                if entry.contains_key("step_change") {
                    let v = crate::format::ft3185_rt::step_change(f, st);
                    entry.insert("step_change".into(), v.into());
                }
            }
        }
        return crate::format::ft3185_image::with_tx(entry);
    }
    if !rules()?.applies_to.iter().any(|p| p == list) {
        return Ok(());
    }
    entry.remove("tx_hz");
    entry.remove("tx_derived_by");
    let conv = doc.pointer("/vendor/rtsystems/conversion");
    let country = conv
        .and_then(|c| c.get("radio_country"))
        .and_then(Value::as_i64);
    let shifts: Option<Vec<i64>> = conv
        .and_then(|c| c.get("rpt_shifts_hz"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect());
    if let (Some(country), Some(s)) = (country, shifts) {
        if let Ok(shifts) = <[i64; 4]>::try_from(s) {
            add_tx(entry, Some(&shifts), country)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn tx(v: Value, shifts: Option<[i64; 4]>, country: i64) -> (i64, String) {
        let mut e = entry(v);
        add_tx(&mut e, shifts.as_ref(), country).unwrap();
        (
            e["tx_hz"].as_i64().unwrap(),
            e["tx_derived_by"].as_str().unwrap().to_owned(),
        )
    }

    #[test]
    fn simplex_split_and_missing_frequency() {
        assert_eq!(
            tx(json!({"freq_hz": 145500000, "rpt": "SIMP"}), None, 4),
            (145_500_000, "simplex".into())
        );
        assert_eq!(
            tx(
                json!({"freq_hz": 145500000, "rpt": "-", "split": true, "tx_freq_hz": 147500000}),
                None,
                4
            ),
            (147_500_000, "split".into())
        );
        assert_eq!(
            tx(json!({"freq_hz": 1, "rpt": "SIMP", "split": true}), None, 4),
            (0, "split".into()),
            "no tx word: 0"
        );
        let mut e = entry(json!({"freq_hz": 0, "rpt": "SIMP"}));
        add_tx(&mut e, None, 4).unwrap();
        assert!(!e.contains_key("tx_hz"));
    }

    #[test]
    fn band_shifts_factory_stored_and_marker() {
        let up = json!({"freq_hz": 433500000, "rpt": "+"});
        assert_eq!(
            tx(up.clone(), None, 4),
            (438_500_000, "band-shift:factory".into())
        );
        let stored = Some([10_000, 20_000, 700_000, 1]);
        assert_eq!(
            tx(json!({"freq_hz": 145500000, "rpt": "-"}), stored, 4),
            (144_800_000, "band-shift".into())
        );
        assert_eq!(
            tx(
                json!({"freq_hz": 29000000, "rpt": "+"}),
                Some([1, 0, 0, 0]),
                4
            ),
            (29_000_000, "band-shift".into()),
            "the none marker counts as 0"
        );
        assert_eq!(
            tx(json!({"freq_hz": 20000000, "rpt": "-"}), None, 4),
            (20_000_000, "band-shift:factory".into()),
            "outside every band: no shift"
        );
    }

    #[test]
    fn ars_uses_the_country_table_label_and_fallback() {
        let r = json!({"freq_hz": 145700000, "rpt": "ARS"});
        let (tx_hz, by) = tx(r.clone(), None, 4);
        assert_eq!((tx_hz, by.as_str()), (145_100_000, "ars:EU"));
        // a country outside the tables: the fallback table, the number as label
        let (tx_hz, by) = tx(json!({"freq_hz": 146200000, "rpt": "ARS"}), None, 99);
        assert_eq!((tx_hz, by.as_str()), (146_800_000, "ars:99"));
        // no range in the table
        assert_eq!(
            tx(json!({"freq_hz": 7100000, "rpt": "ARS"}), None, 4),
            (7_100_000, "ambiguous".into())
        );
        // an unknown raw direction number is treated like ARS
        assert_eq!(
            tx(json!({"freq_hz": 7100000, "rpt": 3}), None, 4).1,
            "ambiguous"
        );
    }

    #[test]
    fn the_image_shifts_come_from_the_menu_cells() {
        let s = spec().unwrap();
        assert_eq!(band_shifts_of_image(&vec![0u8; 129_011]).unwrap(), None);
        let mut img = vec![0u8; 129_011];
        // 28 MHz: 5 x 10 kHz (u8); 144 MHz: 16 x 50 kHz (u16 be)
        img[13684] = 5;
        img[13687..13689].copy_from_slice(&16u16.to_be_bytes());
        assert_eq!(
            band_shifts_of_image(&img).unwrap(),
            Some([50_000, 0, 800_000, 0])
        );
        assert!(band_shifts_of_image(&[0u8; 10]).is_err());
        assert_eq!(s.normalisation["countries"].as_array().unwrap().len(), 6);
        assert_eq!(default_country().unwrap(), 4);
    }

    #[test]
    fn refresh_derived_leaves_lists_the_rule_does_not_name_alone() {
        for radio in ["FTX-1", "FT-3185"] {
            let doc = json!({"radio": radio});
            let mut e = entry(json!({"freq_hz": 145_500_000, "tx_hz": 1, "tx_derived_by": "x"}));
            refresh_derived(&doc, "special.wx", &mut e).unwrap();
            assert_eq!(e["tx_hz"], 1);
        }
        // an FT-3185 entry that lacks `step_change` or `step` gets no step_change
        let doc = json!({"radio": "FT-3185", "source": {"format": "ft3185_rt"}});
        let mut e = entry(json!({"freq_hz": 145_037_500, "step": "5k", "rpt": "SIMP"}));
        refresh_derived(&doc, "vfo", &mut e).unwrap();
        assert!(!e.contains_key("step_change"));
        assert_eq!(e["tx_hz"], 145_037_500);
        // an FTX-1 document whose recorded shifts are not four numbers is treated as recording none
        let doc = json!({"radio": "FTX-1", "vendor": {"rtsystems": {"conversion":
            {"radio_country": 4, "rpt_shifts_hz": [1, 2]}}}});
        let mut e = entry(json!({"freq_hz": 145_500_000, "rpt": "SIMP", "tx_hz": 1}));
        refresh_derived(&doc, "channels", &mut e).unwrap();
        assert!(!e.contains_key("tx_hz"));
    }

    #[test]
    fn apply_tx_walks_the_listed_paths_only() {
        let mut doc = json!({
            "channels": [{"freq_hz": 145500000, "rpt": "SIMP"}],
            "special": {"emg": [{"freq_hz": 5167500, "rpt": "SIMP"}], "wx": [{"freq_hz": 162400000, "rpt": "SIMP"}]},
            "home": [{"freq_hz": 7100000, "rpt": "SIMP"}],
        });
        apply_tx(&mut doc, None, 4).unwrap();
        assert!(doc["channels"][0].get("tx_hz").is_some());
        assert!(doc["special"]["emg"][0].get("tx_hz").is_some());
        assert!(doc["special"]["wx"][0].get("tx_hz").is_none());
        assert!(doc["home"][0].get("tx_hz").is_some());
    }
}
