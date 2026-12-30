//! The pack option `country` (ADR 0047): the RadioCountry of an RT Systems import and of the derivation of `tx_hz` on
//! export. The values come from the table of `countries.json`; no list of them is written a second time.
//!
//! A value is `c<number>` (a value of an option is a lower-case key), and `none` (the default) names no country: an
//! export then uses the default country of rule `tx_derivation`, and an RT import uses the country its document
//! records, else it is refused (rule `rt_country`).

use std::sync::OnceLock;

use rigpack_codec::{Error, PackOption, PackOptions, Result};

use crate::normalise;
use crate::spec::pack_spec;

/// The name of the option.
pub(crate) const COUNTRY: &str = "country";
/// The value that names no country.
pub(crate) const NONE: &str = "none";

/// The options of the pack.
pub(crate) fn declared() -> &'static [PackOption] {
    static DECLARED: OnceLock<Vec<PackOption>> = OnceLock::new();
    DECLARED.get_or_init(|| {
        let mut values: Vec<&'static str> = vec![NONE];
        let countries = pack_spec()
            .dictionary("countries.json")
            .ok()
            .and_then(|v| v.as_array())
            .map(Vec::as_slice)
            .unwrap_or_default();
        for c in countries {
            if let Some(n) = c["number"].as_i64() {
                values.push(Box::leak(format!("c{n}").into_boxed_str()));
            }
        }
        let values: &'static [&'static str] = Box::leak(values.into_boxed_slice());
        vec![PackOption {
            name: COUNTRY,
            values,
            default: NONE,
            description:
                "The RadioCountry of the automatic repeater shift tables (c<number>, the numbers of the vendor program); none: the default country on export, the recorded one on an RT import",
        }]
    })
}

/// The country that the resolved options name; `None` for `none`.
pub(crate) fn country(options: &PackOptions) -> Result<Option<i64>> {
    match options.get(COUNTRY).map(String::as_str) {
        None | Some(NONE) => Ok(None),
        Some(v) => v
            .strip_prefix('c')
            .and_then(|n| n.parse().ok())
            .map(Some)
            .ok_or_else(|| Error::Request(format!("option {COUNTRY:?}: {v:?} is no country"))),
    }
}

/// Run `f` with the derivation of `tx_hz` under `country` (see [`normalise::with_country`]).
pub(crate) fn in_country<T>(country: Option<i64>, f: impl FnOnce() -> T) -> T {
    match country {
        Some(c) => normalise::with_country(c, f),
        None => f(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FTX1, PACK_ID};
    use rigpack_codec::{Kit, Pack};

    fn given(v: &str) -> PackOptions {
        PackOptions::from([(COUNTRY.to_owned(), v.to_owned())])
    }

    #[test]
    fn the_values_are_none_and_the_numbers_of_the_countries_table() {
        let o = FTX1.options();
        assert_eq!(o.len(), 1);
        assert_eq!((o[0].name, o[0].default), (COUNTRY, NONE));
        let table = pack_spec()
            .dictionary("countries.json")
            .unwrap()
            .as_array()
            .unwrap();
        let mut want = vec![NONE.to_owned()];
        want.extend(table.iter().map(|c| format!("c{}", c["number"])));
        let got: Vec<String> = o[0].values.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(got, want);
        assert!(got.len() > 2);
        static KIT: Kit = Kit::new(&[&FTX1]);
        KIT.validate().unwrap();
        assert_eq!(KIT.pack_options(PACK_ID).unwrap(), o);
    }

    #[test]
    fn a_value_gives_a_number_and_none_gives_none() {
        assert_eq!(country(&PackOptions::new()).unwrap(), None);
        assert_eq!(country(&given(NONE)).unwrap(), None);
        assert_eq!(country(&given("c3")).unwrap(), Some(3));
        let e = country(&given("x")).unwrap_err().to_string();
        assert!(e.contains(COUNTRY), "{e}");
    }

    #[test]
    fn the_override_of_the_country_ends_with_its_scope() {
        let default = normalise::default_country().unwrap();
        let inside = in_country(Some(default + 7), || normalise::default_country().unwrap());
        assert_eq!(inside, default + 7);
        assert_eq!(normalise::default_country().unwrap(), default);
        assert_eq!(
            in_country(None, || normalise::default_country().unwrap()),
            default
        );
        let r = std::panic::catch_unwind(|| in_country(Some(1), || panic!("inside")));
        assert!(r.is_err());
        assert_eq!(normalise::default_country().unwrap(), default);
    }

    /// The document check of an RT document without a recorded country: one warning with the path, none otherwise.
    #[test]
    fn the_document_check_reports_a_missing_country_once() {
        static KIT: Kit = Kit::new(&[&FTX1]);
        let check =
            |doc: &serde_json::Value| KIT.check(doc.to_string().as_bytes()).unwrap().findings;
        let without =
            serde_json::json!({"radio": "FTX-1", "vendor": {"rtsystems": {"conversion": {}}}});
        let f = check(&without);
        assert_eq!(f.len(), 1);
        assert_eq!(
            (
                f[0].code.as_str(),
                f[0].rule.as_str(),
                f[0].offset,
                f[0].path.as_deref()
            ),
            (
                "missing-country",
                "rt_country_recorded",
                None,
                Some("$.vendor.rtsystems.conversion.radio_country")
            )
        );
        let with = serde_json::json!({"radio": "FTX-1", "vendor": {"rtsystems": {"conversion": {"radio_country": 4}}}});
        assert!(check(&with).is_empty());
        assert!(check(&serde_json::json!({"radio": "FTX-1", "channels": []})).is_empty());
    }
}
