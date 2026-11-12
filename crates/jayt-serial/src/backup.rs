//! The backup files of a write (the command line and the desktop application share this module) (docs/SAFETY.md, "Write procedure", steps 3-4): the full image read from the radio
//! immediately before a write, stored in the directory the user named.
//!
//! * A backup is a **new** file: it is created exclusively and an existing file is never touched or replaced.
//! * The name holds the radio, the UTC time stamp and the first eight hex digits of the image's sha256:
//!   `jayt-backup-ftx1-20261110T093015Z-1a2b3c4d.bin`.
//! * The bytes are written and fsynced (and the directory with them, where the system allows it) before the function
//!   returns; the write machine sends its first write frame only after that.
//! * An FTX-1 backup also has a sidecar `<name>.json` with the identity the radio gave and the EX and CAT values read.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::link::Radio;
use jayt_core::protocol::session::Backup;
use serde_json::{json, Value};

fn sha256_hex(bytes: &[u8]) -> String {
    crate::capture::sha256_hex(bytes)
}

/// `20261110T093015Z` for the seconds since the Unix epoch (proleptic Gregorian calendar, UTC).
pub fn utc_stamp(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rest = secs % 86_400;
    // days since 1970-01-01 to a civil date (H. Hinnant, "chrono-compatible low-level date algorithms")
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// The file name of the backup of `image` made at `secs`.
pub fn file_name(radio: Radio, secs: u64, image: &[u8]) -> String {
    format!(
        "jayt-backup-{}-{}-{}.bin",
        radio.key(),
        utc_stamp(secs),
        &sha256_hex(image)[..8]
    )
}

/// Create `path` (it must not exist), write `bytes`, flush them to the device.
fn create_new_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

fn settings_json(map: &BTreeMap<String, Option<String>>) -> Value {
    Value::Object(
        map.iter()
            .map(|(k, v)| (k.clone(), v.as_ref().map_or(Value::Null, |s| json!(s))))
            .collect(),
    )
}

/// Store a backup in `dir`, which must exist. `extra` is the FTX-1 backup with its identity and settings (a sidecar
/// file is written for it). Returns the path of the image file. Nothing that exists is replaced.
pub fn save(
    dir: &Path,
    radio: Radio,
    secs: u64,
    image: &[u8],
    extra: Option<&Backup>,
) -> std::io::Result<PathBuf> {
    let name = file_name(radio, secs, image);
    let path = dir.join(&name);
    create_new_synced(&path, image)?;
    if let Some(b) = extra {
        let side = dir.join(format!("{name}.json"));
        let doc = json!({
            "radio": radio.key(),
            "created_utc": utc_stamp(secs),
            "image_file": name,
            "image_bytes": image.len(),
            "image_sha256": sha256_hex(image),
            "identity": b.identity.to_value(),
            "ex": settings_json(&b.ex),
            "cat": settings_json(&b.cat),
        });
        let text = serde_json::to_vec_pretty(&doc).unwrap_or_default();
        create_new_synced(&side, &text)?;
    }
    // make the directory entries durable too; not every system lets a directory be opened, which is no failure
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(path)
}

/// The seconds since the Unix epoch now (0 if the clock is before it).
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The backup directory must exist and accept a new file (tried with a probe file that is removed again).
pub fn dir_usable(dir: &Path) -> Result<(), String> {
    match std::fs::metadata(dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(format!("{} is not a directory", dir.display())),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    let probe = dir.join(format!(".jayt-write-probe-{}", std::process::id()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(format!("{} is not writable: {e}", dir.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("jayt-serial-backup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn utc_stamps_are_calendar_correct() {
        assert_eq!(utc_stamp(0), "19700101T000000Z");
        assert_eq!(utc_stamp(951_782_400), "20000229T000000Z"); // a leap day in a century year
        assert_eq!(utc_stamp(1_078_012_799), "20040228T235959Z");
        assert_eq!(utc_stamp(1_078_012_800), "20040229T000000Z");
        assert_eq!(utc_stamp(1_078_099_199), "20040229T235959Z");
        assert_eq!(utc_stamp(1_078_099_200), "20040301T000000Z");
        assert_eq!(utc_stamp(1_793_179_815), "20261028T093015Z");
        assert_eq!(utc_stamp(4_102_444_799), "20991231T235959Z");
    }

    #[test]
    fn the_name_holds_radio_time_and_digest() {
        let n = file_name(Radio::Ftx1, 0, b"abc");
        assert_eq!(n, "jayt-backup-ftx1-19700101T000000Z-ba7816bf.bin");
        let n = file_name(Radio::Ft3185, 86_400, b"abc");
        assert_eq!(n, "jayt-backup-ft3185-19700102T000000Z-ba7816bf.bin");
    }

    #[test]
    fn a_backup_is_a_new_file_and_never_replaces_one() {
        let dir = scratch("new");
        let p = save(&dir, Radio::Ft3185, 5, b"image one", None).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"image one");
        assert_eq!(p.parent().unwrap(), dir);
        // the same radio, second and content again: the name is the same, and the file stays as it was
        let e = save(&dir, Radio::Ft3185, 5, b"image one", None).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&p).unwrap(), b"image one");
        // another second is another file
        let q = save(&dir, Radio::Ft3185, 6, b"image one", None).unwrap();
        assert_ne!(p, q);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    }

    #[test]
    fn an_ftx1_backup_has_a_sidecar_with_identity_and_settings() {
        use jayt_core::protocol::session::Details;
        let dir = scratch("sidecar");
        let mut identity = Details::default();
        identity.0.insert("id".into(), json!("0840"));
        let backup = Backup {
            image: vec![1, 2, 3],
            ex: BTreeMap::from([
                ("01-01-01".to_owned(), Some("+05".to_owned())),
                ("x".into(), None),
            ]),
            cat: BTreeMap::new(),
            identity,
        };
        let p = save(&dir, Radio::Ftx1, 0, &backup.image, Some(&backup)).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), [1, 2, 3]);
        let side = PathBuf::from(format!("{}.json", p.display()));
        let doc: Value = serde_json::from_slice(&std::fs::read(&side).unwrap()).unwrap();
        assert_eq!(doc["identity"]["id"], "0840");
        assert_eq!(doc["ex"]["01-01-01"], "+05");
        assert_eq!(doc["ex"]["x"], Value::Null);
        assert_eq!(doc["image_bytes"], 3);
        assert_eq!(doc["image_sha256"], sha256_hex(&[1, 2, 3]));
        assert_eq!(doc["image_file"], p.file_name().unwrap().to_str().unwrap());
    }

    #[test]
    fn a_missing_directory_is_an_error() {
        let dir = scratch("gone").join("no-such-dir");
        assert!(save(&dir, Radio::Ftx1, 0, b"x", None).is_err());
    }
}
