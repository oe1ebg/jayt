//! Format `ft3185_image`: container parse/build on top of [`super::walker`]. Stub; filled in by an M1 builder.

use crate::detect::Detected;
use crate::document::Parsed;
use crate::error::{Error, Result};

/// Parse a file detected as `ft3185_image`.
pub fn parse(_detected: &Detected, _bytes: &[u8]) -> Result<Parsed> {
    Err(Error::Unsupported("parse of ft3185_image"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_reports_unsupported() {
        let d = crate::detect::Detected {
            format: "ft3185_image".into(),
            layout: String::new(),
            radio: String::new(),
            size: 0,
            image_state: None,
            sd_kind: None,
            notes: vec![],
        };
        assert!(matches!(parse(&d, &[]), Err(Error::Unsupported(_))));
    }
}
