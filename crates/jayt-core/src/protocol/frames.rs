//! Frame codecs of the radio protocols (sans-IO: bytes in, bytes out).
//!
//! What a byte layout says comes from `spec/ksy/cat_block_frame.ksy` and `spec/ksy/ft3185_wire.ksy`: the keyed block
//! frame (key in clear after the command letters, payload bytes sent as `(b + key) mod 256`, big-endian address and
//! length, BCC, `;`) and the FT-3185 frames (opcode, length byte, address, data, checksum). What a layout cannot say
//! (command letters, frame sizes, request frames, model code, the clone image size) is read from
//! `spec/dictionary/protocol_<radio>.json` and `fields.json`; this module carries no command string of its own.
//!
//! Building a frame here does not admit it: every frame that leaves the core goes through [`super::gate::Gate::check`].

use crate::error::{Error, Result};
use crate::spec::spec;
use serde_json::Value;

/// `cat_block_frame.ksy`: every frame ends with `;`.
pub const TERMINATOR: u8 = 0x3B;

/// The low 8 bits of the sum of the bytes (the frame checksum of both radios).
pub fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |a, &b| a.wrapping_add(b))
}

// ---- FTX-1 keyed frames --------------------------------------------------------------------------------------------

/// Command letters, key in clear, payload bytes `(b + key) mod 256`, BCC, `;` (`cat_block_frame.ksy`).
pub fn keyed_frame(command: &[u8], key: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = command.to_vec();
    out.push(key);
    out.extend(payload.iter().map(|&b| b.wrapping_add(key)));
    out.push(checksum(&out));
    out.push(TERMINATOR);
    out
}

/// A keyed frame taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyed {
    pub key: u8,
    /// The payload with the key taken off.
    pub plain: Vec<u8>,
    /// The BCC is right and the frame ends with `;`.
    pub valid: bool,
}

/// The key, the plain payload and the validity of a keyed frame, or `None` when it does not start with `command` or is
/// too short to hold the key, the BCC and the terminator.
pub fn parse_keyed(frame: &[u8], command: &[u8]) -> Option<Keyed> {
    let head = command.len();
    if frame.len() < head + 3 || !frame.starts_with(command) {
        return None;
    }
    let n = frame.len();
    let key = frame[head];
    Some(Keyed {
        key,
        plain: frame[head + 1..n - 2]
            .iter()
            .map(|&b| b.wrapping_sub(key))
            .collect(),
        valid: frame[n - 1] == TERMINATOR && frame[n - 2] == checksum(&frame[..n - 2]),
    })
}

/// A block read request, a block read answer or a block write request taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub key: u8,
    /// Image offset of the first data byte.
    pub address: u32,
    /// The number of valid data bytes (an answer echoes the request's length).
    pub length: u16,
    /// The data area after the header: empty in a request, the whole padded block in an answer or a write request.
    pub data: Vec<u8>,
    /// BCC and terminator are right.
    pub valid: bool,
}

/// The facts of `protocol_ftx1.json` the FTX-1 frame code needs, read once by [`Ftx1Frames::load`].
#[derive(Debug, Clone)]
pub struct Ftx1Frames {
    /// Command letters of the block read (`A0R`) and the block write (`A0W`).
    pub a0r: Vec<u8>,
    pub a0w: Vec<u8>,
    /// Bytes of the data area of a block frame (1024).
    pub block: usize,
    /// Sizes of the block frames: request, answer or write request (the padded form), acknowledgement, A1 and A2 answer.
    pub read_request_size: usize,
    pub read_answer_size: usize,
    pub write_request_size: usize,
    pub ack_size: usize,
    pub a1_answer_size: usize,
    pub a2_answer_size: usize,
    /// First byte beyond the image that a block read may reach (`end_limit`).
    pub end_limit: usize,
    /// The unkeyed byte of a write acknowledgement.
    pub ack_plain: u8,
    pub a1_request: Vec<u8>,
    pub a2_request: Vec<u8>,
    /// `ID;`
    pub id_request: Vec<u8>,
    /// The digits the radio answers to `ID;` (`ID0840;`).
    pub radio_id: String,
    /// `PS9;`: the power command the vendor program sends after a write.
    pub power_frame: Vec<u8>,
    /// `?;`
    pub error_answer: Vec<u8>,
    /// The model code the A2 answer carries, and the memory usage the A1 answer carries.
    pub model_code: String,
    pub usage: u32,
    /// The non-EX settings reads (`DA;`, `PL;`, ...), opt-in `cat_settings`.
    pub cat_reads: Vec<Vec<u8>>,
    ex_prefix: Vec<u8>,
}

fn bad(what: impl Into<String>) -> Error {
    Error::Spec(format!("protocol dictionary: {}", what.into()))
}

fn entry<'a>(doc: &'a Value, id: &str) -> Result<&'a Value> {
    ["read_allowlist", "write_set"]
        .iter()
        .filter_map(|l| doc.get(*l).and_then(Value::as_array))
        .flatten()
        .find(|e| e.get("id").and_then(Value::as_str) == Some(id))
        .ok_or_else(|| bad(format!("no entry {id}")))
}

