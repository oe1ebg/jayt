//! `jayt mcp`: the local MCP server over stdio (SPEC R12, ADR 0005, docs/SAFETY.md "The MCP server").
//!
//! The default tier is **read-only**. The tool table below holds file tools (on files by path; the ones that
//! change a document write a NEW output file and refuse to overwrite one unless `force`), lookup tools (the embedded
//! spec) and radio read tools (identify, read; the read-path gate of the dictionary only). The write tier
//! (`--allow-write --backup-dir DIR`, checked by `main.rs` before this module is entered) adds exactly three tools,
//! defined in `mcp_write.rs`: `radio_write_plan`, `radio_write` and `radio_set_setting`. No environment variable and no
//! tool argument adds a tool or widens a list; `--allow-operate` is refused.
//!
//! Most tools run the command-line tool in process (`crate::run` with `--json`), so a tool and its command give the
//! same answer, the same error text and pass the same gates; the radio tools therefore use exactly the read path of
//! `jayt identify` and `jayt read`. The tools that edit a document (`channels_*`, `settings_set`) use
//! `jayt_core::edit`, `jayt_core::import` and `jayt_core::check_report`. Serial work runs on the blocking thread pool;
//! the core stays sans-IO and synchronous.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use base64::Engine;
use jayt_core::{ExportMode, ExportOptions, ImportOptions};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::stdio;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler, ServiceExt};
use serde_json::{json, Map, Value};

use crate::{FAILED, OK};

#[path = "mcp_write.rs"]
mod write_tier;

type Args = Map<String, Value>;
type Handler = fn(&Ctx, &Args) -> Result<Value, String>;

// ---- the tool table ------------------------------------------------------------------------------------------------

/// Tier text of a tool that only reads files.
const FILE: &str = "read-only, file";
/// Tier text of a tool that reads files and writes a new output file (never a radio).
const FILE_OUT: &str = "read-only, file; writes a new output file";
/// Tier text of a lookup in the embedded spec.
const LOOKUP: &str = "read-only, lookup";
/// Tier text of a tool that talks to a radio with read-path frames only.
const RADIO: &str = "read-only, radio";

struct ToolDef {
    name: &'static str,
    tier: &'static str,
    about: &'static str,
    schema: fn() -> Value,
    run: Handler,
}

