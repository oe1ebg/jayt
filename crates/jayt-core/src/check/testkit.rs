//! Builders shared by the unit tests of `check` (data-free).

use super::Ctx;

/// A valid FT-3185 image: the model code, a TX power code in every channel record that is always read (VFO, HOME and
/// the five PMG records: the code 0 is no TX power), the rest zero.
pub(crate) fn ft3185_image() -> Vec<u8> {
    let s = Ctx::new().unwrap().spec;
    let off = |k: &str| s.region(k).unwrap().offset;
    let mut v = vec![0u8; 6356];
    v[..6].copy_from_slice(b"AH087N");
    let tx_power = s
        .fields
        .iter()
        .find(|f| f.key == "ft3185.channel_record.tx_power")
        .unwrap()
        .offset;
    let mut records = vec![off("ft3185_image.vfo"), off("ft3185_image.home")];
    records.extend((0..5).map(|i| off("ft3185_image.pmg") + 16 * i));
    for r in records {
        v[r + tx_power] = 0x80;
    }
    v
}
