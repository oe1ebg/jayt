//! The protocol gate (AGENTS.md "Radio safety", SPEC R5): decides whether one outgoing frame may reach a transport.
//! Port of the reference gate `tools/protocol_gate.py`; the rules are the same, rule by rule.
//!
//! Everything the gate admits or refuses comes from `spec/dictionary/protocol_<radio>.json` (and, for EX set values,
//! from `spec/dictionary/menu_<radio>.json` through [`crate::menu::ex_value_rules`]). This module carries no command
//! string of its own. Only the framing that the match kinds of `spec/schema/protocol.schema.json` define is fixed
//! here: the `EX` prefix of `ex_read`/`ex_set`, the `;` terminator of keyed block frames, and the opcode `0x52` of the
//! FT-3185 host data frame (`spec/ksy/ft3185_wire.ksy`, `host_data_frame`).
//!
//! Rules:
//!
//! * a frame is a byte slice, nothing else;
//! * the read path admits the enabled `read_allowlist` entries; the write path admits the enabled `write_set` entries
//!   and the read path; the `p105` opt-in never opens on the write path ([`NEVER_ON_WRITE`]);
//! * opt-ins are a set of keys declared in `opt_ins`; a key that is not declared is an error ([`GateError::UnknownOptIn`]);
//! * a frame is admitted only if some enabled entry of the path matches it exactly; a frame that also matches a deny
//!   entry is refused unless every admitting entry is named in that deny entry's `except`;
//! * patterns are matched over the whole frame, read as Latin-1 text, with dot-all (protocol.schema.json, match kind
//!   `regex`), and only the portable subset of regular expressions is accepted ([`check_portable`]);
//! * [`Gate::check`] returns the id of the admitting entry or [`Refused`]. The gate does not own a transport (the core is
//!   sans-IO): the transport layer and every state machine call `check` before a frame leaves, and never write a frame
//!   that was refused.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;

use regex::{Regex, RegexBuilder};
use serde_json::Value;

use crate::link::Radio;
use crate::menu::{ex_value_rules, ExValueRule};
use crate::spec::spec;

#[cfg(test)]
mod tests;

/// Opt-ins that stay closed on the write path (spec: `opt_ins[].doc` of `p105`).
pub const NEVER_ON_WRITE: [&str; 1] = ["p105"];
/// Match kinds `ex_read` and `ex_set` are defined as the `EX` command.
pub const EX_PREFIX: &[u8] = b"EX";
/// `;` ends every keyed block frame.
pub const TERMINATOR: u8 = 0x3B;
/// `ft3185_wire.ksy` `host_data_frame`: the first byte of the host's data frame.
pub const HOST_DATA_OPCODE: u8 = 0x52;
/// Keyed block payload: the address is 3 bytes, big endian ...
const KEYED_ADDR: usize = 3;
/// ... and the length is 2 bytes, big endian.
const KEYED_LEN: usize = 2;

/// The id of the dictionary entry (`R4`, `W1`, ...) that admitted a frame.
pub type EntryId = String;

/// The path a gate guards: what the host may send while it reads, or while it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Path {
    Read,
    Write,
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Path::Read => "read",
            Path::Write => "write",
        })
    }
}

/// The frame is not admitted; nothing may be sent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    /// No enabled entry of the path matches the frame.
    #[error("no {0} path entry admits this frame")]
    NoEntry(Path),
    /// A deny entry matches the frame and not every admitting entry is excepted by it.
    #[error("deny entry {0} matches this frame")]
    Deny(String),
}

/// A gate could not be built: the request or the spec data is wrong. No gate exists then, so nothing can be sent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GateError {
    #[error("unknown radio {0:?} (ftx1, ft3185)")]
    UnknownRadio(String),
    #[error("opt-in {0:?} is not declared; the declared keys are {1:?}")]
    UnknownOptIn(String, Vec<String>),
    #[error("entry {0} names an undeclared opt-in")]
    UndeclaredOptIn(String),
    #[error("deny entry {0}: unsupported match kind")]
    UnsupportedDenyKind(String),
    #[error("unknown match kind {0:?}")]
    UnknownMatchKind(String),
    #[error("entry {0}: the match needs the menu dictionary, none was given")]
    MenuMissing(String),
    #[error("protocol dictionary: {0}")]
    Spec(String),
    #[error("pattern {pattern:?}: {reason}")]
    Pattern { pattern: String, reason: String },
}