fn st(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}
fn bo(desc: &str) -> Value {
    json!({"type": "boolean", "description": desc})
}
fn int(desc: &str) -> Value {
    json!({"type": "integer", "description": desc})
}
fn en(desc: &str, values: &[&str]) -> Value {
    json!({"type": "string", "enum": values, "description": desc})
}
fn list_of(item: &str, desc: &str) -> Value {
    json!({"type": "array", "items": {"type": item}, "description": desc})
}
fn object(desc: &str) -> Value {
    json!({"type": "object", "description": desc})
}
fn anything(desc: &str) -> Value {
    json!({"description": desc})
}
fn props(list: Vec<(&str, Value)>, required: &[&str]) -> Value {
    let properties: Map<String, Value> = list.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

const FORCE: &str =
    "Overwrite the output file if it exists (without it an existing file is refused).";
const IGNORE: &str =
    "Write the file although the check (R10) of the result reports errors (they are returned).";
const PORT: &str = "Serial port of the radio (required; a port is never picked for you, radio_list_ports lists them).";
const RADIO_NAME: &str = "Radio on the port.";
const BAUD: &str = "Serial rate: `auto` (search) or one of the rates the radio offers; default: the rate of the spec.";

fn path_arg() -> Value {
    st("Path of the file (format detected by content).")
}
fn output_arg() -> Value {
    st("Path of the NEW file to write.")
}
fn list_arg() -> Value {
    st("The list of the document (default `channels`): `pms`, `special.wx`, `home`, `vfo`, `pmg`, `qmb`, `band_stack.vfo_a`, ... as the radio's document schema has them; an unknown name is refused with the lists of the radio.")
}

fn tools() -> Vec<ToolDef> {
    vec![
        // ---- files ----
        ToolDef {
            name: "file_detect",
            tier: FILE,
            about: "Identify the format of a codeplug or radio image file by content (never by extension).",
            schema: || props(vec![("path", st("Path of the file."))], &["path"]),
            run: file_detect,
        },
        ToolDef {
            name: "file_check",
            tier: FILE,
            about: "Check a file against the rules of the spec (R10). The result lists the findings; `ok` is false when there is an error finding (or any finding with strict).",
            schema: || props(vec![("path", path_arg()), ("strict", bo("Treat warnings as errors."))], &["path"]),
            run: file_check,
        },
        ToolDef {
            name: "file_info",
            tier: FILE,
            about: "The facts of a file (radio, format, layout, sizes, versions).",
            schema: || props(vec![("path", path_arg())], &["path"]),
            run: file_info,
        },
        ToolDef {
            name: "file_export",
            tier: FILE_OUT,
            about: "Export a file as a radio document. Without `output` the document is returned (JSON; with format yaml an object {format, text}); with it, a new file is written in the chosen format (the file name does not choose it).",
            schema: || props(
                vec![
                    ("path", path_arg()),
                    ("output", output_arg()),
                    ("format", st("Text format of the document: `json` (default) or `yaml` (block style, stable key order, readable in git diffs).")),
                    ("lossless", bo("Lossless export: add the keys only a lossless document holds (raw container bytes).")),
                    ("country", st("RadioCountry for the conversion (name such as UK or EU, or its number).")),
                    ("force", bo(FORCE)),
                ],
                &["path"],
            ),
            run: file_export,
        },
        ToolDef {
            name: "file_import",
            tier: FILE_OUT,
            about: "Build a file from a radio document (JSON) into a new file; the result is checked (R10) first. The template (a file) supplies what the document lacks.",
            schema: || props(
                vec![
                    ("document", st("Path of the radio document (JSON).")),
                    ("output", output_arg()),
                    ("to", st("Format to build (ftx1_adms, ftx1_image, ftx1_rt, ftx1_sd, ft3185_image, ft3185_wire, ft3185_rt); default: the source.format of the document.")),
                    ("template", st("Path of an existing file (or lossless document) that supplies what the document lacks.")),
                    ("country", st("RadioCountry for the ARS tables.")),
                    ("region", st("Region of an FT-3185 (USA, Asia or Europe) whose factory defaults a build without a template uses.")),
                    ("force", bo(FORCE)),
                    ("ignore_check_errors", bo(IGNORE)),
                ],
                &["document", "output"],
            ),
            run: file_import,
        },
        ToolDef {
            name: "file_diff",
            tier: FILE,
            about: "Compare two files: named differences first, byte ranges for the rest.",
            schema: || props(vec![("old", path_arg()), ("new", path_arg())], &["old", "new"]),
            run: file_diff,
        },
        ToolDef {
            name: "file_dump",
            tier: FILE,
            about: "Dump one region of a file: hex with offsets, or the decoded fields.",
            schema: || props(
                vec![
                    ("path", path_arg()),
                    ("region", st("A region key of the spec (an unknown name lists the keys).")),
                    ("decoded", bo("Return the decoded fields of the region instead of the bytes.")),
                ],
                &["path", "region"],
            ),
            run: file_dump,
        },
        ToolDef {
            name: "channels_get",
            tier: FILE,
            about: "The memory channels (or PMS entries) of a file as radio-document entries; all, or the given slots.",
            schema: || props(
                vec![("path", path_arg()), ("list", list_arg()), ("slots", list_of("integer", "Slots to return (default: all entries)."))],
                &["path"],
            ),
            run: channels_get,
        },
        ToolDef {
            name: "channels_set",
            tier: FILE_OUT,
            about: "Set fields of one memory channel and write the result as a NEW file (the input is the template, the result is built and checked, a failed check writes nothing). A slot without an entry gets a new channel made of the spec's defaults. Never touches a radio.",
            schema: || props(
                vec![
                    ("path", path_arg()),
                    ("output", output_arg()),
                    ("slot", int("Slot of the channel.")),
                    ("fields", object("Fields to set, as in channels_get (nested objects merge; only existing fields can be set).")),
                    ("list", list_arg()),
                    ("force", bo(FORCE)),
                ],
                &["path", "output", "slot", "fields"],
            ),
            run: channels_set,
        },
        ToolDef {
            name: "channels_delete",
            tier: FILE_OUT,
            about: "Remove memory channels and write the result as a NEW file (built and checked; a failed check writes nothing). Never touches a radio.",
            schema: || props(
                vec![
                    ("path", path_arg()),
                    ("output", output_arg()),
                    ("slots", list_of("integer", "Slots to remove (each must have an entry).")),
                    ("list", list_arg()),
                    ("force", bo(FORCE)),
                ],
                &["path", "output", "slots"],
            ),
            run: channels_delete,
        },
        ToolDef {
            name: "settings_get",
            tier: FILE,
            about: "The settings of a file, or one setting by dotted path below `settings` (for example `apo` on an FT-3185, `radio_setting.mode_ssb.lcut_freq` on an FTX-1 RT or MENU file).",
            schema: || props(vec![("path", path_arg()), ("setting", st("Dotted path of a setting or group (default: all settings)."))], &["path"]),
            run: settings_get,
        },
        ToolDef {
            name: "settings_set",
            tier: FILE_OUT,
            about: "Set one setting and write the result as a NEW file (built and checked; a failed check writes nothing). Never touches a radio.",
            schema: || props(
                vec![
                    ("path", path_arg()),
                    ("output", output_arg()),
                    ("setting", st("Dotted path of the setting (see settings_get).")),
                    ("value", anything("New value, of the same JSON kind as the old one (an enum setting takes its name).")),
                    ("force", bo(FORCE)),
                ],
                &["path", "output", "setting", "value"],
            ),
            run: settings_set,
        },
        ToolDef {
            name: "convert",
            tier: FILE_OUT,
            about: "Convert a radio document between the FTX-1 and the FT-3185 into a new document, or with `to` into a new file.",
            schema: || props(
                vec![
                    ("document", st("Path of the radio document (JSON).")),
                    ("to_radio", en("Target radio.", &["FTX-1", "FT-3185"])),
                    ("output", output_arg()),
                    ("template", st("Path of a file or document of the target radio (the base the converted channels go into).")),
                    ("to", st("Write a file of this format (as file_import `to`) instead of the converted document.")),
                    ("region", st("With `to` and an FT-3185 file: USA, Asia or Europe.")),
                    ("force", bo(FORCE)),
                    ("ignore_check_errors", bo(IGNORE)),
                ],
                &["document", "to_radio", "output"],
            ),
            run: convert,
        },
        // ---- lookup ----
        ToolDef {
            name: "dict_lookup",
            tier: LOOKUP,
            about: "Entries of the embedded spec by key (field key, menu item key such as 01-01-01 or apo, CAT command code, enum, check code, ...).",
            schema: || props(vec![("key", st("The key; case does not matter.")), ("limit", int("At most this many entries (default 20)."))], &["key"]),
            run: dict_lookup,
        },
        ToolDef {
            name: "dict_search",
            tier: LOOKUP,
            about: "Search the embedded spec for entries whose key, name or documentation contain all the words.",
            schema: || props(vec![("query", st("Words to find.")), ("limit", int("At most this many hits (default 20)."))], &["query"]),
            run: dict_search,
        },
        ToolDef {
            name: "cat_describe",
            tier: LOOKUP,
            about: "Describe a CAT command (code such as FA, or a frame such as FA014250000;): its dictionary entry and, for a frame, what the read gate and the write gate say about it. Nothing is sent.",
            schema: || props(vec![("command", st("Command code or frame.")), ("radio", en(RADIO_NAME, &["FTX-1", "FT-3185"]))], &["command"]),
            run: cat_describe,
        },
        ToolDef {
            name: "tones",
            tier: LOOKUP,
            about: "The CTCSS tones, DCS codes and tone/squelch mode names of the spec.",
            schema: || props(vec![("radio", en(RADIO_NAME, &["FTX-1", "FT-3185"]))], &[]),
            run: tones,
        },
        ToolDef {
            name: "spec_version",
            tier: LOOKUP,
            about: "The version and date of the embedded spec.",
            schema: || props(vec![], &[]),
            run: spec_version,
        },
        // ---- radio, read path only ----
        ToolDef {
            name: "radio_list_ports",
            tier: RADIO,
            about: "List the serial ports with their class (candidate, interface_unknown, not_programming, other) and why. Opens nothing.",
            schema: || props(vec![], &[]),
            run: radio_list_ports,
        },
        ToolDef {
            name: "radio_identify",
            tier: RADIO,
            about: "Identify the FTX-1 on a port (identity reads only). Without `port`, every FTX-1 candidate port is probed this way (FT-3185 ports are listed, not probed).",
            schema: || props(vec![("port", st("Serial port of the radio.")), ("baud", st(BAUD))], &[]),
            run: radio_identify,
        },
        ToolDef {
            name: "radio_read",
            tier: RADIO,
            about: "Read the radio image (read allowlist only) and write it to a new file (`output`) or return it as base64 (`base64`). The image is the raw radio image, not an ADMS-19 or RT Systems container.",
            schema: || props(
                vec![
                    ("port", st(PORT)),
                    ("radio", en(RADIO_NAME, &["ftx1", "ft3185"])),
                    ("output", st("Path of the NEW file for the image.")),
                    ("base64", bo("Return the image as base64 in the result instead of writing a file.")),
                    ("plan", en("FTX-1 read plan: rt the whole image (default), adms only the regions the ADMS-19 reads, none no image.", &["rt", "adms", "none"])),
                    ("baud", st(BAUD)),
                    ("opt_in", list_of("string", "Optional reads to open (FTX-1): cat_settings, p105.")),
                    ("ex", list_of("string", "EX items (PP-QQ-RR) to read after the image (FTX-1).")),
                    ("capture", st("Path of a NEW file for the transcript of every frame.")),
                    ("force", bo("Overwrite an existing output or capture file.")),
                ],
                &["port"],
            ),
            run: radio_read,
        },
        ToolDef {
            name: "radio_get_setting",
            tier: RADIO,
            about: "Read one setting from the radio. FTX-1: one EX read of the item (a narrow read; the answer is decoded by the item's value rule). FT-3185: the clone image is read, then decoded.",
            schema: || props(
                vec![
                    ("port", st(PORT)),
                    ("setting", st("Dotted path of the setting below `settings` (see settings_get, dict_search).")),
                    ("radio", en(RADIO_NAME, &["ftx1", "ft3185"])),
                    ("baud", st(BAUD)),
                ],
                &["port", "setting"],
            ),
            run: radio_get_setting,
        },
        ToolDef {
            name: "radio_get_channel",
            tier: RADIO,
            about: "Read one memory channel from the radio: the image is read (the whole image; the spec has no narrower read of the channel block that is covered by a conformance transcript), then the channel is decoded.",
            schema: || props(
                vec![
                    ("port", st(PORT)),
                    ("slot", int("Slot of the channel.")),
                    ("list", list_arg()),
                    ("radio", en(RADIO_NAME, &["ftx1", "ft3185"])),
                    ("baud", st(BAUD)),
                ],
                &["port", "slot"],
            ),
            run: radio_get_channel,
        },
    ]
}

/// The tools a server registers: the read-only table, and with the write tier the three write tools.
fn table(write: bool) -> Vec<ToolDef> {
    let mut all = tools();
    if write {
        all.extend(write_tier::tools());
    }
    all
}

/// The name, the tier-prefixed description and the input schema of every tool, as MCP lists them.
fn listed(write: bool) -> Vec<Tool> {
    table(write)
        .into_iter()
        .map(|t| {
            let schema = match (t.schema)() {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            Tool::new(t.name, format!("[{}] {}", t.tier, t.about), schema)
        })
        .collect()
}

// ---- argument validation ---------------------------------------------------------------------------------------------

fn type_ok(v: &Value, ty: &str) -> bool {
    match ty {
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "integer" => v.is_i64() || v.is_u64(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        _ => true,
    }
}

/// Check `args` against the input schema of a tool: no unknown argument, every required one present, each of the
/// declared type (and enum member, and list item type).
fn validate(schema: &Value, args: &Args) -> Result<(), String> {
    let empty = Map::new();
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for key in args.keys() {
        if !properties.contains_key(key) {
            let known: Vec<&str> = properties.keys().map(String::as_str).collect();
            return Err(format!(
                "unknown argument `{key}`; the arguments are: {}",
                if known.is_empty() {
                    "none".into()
                } else {
                    known.join(", ")
                }
            ));
        }
    }
    for required in schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !args.contains_key(required) {
            return Err(format!("missing argument `{required}`"));
        }
    }
    for (key, value) in args {
        let spec = &properties[key];
        if let Some(ty) = spec.get("type").and_then(Value::as_str) {
            if !type_ok(value, ty) {
                return Err(format!("argument `{key}` must be of type {ty}"));
            }
            if let (Some(item), Some(items)) = (
                spec.pointer("/items/type").and_then(Value::as_str),
                value.as_array(),
            ) {
                if !items.iter().all(|i| type_ok(i, item)) {
                    return Err(format!("argument `{key}` must be a list of {item}"));
                }
            }
        }
        if let Some(allowed) = spec.get("enum").and_then(Value::as_array) {
            if !allowed.contains(value) {
                let names: Vec<&str> = allowed.iter().filter_map(Value::as_str).collect();
                return Err(format!(
                    "argument `{key}` must be one of: {}",
                    names.join(", ")
                ));
            }
        }
    }
    Ok(())
}

fn opt_s<'a>(a: &'a Args, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str)
}
fn req_s<'a>(a: &'a Args, k: &str) -> Result<&'a str, String> {
    opt_s(a, k).ok_or_else(|| format!("missing argument `{k}`"))
}
fn flag(a: &Args, k: &str) -> bool {
    a.get(k).and_then(Value::as_bool).unwrap_or(false)
}
fn strings(a: &Args, k: &str) -> Vec<String> {
    a.get(k)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}
