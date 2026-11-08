//! Error type of the core. Every parse error carries the offset and the name of the region it was found in (AGENTS.md).

use std::fmt;

/// Result alias used by the whole crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Where in a file a problem was found: absolute byte offset and the key of the smallest enclosing region
/// of `spec/dictionary/fields.json` (or the format key when the problem concerns the whole file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub offset: usize,
    pub region: String,
}

impl Location {
    pub fn new(offset: usize, region: impl Into<String>) -> Self {
        Location {
            offset,
            region: region.into(),
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at offset {}", self.region, self.offset)
    }
}

/// Errors of `jayt-core`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The bytes are not (or not completely) a file of the format; the location says where.
    #[error("{location}: {message}")]
    Parse { location: Location, message: String },
    /// Content detection found no known format (or more than one).
    #[error("not a recognised file: {0}")]
    UnknownFormat(String),
    /// The embedded spec is inconsistent or lacks a fact the operation needs. This is a bug in `spec/` or in the core.
    #[error("spec: {0}")]
    Spec(String),
    /// A document (import input) is invalid.
    #[error("document: {0}")]
    Document(String),
    /// The operation exists in the API but its module has not been written yet.
    #[error("not implemented yet: {0}")]
    Unsupported(&'static str),
    /// A conversion that needs a template (rule `cross_template`) was asked for without one.
    #[error("{0}")]
    TemplateRequired(String),
    /// An RT document was imported without a RadioCountry (rule `rt_country`, check `missing-country`): the user must
    /// name it.
    #[error("missing-country: {0}")]
    MissingCountry(String),
    /// A request that cannot be served as asked (unknown region name, files of different radios).
    #[error("{0}")]
    Request(String),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

impl Error {
    /// A parse error at `offset` in `region`.
    pub fn parse(offset: usize, region: impl Into<String>, message: impl Into<String>) -> Self {
        Error::Parse {
            location: Location::new(offset, region),
            message: message.into(),
        }
    }

    /// The location of a parse error, if this is one.
    pub fn location(&self) -> Option<&Location> {
        match self {
            Error::Parse { location, .. } => Some(location),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_error_carries_offset_and_region() {
        let e = Error::parse(93, "ft3185_rt.header", "bad checksum");
        let loc = e.location().expect("location");
        assert_eq!(loc.offset, 93);
        assert_eq!(loc.region, "ft3185_rt.header");
        assert_eq!(e.to_string(), "ft3185_rt.header at offset 93: bad checksum");
    }

    #[test]
    fn other_errors_have_no_location() {
        assert!(Error::Unsupported("x").location().is_none());
        assert!(Error::UnknownFormat("x".into()).location().is_none());
        assert_eq!(Error::Spec("s".into()).to_string(), "spec: s");
        assert_eq!(Error::Document("d".into()).to_string(), "document: d");
        let j: Error = serde_json::from_str::<u8>("x").unwrap_err().into();
        assert!(j.to_string().starts_with("json: "));
    }
}