fn matched<'a>(doc: &'a Value, id: &str) -> Result<&'a Value> {
    entry(doc, id)?
        .get("match")
        .ok_or_else(|| bad(format!("entry {id} has no match")))
}

fn text<'a>(v: &'a Value, ptr: &str) -> Result<&'a str> {
    v.pointer(ptr)
        .and_then(Value::as_str)
        .ok_or_else(|| bad(format!("{ptr} is not a string")))
}

fn number(v: &Value, ptr: &str) -> Result<usize> {
    v.pointer(ptr)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| bad(format!("{ptr} is not a number")))
}

fn hex(s: &str) -> Result<Vec<u8>> {
    let digits: String = s.split_ascii_whitespace().collect();
    if !digits.len().is_multiple_of(2) || !digits.is_ascii() {
        return Err(bad(format!("{s:?} is not hex")));
    }
    digits
        .as_bytes()
        .chunks(2)
        .map(|p| {
            std::str::from_utf8(p)
                .ok()
                .and_then(|d| u8::from_str_radix(d, 16).ok())
                .ok_or_else(|| bad(format!("{s:?} is not hex")))
        })
        .collect()
}

/// The frames list entry `key` of a protocol document.
fn frame_doc<'a>(doc: &'a Value, key: &str) -> Result<&'a Value> {
    doc.get("frames")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|f| f.get("key").and_then(Value::as_str) == Some(key))
        .ok_or_else(|| bad(format!("no frame {key}")))
}

fn frame_size(doc: &Value, key: &str) -> Result<usize> {
    number(frame_doc(doc, key)?, "/size")
}

