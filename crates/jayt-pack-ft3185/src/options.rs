//! The pack option `region` (ADR 0047): the region of the factory defaults of the FT-3185 (rule `template_free`).
//!
//! The values are the lower-case names of the regions of the rule, and `none` (the default): a default is never
//! chosen silently. The names of the rule are `USA`, `Asia` and `Europe`; the kit takes option values in lower case,
//! so a shell lower-cases a region name before it passes it on.

use std::sync::OnceLock;

use rigpack_codec::PackOption;

use crate::spec::pack_spec;

/// The name of the option.
pub(crate) const REGION: &str = "region";
/// The value that names no region.
pub(crate) const NONE: &str = "none";

/// The options of the pack.
pub(crate) fn declared() -> &'static [PackOption] {
    static DECLARED: OnceLock<Vec<PackOption>> = OnceLock::new();
    DECLARED.get_or_init(|| {
        let mut values: Vec<&'static str> = vec![NONE];
        let regions = pack_spec()
            .normalisation_rule("template_free")
            .and_then(|r| r["params"]["regions"].as_array())
            .map(Vec::as_slice)
            .unwrap_or_default();
        for r in regions.iter().filter_map(serde_json::Value::as_str) {
            values.push(Box::leak(r.to_ascii_lowercase().into_boxed_str()));
        }
        let values: &'static [&'static str] = Box::leak(values.into_boxed_slice());
        vec![PackOption {
            name: REGION,
            values,
            default: NONE,
            description:
                "The region of the factory defaults that depend on it (rule template_free); none: no region named",
        }]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FT3185;
    use rigpack_codec::{Kit, Pack};

    #[test]
    fn the_values_are_none_and_the_lower_case_regions_of_the_rule() {
        let o = FT3185.options();
        assert_eq!(o.len(), 1);
        assert_eq!((o[0].name, o[0].default), (REGION, NONE));
        let rule = pack_spec().normalisation_rule("template_free").unwrap();
        let mut want = vec![NONE.to_owned()];
        want.extend(
            rule["params"]["regions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap().to_ascii_lowercase()),
        );
        let got: Vec<String> = o[0].values.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(got, want);
        assert_eq!(got.len(), 4);
        static KIT: Kit = Kit::new(&[&FT3185]);
        KIT.validate().unwrap();
    }
}
