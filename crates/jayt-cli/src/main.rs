//! `jayt`: the command-line tool (R11). `detect` works; the other subcommands are declared and report that they are not
//! implemented yet (exit code 2).

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Exit code of a successful run.
const OK: u8 = 0;
/// Exit code when a file was not recognised or could not be read.
const FAILED: u8 = 1;
/// Exit code for usage errors and subcommands that do not exist yet.
const NOT_IMPLEMENTED: u8 = 2;

#[derive(Debug, Parser)]
#[command(
    name = "jayt",
    version,
    about = "Just a Yaesu tool: FTX-1 and FT-3185 codeplug files and radio protocols"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Identify the format of files by content (never by extension).
    Detect {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Print one JSON object per file instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Check files against the rules of the spec.
    Check {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Treat warnings as errors.
        #[arg(long)]
        strict: bool,
    },
    /// Show the facts of a file.
    Info { file: PathBuf },
    /// Dump one region of a file.
    Dump { file: PathBuf, region: String },
    /// Compare two files: named differences first, byte ranges for the rest.
    Diff { old: PathBuf, new: PathBuf },
    /// Export a file as a radio document (JSON or YAML).
    Export { file: PathBuf },
    /// Build a file from a radio document.
    Import { document: PathBuf },
    /// Read a radio (allowlist only) and write a backup file.
    Read,
    /// Write a radio (dry run by default).
    Write,
    /// Decode captured traffic.
    Capture {
        #[command(subcommand)]
        action: CaptureAction,
    },
    /// Run the local MCP server.
    Mcp,
}

#[derive(Debug, Subcommand)]
enum CaptureAction {
    /// Decode a pcap or pcapng capture into frames.
    Decode { file: PathBuf },
}

impl Command {
    fn name(&self) -> &'static str {
        match self {
            Command::Detect { .. } => "detect",
            Command::Check { .. } => "check",
            Command::Info { .. } => "info",
            Command::Dump { .. } => "dump",
            Command::Diff { .. } => "diff",
            Command::Export { .. } => "export",
            Command::Import { .. } => "import",
            Command::Read => "read",
            Command::Write => "write",
            Command::Capture { .. } => "capture decode",
            Command::Mcp => "mcp",
        }
    }
}

/// Run the CLI on `args` (first element is the program name); text goes to `out`, diagnostics to `err`.
fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let cli = match Cli::try_parse_from(args) {
        Ok(c) => c,
        Err(e) => {
            // --help and --version print to stdout and succeed; usage errors go to stderr with code 2
            let code = if e.use_stderr() { NOT_IMPLEMENTED } else { OK };
            let target: &mut dyn Write = if e.use_stderr() { err } else { out };
            let _ = write!(target, "{e}");
            return code;
        }
    };
    match cli.command {
        Command::Detect { files, json } => detect(&files, json, out, err),
        other => {
            let _ = writeln!(err, "jayt {}: not implemented yet", other.name());
            NOT_IMPLEMENTED
        }
    }
}