impl Ftx1Frames {
    /// Reads the facts from the embedded `protocol_ftx1.json`.
    pub fn load() -> Result<Ftx1Frames> {
        let d = &spec()?.protocol_ftx1;
        let r4 = matched(d, "R4")?;
        let w1 = matched(d, "W1")?;
        let r3 = matched(d, "R3")?
            .get("frames")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("R3 frames"))?;
        let [a1, a2] = r3.as_slice() else {
            return Err(bad("R3 must list the A1 and the A2 request"));
        };
        let id_answer = d
            .get("commands")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|c| c.get("code").and_then(Value::as_str) == Some("ID"))
            .map(|c| text(c, "/answer_form"))
            .transpose()?
            .ok_or_else(|| bad("no ID command"))?;
        let radio_id = id_answer
            .strip_prefix("ID")
            .and_then(|r| r.strip_suffix(';'))
            .filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| bad("ID answer_form is not ID<digits>;"))?;
        let ex_prefix = text(frame_doc(d, "ex_set")?, "/template")?
            .split('<')
            .next()
            .unwrap_or_default();
        let cat_reads = matched(d, "R6")?
            .get("frames")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("R6 frames"))?
            .iter()
            .map(|f| {
                f.as_str()
                    .map(|s| s.bytes().collect::<Vec<u8>>())
                    .ok_or_else(|| bad("R6 frame"))
            })
            .collect::<Result<_>>()?;
        let acknowledgement = spec()?
            .format("cat_block_frame")
            .and_then(|f| f.wire.pointer("/keying/acknowledgement_plain"))
            .and_then(Value::as_u64)
            .and_then(|n| u8::try_from(n).ok())
            .ok_or_else(|| bad("cat_block_frame keying.acknowledgement_plain"))?;
        let error_answer = hex(text(frame_doc(d, "ascii_error")?, "/bytes_hex")?)?;
        Ok(Ftx1Frames {
            a0r: text(r4, "/command")?.bytes().collect(),
            a0w: text(w1, "/command")?.bytes().collect(),
            block: number(r4, "/max_len")?,
            read_request_size: number(r4, "/frame_size")?,
            read_answer_size: frame_size(d, "a0r_answer")?,
            write_request_size: number(w1, "/frame_size")?,
            ack_size: frame_size(d, "a0w_answer")?,
            a1_answer_size: frame_size(d, "a1_answer")?,
            a2_answer_size: frame_size(d, "a2_answer")?,
            end_limit: number(r4, "/end_limit")?,
            ack_plain: acknowledgement,
            a1_request: hex(a1.as_str().ok_or_else(|| bad("A1 request"))?)?,
            a2_request: hex(a2.as_str().ok_or_else(|| bad("A2 request"))?)?,
            id_request: text(matched(d, "R1")?, "/frames/0")?.bytes().collect(),
            radio_id: radio_id.to_owned(),
            power_frame: text(matched(d, "W2")?, "/frames/0")?.bytes().collect(),
            error_answer,
            model_code: text(d, "/gates/identity/model_code")?.to_owned(),
            usage: u32::try_from(number(d, "/gates/identity/memory_usage")?)
                .map_err(|_| bad("memory_usage"))?,
            cat_reads,
            ex_prefix: ex_prefix.bytes().collect(),
        })
    }

    // ---- builders --------------------------------------------------------------------------------------------------

    /// `A0R` request for `n` bytes at `addr`.
    pub fn a0r_request(&self, addr: u32, n: u16, key: u8) -> Vec<u8> {
        keyed_frame(&self.a0r, key, &header(addr, n))
    }

    /// The radio's answer to a block read: echoes `addr` and `n`, the data zero padded to the block size (or exactly
    /// `n` bytes when `padded` is false, the form one vendor program also accepts).
    pub fn a0r_answer(&self, addr: u32, n: u16, data: &[u8], key: u8, padded: bool) -> Vec<u8> {
        keyed_frame(&self.a0r, key, &self.with_data(addr, n, data, padded))
    }

    /// `A0W` block write of `data` (at most one block) at `addr`, padded with zero to the block size.
    pub fn a0w_request(&self, addr: u32, data: &[u8], key: u8) -> Vec<u8> {
        let n = u16::try_from(data.len()).unwrap_or(u16::MAX);
        keyed_frame(&self.a0w, key, &self.with_data(addr, n, data, true))
    }

    /// The write acknowledgement of the radio.
    pub fn a0w_ack(&self, key: u8) -> Vec<u8> {
        keyed_frame(&self.a0w, key, &[self.ack_plain])
    }

    /// The A1 answer: the memory usage, 3 bytes.
    pub fn a1_answer(&self, usage: u32, key: u8) -> Vec<u8> {
        keyed_frame(&self.a1_request[..2], key, &usage.to_be_bytes()[1..])
    }

    /// The A2 answer: the model code (6 ASCII characters) and `mtx_ptn` (2 bytes).
    pub fn a2_answer(&self, model: &str, mtx_ptn: u16, key: u8) -> Vec<u8> {
        let mut payload = model.as_bytes().to_vec();
        payload.extend(mtx_ptn.to_be_bytes());
        keyed_frame(&self.a2_request[..2], key, &payload)
    }

    fn with_data(&self, addr: u32, n: u16, data: &[u8], padded: bool) -> Vec<u8> {
        let mut payload = header(addr, n).to_vec();
        let data = &data[..data.len().min(usize::from(n))];
        payload.extend(data);
        if padded {
            payload.resize(payload.len() + self.block.saturating_sub(data.len()), 0);
        }
        payload
    }

    // ---- parsers ---------------------------------------------------------------------------------------------------

    fn parse_block(&self, frame: &[u8], command: &[u8], size: usize) -> Option<Block> {
        if frame.len() != size {
            return None;
        }
        let k = parse_keyed(frame, command)?;
        if k.plain.len() < 5 {
            return None;
        }
        let be = |b: &[u8]| b.iter().fold(0u32, |a, &x| (a << 8) | u32::from(x));
        Some(Block {
            key: k.key,
            address: be(&k.plain[..3]),
            length: u16::try_from(be(&k.plain[3..5])).unwrap_or(u16::MAX),
            data: k.plain[5..].to_vec(),
            valid: k.valid,
        })
    }

    /// A block read request (`valid` is false for a wrong BCC or terminator).
    pub fn parse_a0r_request(&self, frame: &[u8]) -> Option<Block> {
        self.parse_block(frame, &self.a0r, self.read_request_size)
    }

    /// A block read answer.
    pub fn parse_a0r_answer(&self, frame: &[u8]) -> Option<Block> {
        self.parse_block(frame, &self.a0r, self.read_answer_size)
    }

    /// A block write request.
    pub fn parse_a0w_request(&self, frame: &[u8]) -> Option<Block> {
        self.parse_block(frame, &self.a0w, self.write_request_size)
    }

    /// The key of a valid write acknowledgement, or `None`.
    pub fn parse_a0w_ack(&self, frame: &[u8]) -> Option<u8> {
        let k = parse_keyed(frame, &self.a0w)?;
        (frame.len() == self.ack_size && k.valid && k.plain == [self.ack_plain]).then_some(k.key)
    }

    /// The memory usage of a valid A1 answer.
    pub fn parse_a1(&self, frame: &[u8]) -> Option<u32> {
        let k = parse_keyed(frame, &self.a1_request[..2])?;
        (frame.len() == self.a1_answer_size && k.valid)
            .then(|| k.plain.iter().fold(0u32, |a, &x| (a << 8) | u32::from(x)))
    }

    /// The model code and `mtx_ptn` of a valid A2 answer.
    pub fn parse_a2(&self, frame: &[u8]) -> Option<(String, u16)> {
        let k = parse_keyed(frame, &self.a2_request[..2])?;
        if frame.len() != self.a2_answer_size || !k.valid || k.plain.len() < 8 {
            return None;
        }
        let model = k.plain[..6].iter().map(|&b| char::from(b)).collect();
        Some((model, u16::from(k.plain[6]) << 8 | u16::from(k.plain[7])))
    }

    /// The length of the first whole frame at the start of `buf`, or `None` when more bytes are needed. A frame that
    /// starts with the binary letter has its length from its command letters (an unknown binary start hands over what
    /// there is); any other starts an ASCII frame that ends at the first `;`.
    pub fn split(&self, buf: &[u8]) -> Option<usize> {
        let first = *buf.first()?;
        if first == self.a0r[0] {
            if buf.len() < 3 {
                return None;
            }
            let table = [
                (self.a0r.as_slice(), self.read_request_size),
                (self.a0w.as_slice(), self.write_request_size),
                (&self.a1_request[..2], self.a1_request.len()),
                (&self.a2_request[..2], self.a2_request.len()),
            ];
            let size = table
                .iter()
                .find(|(c, _)| buf.starts_with(c) && c.len() == 3)
                .or_else(|| table.iter().find(|(c, _)| buf.starts_with(c)))
                .map_or(buf.len(), |&(_, s)| s);
            return (buf.len() >= size).then_some(size);
        }
        buf.iter().position(|&b| b == TERMINATOR).map(|i| i + 1)
    }

    // ---- ASCII CAT frames ------------------------------------------------------------------------------------------

    /// `EX` read of the item `key` (`PP-QQ-RR`): the prefix, six digits, `;`.
    pub fn ex_read(&self, key: &str) -> Option<Vec<u8>> {
        self.ex_set(key, b"")
    }

    /// `EX` set of the item `key` (`PP-QQ-RR`) to `value`; an empty value is the read form.
    pub fn ex_set(&self, key: &str, value: &[u8]) -> Option<Vec<u8>> {
        let parts: Vec<&str> = key.split('-').collect();
        let ok = parts.len() == 3
            && parts
                .iter()
                .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()));
        ok.then(|| {
            let mut out = self.ex_prefix.clone();
            out.extend(parts.concat().bytes());
            out.extend(value);
            out.push(TERMINATOR);
            out
        })
    }

    /// The item key and the value of an `EX` frame (read, set or answer): `EX`, six digits, value, `;`.
    pub fn parse_ex(&self, frame: &[u8]) -> Option<(String, Vec<u8>)> {
        let p = self.ex_prefix.len();
        let n = frame.len();
        if n < p + 7 || !frame.starts_with(&self.ex_prefix) || frame[n - 1] != TERMINATOR {
            return None;
        }
        let digits = std::str::from_utf8(&frame[p..p + 6])
            .ok()
            .filter(|d| d.bytes().all(|b| b.is_ascii_digit()))?;
        Some((
            format!("{}-{}-{}", &digits[0..2], &digits[2..4], &digits[4..6]),
            frame[p + 6..n - 1].to_vec(),
        ))
    }

    /// The answer to `ID;` as the radio sends it.
    pub fn id_answer(&self) -> Vec<u8> {
        format!("ID{};", self.radio_id).into_bytes()
    }

    /// The digits of an `ID` answer.
    pub fn parse_id(&self, frame: &[u8]) -> Option<String> {
        let digits = frame.strip_prefix(b"ID")?.strip_suffix(&[TERMINATOR])?;
        (!digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
            .then(|| digits.iter().map(|&b| char::from(b)).collect())
    }

    /// `VE<unit>;`, the firmware version request of a unit (0 MAIN .. 5 FC-80).
    pub fn ve_request(&self, unit: u8) -> Vec<u8> {
        format!("VE{unit};").into_bytes()
    }

    /// `VE<unit><version>;`, the answer of the radio (`version` is the four digits `MMmm`).
    pub fn ve_answer(&self, unit: u8, version: &str) -> Vec<u8> {
        format!("VE{unit}{version};").into_bytes()
    }

    /// The unit and the version text of a `VE` answer.
    pub fn parse_ve(&self, frame: &[u8]) -> Option<(u8, String)> {
        let body = frame.strip_prefix(b"VE")?.strip_suffix(&[TERMINATOR])?;
        let (unit, version) = body.split_first()?;
        (unit.is_ascii_digit() && !version.is_empty() && version.iter().all(u8::is_ascii_digit))
            .then(|| {
                (
                    unit - b'0',
                    version.iter().map(|&b| char::from(b)).collect(),
                )
            })
    }

    /// A CAT settings set or read frame: `command`, `params`, `;` (`KS030;` is `("KS", "030")`; a read has no params).
    pub fn cat_frame(&self, command: &str, params: &[u8]) -> Vec<u8> {
        let mut out = command.as_bytes().to_vec();
        out.extend(params);
        out.push(TERMINATOR);
        out
    }

    /// The command (the first two letters) and the parameters of an ASCII CAT frame that ends with its only `;`.
    pub fn parse_cat(&self, frame: &[u8]) -> Option<(String, Vec<u8>)> {
        let body = frame.strip_suffix(&[TERMINATOR])?;
        if body.len() < 2
            || body.contains(&TERMINATOR)
            || !body[..2].iter().all(u8::is_ascii_uppercase)
        {
            return None;
        }
        Some((
            body[..2].iter().map(|&b| char::from(b)).collect(),
            body[2..].to_vec(),
        ))
    }

    /// Whether `frame` is the radio's error answer `?;`.
    pub fn is_error_answer(&self, frame: &[u8]) -> bool {
        frame == self.error_answer
    }
}

