//! The scripted radio must not exist in a release build, and the write commands are the only two that can write, refused
//! on every real port (AGENTS.md, "Radio safety"; SPEC R17).
//!
//! `ScriptedRadios` is compiled only under `cfg(test)` or the `integration` feature. This file is compiled only without
//! that feature, which is how the unit tier (`cargo test --workspace`) builds the executable: so the unit tier proves, on
//! the real executable, that the test radio and the write commands are not in it, and (as a control) that the real serial
//! radio is, so the search can find names at all.
#![cfg(not(feature = "integration"))]

fn executable() -> Vec<u8> {
    std::fs::read(env!("CARGO_BIN_EXE_jayt-desktop")).expect("read the executable")
}

fn has(bytes: &[u8], needle: &str) -> bool {
    let n = needle.as_bytes();
    bytes.windows(n.len()).any(|w| w == n)
}

fn u16_at(b: &[u8], off: usize) -> Result<usize, String> {
    let s = b
        .get(off..off.checked_add(2).ok_or("offset overflow")?)
        .ok_or_else(|| format!("read past the end at offset {off}"))?;
    Ok(u16::from_le_bytes([s[0], s[1]]) as usize)
}

fn u32_at(b: &[u8], off: usize) -> Result<usize, String> {
    let s = b
        .get(off..off.checked_add(4).ok_or("offset overflow")?)
        .ok_or_else(|| format!("read past the end at offset {off}"))?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

/// The PDB path that a PE image names in the CodeView (RSDS) entry of its debug directory.
///
/// `Ok(None)`: not a PE image, no debug directory or no CodeView entry. `Err`: the image is cut off or inconsistent.
fn pdb_path(image: &[u8]) -> Result<Option<String>, String> {
    if image.get(0..2) != Some(b"MZ".as_slice()) {
        return Ok(None);
    }
    let pe = u32_at(image, 0x3c)?;
    if image.get(pe..pe + 4) != Some(b"PE\0\0".as_slice()) {
        return Ok(None);
    }
    let sections = u16_at(image, pe + 6)?;
    let opt_size = u16_at(image, pe + 20)?;
    let opt = pe + 24;
    let dirs = match u16_at(image, opt)? {
        0x10b => opt + 96,
        0x20b => opt + 112,
        _ => return Ok(None),
    };
    // data directory 6 is the debug directory
    let (dbg_rva, dbg_size) = (
        u32_at(image, dirs + 6 * 8)?,
        u32_at(image, dirs + 6 * 8 + 4)?,
    );
    if dbg_rva == 0 || dbg_size == 0 {
        return Ok(None);
    }
    // map the RVA to a file offset through the section table
    let table = opt + opt_size;
    let mut dbg_off = None;
    for i in 0..sections {
        let s = table + i * 40;
        let (vsize, va, rawsize, rawptr) = (
            u32_at(image, s + 8)?,
            u32_at(image, s + 12)?,
            u32_at(image, s + 16)?,
            u32_at(image, s + 20)?,
        );
        if dbg_rva >= va && dbg_rva - va < vsize.max(rawsize) {
            dbg_off = Some(rawptr + (dbg_rva - va));
            break;
        }
    }
    let dbg_off = dbg_off.ok_or("the debug directory is in no section")?;
    for i in 0..dbg_size / 28 {
        let e = dbg_off + i * 28;
        if u32_at(image, e + 12)? != 2 {
            continue; // not CodeView
        }
        let (size, ptr) = (u32_at(image, e + 16)?, u32_at(image, e + 24)?);
        let data = image
            .get(ptr..ptr.checked_add(size).ok_or("offset overflow")?)
            .ok_or("the CodeView entry is cut off")?;
        if data.get(0..4) != Some(b"RSDS".as_slice()) || data.len() < 25 {
            continue;
        }
        let name = &data[24..];
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let path = std::str::from_utf8(&name[..end]).map_err(|_| "the PDB path is not UTF-8")?;
        return Ok(Some(path.to_string()));
    }
    Ok(None)
}

/// The bytes the release-content checks search: the executable and, on Windows, the PDB it names (MSVC keeps the type
/// names there). A missing or unreadable PDB fails the test; it never falls back to the executable alone.
fn searched_bytes() -> Vec<u8> {
    let mut bytes = executable();
    if cfg!(windows) {
        let path = match pdb_path(&bytes) {
            Ok(Some(p)) => p,
            Ok(None) => {
                panic!("the executable names no PDB (no debug directory or CodeView entry)")
            }
            Err(e) => panic!("cannot read the PE debug directory of the executable: {e}"),
        };
        let exe = std::path::Path::new(env!("CARGO_BIN_EXE_jayt-desktop"));
        let candidates = pdb_candidates(&path, exe);
        let found = candidates.iter().find(|c| c.exists()).unwrap_or_else(|| {
            let tried: Vec<String> = candidates.iter().map(|c| c.display().to_string()).collect();
            panic!(
                "no PDB the executable names ({path}) exists; tried: {}",
                tried.join(", ")
            )
        });
        let pdb = std::fs::read(found).unwrap_or_else(|e| {
            panic!(
                "cannot read the PDB the executable names ({}): {e}",
                found.display()
            )
        });
        bytes.extend_from_slice(&pdb);
    }
    bytes
}

/// The places to look for the PDB, in order. An absolute recorded path is used as it is. A relative one (Rust MSVC
/// builds record only the file name) is looked up next to the executable, then in that folder's `deps` subfolder.
fn pdb_candidates(recorded: &str, exe: &std::path::Path) -> Vec<std::path::PathBuf> {
    let recorded = std::path::Path::new(recorded);
    if recorded.is_absolute() {
        return vec![recorded.to_path_buf()];
    }
    let dir = exe.parent().unwrap_or_else(|| std::path::Path::new(""));
    vec![dir.join(recorded), dir.join("deps").join(recorded)]
}

#[cfg(test)]
mod pe_tests {
    use super::{pdb_candidates, pdb_path};
    use std::path::{Path, PathBuf};

    #[test]
    fn a_relative_name_is_tried_next_to_the_executable_then_in_deps() {
        let exe = Path::new("target").join("debug").join("app.exe");
        let dir = Path::new("target").join("debug");
        assert_eq!(
            pdb_candidates("app.pdb", &exe),
            vec![dir.join("app.pdb"), dir.join("deps").join("app.pdb")]
        );
    }

    #[test]
    fn an_absolute_path_is_the_only_candidate() {
        let abs: PathBuf = std::env::temp_dir().join("out").join("app.pdb");
        let exe = Path::new("target").join("debug").join("app.exe");
        assert_eq!(
            pdb_candidates(abs.to_str().unwrap(), &exe),
            vec![abs.clone()]
        );
    }

    /// A minimal PE32+ image: one section at RVA 0x1000 / file offset 0x200 holding the debug directory with one
    /// CodeView entry. `with_debug` false leaves the debug directory empty.
    fn image(with_debug: bool, path: &str) -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[0..2].copy_from_slice(b"MZ");
        b[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        b[0x86..0x88].copy_from_slice(&1u16.to_le_bytes()); // sections
        b[0x94..0x96].copy_from_slice(&240u16.to_le_bytes()); // optional header size
        let opt = 0x98;
        b[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        if with_debug {
            let d = opt + 112 + 6 * 8;
            b[d..d + 4].copy_from_slice(&0x1000u32.to_le_bytes());
            b[d + 4..d + 8].copy_from_slice(&28u32.to_le_bytes());
        }
        let s = opt + 240;
        b[s + 8..s + 12].copy_from_slice(&0x200u32.to_le_bytes()); // virtual size
        b[s + 12..s + 16].copy_from_slice(&0x1000u32.to_le_bytes()); // virtual address
        b[s + 16..s + 20].copy_from_slice(&0x200u32.to_le_bytes()); // raw size
        b[s + 20..s + 24].copy_from_slice(&0x200u32.to_le_bytes()); // raw pointer
        let e = 0x200;
        let data = 0x300usize;
        b[e + 12..e + 16].copy_from_slice(&2u32.to_le_bytes());
        b[e + 16..e + 20].copy_from_slice(&((24 + path.len() + 1) as u32).to_le_bytes());
        b[e + 24..e + 28].copy_from_slice(&(data as u32).to_le_bytes());
        b[data..data + 4].copy_from_slice(b"RSDS");
        b[data + 24..data + 24 + path.len()].copy_from_slice(path.as_bytes());
        b
    }

    #[test]
    fn finds_the_stored_pdb_path() {
        let img = image(true, "out/app.pdb");
        assert_eq!(pdb_path(&img), Ok(Some("out/app.pdb".to_string())));
    }

    #[test]
    fn reports_no_pdb_for_other_bytes_and_no_debug_directory() {
        assert_eq!(pdb_path(b"\x7fELF not a pe image"), Ok(None));
        assert_eq!(pdb_path(&[]), Ok(None));
        assert_eq!(pdb_path(&image(false, "x.pdb")), Ok(None));
    }

    #[test]
    fn reports_bounds_errors() {
        let img = image(true, "out/app.pdb");
        assert!(pdb_path(&img[..0x90]).is_err());
        assert!(pdb_path(&img[..0x210]).is_err());
        assert!(pdb_path(&img[..0x310]).is_err());
    }
}

#[test]
fn the_executable_does_not_contain_the_scripted_radio() {
    let bytes = searched_bytes();
    assert!(
        has(&bytes, "SerialRadios"),
        "control: the real radio's name is in the executable"
    );
    for name in ["ScriptedRadios", "TEST-ONLY", "ScriptedTransport"] {
        assert!(!has(&bytes, name), "{name} is in the executable");
    }
}

#[test]
fn the_executable_has_the_two_write_commands_and_no_way_to_enable_them() {
    let bytes = executable();
    assert!(
        has(&bytes, "list_ports") && has(&bytes, "allow-list-ports"),
        "control: the read commands are in the executable"
    );
    // the commands exist, with their permissions
    for name in [
        "write_plan",
        "allow-write-plan",
        "allow-write",
        "choose_backup_dir",
    ] {
        assert!(has(&bytes, name), "{name} is not in the executable");
    }
    // the refusal text of a real port is in it; the scripted radio and its test-only texts are not
    assert!(
        has(&bytes, "live writes are not enabled in this build"),
        "the refusal for a real port is in the executable"
    );
    for name in ["TEST-ONLY", "with_write_transcript", "ScriptedRadios"] {
        assert!(!has(&bytes, name), "{name} is in the executable");
    }
}