// ---- reading the dictionary ----------------------------------------------------------------------------------------

fn spec_err(what: impl Into<String>) -> GateError {
    GateError::Spec(what.into())
}

fn req<'a>(v: &'a Value, key: &str) -> Result<&'a Value, GateError> {
    v.get(key)
        .ok_or_else(|| spec_err(format!("missing {key:?}")))
}

fn req_str<'a>(v: &'a Value, key: &str) -> Result<&'a str, GateError> {
    req(v, key)?
        .as_str()
        .ok_or_else(|| spec_err(format!("{key:?} is not a string")))
}

fn req_usize(v: &Value, key: &str) -> Result<usize, GateError> {
    req(v, key)?
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| spec_err(format!("{key:?} is not a non-negative integer")))
}

fn req_arr<'a>(v: &'a Value, key: &str) -> Result<&'a Vec<Value>, GateError> {
    req(v, key)?
        .as_array()
        .ok_or_else(|| spec_err(format!("{key:?} is not a list")))
}

fn str_items(list: &[Value]) -> Result<Vec<&str>, GateError> {
    list.iter()
        .map(|v| {
            v.as_str()
                .ok_or_else(|| spec_err("a list item is not a string"))
        })
        .collect()
}

fn range_list(list: &[Value]) -> Result<Vec<(usize, usize)>, GateError> {
    list.iter()
        .map(|r| Ok((req_usize(r, "start")?, req_usize(r, "end")?)))
        .collect()
}

/// A frame text of a `literal` match: its characters are Latin-1, one byte each.
fn latin1(text: &str) -> Result<Vec<u8>, GateError> {
    text.chars()
        .map(|c| {
            u8::try_from(u32::from(c)).map_err(|_| spec_err(format!("{text:?} is not Latin-1")))
        })
        .collect()
}

/// A frame of a `literal_hex` match: hex bytes, optionally separated by white space.
fn from_hex(text: &str) -> Result<Vec<u8>, GateError> {
    let mut out = Vec::new();
    for token in text.split_ascii_whitespace() {
        if !token.len().is_multiple_of(2) || !token.is_ascii() {
            return Err(spec_err(format!("{text:?} is not hex")));
        }
        for pair in token.as_bytes().chunks(2) {
            let digits: String = pair.iter().map(|&b| char::from(b)).collect();
            out.push(
                u8::from_str_radix(&digits, 16)
                    .map_err(|_| spec_err(format!("{text:?} is not hex")))?,
            );
        }
    }
    Ok(out)
}

// ---- regular expressions -------------------------------------------------------------------------------------------