/// The address (3 bytes) and the length (2 bytes), big endian, of a block header.
fn header(addr: u32, n: u16) -> [u8; 5] {
    let a = addr.to_be_bytes();
    let l = n.to_be_bytes();
    [a[1], a[2], a[3], l[0], l[1]]
}

// ---- FT-3185 clone frames ------------------------------------------------------------------------------------------

/// A data frame (`54 L AH AL data ck`, or the host's `52 ...`) taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFrame {
    pub opcode: u8,
    pub address: u16,
    pub data: Vec<u8>,
    /// `L >= 3`, the frame is `L + 2` bytes long and the checksum is right.
    pub valid: bool,
}

/// A request of the radio (`52 04 AH AL n ck`) taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub address: u16,
    pub count: u8,
    pub valid: bool,
}

/// The facts of `protocol_ft3185.json` and `fields.json` (format `ft3185_wire`) the FT-3185 frame code needs.
#[derive(Debug, Clone)]
pub struct Ft3185Frames {
    /// `53 03 00 56`, `45 01 46`, `06 01 07`.
    pub start: Vec<u8>,
    pub end: Vec<u8>,
    pub ack: Vec<u8>,
    /// First bytes of the radio's data frame, the host's data frame (and the radio's request) and of the start and
    /// end frames.
    pub data_opcode: u8,
    pub host_opcode: u8,
    pub start_opcode: u8,
    pub end_opcode: u8,
    /// Size of the radio image, and the most data bytes the gate lets one host data frame carry.
    pub image_size: usize,
    pub max_len: usize,
    /// Image ranges `(start, end)` never transferred.
    pub gap: Vec<(usize, usize)>,
    /// The model code a write must find in the target image.
    pub model_code: String,
}