fn limit(a: &Args) -> usize {
    a.get("limit")
        .and_then(Value::as_u64)
        .map_or(20, |n| usize::try_from(n).unwrap_or(200).clamp(1, 200))
}

// ---- running the command-line tool in process -----------------------------------------------------------------------

/// What one run of a `jayt` command printed.
struct Ran {
    code: u8,
    out: String,
    err: String,
}

/// The state of a server: the test-only flags (`--test-ports`, `--test-transcript`) every nested command gets, so the
/// radio tools can be driven over the simulated transport in test builds. Empty in a release build.
#[derive(Clone, Default)]
struct Ctx {
    test_args: Vec<String>,
    /// The write tier: present only when the server was started with `--allow-write --backup-dir`.
    write: Option<Arc<write_tier::WriteTier>>,
}

impl Ctx {
    fn cli(&self, args: &[String]) -> Ran {
        let mut argv = vec!["jayt".to_owned()];
        argv.extend(self.test_args.iter().cloned());
        argv.push("--json".into());
        argv.extend(args.iter().cloned());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = crate::run_nested(&argv, &mut out, &mut err);
        Ran {
            code,
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::from_utf8_lossy(&err).into_owned(),
        }
    }
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_owned()).collect()
}

/// stdout of a command as JSON: one value, several lines as a list, else the text.
fn parse_out(out: &str) -> Value {
    let text = out.trim();
    if text.is_empty() {
        return Value::Null;
    }
    if let Ok(v) = serde_json::from_str(text) {
        return v;
    }
    let lines: Result<Vec<Value>, _> = text.lines().map(serde_json::from_str).collect();
    lines.map_or_else(|_| Value::String(text.to_owned()), Value::Array)
}