/// Refuses a pattern outside the portable subset that means the same in the reference gate (Python `re`) and in the
/// Rust `regex` crate: no group extension other than `(?:`, so no lookaround, named group, inline flag or comment; no
/// backreference; no class set operation or nested class; escapes only `\d \D \xNN \t \n \r \f \v` and escaped ASCII
/// punctuation other than `<` `>` (so no `\s \w \b \p`, whose Unicode tables differ). Everything the dictionary uses is
/// inside this subset.
pub fn check_portable(pattern: &str) -> Result<(), String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    let mut in_class = false;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\\' => {
                match next {
                    Some('d' | 'D' | 't' | 'n' | 'r' | 'f' | 'v') => {}
                    Some('x') => {
                        let ok = chars.len() > i + 3
                            && chars[i + 2].is_ascii_hexdigit()
                            && chars[i + 3].is_ascii_hexdigit();
                        if !ok {
                            return Err("\\x needs exactly two hex digits".into());
                        }
                        i += 2;
                    }
                    Some(e) if e.is_ascii_punctuation() && e != '<' && e != '>' => {}
                    Some(e) => return Err(format!("escape \\{e} is not in the portable subset")),
                    None => return Err("a trailing backslash".into()),
                }
                i += 2;
                continue;
            }
            '[' if in_class => return Err("a nested character class".into()),
            '[' => {
                in_class = true;
                if next == Some('^') {
                    i += 1;
                }
                if chars.get(i + 1) == Some(&']') {
                    return Err("a character class that starts with ]".into());
                }
            }
            ']' => in_class = false,
            '(' if !in_class && next == Some('?') && chars.get(i + 2) != Some(&':') => {
                return Err("a group extension other than (?: (lookaround, name, flag)".into());
            }
            '&' | '-' | '~' if in_class && next == Some(c) => {
                return Err("a character class set operation".into());
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

/// A pattern as a matcher of the whole frame with dot-all.
fn compile_regex(pattern: &str) -> Result<Regex, GateError> {
    let bad = |reason: String| GateError::Pattern {
        pattern: pattern.to_owned(),
        reason,
    };
    check_portable(pattern).map_err(bad)?;
    // the pattern alone must be well formed, so that wrapping it cannot change what it means
    Regex::new(pattern).map_err(|e| bad(e.to_string()))?;
    RegexBuilder::new(&format!(r"\A(?:{pattern})\z"))
        .dot_matches_new_line(true)
        .build()
        .map_err(|e| bad(e.to_string()))
}

/// The frame as the Latin-1 text the patterns are matched against.
fn latin1_text(frame: &[u8]) -> String {
    frame.iter().map(|&b| char::from(b)).collect()
}

// ---- framing helpers -----------------------------------------------------------------------------------------------

/// The checksum of a keyed block frame: the last two bytes are `BCC ;` and BCC is the low 8 bits of the sum of every
/// earlier byte.
fn bcc_ok(frame: &[u8]) -> bool {
    let n = frame.len();
    n >= 2 && frame[n - 2] == frame[..n - 2].iter().fold(0u8, |a, &b| a.wrapping_add(b))
}

/// The payload of a keyed block frame (command, key, keyed payload, BCC, `;`), or `None`.
fn unkey(frame: &[u8], command: &[u8], size: usize) -> Option<Vec<u8>> {
    let head = command.len();
    if frame.len() != size
        || size < head + 3
        || !frame.starts_with(command)
        || frame[size - 1] != TERMINATOR
        || !bcc_ok(frame)
    {
        return None;
    }
    let key = frame[head];
    Some(
        frame[head + 1..size - 2]
            .iter()
            .map(|&b| b.wrapping_sub(key))
            .collect(),
    )
}

/// The address and the length of the header of a keyed block payload.
fn addr_len(payload: &[u8]) -> (usize, usize) {
    let be = |bytes: &[u8]| bytes.iter().fold(0usize, |a, &b| (a << 8) | usize::from(b));
    (
        be(&payload[..KEYED_ADDR]),
        be(&payload[KEYED_ADDR..KEYED_ADDR + KEYED_LEN]),
    )
}

/// The radio key `PP-QQ-RR` and the value bytes of `EX` + six digits + value + `;`, or `None`.
fn ex_parts(frame: &[u8]) -> Option<(String, &[u8])> {
    let n = frame.len();
    if n < 9 || !frame.starts_with(EX_PREFIX) || frame[n - 1] != TERMINATOR {
        return None;
    }
    let digits = &frame[2..8];
    if !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let d: String = digits.iter().map(|&b| char::from(b)).collect();
    Some((
        format!("{}-{}-{}", &d[0..2], &d[2..4], &d[4..6]),
        &frame[8..n - 1],
    ))
}

// ---- matchers ------------------------------------------------------------------------------------------------------

/// One `match` object of the schema, compiled.
enum Matcher {
    /// `literal`, `literal_hex`: the exact frames.
    Frames(HashSet<Vec<u8>>),
    /// `regex` (one pattern), `set_forms` (one per form): the whole frame matches one of them.
    Patterns(Vec<Regex>),
    ExRead {
        keys: HashSet<String>,
    },
    ExSet {
        keys: HashSet<String>,
        /// key -> the opt-in that must be enabled
        gated: HashMap<String, String>,
        enabled: BTreeSet<String>,
        /// the value rule of each key that has one
        rules: HashMap<String, ExValueRule>,
    },
    BlockRead {
        command: Vec<u8>,
        frame_size: usize,
        min_len: usize,
        max_len: usize,
        end_limit: usize,
    },
    BlockWrite {
        command: Vec<u8>,
        frame_size: usize,
        min_len: usize,
        max_len: usize,
        /// the enabled regions `(start, end)`
        regions: Vec<(usize, usize)>,
    },
    CloneData {
        max_len: usize,
        image_size: usize,
        equals_target: bool,
        forbidden: Vec<(usize, usize)>,
        target: Option<Vec<u8>>,
    },
}

type Rules = HashMap<String, Option<ExValueRule>>;

impl Matcher {
    /// Compiles one `match` object. `enabled` are the opt-ins that are open; `rules` the EX value rules of the menu.
    fn compile(
        m: &Value,
        enabled: &BTreeSet<String>,
        target: Option<&[u8]>,
        rules: &Rules,
    ) -> Result<Matcher, GateError> {
        let kind = req_str(m, "kind")?;
        match kind {
            "literal" => Ok(Matcher::Frames(
                str_items(req_arr(m, "frames")?)?
                    .into_iter()
                    .map(latin1)
                    .collect::<Result<_, _>>()?,
            )),
            "literal_hex" => Ok(Matcher::Frames(
                str_items(req_arr(m, "frames")?)?
                    .into_iter()
                    .map(from_hex)
                    .collect::<Result<_, _>>()?,
            )),
            "regex" => Ok(Matcher::Patterns(vec![compile_regex(req_str(
                m, "pattern",
            )?)?])),
            "set_forms" => Ok(Matcher::Patterns(
                req_arr(m, "forms")?
                    .iter()
                    .map(|f| compile_regex(req_str(f, "pattern")?))
                    .collect::<Result<_, _>>()?,
            )),
            "ex_read" => Ok(Matcher::ExRead { keys: key_set(m)? }),
            "ex_set" => {
                let keys = key_set(m)?;
                let mut gated = HashMap::new();
                for g in m
                    .get("gated_keys")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let opt_in = req_str(g, "opt_in")?;
                    for k in str_items(req_arr(g, "keys")?)? {
                        gated.insert(k.to_owned(), opt_in.to_owned());
                    }
                }
                let rules = keys
                    .iter()
                    .filter_map(|k| Some((k.clone(), rules.get(k)?.clone()?)))
                    .collect();
                Ok(Matcher::ExSet {
                    keys,
                    gated,
                    enabled: enabled.clone(),
                    rules,
                })
            }
            "block_read" => Ok(Matcher::BlockRead {
                command: latin1(req_str(m, "command")?)?,
                frame_size: req_usize(m, "frame_size")?,
                min_len: req_usize(m, "min_len")?,
                max_len: req_usize(m, "max_len")?,
                end_limit: req_usize(m, "end_limit")?,
            }),
            "block_write" => {
                let mut regions = Vec::new();
                for r in req_arr(m, "regions")? {
                    let open = match r.get("opt_in") {
                        None => true,
                        Some(o) => o.as_str().is_some_and(|o| enabled.contains(o)),
                    };
                    if open {
                        regions.push((req_usize(r, "start")?, req_usize(r, "end")?));
                    }
                }
                Ok(Matcher::BlockWrite {
                    command: latin1(req_str(m, "command")?)?,
                    frame_size: req_usize(m, "frame_size")?,
                    min_len: req_usize(m, "min_len")?,
                    max_len: req_usize(m, "max_len")?,
                    regions,
                })
            }
            "clone_data" => Ok(Matcher::CloneData {
                max_len: req_usize(m, "max_len")?,
                image_size: req_usize(m, "image_size")?,
                equals_target: req(m, "equals_target")?
                    .as_bool()
                    .ok_or_else(|| spec_err("\"equals_target\" is not a boolean"))?,
                forbidden: range_list(req_arr(m, "forbidden")?)?,
                target: target.map(<[u8]>::to_vec),
            }),
            other => Err(GateError::UnknownMatchKind(other.to_owned())),
        }
    }

    /// Whether the frame is exactly what the match describes.
    fn matches(&self, frame: &[u8]) -> bool {
        match self {
            Matcher::Frames(frames) => frames.contains(frame),
            Matcher::Patterns(patterns) => {
                let text = latin1_text(frame);
                patterns.iter().any(|rx| rx.is_match(&text))
            }
            Matcher::ExRead { keys } => {
                matches!(ex_parts(frame), Some((key, value)) if value.is_empty() && keys.contains(&key))
            }
            Matcher::ExSet {
                keys,
                gated,
                enabled,
                rules,
            } => {
                let Some((key, value)) = ex_parts(frame) else {
                    return false;
                };
                if value.is_empty() || !keys.contains(&key) {
                    return false;
                }
                if gated
                    .get(&key)
                    .is_some_and(|opt_in| !enabled.contains(opt_in))
                {
                    return false;
                }
                rules.get(&key).is_some_and(|rule| rule.accepts(value))
            }
            Matcher::BlockRead {
                command,
                frame_size,
                min_len,
                max_len,
                end_limit,
            } => {
                let Some(payload) = unkey(frame, command, *frame_size) else {
                    return false;
                };
                if payload.len() != KEYED_ADDR + KEYED_LEN {
                    return false;
                }
                let (addr, n) = addr_len(&payload);
                (*min_len..=*max_len).contains(&n) && addr + n <= *end_limit
            }
            Matcher::BlockWrite {
                command,
                frame_size,
                min_len,
                max_len,
                regions,
            } => {
                let Some(payload) = unkey(frame, command, *frame_size) else {
                    return false;
                };
                if payload.len() != KEYED_ADDR + KEYED_LEN + max_len {
                    return false;
                }
                let (addr, n) = addr_len(&payload);
                if !(*min_len..=*max_len).contains(&n) {
                    return false;
                }
                // the padding is zero
                if payload[KEYED_ADDR + KEYED_LEN + n..]
                    .iter()
                    .any(|&b| b != 0)
                {
                    return false;
                }
                regions
                    .iter()
                    .any(|&(start, end)| start <= addr && addr + n <= end)
            }
            Matcher::CloneData {
                max_len,
                image_size,
                equals_target,
                forbidden,
                target,
            } => clone_data(
                frame,
                *max_len,
                *image_size,
                *equals_target,
                forbidden,
                target.as_deref(),
            ),
        }
    }
}