impl Ft3185Frames {
    /// Reads the facts from the embedded `protocol_ft3185.json` and `fields.json`.
    pub fn load() -> Result<Ft3185Frames> {
        let s = spec()?;
        let d = &s.protocol_ft3185;
        let w2 = matched(d, "W2")?;
        let opcode = |key: &str| -> Result<u8> {
            let hexed = s
                .format("ft3185_wire")
                .and_then(|f| f.wire.get("frames"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|f| f.get("key").and_then(Value::as_str) == Some(key))
                .and_then(|f| f.get("first_byte_hex"))
                .and_then(Value::as_str)
                .ok_or_else(|| bad(format!("ft3185_wire frame {key}: first_byte_hex")))?;
            u8::from_str_radix(hexed, 16).map_err(|_| bad("first_byte_hex"))
        };
        let fixed = |key: &str| hex(text(frame_doc(d, key)?, "/bytes_hex")?);
        let gap = w2
            .get("forbidden")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("W2 forbidden"))?
            .iter()
            .map(|f| Ok((number(f, "/start")?, number(f, "/end")?)))
            .collect::<Result<_>>()?;
        let image_size = number(w2, "/image_size")?;
        if number(d, "/gates/identity/image_size")? != image_size {
            return Err(bad("identity image_size differs from the clone image size"));
        }
        Ok(Ft3185Frames {
            start: fixed("start")?,
            end: fixed("end")?,
            ack: fixed("ack")?,
            data_opcode: opcode("data")?,
            host_opcode: opcode("host_data")?,
            start_opcode: opcode("start")?,
            end_opcode: opcode("end")?,
            image_size,
            max_len: number(w2, "/max_len")?,
            gap,
            model_code: text(d, "/gates/identity/model_code")?.to_owned(),
        })
    }

    /// `opcode L AH AL data ck` with `L = data.len() + 3` (at most 252 data bytes).
    pub fn data_frame(&self, addr: u16, data: &[u8], opcode: u8) -> Vec<u8> {
        let len = u8::try_from(data.len() + 3).unwrap_or(u8::MAX);
        let mut out = vec![opcode, len];
        out.extend(addr.to_be_bytes());
        out.extend(data);
        out.push(checksum(&out));
        out
    }

    /// The host's data frame of a write: the requested address and the image bytes.
    pub fn host_data(&self, addr: u16, data: &[u8]) -> Vec<u8> {
        self.data_frame(addr, data, self.host_opcode)
    }

    /// The radio's data frame of a read.
    pub fn radio_data(&self, addr: u16, data: &[u8]) -> Vec<u8> {
        self.data_frame(addr, data, self.data_opcode)
    }

    /// The radio's request for `n` image bytes at `addr` (write): `52 04 AH AL n ck`.
    pub fn request(&self, addr: u16, n: u8) -> Vec<u8> {
        let mut out = vec![self.host_opcode, 4];
        out.extend(addr.to_be_bytes());
        out.push(n);
        out.push(checksum(&out));
        out
    }

    /// A data frame of either direction, or `None` when the frame is too short, does not start with a data opcode or
    /// has a length byte that does not match its size.
    pub fn parse_data(&self, frame: &[u8]) -> Option<DataFrame> {
        let (&opcode, rest) = frame.split_first()?;
        if opcode != self.data_opcode && opcode != self.host_opcode {
            return None;
        }
        let len = usize::from(*rest.first()?);
        if frame.len() != len + 2 || len < 3 {
            return None;
        }
        let n = frame.len();
        Some(DataFrame {
            opcode,
            address: u16::from(frame[2]) << 8 | u16::from(frame[3]),
            data: frame[4..n - 1].to_vec(),
            valid: frame[n - 1] == checksum(&frame[..n - 1]),
        })
    }