/// The result of a command whose exit code is one of `ok`: its JSON (with `stderr` added when it said something); any
/// other exit code is a tool error carrying the text of the command.
fn finish(ran: &Ran, ok: &[u8]) -> Result<Value, String> {
    if !ok.contains(&ran.code) {
        let text = if ran.err.trim().is_empty() {
            &ran.out
        } else {
            &ran.err
        };
        let text = text.trim();
        return Err(if text.is_empty() {
            format!("the command failed (exit code {})", ran.code)
        } else {
            text.to_owned()
        });
    }
    let mut v = parse_out(&ran.out);
    if let (Some(m), false) = (v.as_object_mut(), ran.err.trim().is_empty()) {
        m.insert("stderr".into(), ran.err.trim().into());
    }
    Ok(v)
}

/// An output path that may be written: not a directory, and not an existing file unless `force`.
fn new_output(path: &str, force: bool) -> Result<PathBuf, String> {
    let p = PathBuf::from(path);
    if p.is_dir() {
        return Err(format!("{path}: is a directory"));
    }
    if p.exists() && !force {
        return Err(format!(
            "{path}: exists already; pass force: true to overwrite it"
        ));
    }
    Ok(p)
}

/// A scratch directory that is removed when it goes out of scope.
struct Scratch(PathBuf);

