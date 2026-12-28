//! Rule `tx_derivation`: `tx_hz` and `tx_derived_by` of the channel entries, with the band shifts of
//! `rt_band_shifts` (stored in the image, else the factory shifts) and the ARS tables of `countries.json` for the
//! default country of the rule. The rules of `normalisation.rs` in the core library, on the spec of the pack.

use rigpack_codec::format::walker::{get_path, set_path};
use rigpack_codec::{Error, Result};
use serde_json::{Map, Value};

use crate::spec::pack_spec;

fn int(v: &Value, what: &str) -> Result<i64> {
    v.as_i64()
        .ok_or_else(|| Error::Spec(format!("normalisation.json: {what} is not an integer")))
}

/// The `params` of the normalisation rule `key`.
pub(crate) fn params(key: &str) -> Result<&'static Value> {
    pack_spec()
        .normalisation_rule(key)
        .and_then(|r| r.get("params"))
        .ok_or_else(|| Error::Spec(format!("normalisation.json: no rule {key}")))
}

fn entries(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The stored RPT SHIFT settings of an image in Hz, in the order of the bands of `rt_band_shifts`. `None` when all
/// are 0: the image does not carry the menu block and the factory shifts apply.
fn stored_shifts(image: &[u8]) -> Result<Option<Vec<i64>>> {
    let items = entries(&pack_spec().dictionary("menu_ftx1.json")?["items"]);
    let mut out = Vec::new();
    for band in entries(&params("rt_band_shifts")?["bands"]) {
        let key = &band["menu_item"];
        let item = items
            .iter()
            .find(|i| i["key"] == *key)
            .ok_or_else(|| Error::Spec(format!("menu item {key} not found")))?;
        let st = &item["storage"]["image"];
        let mut raw: i64 = 0;
        for c in entries(&st["cells"]) {
            let (off, size) = (
                int(&c["offset"], "offset")? as usize,
                int(&c["size"], "size")? as usize,
            );
            let cell = image.get(off..off + size).ok_or_else(|| {
                Error::parse(
                    off,
                    "ftx1_image",
                    format!("menu item {key} is beyond the image"),
                )
            })?;
            raw = cell.iter().fold(raw, |a, &b| (a << 8) | i64::from(b));
        }
        let mul = st["transform"]["mul"]
            .as_i64()
            .or_else(|| item["value"]["unit_scale"].as_i64())
            .unwrap_or(1);
        out.push(raw * mul * 1000);
    }
    Ok(out.iter().any(|&v| v != 0).then_some(out))
}

/// What the derivation of one image needs.
struct Tx {
    /// `(low, high, shift)` per band.
    bands: Vec<(i64, i64, i64)>,
    tag: &'static str,
    none_marker: i64,
    /// The default country of the rule.
    country: i64,
}

impl Tx {
    fn load(image: &[u8]) -> Result<Tx> {
        Tx::with(stored_shifts(image)?, default_country()?)
    }

    /// The derivation with the band shifts `stored` (`None`: the factory shifts) and the ARS tables of `country`.
    fn with(stored: Option<Vec<i64>>, country: i64) -> Result<Tx> {
        let shifts = params("rt_band_shifts")?;
        let mut bands = Vec::new();
        for (i, b) in entries(&shifts["bands"]).iter().enumerate() {
            let shift = match stored.as_ref().and_then(|s| s.get(i)) {
                Some(&s) => s,
                None => int(&b["factory_shift_hz"], "factory_shift_hz")?,
            };
            bands.push((
                int(&b["low_hz"], "low_hz")?,
                int(&b["high_hz"], "high_hz")?,
                shift,
            ));
        }
        Ok(Tx {
            bands,
            tag: if stored.is_some() {
                "band-shift"
            } else {
                "band-shift:factory"
            },
            none_marker: int(&shifts["none_marker_hz"], "none_marker_hz")?,
            country,
        })
    }

    /// `(label, offset, direction is minus)` of the ARS table of the country at `rx`; a country outside the tables
    /// uses the fallback table. `None` when the table has no range for `rx`.
    fn ars(&self, rx: i64) -> Result<Option<(String, i64, bool)>> {
        let countries = entries(pack_spec().dictionary("countries.json")?);
        let fallback = int(&params("rt_country")?["fallback"], "fallback")?;
        let of = |n: i64| countries.iter().find(|c| c["number"].as_i64() == Some(n));
        let own = of(self.country);
        let Some(table) = own.or_else(|| of(fallback)) else {
            return Ok(None);
        };
        let label = own.map_or_else(
            || self.country.to_string(),
            |c| {
                c["label"]
                    .as_str()
                    .or_else(|| c["name"].as_str())
                    .unwrap_or_default()
                    .to_owned()
            },
        );
        for e in entries(&table["ars"]) {
            if int(&e["low_hz"], "low_hz")? <= rx && rx <= int(&e["high_hz"], "high_hz")? {
                let off = int(&e["offset_hz"], "offset_hz")?;
                return Ok(Some((label, off, e["direction"] == "minus")));
            }
        }
        Ok(None)
    }

    /// Add the two keys to one entry; nothing when it has no receive frequency.
    fn add(&self, entry: &mut Map<String, Value>) -> Result<()> {
        let rx = entry.get("freq_hz").and_then(Value::as_i64).unwrap_or(0);
        if rx == 0 {
            return Ok(());
        }
        let rpt = entry.get("rpt").and_then(Value::as_str).unwrap_or_default();
        let (tx, by) = if entry.get("split").and_then(Value::as_bool) == Some(true) {
            (
                entry.get("tx_freq_hz").and_then(Value::as_i64).unwrap_or(0),
                "split".to_owned(),
            )
        } else if rpt == "SIMP" {
            (rx, "simplex".to_owned())
        } else if rpt == "-" || rpt == "+" {
            let off = self
                .bands
                .iter()
                .find(|b| b.0 <= rx && rx <= b.1)
                .map_or(0, |b| b.2);
            let off = if off == self.none_marker { 0 } else { off };
            (
                if rpt == "-" { rx - off } else { rx + off },
                self.tag.to_owned(),
            )
        } else {
            match self.ars(rx)? {
                Some((label, off, minus)) if off != 0 => (
                    if minus { rx - off } else { rx + off },
                    format!("ars:{label}"),
                ),
                _ => (rx, "ambiguous".to_owned()),
            }
        };
        entry.insert("tx_hz".into(), tx.into());
        entry.insert("tx_derived_by".into(), by.into());
        Ok(())
    }
}

thread_local! {
    /// The country that a scoped override names (see [`with_country`]).
    static OVERRIDE: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// Run `f` with `country` as the country of the derivation instead of the default of the rule. The override ends when
/// `f` returns, also on a panic.
pub(crate) fn with_country<T>(country: i64, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<i64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(OVERRIDE.with(|c| c.replace(Some(country))));
    f()
}

/// The country the rule uses when none is named (`country_sources.without_record`), or the one of a scoped override.
pub(crate) fn default_country() -> Result<i64> {
    if let Some(c) = OVERRIDE.with(std::cell::Cell::get) {
        return Ok(c);
    }
    int(
        &params("tx_derivation")?["country_sources"]["without_record"],
        "without_record",
    )
}

/// Apply the rule to every entry of the lists it names (`applies_to`: dotted paths of `doc`).
pub(crate) fn apply_tx(doc: &mut Map<String, Value>, image: &[u8]) -> Result<()> {
    apply(doc, &Tx::load(image)?)
}

/// Apply the rule with the stored band shifts and the country of an RT document (the tag is `band-shift` even when
/// all four shifts are 0).
pub(crate) fn apply_tx_shifts(
    doc: &mut Map<String, Value>,
    shifts: &[i64; 4],
    country: i64,
) -> Result<()> {
    apply(doc, &Tx::with(Some(shifts.to_vec()), country)?)
}

fn apply(doc: &mut Map<String, Value>, tx: &Tx) -> Result<()> {
    let root = Value::Object(std::mem::take(doc));
    let mut changed = Vec::new();
    for path in entries(&params("tx_derivation")?["applies_to"]) {
        let Some(path) = path.as_str() else { continue };
        if let Some(Value::Array(list)) = get_path(&root, path) {
            let mut list = list.clone();
            for e in &mut list {
                if let Value::Object(m) = e {
                    tx.add(m)?;
                }
            }
            changed.push((path, list));
        }
    }
    if let Value::Object(m) = root {
        *doc = m;
    }
    for (path, list) in changed {
        set_path(doc, path, Value::Array(list));
    }
    Ok(())
}