    /// A request of the radio (6 bytes, `52 04 ...`).
    pub fn parse_request(&self, frame: &[u8]) -> Option<Request> {
        (frame.len() == 6 && frame[0] == self.host_opcode && frame[1] == 4).then(|| Request {
            address: u16::from(frame[2]) << 8 | u16::from(frame[3]),
            count: frame[4],
            valid: frame[5] == checksum(&frame[..5]),
        })
    }

    /// Whether `n` bytes at `addr` touch an image range that is never transferred.
    pub fn touches_gap(&self, addr: usize, n: usize) -> bool {
        self.gap.iter().any(|&(s, e)| addr < e && addr + n > s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ftx1() -> Ftx1Frames {
        Ftx1Frames::load().unwrap()
    }

    fn ft3185() -> Ft3185Frames {
        Ft3185Frames::load().unwrap()
    }

    fn hexb(s: &str) -> Vec<u8> {
        hex(s).unwrap()
    }

    #[test]
    fn facts_come_from_the_dictionary() {
        let f = ftx1();
        assert_eq!(f.a0r, b"A0R");
        assert_eq!(f.a0w, b"A0W");
        assert_eq!(f.block, 1024);
        assert_eq!(
            (
                f.read_request_size,
                f.read_answer_size,
                f.write_request_size
            ),
            (11, 1035, 1035)
        );
        assert_eq!((f.ack_size, f.a1_answer_size, f.a2_answer_size), (7, 8, 13));
        assert_eq!(f.end_limit, 129_024);
        assert_eq!(f.ack_plain, 6);
        assert_eq!(f.a1_request, hexb("41 31 72 3b"));
        assert_eq!(f.a2_request, hexb("41 32 73 3b"));
        assert_eq!(f.id_request, b"ID;");
        assert_eq!(f.radio_id, "0840");
        assert_eq!(f.power_frame, b"PS9;");
        assert_eq!(f.error_answer, b"?;");
        assert_eq!(f.model_code, "AH084M");
        assert_eq!(f.usage, 129_011);
        assert_eq!(f.cat_reads.len(), 22);
        assert_eq!(f.cat_reads[0], b"DA;");
        let t = ft3185();
        assert_eq!(t.start, hexb("53 03 00 56"));
        assert_eq!(t.end, hexb("45 01 46"));
        assert_eq!(t.ack, hexb("06 01 07"));
        assert_eq!(
            (t.data_opcode, t.host_opcode, t.start_opcode, t.end_opcode),
            (0x54, 0x52, 0x53, 0x45)
        );
        assert_eq!((t.image_size, t.max_len), (6356, 64));
        assert_eq!(t.gap, [(16, 48)]);
        assert_eq!(t.model_code, "AH087N");
    }

    #[test]
    fn keyed_frames_round_trip() {
        let k = keyed_frame(b"A0R", 0x30, &[0, 0, 0, 4, 0]);
        assert_eq!(k, hexb("41 30 52 30 30 30 30 34 30 e7 3b"));
        let p = parse_keyed(&k, b"A0R").unwrap();
        assert_eq!(
            (p.key, p.plain.as_slice(), p.valid),
            (0x30, &[0u8, 0, 0, 4, 0][..], true)
        );
        // wrong BCC, wrong terminator, wrong command, too short
        let mut bad = k.clone();
        bad[9] ^= 1;
        assert!(!parse_keyed(&bad, b"A0R").unwrap().valid);
        let mut bad = k.clone();
        bad[10] = b'X';
        assert!(!parse_keyed(&bad, b"A0R").unwrap().valid);
        assert_eq!(parse_keyed(&k, b"A0W"), None);
        assert_eq!(parse_keyed(&k[..5], b"A0RXYZ"), None);
        assert_eq!(parse_keyed(b"A0", b"A0R"), None);
        // the key wraps the payload bytes
        assert_eq!(&keyed_frame(b"A1", 0xFF, &[1, 0])[3..5], &[0, 0xFF]);
    }

    #[test]
    fn block_frames_build_and_parse() {
        let f = ftx1();
        let req = f.a0r_request(0x70D6, 1024, 0x30);
        assert_eq!(req.len(), 11);
        let b = f.parse_a0r_request(&req).unwrap();
        assert_eq!(
            (b.key, b.address, b.length, b.valid),
            (0x30, 0x70D6, 1024, true)
        );
        assert!(b.data.is_empty());
        let data: Vec<u8> = (1..=5).collect();
        let ans = f.a0r_answer(0x70D6, 5, &data, 0xD9, true);
        assert_eq!(ans.len(), 1035);
        let b = f.parse_a0r_answer(&ans).unwrap();
        assert_eq!((b.address, b.length, b.valid), (0x70D6, 5, true));
        assert_eq!(&b.data[..5], data.as_slice());
        assert!(b.data[5..].iter().all(|&x| x == 0) && b.data.len() == 1024);
        let short = f.a0r_answer(0x70D6, 5, &data, 0xD9, false);
        assert_eq!(short.len(), 11 + 5);
        assert!(
            f.parse_a0r_answer(&short).is_none(),
            "the padded size is the answer size"
        );
        // more data than the length says is cut
        assert_eq!(f.a0r_answer(0, 2, &data, 1, false).len(), 11 + 2);
        let w = f.a0w_request(28_886, &data, 0x55);
        assert_eq!(w.len(), 1035);
        let b = f.parse_a0w_request(&w).unwrap();
        assert_eq!(
            (b.key, b.address, b.length, b.valid),
            (0x55, 28_886, 5, true)
        );
        assert_eq!(&b.data[..5], data.as_slice());
        assert!(f.parse_a0w_request(&req).is_none() && f.parse_a0r_request(&w).is_none());
        // a frame of the right size but another command, and one whose payload is too short for the header
        assert!(f.parse_a0r_request(&w[..11]).is_none());
        let tiny = keyed_frame(b"A0R", 1, &[0, 0, 0]);
        assert!(f.parse_block(&tiny, b"A0R", tiny.len()).is_none());
    }

    #[test]
    fn acknowledgement_and_system_information() {
        let f = ftx1();
        let ack = f.a0w_ack(0x30);
        assert_eq!(ack, hexb("41 30 57 30 36 2e 3b"));
        assert_eq!(f.parse_a0w_ack(&ack), Some(0x30));
        let mut bad = ack.clone();
        bad[5] ^= 1;
        assert_eq!(f.parse_a0w_ack(&bad), None);
        assert_eq!(
            f.parse_a0w_ack(&keyed_frame(b"A0W", 0x30, &[7])),
            None,
            "not the ack byte"
        );
        assert_eq!(f.parse_a0w_ack(&f.a0r_request(0, 1, 0)), None);
        let a1 = f.a1_answer(f.usage, 0x30);
        assert_eq!(a1, hexb("41 31 30 31 27 23 1d 3b"));
        assert_eq!(f.parse_a1(&a1), Some(129_011));
        assert_eq!(f.parse_a1(&a1[..7]), None);
        let mut bad = a1.clone();
        bad[6] ^= 1;
        assert_eq!(f.parse_a1(&bad), None);
        let a2 = f.a2_answer("AH084M", 0, 0x30);
        assert_eq!(a2, hexb("41 32 30 71 78 60 68 64 7d 30 30 95 3b"));
        assert_eq!(f.parse_a2(&a2), Some(("AH084M".to_owned(), 0)));
        assert_eq!(
            f.parse_a2(&f.a2_answer("AH084M", 0x0102, 9)),
            Some(("AH084M".to_owned(), 0x0102))
        );
        assert_eq!(f.parse_a2(&a2[..12]), None);
        assert_eq!(f.parse_a2(&a1), None);
        let mut bad = a2.clone();
        bad[11] ^= 1;
        assert_eq!(f.parse_a2(&bad), None);
        // right size, payload too short
        let short = keyed_frame(&f.a2_request[..2], 1, &[0; 7]);
        let mut sized = Ftx1Frames {
            a2_answer_size: short.len(),
            ..f.clone()
        };
        assert_eq!(sized.parse_a2(&short), None);
        sized.a2_answer_size = 13;
        assert_eq!(sized.parse_a2(&short), None);
    }

    #[test]
    fn split_follows_the_stream_rules() {
        let f = ftx1();
        assert_eq!(f.split(b""), None);
        assert_eq!(f.split(b"ID;VE0;"), Some(3));
        assert_eq!(f.split(b"ID"), None);
        assert_eq!(f.split(b"?;"), Some(2));
        assert_eq!(
            f.split(b"A0"),
            None,
            "a binary start needs its command letters"
        );
        let req = f.a0r_request(0, 1024, 0x30);
        assert_eq!(f.split(&req), Some(11));
        assert_eq!(f.split(&req[..10]), None);
        assert_eq!(f.split(&[req.clone(), b"ID;".to_vec()].concat()), Some(11));
        let w = f.a0w_request(28_886, &[1], 7);
        assert_eq!(f.split(&w), Some(1035));
        assert_eq!(f.split(&w[..1034]), None);
        assert_eq!(f.split(&f.a1_request), Some(4));
        assert_eq!(f.split(&f.a2_request), Some(4));
        assert_eq!(
            f.split(&f.a0w_ack(1)[..4]),
            None,
            "an A0W start is a 1035 byte frame"
        );
        assert_eq!(f.split(&f.a0w_ack(1)), None);
        assert_eq!(
            f.split(b"A0Xabc"),
            Some(6),
            "an unknown binary start hands over what there is"
        );
        assert_eq!(f.split(b"A7;"), Some(3));
    }

    #[test]
    fn ascii_cat_frames() {
        let f = ftx1();
        assert_eq!(f.ex_read("01-02-03").unwrap(), b"EX010203;");
        assert_eq!(f.ex_set("01-02-03", b"+05").unwrap(), b"EX010203+05;");
        for bad in [
            "",
            "01-02",
            "01-02-03-04",
            "1-02-03",
            "ab-02-03",
            "01-02-0x",
            "010203",
        ] {
            assert_eq!(f.ex_set(bad, b"1"), None, "{bad}");
        }
        assert_eq!(
            f.parse_ex(b"EX010203;"),
            Some(("01-02-03".to_owned(), vec![]))
        );
        assert_eq!(
            f.parse_ex(b"EX010203+05;"),
            Some(("01-02-03".to_owned(), b"+05".to_vec()))
        );
        for bad in [
            &b"EX01020;"[..],
            b"EX010203",
            b"EX01020x3;",
            b"XX010203;",
            b"EX01020\xb2;",
        ] {
            assert_eq!(f.parse_ex(bad), None, "{bad:?}");
        }
        assert_eq!(f.id_answer(), b"ID0840;");
        assert_eq!(f.parse_id(b"ID0840;").as_deref(), Some("0840"));
        for bad in [&b"ID;"[..], b"ID08x0;", b"ID0840", b"VE0;"] {
            assert_eq!(f.parse_id(bad), None, "{bad:?}");
        }
        assert_eq!(f.ve_request(3), b"VE3;");
        assert_eq!(f.ve_answer(0, "0113"), b"VE00113;");
        assert_eq!(f.parse_ve(b"VE00113;"), Some((0, "0113".to_owned())));
        for bad in [
            &b"VE0;"[..],
            b"VEx0113;",
            b"VE00113",
            b"VE001a3;",
            b"ID00113;",
            b"VE;",
        ] {
            assert_eq!(f.parse_ve(bad), None, "{bad:?}");
        }
        assert_eq!(f.cat_frame("KS", b"030"), b"KS030;");
        assert_eq!(f.cat_frame("DA", b""), b"DA;");
        assert_eq!(
            f.parse_cat(b"KS030;"),
            Some(("KS".to_owned(), b"030".to_vec()))
        );
        assert_eq!(f.parse_cat(b"DA;"), Some(("DA".to_owned(), vec![])));
        for bad in [&b"KS030"[..], b"K;", b"ks030;", b"KS0;30;", b";", b""] {
            assert_eq!(f.parse_cat(bad), None, "{bad:?}");
        }
        assert!(f.is_error_answer(b"?;") && !f.is_error_answer(b"?"));
    }

    #[test]
    fn clone_frames_build_and_parse() {
        let t = ft3185();
        let data: Vec<u8> = (0..5).collect();
        let radio = t.radio_data(0x30, &data);
        assert_eq!(radio, hexb("54 08 00 30 00 01 02 03 04 96"));
        let d = t.parse_data(&radio).unwrap();
        assert_eq!((d.opcode, d.address, d.valid), (0x54, 0x30, true));
        assert_eq!(d.data, data);
        let host = t.host_data(0x30, &data);
        assert_eq!(host, hexb("52 08 00 30 00 01 02 03 04 94"));
        assert_eq!(t.parse_data(&host).unwrap().opcode, 0x52);
        let mut bad = radio.clone();
        *bad.last_mut().unwrap() ^= 0xFF;
        assert!(!t.parse_data(&bad).unwrap().valid);
        let req = t.request(0x30, 0x20);
        assert_eq!(req, hexb("52 04 00 30 20 a6"));
        let r = t.parse_request(&req).unwrap();
        assert_eq!((r.address, r.count, r.valid), (0x30, 0x20, true));
        let mut bad = req.clone();
        bad[5] ^= 1;
        assert!(!t.parse_request(&bad).unwrap().valid);
        assert_eq!(t.parse_request(&host), None);
        assert_eq!(t.parse_request(&hexb("52 05 00 30 20 a7")), None);
        assert_eq!(t.parse_request(&hexb("53 04 00 30 20 a7")), None);
        // not a data frame: other opcode, length byte that does not match, too short, no data length
        for bad in [
            &hexb("53 03 00 56")[..],
            b"",
            b"\x54",
            &hexb("54 09 00 30 00 01 02 03 04 96"),
            &hexb("54 02 00 30 85"),
        ] {
            assert_eq!(t.parse_data(bad), None, "{bad:?}");
        }
        assert!(
            t.touches_gap(0x10, 1)
                && t.touches_gap(0x2F, 1)
                && t.touches_gap(0, 17)
                && t.touches_gap(0x2F, 9)
        );
        assert!(!t.touches_gap(0, 16) && !t.touches_gap(0x30, 5) && !t.touches_gap(0x30, 0));
        // a data frame longer than the length byte can say is cut to the byte, never to a wrong frame
        assert_eq!(t.data_frame(0, &[0; 300], 0x54)[1], 0xFF);
    }

    #[test]
    fn dictionary_problems_are_spec_errors() {
        assert!(hex("4").is_err() && hex("zz").is_err() && hex("\u{e9}\u{e9}").is_err());
        assert_eq!(hex("41 3b").unwrap(), b"A;");
        let doc =
            json!({"read_allowlist": [{"id": "R1"}], "write_set": [], "frames": [{"key": "k"}]});
        assert!(entry(&doc, "R9").is_err());
        assert!(matched(&doc, "R1").is_err());
        assert!(frame_doc(&doc, "x").is_err());
        assert!(text(&doc, "/nothing").is_err());
        assert!(number(&doc, "/frames/0/size").is_err());
        assert!(frame_size(&doc, "k").is_err());
        assert!(matches!(bad("x"), Error::Spec(m) if m.contains("protocol dictionary")));
    }
}