impl Scratch {
    /// A new, empty directory that only this user can enter (a name that exists already is never reused).
    fn new() -> Result<Scratch, String> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let builder = {
            #[cfg(unix)]
            let builder = {
                let mut b = std::fs::DirBuilder::new();
                std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
                b
            };
            #[cfg(not(unix))]
            let builder = std::fs::DirBuilder::new();
            builder
        };
        for _ in 0..100 {
            let dir = std::env::temp_dir().join(format!(
                "jayt-mcp-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match builder.create(&dir) {
                Ok(()) => return Ok(Scratch(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("{}: {e}", dir.display())),
            }
        }
        Err("no free scratch directory name".to_owned())
    }
    fn file(&self, name: &str) -> String {
        self.0.join(name).display().to_string()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- file tools -------------------------------------------------------------------------------------------------------

fn file_detect(c: &Ctx, a: &Args) -> Result<Value, String> {
    finish(&c.cli(&argv(&["detect", req_s(a, "path")?])), &[OK])
}

fn file_check(c: &Ctx, a: &Args) -> Result<Value, String> {
    let mut args = argv(&["check", req_s(a, "path")?]);
    if flag(a, "strict") {
        args.push("--strict".into());
    }
    let ran = c.cli(&args);
    let mut v = finish(&ran, &[OK, FAILED])?;
    if let Some(m) = v.as_object_mut() {
        m.insert("ok".into(), (ran.code == OK).into());
    }
    Ok(v)
}

fn file_info(c: &Ctx, a: &Args) -> Result<Value, String> {
    finish(&c.cli(&argv(&["info", req_s(a, "path")?])), &[OK])
}

fn file_export(c: &Ctx, a: &Args) -> Result<Value, String> {
    let mut args = argv(&["export", req_s(a, "path")?]);
    let yaml = match opt_s(a, "format") {
        None | Some("json") => false,
        Some("yaml") => true,
        Some(other) => return Err(format!("`format` must be json or yaml, not `{other}`")),
    };
    if yaml {
        args.extend(["--format".into(), "yaml".into()]);
    }
    if flag(a, "lossless") {
        args.push("--lossless".into());
    }
    if let Some(country) = opt_s(a, "country") {
        args.extend(["--country".into(), country.to_owned()]);
    }
    let Some(output) = opt_s(a, "output") else {
        if yaml {
            // the document as YAML text, not parsed as JSON
            let ran = c.cli(&args);
            return finish(&ran, &[OK]).map(|_| json!({"format": "yaml", "text": ran.out}));
        }
        return finish(&c.cli(&args), &[OK]);
    };
    new_output(output, flag(a, "force"))?;
    args.extend(["-o".into(), output.to_owned()]);
    finish(&c.cli(&args), &[OK])?;
    written(output)
}

fn written(output: &str) -> Result<Value, String> {
    let bytes = std::fs::metadata(output)
        .map_err(|e| format!("{output}: {e}"))?
        .len();
    Ok(json!({"output": output, "bytes": bytes}))
}

fn file_import(c: &Ctx, a: &Args) -> Result<Value, String> {
    let output = req_s(a, "output")?;
    new_output(output, flag(a, "force"))?;
    let mut args = argv(&["import", req_s(a, "document")?, "-o", output]);
    for (key, option) in [
        ("to", "--to"),
        ("template", "--template"),
        ("country", "--country"),
        ("region", "--region"),
    ] {
        if let Some(v) = opt_s(a, key) {
            args.extend([option.into(), v.to_owned()]);
        }
    }
    if flag(a, "ignore_check_errors") {
        args.push("--force".into());
    }
    finish(&c.cli(&args), &[OK])
}

fn file_diff(c: &Ctx, a: &Args) -> Result<Value, String> {
    finish(
        &c.cli(&argv(&["diff", req_s(a, "old")?, req_s(a, "new")?])),
        &[OK, FAILED],
    )
}

fn file_dump(c: &Ctx, a: &Args) -> Result<Value, String> {
    let mut args = argv(&["dump", req_s(a, "path")?, req_s(a, "region")?]);
    if flag(a, "decoded") {
        args.push("--decoded".into());
    }
    finish(&c.cli(&args), &[OK])
}

fn convert(c: &Ctx, a: &Args) -> Result<Value, String> {
    let output = req_s(a, "output")?;
    new_output(output, flag(a, "force"))?;
    let mut args = argv(&[
        "convert",
        req_s(a, "document")?,
        "--to-radio",
        req_s(a, "to_radio")?,
        "-o",
        output,
    ]);
    for (key, option) in [
        ("template", "--template"),
        ("to", "--to"),
        ("region", "--region"),
    ] {
        if let Some(v) = opt_s(a, key) {
            args.extend([option.into(), v.to_owned()]);
        }
    }
    if flag(a, "ignore_check_errors") {
        args.push("--force".into());
    }
    finish(&c.cli(&args), &[OK])
}

// ---- documents: channels and settings --------------------------------------------------------------------------------

fn read_file(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

/// The plain radio document of a file.
fn load_document(path: &str) -> Result<Value, String> {
    let bytes = read_file(path)?;
    document_of(&bytes, ExportMode::Plain).map_err(|e| format!("{path}: {e}"))
}

/// The document of a file; a radio document (JSON or YAML, recognised by content) is its own document.
fn document_of(bytes: &[u8], mode: ExportMode) -> Result<Value, jayt_core::Error> {
    if let Some(doc) = jayt_core::yaml::sniff_document(bytes) {
        return doc;
    }
    jayt_core::parse(bytes)?.export(ExportOptions {
        mode,
        country: None,
    })
}

fn list_name(a: &Args) -> &str {
    opt_s(a, "list").unwrap_or("channels")
}

fn slots_of(a: &Args, key: &str) -> Vec<i64> {
    a.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect()
}

fn channels_get(_: &Ctx, a: &Args) -> Result<Value, String> {
    let path = req_s(a, "path")?;
    let doc = load_document(path)?;
    let slots = a.contains_key("slots").then(|| slots_of(a, "slots"));
    let entries = jayt_core::edit::channels_get(&doc, list_name(a), slots.as_deref())
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(
        json!({"radio": doc["radio"], "list": list_name(a), "count": entries.len(), "entries": entries}),
    )
}

fn settings_get(_: &Ctx, a: &Args) -> Result<Value, String> {
    let path = req_s(a, "path")?;
    let doc = load_document(path)?;
    let value = jayt_core::edit::settings_get(&doc, opt_s(a, "setting"))
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(json!({"radio": doc["radio"], "setting": opt_s(a, "setting"), "value": value}))
}

/// Edit the lossless document of `path` with `edit`, build the file from it (the input file is the template), check the
/// result (R10) and write it to the NEW file `output`. A result with check errors is not written. The edit returns
/// what to report. Nothing here talks to a radio.
fn edit_file(
    path: &str,
    output: &str,
    force: bool,
    edit: impl FnOnce(&mut Value) -> Result<Value, jayt_core::Error>,
) -> Result<Value, String> {
    let bytes = read_file(path)?;
    let at = |e: jayt_core::Error| format!("{path}: {e}");
    let mut doc = document_of(&bytes, ExportMode::Lossless).map_err(at)?;
    let target = new_output(output, force)?;
    if same_file(Path::new(path), &target) {
        return Err(format!(
            "{output}: is the input file; give a new output path"
        ));
    }
    let mut report = edit(&mut doc).map_err(at)?;
    let (built, notes) = jayt_core::import_with_notes(
        &doc,
        ImportOptions {
            to: None,
            template: Some(bytes),
            country: None,
            region: None,
        },
    )
    .map_err(|e| format!("the edited document could not be built: {e}"))?;
    let checked = jayt_core::check_report(&built)
        .map_err(|e| format!("the built file could not be checked, nothing was written: {e}"))?;
    if checked.errors() > 0 {
        let lines: Vec<String> = checked
            .findings
            .iter()
            .filter(|f| f.severity == jayt_core::Severity::Error)
            .map(|f| format!("{} [{}] in {}: {}", f.code, f.rule, f.region, f.message))
            .collect();
        return Err(format!(
            "the built file has {} check error(s), nothing was written:\n{}",
            checked.errors(),
            lines.join("\n")
        ));
    }
    std::fs::write(&target, &built).map_err(|e| format!("{output}: {e}"))?;
    if let Some(m) = report.as_object_mut() {
        m.insert("output".into(), output.into());
        m.insert("bytes".into(), built.len().into());
        m.insert("errors".into(), 0.into());
        m.insert("warnings".into(), checked.warnings().into());
        m.insert("notes".into(), json!(notes));
    }
    Ok(report)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn channels_set(_: &Ctx, a: &Args) -> Result<Value, String> {
    let slot = a
        .get("slot")
        .and_then(Value::as_i64)
        .ok_or("`slot` must be an integer")?;
    let fields = a
        .get("fields")
        .and_then(Value::as_object)
        .ok_or("`fields` must be an object")?;
    let list = list_name(a);
    edit_file(
        req_s(a, "path")?,
        req_s(a, "output")?,
        flag(a, "force"),
        |doc| {
            let o = jayt_core::edit::channels_set(doc, list, slot, fields)?;
            Ok(json!({"list": list, "slot": slot, "created": o.created, "changed": o.changed}))
        },
    )
}

fn channels_delete(_: &Ctx, a: &Args) -> Result<Value, String> {
    let slots = slots_of(a, "slots");
    let list = list_name(a);
    edit_file(
        req_s(a, "path")?,
        req_s(a, "output")?,
        flag(a, "force"),
        |doc| {
            let gone = jayt_core::edit::channels_delete(doc, list, &slots)?;
            Ok(json!({"list": list, "removed": gone.len(), "slots": slots}))
        },
    )
}

fn settings_set(_: &Ctx, a: &Args) -> Result<Value, String> {
    let setting = req_s(a, "setting")?;
    let value = a.get("value").ok_or("missing argument `value`")?;
    edit_file(
        req_s(a, "path")?,
        req_s(a, "output")?,
        flag(a, "force"),
        |doc| {
            let old = jayt_core::edit::settings_set(doc, setting, value)?;
            Ok(json!({"setting": setting, "old": old, "new": value}))
        },
    )
}

// ---- lookup tools ----------------------------------------------------------------------------------------------------

fn core_err(e: jayt_core::Error) -> String {
    e.to_string()
}

fn dict_lookup(_: &Ctx, a: &Args) -> Result<Value, String> {
    let hits = jayt_core::lookup::dict_lookup(req_s(a, "key")?, limit(a)).map_err(core_err)?;
    Ok(json!({"count": hits.len(), "entries": hits}))
}

fn dict_search(_: &Ctx, a: &Args) -> Result<Value, String> {
    let s = jayt_core::lookup::dict_search(req_s(a, "query")?, limit(a)).map_err(core_err)?;
    Ok(json!({"total": s.total, "shown": s.hits.len(), "hits": s.hits}))
}

fn cat_describe(_: &Ctx, a: &Args) -> Result<Value, String> {
    jayt_core::lookup::cat_describe(req_s(a, "command")?, opt_s(a, "radio").unwrap_or("FTX-1"))
        .map_err(core_err)
}

fn tones(_: &Ctx, a: &Args) -> Result<Value, String> {
    jayt_core::lookup::tones(opt_s(a, "radio")).map_err(core_err)
}

fn spec_version(_: &Ctx, _: &Args) -> Result<Value, String> {
    jayt_core::lookup::spec_version().map_err(core_err)
}

// ---- radio tools (read path only) --------------------------------------------------------------------------------------

fn radio_list_ports(c: &Ctx, _: &Args) -> Result<Value, String> {
    finish(&c.cli(&argv(&["ports"])), &[OK])
}

fn radio_identify(c: &Ctx, a: &Args) -> Result<Value, String> {
    let mut args = argv(&["identify"]);
    if let Some(port) = opt_s(a, "port") {
        args.extend(["--port".into(), port.to_owned()]);
    }
    if let Some(baud) = opt_s(a, "baud") {
        args.extend(["--baud".into(), baud.to_owned()]);
    }
    finish(&c.cli(&args), &[OK])
}

fn read_args(a: &Args, output: &str) -> Vec<String> {
    let mut args = argv(&["read", "--port", req_s(a, "port").unwrap_or_default()]);
    for (key, option) in [("radio", "--radio"), ("plan", "--plan"), ("baud", "--baud")] {
        if let Some(v) = opt_s(a, key) {
            args.extend([option.into(), v.to_owned()]);
        }
    }
    for o in strings(a, "opt_in") {
        args.extend(["--opt-in".into(), o]);
    }
    for k in strings(a, "ex") {
        args.extend(["--ex".into(), k]);
    }
    if let Some(c) = opt_s(a, "capture") {
        args.extend(["--capture".into(), c.to_owned()]);
    }
    if flag(a, "force") {
        args.push("--force".into());
    }
    if !output.is_empty() {
        args.extend(["-o".into(), output.to_owned()]);
    }
    args
}

fn radio_read(c: &Ctx, a: &Args) -> Result<Value, String> {
    let wants_image = opt_s(a, "plan") != Some("none");
    let output = opt_s(a, "output");
    let as_base64 = flag(a, "base64");
    if wants_image && output.is_some() == as_base64 {
        return Err(
            "give exactly one of `output` (a path for the new image file) and `base64: true`"
                .into(),
        );
    }
    if !wants_image && (output.is_some() || as_base64) {
        return Err("the plan `none` reads no image; `output` and `base64` do not apply".into());
    }
    if let Some(path) = output {
        // the command refuses an existing file unless --force; the check here gives the tool's own words
        new_output(path, flag(a, "force"))?;
        return finish(&c.cli(&read_args(a, path)), &[OK]);
    }
    if !as_base64 {
        return finish(&c.cli(&read_args(a, "")), &[OK]);
    }
    let scratch = Scratch::new()?;
    let image = scratch.file("image.bin");
    let mut v = finish(&c.cli(&read_args(a, &image)), &[OK])?;
    let bytes = read_file(&image)?;
    if let Some(m) = v.as_object_mut() {
        m.insert(
            "image_base64".into(),
            base64::engine::general_purpose::STANDARD
                .encode(bytes)
                .into(),
        );
        if let Some(i) = m.get_mut("image").and_then(Value::as_object_mut) {
            i.insert("path".into(), "base64".into());
        }
    }
    Ok(v)
}

/// Read the whole image of the radio on `port` into memory (a scratch file the command writes, then removed).
fn read_image(c: &Ctx, a: &Args, radio: &str) -> Result<Vec<u8>, String> {
    let scratch = Scratch::new()?;
    let image = scratch.file("image.bin");
    let mut args = argv(&["read", "--port", req_s(a, "port")?, "--radio", radio]);
    if let Some(baud) = opt_s(a, "baud") {
        args.extend(["--baud".into(), baud.to_owned()]);
    }
    args.extend(["-o".into(), image.clone()]);
    finish(&c.cli(&args), &[OK])?;
    read_file(&image)
}

fn radio_get_setting(c: &Ctx, a: &Args) -> Result<Value, String> {
    let setting = req_s(a, "setting")?;
    let radio = opt_s(a, "radio").unwrap_or("ftx1");
    if radio == "ft3185" {
        let bytes = read_image(c, a, radio)?;
        let doc = document_of(&bytes, ExportMode::Plain).map_err(core_err)?;
        let value = jayt_core::edit::settings_get(&doc, Some(setting)).map_err(core_err)?;
        return Ok(
            json!({"radio": "FT-3185", "setting": setting, "value": value, "read": "clone image"}),
        );
    }
    let Some((item, key)) = jayt_core::menu::ftx1_ex_item(setting).map_err(core_err)? else {
        return Err(format!(
            "no FTX-1 menu item has the document key settings.{setting}; dict_search finds items by name"
        ));
    };
    let mut args = argv(&[
        "read",
        "--port",
        req_s(a, "port")?,
        "--plan",
        "none",
        "--ex",
        &key,
    ]);
    if let Some(baud) = opt_s(a, "baud") {
        args.extend(["--baud".into(), baud.to_owned()]);
    }
    let v = finish(&c.cli(&args), &[OK])?;
    let answer = v
        .pointer("/details/ex")
        .and_then(|ex| ex.get(&key))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the radio gave no answer to the EX read of {key}"))?;
    let decoded = jayt_core::menu::ex_decode(item, answer.as_bytes());
    Ok(json!({
        "radio": "FTX-1",
        "setting": setting,
        "name": item.get("name"),
        "ex_key": key,
        "answer": answer,
        "value": decoded,
        "read": "EX read",
    }))
}

fn radio_get_channel(c: &Ctx, a: &Args) -> Result<Value, String> {
    let slot = a
        .get("slot")
        .and_then(Value::as_i64)
        .ok_or("`slot` must be an integer")?;
    let radio = opt_s(a, "radio").unwrap_or("ftx1");
    let bytes = read_image(c, a, radio)?;
    let doc = document_of(&bytes, ExportMode::Plain).map_err(core_err)?;
    let mut entries =
        jayt_core::edit::channels_get(&doc, list_name(a), Some(&[slot])).map_err(core_err)?;
    Ok(
        json!({"radio": doc["radio"], "list": list_name(a), "slot": slot, "entry": entries.remove(0)}),
    )
}

// ---- the server ------------------------------------------------------------------------------------------------------

#[derive(Clone)]
struct Server {
    ctx: Arc<Ctx>,
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let text = if self.ctx.write.is_some() {
            "jayt: Yaesu FTX-1 and FT-3185 codeplug files and radios. This server has the write tier: radio_write_plan \
             (a dry run that returns a single-use plan token), radio_write (needs that token) and radio_set_setting \
             (an EX item, plan then token). A live write goes to the real serial port of the plan (FTX-1 and FT-3185), after a full backup read. Tools \
             that change a document write a new file and refuse to overwrite one unless force is true. Every \
             description starts with its tier."
        } else {
            "jayt: Yaesu FTX-1 and FT-3185 codeplug files and radios. This server is read-only: it has file, lookup \
             and radio-read tools and no tool that writes to a radio. Tools that change a document write a new file \
             and refuse to overwrite one unless force is true. Every description starts with its tier."
        };
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("jayt", env!("CARGO_PKG_VERSION")))
            .with_instructions(text)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(listed(
            self.ctx.write.is_some(),
        )))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let Some(tool) = table(self.ctx.write.is_some())
            .into_iter()
            .find(|t| t.name == request.name)
        else {
            return Err(McpError::invalid_params(
                format!("unknown tool {:?}", request.name),
                None,
            ));
        };
        let ctx = self.ctx.clone();
        let args = request.arguments.unwrap_or_default();
        let result = tokio::task::spawn_blocking(move || {
            validate(&(tool.schema)(), &args)?;
            (tool.run)(&ctx, &args)
        })
        .await
        .unwrap_or_else(|e| Err(format!("the tool stopped: {e}")));
        Ok(CallToolResponse::Complete(match result {
            Ok(v) => CallToolResult::success(vec![ContentBlock::text(v.to_string())]),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
        }))
    }
}

/// Serve MCP on stdin and stdout until the client closes them. `test_args` are the test-only global options of the
/// command line (empty in a release build) that every nested command gets. `write_backup_dir` is the backup directory
/// of the write tier (`--allow-write --backup-dir`, already checked); `None` serves the read-only tier.
pub fn serve(test_args: Vec<String>, write_backup_dir: Option<PathBuf>) -> u8 {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("jayt mcp: {e}");
            return FAILED;
        }
    };
    let server = Server {
        ctx: Arc::new(Ctx {
            test_args,
            write: write_backup_dir.map(|d| Arc::new(write_tier::WriteTier::new(d))),
        }),
    };
    runtime.block_on(async {
        match server.serve(stdio()).await {
            Ok(running) => {
                let _ = running.waiting().await;
                OK
            }
            Err(e) => {
                eprintln!("jayt mcp: {e}");
                FAILED
            }
        }
    })
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
