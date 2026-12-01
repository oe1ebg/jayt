//! The walker as the format modules use it: free functions over the pack's spec, each a call of the kit's [`Codec`].

use rigpack_codec::format::walker::Codec;
use rigpack_codec::FieldTypes;
use serde_json::{Map, Value};

pub use rigpack_codec::format::walker::{
    apply_unknown_hex, doc_name, from_hex, get_path, hex, lookup, runs, segment, set_path,
    sha256_hex, unknown_entry, At, EncodeOptions, RawField,
};

use crate::error::Result;
use crate::spec::{pack_spec, Field};

/// The codec of the pack: its spec and no field types of its own (every field is of a built-in type).
pub fn codec() -> Codec<'static> {
    Codec::new(pack_spec(), FieldTypes::NONE)
}

/// The non-derived fields of records and the enum tables of the pack.
pub struct Plans;

/// The tables of the spec.
pub fn plans() -> Result<Plans> {
    Ok(Plans)
}

impl Plans {
    /// The non-derived fields of a record, in file order.
    pub fn fields(&self, record: &str) -> Vec<&'static Field> {
        pack_spec().record_fields(record)
    }
}

/// Decode the record `record` from `buf` into `out`.
pub fn decode_record(
    record: &str,
    buf: &[u8],
    at: At,
    out: &mut Map<String, Value>,
) -> Result<Vec<RawField>> {
    codec().decode_record(record, buf, at, out)
}

/// Decode `fields` of a record into `out`.
pub fn decode_fields(
    fields: &[&Field],
    rec: &[u8],
    at: At,
    out: &mut Map<String, Value>,
) -> Result<Vec<RawField>> {
    codec().decode_fields(fields, rec, at, out)
}

/// Encode record `record` from `doc` into `buf` at `base`.
pub fn encode_record(
    record: &str,
    doc: &Value,
    buf: &mut [u8],
    base: usize,
    opts: EncodeOptions,
) -> Result<()> {
    codec().encode_record(record, doc, buf, base, opts)
}

/// Put the bits of `unknown` into the bits of `buf` that no field of `record` covers.
pub fn apply_residual(record: &str, buf: &mut [u8], unknown: Option<&str>) -> Result<()> {
    codec().apply_residual(record, buf, unknown)
}

/// The bits of `buf` that no field of `record` covers, as hex; `None` when all are 0.
pub fn residual_hex(record: &str, buf: &[u8]) -> Result<Option<String>> {
    codec().residual_hex(record, buf)
}

/// The `radio_digest` of a vendor override entry.
pub use super::pydigest::radio_digest;

/// The regions of the format that its container leaves undecoded.
pub use rigpack_codec::format::walker::undecoded_regions;