fn key_set(m: &Value) -> Result<HashSet<String>, GateError> {
    Ok(str_items(req_arr(m, "keys")?)?
        .into_iter()
        .map(str::to_owned)
        .collect())
}

/// Match kind `clone_data`: opcode, `L = n + 3`, `AH`, `AL`, n data bytes, checksum (the low 8 bits of the sum of
/// the earlier bytes).
fn clone_data(
    frame: &[u8],
    max_len: usize,
    image_size: usize,
    equals_target: bool,
    forbidden: &[(usize, usize)],
    target: Option<&[u8]>,
) -> bool {
    let n_all = frame.len();
    if n_all < 6
        || frame[0] != HOST_DATA_OPCODE
        || frame[1] < 4
        || n_all != usize::from(frame[1]) + 2
    {
        return false;
    }
    let sum = frame[..n_all - 1]
        .iter()
        .fold(0u8, |a, &b| a.wrapping_add(b));
    if frame[n_all - 1] != sum {
        return false;
    }
    let n = usize::from(frame[1]) - 3;
    let addr = usize::from(frame[2]) << 8 | usize::from(frame[3]);
    let data = &frame[4..n_all - 1];
    if n > max_len || addr + n > image_size {
        return false;
    }
    if forbidden
        .iter()
        .any(|&(start, end)| addr < end && addr + n > start)
    {
        return false;
    }
    if equals_target {
        match target {
            Some(t) if t.len() == image_size => {
                if data != &t[addr..addr + n] {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

// ---- the gate ------------------------------------------------------------------------------------------------------

/// Every opt-in key an entry, its regions or its gated keys name.
fn used_opt_ins(entry: &Value) -> Result<BTreeSet<String>, GateError> {
    let mut found = BTreeSet::new();
    if let Some(o) = entry.get("opt_in") {
        found.insert(o.as_str().unwrap_or_default().to_owned());
    }
    if let Some(m) = entry.get("match") {
        for r in m
            .get("regions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(o) = r.get("opt_in") {
                found.insert(o.as_str().unwrap_or_default().to_owned());
            }
        }
        for g in m
            .get("gated_keys")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            found.insert(req_str(g, "opt_in")?.to_owned());
        }
    }
    Ok(found)
}

/// The opt-ins of the read path of `radio`: the keys the entries of its `read_allowlist` name (the other opt-ins of
/// the dictionary belong to the write path). Derived from the spec, so no list of keys is carried in code.
pub fn read_opt_ins(radio: &str) -> Result<BTreeSet<String>, GateError> {
    let s = spec().map_err(|e| spec_err(e.to_string()))?;
    let protocol = match radio {
        "ftx1" => &s.protocol_ftx1,
        "ft3185" => &s.protocol_ft3185,
        other => return Err(GateError::UnknownRadio(other.to_owned())),
    };
    let mut found = BTreeSet::new();
    for e in req_arr(protocol, "read_allowlist")? {
        found.extend(used_opt_ins(e)?);
    }
    Ok(found)
}

/// The opt-ins of the write path of `radio`: the keys the entries of its `write_set` name, less those that stay closed
/// on the write path ([`NEVER_ON_WRITE`]). Derived from the spec, so no list of keys is carried in code.
pub fn write_opt_ins(radio: &str) -> Result<BTreeSet<String>, GateError> {
    let s = spec().map_err(|e| spec_err(e.to_string()))?;
    let protocol = match radio {
        "ftx1" => &s.protocol_ftx1,
        "ft3185" => &s.protocol_ft3185,
        other => return Err(GateError::UnknownRadio(other.to_owned())),
    };
    let mut found = BTreeSet::new();
    for e in req_arr(protocol, "write_set")? {
        found.extend(used_opt_ins(e)?);
    }
    found.retain(|k| !NEVER_ON_WRITE.contains(&k.as_str()));
    Ok(found)
}

/// The radios whose write path may run on a real serial port: **the one place** that lifts the write refusals of the
/// serial driver, of the port-opening entry of `jayt-serial` and of `jayt write` (AGENTS.md "Radio safety", docs/SAFETY.md
/// "Before the first live write"). A radio is added only when both conditions are met for it with the owner present
/// (frame conformance with the reference, and a live write of an unchanged backup read back byte-identical) and the
/// owner approves the change. Both radios met both on 2026-11-12 (the FT-3185 enabled first, the FTX-1 the next day).
pub const LIVE_WRITE_RADIOS: &[Radio] = &[Radio::Ft3185, Radio::Ftx1];

/// Whether the write path of `radio` may run on a real serial port ([`LIVE_WRITE_RADIOS`]). An unknown radio may not.
pub fn live_writes_allowed(radio: Option<Radio>) -> bool {
    radio.is_some_and(|r| LIVE_WRITE_RADIOS.contains(&r))
}

/// The gate of one radio and one path; build it with [`Gate::load`].
pub struct Gate {
    path: Path,
    /// The radio of the dictionary the gate was loaded from (`None` for a synthetic document of the tests).
    radio: Option<Radio>,
    /// `(id, matcher)` in dictionary order
    entries: Vec<(String, Matcher)>,
    /// `(id, matcher, ids of the entries it excepts)`
    deny: Vec<(String, Matcher, BTreeSet<String>)>,
}

impl fmt::Debug for Gate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gate")
            .field("path", &self.path)
            .field(
                "entries",
                &self
                    .entries
                    .iter()
                    .map(|e| e.0.as_str())
                    .collect::<Vec<_>>(),
            )
            .field(
                "deny",
                &self.deny.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Gate {
    /// The gate of `radio` (`"ftx1"`, `"ft3185"`) for `path`, from the embedded dictionary. `opt_ins` are the opt-in
    /// keys that are open (each one must be declared in `opt_ins` of the dictionary). `target` is the image a
    /// `clone_data` entry must equal.
    pub fn load(
        radio: &str,
        path: Path,
        opt_ins: &BTreeSet<String>,
        target: Option<&[u8]>,
    ) -> Result<Gate, GateError> {
        let s = spec().map_err(|e| spec_err(e.to_string()))?;
        let (protocol, menu) = match radio {
            "ftx1" => (&s.protocol_ftx1, &s.menu_ftx1),
            "ft3185" => (&s.protocol_ft3185, &s.menu_ft3185),
            other => return Err(GateError::UnknownRadio(other.to_owned())),
        };
        let mut gate = Gate::from_documents(protocol, Some(menu), path, opt_ins, target)?;
        gate.radio = Radio::ALL.into_iter().find(|r| r.key() == radio);
        Ok(gate)
    }

    /// The gate of a protocol dictionary document (and the menu document its EX set values are checked against).
    /// [`Gate::load`] calls it with the embedded dictionary; tests call it with synthetic documents.
    pub fn from_documents(
        protocol: &Value,
        menu: Option<&Value>,
        path: Path,
        opt_ins: &BTreeSet<String>,
        target: Option<&[u8]>,
    ) -> Result<Gate, GateError> {
        let known: BTreeSet<String> = protocol
            .get("opt_ins")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|o| req_str(o, "key").map(str::to_owned))
            .collect::<Result<_, _>>()?;
        if let Some(bad) = opt_ins.iter().find(|k| !known.contains(*k)) {
            return Err(GateError::UnknownOptIn(
                bad.clone(),
                known.iter().cloned().collect(),
            ));
        }
        let mut lists: Vec<&Value> = req_arr(protocol, "read_allowlist")?.iter().collect();
        if path == Path::Write {
            lists.extend(req_arr(protocol, "write_set")?);
        }
        let deny_docs = req_arr(protocol, "deny")?;
        for e in lists.iter().copied().chain(deny_docs) {
            if !used_opt_ins(e)?.is_subset(&known) {
                return Err(GateError::UndeclaredOptIn(req_str(e, "id")?.to_owned()));
            }
        }
        let enabled: BTreeSet<String> = opt_ins
            .iter()
            .filter(|k| path != Path::Write || !NEVER_ON_WRITE.contains(&k.as_str()))
            .cloned()
            .collect();
        let mut rules = Rules::new();
        for e in &lists {
            if e.pointer("/match/kind").and_then(Value::as_str) == Some("ex_set") {
                let menu = menu.ok_or_else(|| {
                    GateError::MenuMissing(
                        e.get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    )
                })?;
                rules = ex_value_rules(menu);
                break;
            }
        }
        let mut entries = Vec::new();
        for e in &lists {
            let open = match e.get("opt_in") {
                None => true,
                Some(o) => o.as_str().is_some_and(|o| enabled.contains(o)),
            };
            if open {
                entries.push((
                    req_str(e, "id")?.to_owned(),
                    Matcher::compile(req(e, "match")?, &enabled, target, &rules)?,
                ));
            }
        }
        let mut deny = Vec::new();
        for d in deny_docs {
            let id = req_str(d, "id")?;
            let m = req(d, "match")?;
            if !matches!(req_str(m, "kind")?, "literal" | "literal_hex" | "regex") {
                return Err(GateError::UnsupportedDenyKind(id.to_owned()));
            }
            let excepted = d
                .get("except")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            deny.push((
                id.to_owned(),
                Matcher::compile(m, &enabled, target, &rules)?,
                excepted,
            ));
        }
        Ok(Gate {
            path,
            radio: None,
            entries,
            deny,
        })
    }

    /// The path this gate guards.
    pub fn path(&self) -> Path {
        self.path
    }

    /// The radio of the dictionary this gate was loaded from.
    pub fn radio(&self) -> Option<Radio> {
        self.radio
    }

    /// The id of the entry that admits `frame`, or [`Refused`]. Called before every frame that leaves the core; a
    /// refused frame is never written.
    pub fn check(&self, frame: &[u8]) -> Result<EntryId, Refused> {
        let hits: Vec<(&str, &BTreeSet<String>)> = self
            .deny
            .iter()
            .filter(|(_, matcher, _)| matcher.matches(frame))
            .map(|(id, _, excepted)| (id.as_str(), excepted))
            .collect();
        let admitted: Vec<&str> = self
            .entries
            .iter()
            .filter(|(_, matcher)| matcher.matches(frame))
            .map(|(id, _)| id.as_str())
            .collect();
        let Some(first) = admitted.first() else {
            return Err(Refused::NoEntry(self.path));
        };
        for (deny_id, excepted) in hits {
            if !admitted.iter().all(|id| excepted.contains(*id)) {
                return Err(Refused::Deny(deny_id.to_owned()));
            }
        }
        Ok((*first).to_owned())
    }
}