fn detect(files: &[PathBuf], json: bool, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let mut code = OK;
    for path in files {
        let shown = path.display();
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                let _ = writeln!(err, "{shown}: {e}");
                code = FAILED;
                continue;
            }
        };
        match jayt_core::detect(&bytes) {
            Ok(d) if json => {
                let mut v = serde_json::to_value(&d).unwrap_or(serde_json::Value::Null);
                v["file"] = serde_json::Value::String(shown.to_string());
                let _ = writeln!(out, "{v}");
            }
            Ok(d) => {
                let mut line = format!(
                    "{shown}: {} ({}), layout {}, {} bytes",
                    d.format, d.radio, d.layout, d.size
                );
                if let Some(s) = &d.image_state {
                    line.push_str(&format!(", image state {s}"));
                }
                if let Some(k) = &d.sd_kind {
                    line.push_str(&format!(", kind {k}"));
                }
                let _ = writeln!(out, "{line}");
                for n in &d.notes {
                    let _ = writeln!(out, "  note: {n}");
                }
            }
            Err(e) => {
                let _ = writeln!(err, "{shown}: {e}");
                code = FAILED;
            }
        }
    }
    code
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (mut out, mut err) = (std::io::stdout().lock(), std::io::stderr().lock());
    ExitCode::from(run(&args, &mut out, &mut err))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(args: &[&str]) -> (u8, String, String) {
        let args: Vec<String> = std::iter::once("jayt")
            .chain(args.iter().copied())
            .map(String::from)
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&args, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    fn temp(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jayt-cli-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn every_unimplemented_subcommand_exits_2() {
        for args in [
            &["check", "f"][..],
            &["info", "f"],
            &["dump", "f", "r"],
            &["diff", "a", "b"],
            &["export", "f"],
            &["import", "d"],
            &["read"],
            &["write"],
            &["capture", "decode", "f"],
            &["mcp"],
        ] {
            let (code, out, err) = run_args(args);
            assert_eq!(code, 2, "{args:?}");
            assert!(out.is_empty());
            assert!(err.contains("not implemented yet"), "{err}");
        }
    }

    #[test]
    fn usage_errors_exit_2_help_exits_0() {
        let (code, _, err) = run_args(&[]);
        assert_eq!(code, 2);
        assert!(err.contains("Usage"));
        let (code, out, _) = run_args(&["--help"]);
        assert_eq!(code, 0);
        assert!(out.contains("detect"));
    }

    #[test]
    fn detect_prints_format_and_layout() {
        let mut v = vec![0u8; 6356];
        v[..6].copy_from_slice(b"AH087N");
        let p = temp("image.whatever", &v);
        let (code, out, err) = run_args(&["detect", p.to_str().unwrap()]);
        assert_eq!(code, 0, "{err}");
        assert!(
            out.contains("ft3185_image (FT-3185), layout image, 6356 bytes"),
            "{out}"
        );
        let (code, out, _) = run_args(&["detect", "--json", p.to_str().unwrap()]);
        assert_eq!(code, 0);
        let j: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(j["format"], "ft3185_image");
        assert_eq!(j["file"], p.to_str().unwrap());
    }

    #[test]
    fn detect_prints_state_kind_and_notes() {
        let mut rt = vec![0u8; 74113];
        rt[0] = 94;
        rt[1..14].copy_from_slice(b"Yaesu FT-3185");
        rt[67748..67757].copy_from_slice(b"READIMAGE");
        let p = temp("rt.bin", &rt); // checksum left wrong on purpose: a note
        let (code, out, _) = run_args(&["detect", p.to_str().unwrap()]);
        assert_eq!(code, 0);
        assert!(out.contains("image state READIMAGE"), "{out}");
        assert!(out.contains("  note: header checksum"), "{out}");

        let mut sd = Vec::new();
        for _ in 0..8 {
            sd.extend_from_slice(&[b' '; 62]);
            sd.extend_from_slice(b"\r\n");
        }
        sd.extend_from_slice(b"Menu  80  0123ABCD");
        sd.resize(512 + 64, b' ');
        sd[574..576].copy_from_slice(b"\r\n");
        sd.resize(101592, 0);
        let p = temp("sd.dat", &sd);
        let (code, out, _) = run_args(&["detect", p.to_str().unwrap()]);
        assert_eq!(code, 0);
        assert!(out.contains("kind Menu"), "{out}");
    }

    #[test]
    fn detect_reports_unknown_and_unreadable_files() {
        let junk = temp("junk.FTX1", b"not a codeplug");
        let (code, out, err) = run_args(&["detect", junk.to_str().unwrap(), "/no/such/file"]);
        assert_eq!(code, 1);
        assert!(out.is_empty());
        assert!(err.contains("not a recognised file"), "{err}");
        assert!(err.contains("/no/such/file"), "{err}");
    }
}
