//! `jayt`: the command-line tool (R11). The file commands (`detect`, `check`, `info`, `dump`, `diff`, `export`, `import`,
//! `convert`), the radio commands `ports`, `identify`, `read` and `capture decode`, and the MCP server `mcp` (R12; read-only by default,
//! with `--allow-write --backup-dir` also the plan-token write tools) work. `write` plans and gates a write (dry run by default); a live write to a real radio is refused in this build, and
//! the live flow runs on the simulated transport of the test builds only. Exit codes: 0 ok, 1 errors or findings, 2 usage
//! or a tier flag refused (`mcp`), 3 written but the read-back differs, 4 refused by a safety gate
//! or an identity check (nothing was written).

use jayt_serial::backup;
mod mcp;
mod progress;
mod radio_cmds;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use jayt_core::{ExportMode, ExportOptions};

/// Exit code of a successful run.
const OK: u8 = 0;
/// Exit code when a file was not recognised or could not be read.
const FAILED: u8 = 1;
/// Exit code for usage errors and subcommands that do not exist yet.
const NOT_IMPLEMENTED: u8 = 2;
/// Exit code of `write` when the radio was written but the read-back differs from the target.
const WRITTEN_DIFFERENT: u8 = 3;
/// Exit code when a safety gate or an identity check refused the operation; nothing outside the read allowlist was sent.
const REFUSED: u8 = 4;

#[derive(Debug, Parser)]
#[command(
    name = "jayt",
    version,
    about = "Just a Yaesu tool: FTX-1 and FT-3185 codeplug files and radio protocols"
)]
struct Cli {
    /// Machine-readable output (one JSON value per result) for every subcommand.
    #[arg(long, global = true)]
    json: bool,
    /// Test builds only: play the radio of this transcript instead of opening the port. The option does not exist in a
    /// release build.
    #[cfg(any(test, feature = "integration"))]
    #[arg(long, global = true, hide = true, value_name = "FILE")]
    test_transcript: Option<PathBuf>,
    /// Test builds only: a made-up list of ports (JSON) instead of the ports of this computer. The option does not
    /// exist in a release build.
    #[cfg(any(test, feature = "integration"))]
    #[arg(long, global = true, hide = true, value_name = "FILE")]
    test_ports: Option<PathBuf>,
    /// Test builds only: with --test-transcript, the transcript the clone receive before an FT-3185 write plays. The
    /// option does not exist in a release build.
    #[cfg(any(test, feature = "integration"))]
    #[arg(
        long,
        global = true,
        hide = true,
        value_name = "FILE",
        requires = "test_transcript"
    )]
    test_backup_transcript: Option<PathBuf>,
    /// Test builds only: behave as if stdout were a terminal. The option does not exist in a release build.
    #[cfg(any(test, feature = "integration"))]
    #[arg(long, global = true, hide = true)]
    test_stdout_terminal: bool,
    /// Test builds only: behave as if stderr were a terminal. The option does not exist in a release build.
    #[cfg(any(test, feature = "integration"))]
    #[arg(long, global = true, hide = true)]
    test_stderr_terminal: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Identify the format of files by content (never by extension).
    Detect {
        #[arg(required = true)]
        files: Vec<PathBuf>,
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
    Dump {
        file: PathBuf,
        /// A region key of `fields.json` (or its name); an unknown name lists the keys.
        region: String,
        /// Hex dump with offsets (the default).
        #[arg(long, conflicts_with = "decoded")]
        hex: bool,
        /// The decoded fields of the region as JSON.
        #[arg(long)]
        decoded: bool,
    },
    /// Compare two files: named differences first, byte ranges for the rest.
    Diff { old: PathBuf, new: PathBuf },
    /// Export a file as a radio document (JSON or YAML).
    Export {
        file: PathBuf,
        /// Write the document to this file instead of standard output.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Text format of the document: `json` or `yaml` (block style, stable key order, readable in `git diff`). The
        /// output file name does not choose it; `import`, `convert` and `check` read both by content.
        #[arg(long, value_enum, default_value_t = DocFormat::Json)]
        format: DocFormat,
        /// Lossless export: add the keys only a lossless document holds (raw container bytes).
        #[arg(long)]
        lossless: bool,
        /// RadioCountry for the conversion (name such as UK or EU, or its number); default: the spec's rule.
        #[arg(long)]
        country: Option<String>,
    },
    /// Build a file from a radio document (JSON).
    Import {
        document: PathBuf,
        /// Write the file here.
        #[arg(short, long)]
        output: PathBuf,
        /// Format to build (`ftx1_adms`, `ftx1_image`, `ftx1_rt`, `ftx1_sd`, `ft3185_image`, `ft3185_wire`,
        /// `ft3185_rt`); default: the `source.format` of the document.
        #[arg(long)]
        to: Option<String>,
        /// Existing file (or lossless document) that supplies what the document lacks. Without one, the ADMS-19 file,
        /// the bare FTX-1 image, the MEM LIST file and the three FT-3185 formats are built from the defaults of the
        /// spec (every defaulted range or setting is printed as a note); the RT `.FTX1` file and the MENU file need a
        /// template, because most FTX-1 menu defaults are not documented.
        #[arg(long)]
        template: Option<PathBuf>,
        /// RadioCountry for the ARS tables (name such as UK or EU, or its number).
        #[arg(long)]
        country: Option<String>,
        /// Region of an FT-3185 (USA, Asia or Europe) whose factory defaults (PRG P4 key, TOT, HOME frequency) a build
        /// without a template uses. Required then; no region is assumed.
        #[arg(long)]
        region: Option<String>,
        /// Write the file although the check of the result reports errors (they are printed, with a warning).
        #[arg(long)]
        force: bool,
    },
    /// Read a radio (read allowlist only) and write its image to a new file.
    ///
    /// FTX-1: the file is the raw radio image (what the radio holds, `memory_usage` bytes), not the ADMS-19 or RT
    /// Systems container; FT-3185: the raw image assembled from the clone transfer. The command says what `detect`
    /// makes of it. Without `-o` the image goes to stdout (only when stdout is not a terminal; the messages then go to
    /// stderr); an existing file is refused unless `--force`. The read sends only frames of `read_allowlist`; the
    /// opt-ins are the flags you give and nothing else.
    Read {
        /// Serial port of the radio (required; a port is never picked for you, `jayt ports` lists them).
        #[arg(long)]
        port: String,
        /// Write the radio image here. Without it the image goes to stdout, unless stdout is a terminal (then the
        /// command refuses: use `-o FILE` or redirect). `--json` needs `-o`.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Radio to read.
        #[arg(long, default_value = "ftx1", value_parser = ["ftx1", "ft3185"])]
        radio: String,
        /// FTX-1 read plan: `rt` the whole image (default), `adms` only the regions the ADMS-19 reads, `none` no image.
        #[arg(long, value_parser = ["rt", "adms", "none"])]
        plan: Option<String>,
        /// FTX-1 serial rate: `auto` (search) or one of the rates the radio offers; default: the rate of the spec.
        #[arg(long)]
        baud: Option<String>,
        /// Open an optional read (FTX-1): `cat_settings` (CAT settings reads) or `p105` (P1 05 reads). Repeatable.
        #[arg(long = "opt-in", value_name = "KEY", value_parser = ["cat_settings", "p105"])]
        opt_in: Vec<String>,
        /// FTX-1: read this EX item (`PP-QQ-RR`) after the image. Repeatable.
        #[arg(long = "ex", value_name = "PP-QQ-RR")]
        ex: Vec<String>,
        /// Also write every frame both ways, with time stamps, to this new file (the transcript format of
        /// `conformance/protocol/`; `jayt capture decode` reads it).
        #[arg(long)]
        capture: Option<PathBuf>,
        /// Overwrite an existing image or capture file (without it an existing file is refused).
        #[arg(long)]
        force: bool,
        /// Show how far the read is on stderr: one updating line on a terminal, else a line per phase and per 10 %.
        #[arg(long)]
        progress: bool,
    },
    /// Write a radio image to a radio: a dry run unless `--live`, and a live write is refused in this build.
    ///
    /// FILE is the radio image itself (what `jayt read` writes; found by content): `ftx1_image` or `ft3185_image`.
    /// `jayt check` runs on it first and any error refuses the write, and no option overrides that. Without `--live` the
    /// command plans every frame (blocks, EX sets, CAT sets), runs each through the write gate, opens no port (also
    /// when --port is given) and sends nothing. With `--live` it needs `--port`, an existing writable `--backup-dir`
    /// and the typed confirmation (the model name, FTX-1 or FT-3185: typed on a terminal, else `--confirm`). The
    /// complete flow reads a backup first, stores it, checks identity and firmware, writes, restarts (FTX-1), reads
    /// back and compares. The port must be a programming port of the image's radio that the computer lists now
    /// (`jayt ports`); otherwise the command stops with exit 4 and opens nothing. Exit codes: 0 done (or dry run), 1 failure (timeout, disconnect:
    /// the radio may be half written), 2 usage, 3 written but the read-back differs, 4 refused before anything
    /// was written.
    Write {
        /// The radio image to write.
        file: PathBuf,
        /// Serial port of the radio (needed with --live; never picked for you, `jayt ports` lists them).
        #[arg(long)]
        port: Option<String>,
        /// Really write. Without it: a dry run.
        #[arg(long)]
        live: bool,
        /// Directory for the backup read immediately before the write (any location you choose, a git repository
        /// included). It must exist and be writable; the backup is a new file (radio, UTC time stamp, short sha256).
        #[arg(long, value_name = "DIR")]
        backup_dir: Option<PathBuf>,
        /// The confirmation text (the radio's model name, FTX-1 or FT-3185) when stdin is not a terminal.
        #[arg(long, value_name = "TEXT")]
        confirm: Option<String>,
        /// FTX-1: also set this EX item (`PP-QQ-RR=VALUE`) and read it back. Repeatable.
        #[arg(long = "ex", value_name = "PP-QQ-RR=VALUE")]
        ex: Vec<String>,
        /// FTX-1: also send this CAT set frame (for example `KS030;`); needs `--opt-in cat_settings`. Repeatable.
        #[arg(long = "cat", value_name = "FRAME")]
        cat: Vec<String>,
        /// Open an optional part of the write path (FTX-1): `cat_settings`, `link_change` or `rt_extra`. The gate says
        /// what each admits; the read-only opt-in `p105` never opens on a write. Repeatable.
        #[arg(long = "opt-in", value_name = "KEY")]
        opt_in: Vec<String>,
        /// FTX-1: write every planned block, also those the backup says the radio already holds.
        #[arg(long)]
        all_blocks: bool,
        /// Show how far the write is on stderr: one updating line on a terminal, else a line per phase and per 10 %.
        #[arg(long)]
        progress: bool,
        /// Also write every frame both ways, with time stamps, to this new file (the transcript format of
        /// `conformance/protocol/`; `jayt capture decode` reads it).
        #[arg(long, value_name = "FILE")]
        capture: Option<PathBuf>,
        /// Overwrite an existing capture file (without it an existing file is refused). It is no way around a
        /// refusal of the write itself.
        #[arg(long)]
        force_capture: bool,
    },
    /// Decode captured traffic.
    Capture {
        #[command(subcommand)]
        action: CaptureAction,
    },
    /// Convert a radio document between the FTX-1 and the FT-3185.
    Convert {
        document: PathBuf,
        /// Target radio: `FTX-1` or `FT-3185`.
        #[arg(long)]
        to_radio: String,
        /// FT-3185 radio document or file (optional; the base the converted channels go into). Without one the converted
        /// fragment stands alone, and with --to the file is built from the defaults of the spec.
        #[arg(long)]
        template: Option<PathBuf>,
        /// Write a file of this format (as `import --to`) instead of the converted document; the template then also
        /// supplies the bytes the document lacks, else the spec defaults do (see `import --template`).
        #[arg(long)]
        to: Option<String>,
        /// With --to and an FT-3185 file: the region (USA, Asia or Europe) whose factory defaults are used. Required
        /// when a default depends on it and no template names the value.
        #[arg(long)]
        region: Option<String>,
        /// With --to: write the file although the check of the result reports errors (printed, with a warning).
        #[arg(long)]
        force: bool,
        /// Text format of the converted document (without --to): `json` or `yaml`. The input is read in either, by
        /// content.
        #[arg(long, value_enum, default_value_t = DocFormat::Json)]
        format: DocFormat,
        /// Write the converted document (or, with --to, the file) here.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// List the serial ports that can be a radio's programming port (with the radio, the port's role and the USB
    /// description); `--all` lists every port with its class and why it is or is not usable.
    Ports {
        /// List every port, with its class (candidate, interface_unknown, not_programming, other) and the reason.
        #[arg(long)]
        all: bool,
    },
    /// Identify the FTX-1 on a port (identity reads only: ID, VE0..VE5, A2, A1). Without --port, every FTX-1
    /// candidate port (see `jayt ports`) is probed this way; FT-3185 ports are listed, not probed.
    Identify {
        /// Serial port of the radio (without it, the candidate ports are probed; no other port is ever opened).
        #[arg(long)]
        port: Option<String>,
        /// Serial rate: `auto` (search) or one of the rates the radio offers; default: the rate of the spec.
        #[arg(long)]
        baud: Option<String>,
        /// Also write every frame both ways, with time stamps, to this new file (needs --port).
        #[arg(long, requires = "port")]
        capture: Option<PathBuf>,
        /// Overwrite an existing capture file (without it an existing file is refused).
        #[arg(long, requires = "capture")]
        force: bool,
    },
    /// Run the local MCP server on standard input and output. By default only the read-only tier: file, lookup and
    /// radio read tools. With `--allow-write --backup-dir DIR` also radio_write_plan, radio_write and
    /// radio_set_setting (a write needs the plan token of a dry run; a live write to a real serial port is not
    /// enabled in this build).
    Mcp {
        /// The read-only tier (the default).
        #[arg(long, conflicts_with_all = ["allow_write", "backup_dir", "allow_operate"])]
        read_only: bool,
        /// The write tier: registers radio_write_plan, radio_write and radio_set_setting. Needs `--backup-dir`.
        #[arg(long)]
        allow_write: bool,
        /// Backup directory of the write tier: an existing writable directory (any location you choose). Needs
        /// `--allow-write`.
        #[arg(long, value_name = "DIR")]
        backup_dir: Option<PathBuf>,
        /// The operate tier (live CAT set commands; reserved, off, no allowlist). Refused.
        #[arg(long)]
        allow_operate: bool,
    },
}

#[derive(Debug, Subcommand)]
enum CaptureAction {
    /// List the frames of a capture or transcript (JSON) with the gate's verdict on every host frame. pcap and pcapng
    /// files are not decoded yet.
    Decode {
        file: PathBuf,
        /// The radio image an FT-3185 write was made for (detected by content; it must be an FT-3185 image). Without it
        /// the clone data frames of a write are shown as not checkable instead of refused.
        #[arg(long, value_name = "FILE")]
        target: Option<PathBuf>,
    },
}

/// One of the process streams whose terminal state a command may need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stream {
    Stdin,
    Stdout,
    Stderr,
}

/// Where a run gets the terminal facts of the three streams: the command line asks a probe (once per stream and run);
/// a run started by the MCP server gets fixed "not a terminal" values and never touches a stream (on Windows the
/// stdin probe waits behind the transport's pending stdin read).
#[derive(Clone, Copy)]
enum Terminals<'a> {
    Probe(&'a dyn Fn(Stream) -> bool),
    NotTerminal,
}

impl Terminals<'_> {
    fn is_terminal(&self, stream: Stream) -> bool {
        match self {
            Terminals::Probe(p) => p(stream),
            Terminals::NotTerminal => false,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Unit tests: how often the real probe was reached on this thread.
    static REAL_PROBE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The real probe of the command line. A unit-test build never asks the real streams.
fn real_probe(stream: Stream) -> bool {
    #[cfg(test)]
    {
        let _ = stream;
        REAL_PROBE_CALLS.with(|c| c.set(c.get() + 1));
        false
    }
    #[cfg(not(test))]
    {
        use std::io::IsTerminal;
        match stream {
            Stream::Stdin => std::io::stdin().is_terminal(),
            Stream::Stdout => std::io::stdout().is_terminal(),
            Stream::Stderr => std::io::stderr().is_terminal(),
        }
    }
}

/// Run the CLI on `args` (first element is the program name); text goes to `out`, diagnostics to `err`.
fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    run_with(args, out, err, Terminals::Probe(&real_probe))
}

/// Run a command for the MCP server: no stream of the process is queried (all three count as not a terminal).
fn run_nested(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    run_with(args, out, err, Terminals::NotTerminal)
}

fn run_with(
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
    terminals: Terminals<'_>,
) -> u8 {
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
    #[cfg(any(test, feature = "integration"))]
    let backend = match &cli.test_ports {
        Some(p) => match radio_cmds::Backend::fake_ports(p) {
            Ok(b) => b,
            Err(e) => {
                let _ = writeln!(err, "jayt: --test-ports: {e}");
                return FAILED;
            }
        },
        None => match (
            cli.test_transcript.clone(),
            cli.test_backup_transcript.clone(),
        ) {
            (Some(write), Some(backup)) => radio_cmds::Backend::ScriptPair { write, backup },
            (Some(path), None) => radio_cmds::Backend::Script(path),
            (None, _) => radio_cmds::Backend::Serial,
        },
    };
    #[cfg(not(any(test, feature = "integration")))]
    let backend = radio_cmds::Backend::Serial;
    #[cfg(any(test, feature = "integration"))]
    let stdout_is_terminal = cli.test_stdout_terminal || terminals.is_terminal(Stream::Stdout);
    #[cfg(not(any(test, feature = "integration")))]
    let stdout_is_terminal = terminals.is_terminal(Stream::Stdout);
    // (a unit test never asks the real stdin: the typed confirmation is tested through `radio_cmds::write` directly)
    let stdin_is_terminal = terminals.is_terminal(Stream::Stdin);
    #[cfg(any(test, feature = "integration"))]
    let stderr_is_terminal = cli.test_stderr_terminal || terminals.is_terminal(Stream::Stderr);
    #[cfg(not(any(test, feature = "integration")))]
    let stderr_is_terminal = terminals.is_terminal(Stream::Stderr);
    // test builds only: the options that select the simulated transport reach the commands the MCP tools run
    #[cfg(any(test, feature = "integration"))]
    let mcp_test_args: Vec<String> = cli
        .test_ports
        .iter()
        .map(|p| ("--test-ports", p))
        .chain(cli.test_transcript.iter().map(|p| ("--test-transcript", p)))
        .chain(
            cli.test_backup_transcript
                .iter()
                .map(|p| ("--test-backup-transcript", p)),
        )
        .flat_map(|(o, p)| [o.to_owned(), p.display().to_string()])
        .collect();
    #[cfg(not(any(test, feature = "integration")))]
    let mcp_test_args: Vec<String> = Vec::new();
    match cli.command {
        Command::Detect { files } => detect(&files, cli.json, out, err),
        Command::Check { files, strict } => check(&files, strict, cli.json, out, err),
        Command::Export {
            file,
            output,
            format,
            lossless,
            country,
        } => export(
            &file,
            output.as_deref(),
            format,
            lossless,
            country.as_deref(),
            out,
            err,
        ),
        Command::Import {
            document,
            output,
            to,
            template,
            country,
            region,
            force,
        } => import_cmd(
            &ImportArgs {
                document: &document,
                output: &output,
                to: to.as_deref(),
                template: template.as_deref(),
                country: country.as_deref(),
                region: region.as_deref(),
                force,
            },
            cli.json,
            out,
            err,
        ),
        Command::Convert {
            document,
            to_radio,
            template,
            to,
            region,
            force,
            format,
            output,
        } => convert_cmd(
            &document,
            &to_radio,
            template.as_deref(),
            &ConvertOut {
                path: &output,
                to: to.as_deref(),
                region: region.as_deref(),
                force,
                format,
            },
            cli.json,
            out,
            err,
        ),
        Command::Info { file } => info(&file, cli.json, out, err),
        Command::Dump {
            file,
            region,
            decoded,
            ..
        } => dump(&file, &region, decoded, cli.json, out, err),
        Command::Diff { old, new } => diff(&old, &new, cli.json, out, err),
        Command::Ports { all } => radio_cmds::ports(all, &backend, cli.json, out, err),
        Command::Identify {
            port: None, baud, ..
        } => radio_cmds::identify_all(baud.as_deref(), &backend, cli.json, out, err),
        Command::Identify {
            port: Some(port),
            baud,
            capture,
            force,
        } => radio_cmds::identify(
            &radio_cmds::IdentifyArgs {
                port: &port,
                baud: baud.as_deref(),
                capture: capture.as_deref(),
                force,
            },
            &backend,
            cli.json,
            out,
            err,
        ),
        Command::Read {
            port,
            output,
            radio,
            plan,
            baud,
            opt_in,
            ex,
            capture,
            force,
            progress,
        } => radio_cmds::read(
            &radio_cmds::ReadArgs {
                port: &port,
                output: output.as_deref(),
                radio: &radio,
                plan: plan.as_deref(),
                baud: baud.as_deref(),
                opt_ins: &opt_in,
                ex_keys: &ex,
                capture: capture.as_deref(),
                force,
                stdout_is_terminal,
                progress,
                stderr_is_terminal,
            },
            &backend,
            cli.json,
            out,
            err,
        ),
        Command::Write {
            file,
            port,
            live,
            backup_dir,
            confirm,
            ex,
            cat,
            opt_in,
            all_blocks,
            progress,
            capture,
            force_capture,
        } => {
            // stdin is locked only when the typed confirmation will be read from it (a live write, no --confirm, on a
            // terminal): the MCP server reads its protocol from stdin, and a lock taken here would never be released
            let stdin = std::io::stdin();
            let mut input: Box<dyn std::io::BufRead> =
                if live && confirm.is_none() && stdin_is_terminal {
                    Box::new(stdin.lock())
                } else {
                    Box::new(std::io::empty())
                };
            radio_cmds::write(
                &radio_cmds::WriteArgs {
                    file: &file,
                    port: port.as_deref(),
                    live,
                    backup_dir: backup_dir.as_deref(),
                    confirm: confirm.as_deref(),
                    ex: &ex,
                    cat: &cat,
                    opt_ins: &opt_in,
                    all_blocks,
                    progress,
                    capture: capture.as_deref(),
                    force_capture,
                    stdin_is_terminal,
                    stderr_is_terminal,
                },
                &backend,
                cli.json,
                &mut input,
                out,
                err,
            )
        }
        Command::Capture {
            action: CaptureAction::Decode { file, target },
        } => radio_cmds::capture_decode(&file, target.as_deref(), cli.json, out, err),
        Command::Mcp {
            allow_write,
            backup_dir,
            allow_operate,
            ..
        } => {
            if allow_operate {
                let _ = writeln!(
                    err,
                    "jayt mcp: the operate tier is reserved and has no allowlist; --allow-operate is refused in this build."
                );
                return NOT_IMPLEMENTED;
            }
            let write_dir = match (allow_write, backup_dir) {
                (false, None) => None,
                (true, None) => {
                    let _ = writeln!(
                        err,
                        "jayt mcp: --allow-write needs --backup-dir DIR, the directory for the backup read immediately before every write (any location you choose)."
                    );
                    return NOT_IMPLEMENTED;
                }
                (false, Some(_)) => {
                    let _ = writeln!(
                        err,
                        "jayt mcp: --backup-dir belongs to the write tier: give --allow-write as well, or neither."
                    );
                    return NOT_IMPLEMENTED;
                }
                (true, Some(dir)) => {
                    if let Err(why) = radio_cmds::backup_dir_usable(&dir) {
                        let _ = writeln!(err, "jayt mcp: --backup-dir: {why}");
                        return NOT_IMPLEMENTED;
                    }
                    Some(dir.canonicalize().unwrap_or(dir))
                }
            };
            mcp::serve(mcp_test_args, write_dir)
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

/// `jayt check FILE... [--strict]` (R10, R11): exit 0 only when no file has an error finding (with `--strict`, any
/// finding); a file that cannot be read or recognised counts as an error.
fn check(
    files: &[PathBuf],
    strict: bool,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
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
        let report = match jayt_core::check_report(&bytes) {
            Ok(r) => r,
            Err(e) => {
                let _ = writeln!(err, "{shown}: {e}");
                code = FAILED;
                continue;
            }
        };
        if report.errors() > 0 || (strict && !report.findings.is_empty()) {
            code = FAILED;
        }
        if json {
            let mut v = serde_json::to_value(&report).unwrap_or(serde_json::Value::Null);
            v["file"] = serde_json::Value::String(shown.to_string());
            let _ = writeln!(out, "{v}");
            continue;
        }
        if report.findings.is_empty() {
            let _ = writeln!(out, "{shown}: ok");
        }
        for f in &report.findings {
            let at = f
                .offset
                .map_or_else(|| "document".to_owned(), |o| format!("offset {o}"));
            let path = f
                .path
                .as_deref()
                .map_or_else(String::new, |p| format!(" ({p})"));
            let _ = writeln!(
                out,
                "{shown}: {}: {} [{}] {at} in {}{path}: {}",
                match f.severity {
                    jayt_core::Severity::Error => "error",
                    jayt_core::Severity::Warning => "warning",
                },
                f.code,
                f.rule,
                f.region,
                f.message
            );
        }
        for n in &report.notes {
            let _ = writeln!(out, "  note: {n}");
        }
    }
    code
}

/// Read and parse a file for `info`, `dump` and `diff`; the error text is already printed.
fn load(path: &Path, err: &mut dyn Write) -> Option<jayt_core::Parsed> {
    let shown = path.display();
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(err, "{shown}: {e}");
            return None;
        }
    };
    match jayt_core::parse(&bytes) {
        Ok(p) => Some(p),
        Err(e) => {
            let _ = writeln!(err, "{shown}: {e}");
            None
        }
    }
}

/// `jayt info FILE` (R11): the facts of `Parsed::info()`; JSON with `--json`, a short text otherwise.
fn info(file: &Path, json: bool, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let Some(p) = load(file, err) else {
        return FAILED;
    };
    let facts = match p.info() {
        Ok(f) => f,
        Err(e) => {
            let _ = writeln!(err, "{}: {e}", file.display());
            return FAILED;
        }
    };
    if json {
        let _ = writeln!(out, "{facts}");
        return OK;
    }
    if let Some(m) = facts.as_object() {
        for (k, v) in m {
            let _ = writeln!(out, "{k}: {}", info_text(v));
        }
    }
    OK
}

/// One value of the `info` text: scalars plain, objects and arrays as compact JSON.
fn info_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// `jayt dump FILE REGION [--hex|--decoded]` (R11).
fn dump(
    file: &Path,
    region: &str,
    decoded: bool,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let Some(p) = load(file, err) else {
        return FAILED;
    };
    let shown = file.display();
    if decoded {
        return match jayt_core::dump::decoded(&p, region) {
            Ok(v) => {
                let text = if json {
                    v.to_string()
                } else {
                    serde_json::to_string_pretty(&v).unwrap_or_default()
                };
                let _ = writeln!(out, "{text}");
                OK
            }
            Err(e) => {
                let _ = writeln!(err, "{shown}: {e}");
                FAILED
            }
        };
    }
    match jayt_core::dump::find_region(&p, region) {
        Ok(d) if json => {
            let _ = writeln!(out, "{}", jayt_core::dump::dump_json(&d));
            OK
        }
        Ok(d) => {
            let _ = writeln!(out, "{}", jayt_core::dump::dump_header(&d));
            let _ = write!(out, "{}", jayt_core::dump::hex_dump(&d.bytes, d.offset));
            OK
        }
        Err(e) => {
            let _ = writeln!(err, "{shown}: {e}");
            FAILED
        }
    }
}

/// `jayt diff OLD NEW` (R11): exit 0 when the files do not differ, 1 when they do or on an error.
fn diff(old: &Path, new: &Path, json: bool, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (Some(a), Some(b)) = (load(old, err), load(new, err)) else {
        return FAILED;
    };
    let report = match jayt_core::diff::diff(&a, &b) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(err, "{e}");
            return FAILED;
        }
    };
    if json {
        let mut v = serde_json::to_value(&report).unwrap_or(serde_json::Value::Null);
        v["old"] = old.display().to_string().into();
        v["new"] = new.display().to_string().into();
        v["differs"] = report.differs().into();
        let _ = writeln!(out, "{v}");
    } else {
        for d in &report.named {
            let _ = writeln!(
                out,
                "{}: {} -> {}",
                d.path,
                jayt_core::diff::show(&d.old),
                jayt_core::diff::show(&d.new)
            );
        }
        for r in &report.ranges {
            let _ = writeln!(
                out,
                "bytes {:#x}..{:#x} ({} bytes) in {}",
                r.offset,
                r.offset + r.length,
                r.length,
                r.region
            );
        }
        if let Some(n) = &report.bytes_skipped {
            let _ = writeln!(out, "note: {n}");
        }
        if !report.differs() {
            let _ = writeln!(out, "no differences");
        }
    }
    if report.differs() {
        FAILED
    } else {
        OK
    }
}

fn export(
    file: &Path,
    output: Option<&Path>,
    format: DocFormat,
    lossless: bool,
    country: Option<&str>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let shown = file.display();
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(err, "{shown}: {e}");
            return FAILED;
        }
    };
    let mode = if lossless {
        ExportMode::Lossless
    } else {
        ExportMode::Plain
    };
    let country = match country
        .map(jayt_core::normalise::country_by_name)
        .transpose()
    {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(err, "{e}");
            return NOT_IMPLEMENTED;
        }
    };
    let doc = jayt_core::parse(&bytes).and_then(|p| p.export(ExportOptions { mode, country }));
    let doc = match doc {
        Ok(d) => d,
        Err(e @ jayt_core::Error::Unsupported(_)) => {
            let _ = writeln!(err, "{shown}: {e}");
            return NOT_IMPLEMENTED;
        }
        Err(e) => {
            let _ = writeln!(err, "{shown}: {e}");
            return FAILED;
        }
    };
    let text = format.render(&doc);
    match output {
        Some(path) => match std::fs::write(path, text) {
            Ok(()) => OK,
            Err(e) => {
                let _ = writeln!(err, "{}: {e}", path.display());
                FAILED
            }
        },
        None => {
            let _ = out.write_all(text.as_bytes());
            OK
        }
    }
}

/// The text format of a radio document (`export --format`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum DocFormat {
    Json,
    Yaml,
}

impl DocFormat {
    /// The document as text with a trailing newline.
    fn render(self, doc: &serde_json::Value) -> String {
        match self {
            DocFormat::Json => {
                let mut text = serde_json::to_string_pretty(doc).unwrap_or_default();
                text.push('\n');
                text
            }
            DocFormat::Yaml => jayt_core::yaml::document_to_yaml(doc),
        }
    }
}

/// A radio document (JSON or YAML, recognised by content) read from a file.
fn read_document_file(path: &Path) -> Result<serde_json::Value, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    jayt_core::yaml::read_document(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The arguments of `jayt import`.
struct ImportArgs<'a> {
    document: &'a Path,
    output: &'a Path,
    to: Option<&'a str>,
    template: Option<&'a Path>,
    country: Option<&'a str>,
    region: Option<&'a str>,
    force: bool,
}

/// `jayt import DOC -o OUT [--to FORMAT] [--template FILE] [--country CC] [--region R] [--force]` (R9, R11): build a file from a
/// radio document. The result is checked (R10) before it is written; errors refuse the write unless `--force`.
fn import_cmd(a: &ImportArgs, json: bool, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, e: &dyn std::fmt::Display, code: u8| {
        let _ = writeln!(err, "{e}");
        code
    };
    let doc: serde_json::Value = match read_document_file(a.document) {
        Ok(d) => d,
        Err(e) => return fail(err, &e, FAILED),
    };
    let template = match a.template.map(std::fs::read).transpose() {
        Ok(t) => t,
        Err(e) => {
            let shown = a
                .template
                .map(|t| t.display().to_string())
                .unwrap_or_default();
            return fail(err, &format!("{shown}: {e}"), FAILED);
        }
    };
    let country = match a
        .country
        .map(jayt_core::normalise::country_by_name)
        .transpose()
    {
        Ok(c) => c.and_then(|c| u32::try_from(c).ok()),
        Err(e) => return fail(err, &e, NOT_IMPLEMENTED),
    };
    let built = jayt_core::import_with_notes(
        &doc,
        jayt_core::ImportOptions {
            to: a.to.map(str::to_owned),
            template,
            country,
            region: a.region.map(str::to_owned),
        },
    );
    let (bytes, notes) = match built {
        Ok(b) => b,
        // a document that needs a template, or a format that is not built yet: usage errors
        Err(
            e @ (jayt_core::Error::TemplateRequired(_)
            | jayt_core::Error::MissingCountry(_)
            | jayt_core::Error::Request(_)
            | jayt_core::Error::Unsupported(_)),
        ) => return fail(err, &e, NOT_IMPLEMENTED),
        Err(e) => return fail(err, &e, FAILED),
    };
    write_built(&bytes, &notes, a.output, a.force, json, out, err)
}

/// Check the built file (R10) and write it: errors refuse the write unless `force`. The notes of the builder go to
/// stderr, or with `--json` into the one JSON value on stdout.
fn write_built(
    bytes: &[u8],
    notes: &[String],
    output: &Path,
    force: bool,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    write_checked(
        jayt_core::check_report(bytes),
        bytes,
        notes,
        output,
        force,
        json,
        out,
        err,
    )
}

/// [`write_built`] with the outcome of the check: a check that cannot run on the built bytes is as good as an error
/// finding (the R10 gate must not be skipped), so it refuses the write unless `force`.
#[allow(clippy::too_many_arguments)]
fn write_checked(
    checked: jayt_core::Result<jayt_core::Report>,
    bytes: &[u8],
    notes: &[String],
    output: &Path,
    force: bool,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let fail = |err: &mut dyn Write, e: &dyn std::fmt::Display, code: u8| {
        let _ = writeln!(err, "{e}");
        code
    };
    if !json {
        for n in notes {
            let _ = writeln!(err, "note: {n}");
        }
    }
    let (report, check_failed) = match checked {
        Ok(r) => (r, None),
        Err(e) => (jayt_core::Report::default(), Some(e.to_string())),
    };
    if let Some(msg) = &check_failed {
        let _ = writeln!(err, "error: the check of the built file failed: {msg}");
        if !force {
            let _ = writeln!(
                err,
                "the built file could not be checked; nothing was written (use --force to write it anyway)"
            );
            return FAILED;
        }
        let _ = writeln!(
            err,
            "WARNING: writing a file that could not be checked ({msg}) because of --force; do not load it into a radio"
        );
    }
    if report.errors() > 0 {
        for f in report
            .findings
            .iter()
            .filter(|f| f.severity == jayt_core::Severity::Error)
        {
            let at = f
                .offset
                .map_or_else(String::new, |o| format!(" at offset {o}"));
            let _ = writeln!(
                err,
                "error: {} [{}]{at} in {}: {}",
                f.code, f.rule, f.region, f.message
            );
        }
        if !force {
            let _ = writeln!(
                err,
                "the built file has errors; nothing was written (use --force to write it anyway)"
            );
            return FAILED;
        }
        let _ = writeln!(
            err,
            "WARNING: writing a file with {} check error(s) because of --force; do not load it into a radio",
            report.errors()
        );
    }
    if let Err(e) = std::fs::write(output, bytes) {
        return fail(err, &format!("{}: {e}", output.display()), FAILED);
    }
    if json {
        let mut v = serde_json::json!({
            "output": output.display().to_string(),
            "bytes": bytes.len(),
            "errors": report.errors() + usize::from(check_failed.is_some()),
            "warnings": report.warnings(),
            "notes": notes,
        });
        if let Some(msg) = check_failed {
            v["check_failed"] = serde_json::Value::String(msg);
        }
        let _ = writeln!(out, "{v}");
    } else if report.warnings() > 0 {
        let _ = writeln!(
            err,
            "note: the built file has {} warning(s)",
            report.warnings()
        );
    }
    OK
}

/// A template: a radio document (JSON or YAML), or any file jayt can export (lossless).
fn load_template(path: &std::path::Path) -> Result<serde_json::Value, jayt_core::Error> {
    let bytes = std::fs::read(path)
        .map_err(|e| jayt_core::Error::Document(format!("{}: {e}", path.display())))?;
    match jayt_core::yaml::sniff_document(&bytes) {
        Some(Ok(v)) if v.get("radio").is_some() => return Ok(v),
        Some(Err(e)) => {
            return Err(jayt_core::Error::Document(format!(
                "{}: {e}",
                path.display()
            )))
        }
        _ => {}
    }
    jayt_core::parse(&bytes)?.export(ExportOptions {
        mode: ExportMode::Lossless,
        country: None,
    })
}

/// Where `jayt convert` writes: the file, and with `--to` the format of the file to build instead of the document.
struct ConvertOut<'a> {
    path: &'a Path,
    to: Option<&'a str>,
    region: Option<&'a str>,
    force: bool,
    format: DocFormat,
}

/// `jayt convert DOC --to-radio FTX-1|FT-3185 [--template FILE] -o OUT`: cross-radio conversion of a radio
/// document. The notes go to stderr, or with `--json` into the one JSON value on stdout.
fn convert_cmd(
    document: &std::path::Path,
    to_radio: &str,
    template: Option<&std::path::Path>,
    target: &ConvertOut,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let output = target.path;
    let fail = |err: &mut dyn Write, e: &dyn std::fmt::Display, code: u8| {
        let _ = writeln!(err, "{e}");
        code
    };
    let doc: serde_json::Value = match read_document_file(document) {
        Ok(d) => d,
        Err(e) => return fail(err, &e, FAILED),
    };
    let tpl = match template.map(load_template).transpose() {
        Ok(t) => t,
        Err(e @ jayt_core::Error::Unsupported(_)) => return fail(err, &e, NOT_IMPLEMENTED),
        Err(e) => return fail(err, &e, FAILED),
    };
    let result = match jayt_core::convert::convert(&doc, to_radio, tpl.as_ref()) {
        Ok(r) => r,
        // a conversion that needs a template: refused before anything is converted (usage error)
        Err(e @ jayt_core::Error::TemplateRequired(_)) => return fail(err, &e, NOT_IMPLEMENTED),
        Err(e) => return fail(err, &e, FAILED),
    };
    if let Some(to) = target.to {
        // the file of the converted document: the template (file or document) also supplies the bytes it lacks
        let template_bytes = match template.map(std::fs::read).transpose() {
            Ok(t) => t,
            Err(e) => return fail(err, &e, FAILED),
        };
        let built = jayt_core::import_with_notes(
            &result.fragment,
            jayt_core::ImportOptions {
                to: Some(to.to_owned()),
                template: template_bytes,
                country: None,
                region: target.region.map(str::to_owned),
            },
        );
        let (bytes, build_notes) = match built {
            Ok(b) => b,
            Err(
                e @ (jayt_core::Error::TemplateRequired(_)
                | jayt_core::Error::MissingCountry(_)
                | jayt_core::Error::Request(_)
                | jayt_core::Error::Unsupported(_)),
            ) => return fail(err, &e, NOT_IMPLEMENTED),
            Err(e) => return fail(err, &e, FAILED),
        };
        let notes: Vec<String> = result.notes.iter().chain(&build_notes).cloned().collect();
        return write_built(&bytes, &notes, output, target.force, json, out, err);
    }
    let text = target.format.render(&result.fragment);
    if let Err(e) = std::fs::write(output, text) {
        return fail(err, &format!("{}: {e}", output.display()), FAILED);
    }
    if json {
        let v = serde_json::json!({"output": output.display().to_string(), "notes": result.notes});
        let _ = writeln!(out, "{v}");
    } else {
        for n in &result.notes {
            let _ = writeln!(err, "note: {n}");
        }
    }
    OK
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    // not locked: `jayt mcp` serves the protocol on stdout from another thread, which a lock held here would block
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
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

    /// A file in a directory of its own: tests run in parallel and reuse file names.
    fn temp(name: &str, bytes: &[u8]) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("jayt-cli-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn the_mcp_server_checks_its_tier_flags_before_it_starts() {
        // the write tier needs both flags, and the directory must be usable; none of these starts a server
        let missing = std::env::temp_dir().join(format!("jayt-no-such-dir-{}", std::process::id()));
        let missing = missing.display().to_string();
        let file = temp("not-a-dir", b"x").display().to_string();
        for (args, want) in [
            (
                &["mcp", "--allow-write"][..],
                "--allow-write needs --backup-dir",
            ),
            (
                &["mcp", "--backup-dir", "/somewhere"],
                "--backup-dir belongs to the write tier",
            ),
            (
                &["mcp", "--allow-write", "--backup-dir", &missing],
                "--backup-dir",
            ),
            (
                &["mcp", "--allow-write", "--backup-dir", &file],
                "is not a directory",
            ),
        ] {
            let (code, out, err) = run_args(args);
            assert_eq!(code, 2, "{args:?}");
            assert!(out.is_empty());
            assert!(err.contains(want), "{args:?}: {err}");
        }
        let (code, out, err) = run_args(&["mcp", "--allow-operate"]);
        assert_eq!(code, 2);
        assert!(out.is_empty());
        assert!(err.contains("operate tier is reserved"), "{err}");
        let (code, out, err) = run_args(&[
            "mcp",
            "--allow-write",
            "--allow-operate",
            "--backup-dir",
            "/tmp",
        ]);
        assert_eq!(code, 2);
        assert!(out.is_empty());
        assert!(err.contains("operate tier is reserved"), "{err}");
        // --read-only names the default tier, and excludes the others
        let (code, _, err) = run_args(&["mcp", "--read-only", "--allow-write"]);
        assert_eq!(code, 2);
        assert!(err.contains("cannot be used with"), "{err}");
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
        let (code, out, _) = run_args(&["--json", "detect", p.to_str().unwrap()]);
        assert_eq!(code, 0);
        let (code, out2, _) = run_args(&["detect", "--json", p.to_str().unwrap()]);
        assert_eq!((code, &out2), (0, &out), "the flag is global");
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

    /// A valid FT-3185 image (the model code and a TX power code in the records that are always read).
    fn good_image() -> Vec<u8> {
        let mut v = vec![0u8; 6356];
        v[..6].copy_from_slice(b"AH087N");
        for at in [448usize, 464, 4277, 4293, 4309, 4325, 4341] {
            v[at + 3] = 0x80;
        }
        v
    }

    #[test]
    fn check_exits_0_for_a_clean_file_and_1_for_errors() {
        let ok = temp("clean.bin", &good_image());
        let (code, out, err) = run_args(&["check", ok.to_str().unwrap()]);
        assert_eq!((code, err.as_str()), (0, ""), "{out}");
        assert!(out.contains(": ok"), "{out}");

        let mut bad = good_image();
        bad[4229 + 5] = 0x5A; // a zero range
        let bad = temp("bad.bin", &bad);
        let (code, out, _) = run_args(&["check", bad.to_str().unwrap()]);
        assert_eq!(code, 1);
        assert!(
            out.contains("error: unknown-bytes [zero_range_nonzero] offset 4234 in ft3185_image.reserved_1085"),
            "{out}"
        );
        // several files: one bad file makes the run fail
        let (code, out, _) = run_args(&["check", ok.to_str().unwrap(), bad.to_str().unwrap()]);
        assert_eq!(code, 1);
        assert!(out.contains(": ok") && out.contains("error:"), "{out}");
    }

    #[test]
    fn check_strict_makes_warnings_fail_and_json_is_one_value_per_file() {
        let mut warn = good_image();
        warn[60 + 3] = 0x21; // BackupData block, kind unknown: a warning
        let warn = temp("warn.bin", &warn);
        let (code, out, _) = run_args(&["check", warn.to_str().unwrap()]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("warning: known-undecoded"), "{out}");
        let (code, _, _) = run_args(&["check", "--strict", warn.to_str().unwrap()]);
        assert_eq!(code, 1);
        let (code, out, _) = run_args(&["--json", "check", warn.to_str().unwrap()]);
        assert_eq!(code, 0);
        let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(v["file"], warn.to_str().unwrap());
        assert_eq!(v["format"], "ft3185_image");
        assert_eq!(v["findings"][0]["rule"], "unknown_range_nonzero");
        assert_eq!(v["findings"][0]["offset"], 63);
        assert!(v["notes"].is_array());
    }

    #[test]
    fn check_reports_unreadable_and_unrecognised_files_and_documents() {
        let junk = temp("junk3.bin", b"not a codeplug");
        let (code, out, err) = run_args(&["check", junk.to_str().unwrap(), "/no/such/file"]);
        assert_eq!(code, 1);
        assert!(out.is_empty());
        assert!(
            err.contains("not a recognised file") && err.contains("/no/such/file"),
            "{err}"
        );
        // a radio document without the RadioCountry is a warning with no offset
        let doc = temp("doc.json", br#"{"vendor": {"rtsystems": {}}}"#);
        let (code, out, _) = run_args(&["check", doc.to_str().unwrap()]);
        assert_eq!(code, 0);
        assert!(
            out.contains("missing-country") && out.contains("document"),
            "{out}"
        );
        let (code, _, _) = run_args(&["check", "--strict", doc.to_str().unwrap()]);
        assert_eq!(code, 1);
    }

    fn adms() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../conformance/files/synthetic_ftx1_adms_basic.FTX-1")
    }

    #[test]
    fn export_prints_the_plain_document_and_lossless_adds_the_rebuild_bytes() {
        let f = adms();
        let (code, out, err) = run_args(&["export", f.to_str().unwrap()]);
        assert_eq!(code, 0, "{err}");
        let plain: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(plain["source"]["format"], "ftx1_adms");
        assert!(plain["vendor"]["adms19"].get("rebuild").is_none());
        let (code, out, _) = run_args(&["export", "--lossless", f.to_str().unwrap()]);
        assert_eq!(code, 0);
        let lossless: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert!(lossless["vendor"]["adms19"].get("rebuild").is_some());
        let (code, _, err) = run_args(&["export", "--all", f.to_str().unwrap()]);
        assert_eq!(code, 2, "--all was removed: {err}");
    }

    #[test]
    fn export_writes_a_file_and_reports_failures() {
        let f = adms();
        let target = temp("exported.json", b"");
        let (code, out, err) = run_args(&[
            "export",
            f.to_str().unwrap(),
            "-o",
            target.to_str().unwrap(),
        ]);
        assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""));
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
        assert_eq!(written["radio"], "FTX-1");
        // output into a directory that does not exist
        let bad = target.join("no/such/dir.json");
        let (code, _, err) =
            run_args(&["export", f.to_str().unwrap(), "-o", bad.to_str().unwrap()]);
        assert_eq!(code, 1, "{err}");
        // unreadable, unrecognised and not-yet-supported inputs
        let (code, _, err) = run_args(&["export", "/no/such/file"]);
        assert_eq!(code, 1);
        assert!(err.contains("/no/such/file"));
        let junk = temp("junk2.bin", b"junk");
        let (code, _, err) = run_args(&["export", junk.to_str().unwrap()]);
        assert_eq!(code, 1, "{err}");
        // a bare FTX-1 image has a document of its own (rule ftx1_image_document)
        let img = temp("ftx1_image.bin", &vec![0u8; 129_011]);
        let (code, out, err) = run_args(&["export", img.to_str().unwrap()]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("\"ftx1_image\""), "{out}");
    }

    #[test]
    fn export_handles_the_three_ft3185_formats() {
        let mut image = vec![0u8; 6356];
        image[..6].copy_from_slice(b"AH087N");
        let f = temp("ft3185_export.bin", &image);
        let (code, out, err) = run_args(&["export", f.to_str().unwrap()]);
        assert_eq!(code, 0, "{err}");
        let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["radio"], "FT-3185");
        assert_eq!(doc["source"]["format"], "ft3185_image");
        let mut wire = vec![0x53, 0x03, 0x00, 0x56];
        wire.extend_from_slice(&[0x54, 0x13, 0x00, 0x00]);
        wire.extend_from_slice(b"AH087N\0\0\0\0\0\0\0\0\0\0");
        let ck = wire[4..].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        wire.push(ck);
        wire.extend_from_slice(&[0x45, 0x01, 0x46]);
        let f = temp("ft3185_export_wire.bin", &wire);
        let (code, out, err) = run_args(&["export", "--lossless", f.to_str().unwrap()]);
        assert_eq!(code, 0, "{err}");
        let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["vendor"]["wire"]["end"], "E");
    }
    const FTX1_DOC: &str = r#"{"radio":"FTX-1","channels":[{"slot":0,"name":"abc","freq_hz":145600000,"mode":"FM","rpt":"-"}]}"#;

    #[test]
    fn convert_to_the_ft3185_takes_an_optional_template_and_merges_it() {
        let doc = temp("conv_ftx1.json", FTX1_DOC.as_bytes());
        let target = temp("conv_out.json", b"");
        let args = |tpl: Option<&str>| {
            let mut a = vec![
                "convert".to_owned(),
                doc.to_str().unwrap().to_owned(),
                "--to-radio".into(),
                "FT-3185".into(),
                "-o".into(),
                target.to_str().unwrap().to_owned(),
            ];
            if let Some(t) = tpl {
                a.push("--template".into());
                a.push(t.to_owned());
            }
            a
        };
        let run_vec = |a: Vec<String>| {
            let refs: Vec<&str> = a.iter().map(String::as_str).collect();
            run_args(&refs)
        };
        // no template: the converted fragment alone, with the note that the HOME comes from the defaults
        let (code, _, err) = run_vec(args(None));
        assert_eq!(code, 0, "{err}");
        assert!(
            err.contains("the HOME comes from the template, else from the defaults of the region")
        );
        let bare: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
        assert_eq!(bare["radio"], "FT-3185");
        assert!(bare.get("settings").is_none());

        let tpl = temp(
            "conv_tpl.json",
            br#"{"radio":"FT-3185","settings":{"keep":true},"channels":[]}"#,
        );
        let (code, out, err) = run_vec(args(Some(tpl.to_str().unwrap())));
        assert_eq!((code, out.as_str()), (0, ""), "{err}");
        assert!(err.contains("note: no 2 m HOME channel"), "{err}");
        let merged: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
        assert_eq!(merged["settings"]["keep"], true);
        assert_eq!(merged["channels"][0]["name"], "ABC");

        // --json: the notes go into the one JSON value on stdout
        let mut a = args(Some(tpl.to_str().unwrap()));
        a.insert(1, "--json".into());
        let (code, out, err) = run_vec(a);
        assert_eq!((code, err.as_str()), (0, ""));
        let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert!(v["notes"].as_array().unwrap().len() >= 2);

        // a template that is a file jayt can export (a synthetic FT-3185 image)
        let mut image = vec![0u8; 6356];
        image[..6].copy_from_slice(b"AH087N");
        let img = temp("conv_tpl_image.bin", &image);
        let (code, _, err) = run_vec(args(Some(img.to_str().unwrap())));
        assert_eq!(code, 0, "{err}");
        // unusable templates and documents
        let (code, _, _) = run_vec(args(Some("/no/such/template")));
        assert_eq!(code, 1);
        let junk = temp("conv_junk.bin", b"junk");
        let (code, _, _) = run_vec(args(Some(junk.to_str().unwrap())));
        assert_eq!(code, 1);
        let ftx_img = temp("conv_ftx1_image.bin", &vec![0u8; 129_011]);
        let (code, _, err) = run_vec(args(Some(ftx_img.to_str().unwrap())));
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("not an FT-3185 radio document"), "{err}");
        let (code, _, _) = run_args(&["convert", "/no/such/doc", "--to-radio", "FTX-1", "-o", "o"]);
        assert_eq!(code, 1);
        let (code, _, _) = run_args(&[
            "convert",
            junk.to_str().unwrap(),
            "--to-radio",
            "FTX-1",
            "-o",
            "o",
        ]);
        assert_eq!(code, 1);
        // wrong target
        let (code, _, err) = run_args(&[
            "convert",
            doc.to_str().unwrap(),
            "--to-radio",
            "FTX-1",
            "-o",
            "o",
        ]);
        assert_eq!(code, 1, "{err}");
        // unwritable output
        let bad = target.join("no/such/dir.json");
        let mut a = args(Some(tpl.to_str().unwrap()));
        let last = a.len() - 3;
        a[last] = bad.to_str().unwrap().to_owned();
        let (code, _, _) = run_vec(a);
        assert_eq!(code, 1);
    }

    #[test]
    fn a_check_that_cannot_run_refuses_the_write_like_an_error() {
        let target = temp("gate_out.bin", b"old");
        let failed = || Err(jayt_core::Error::Spec("no rules".into()));
        let notes = vec!["a note".to_owned()];
        let run_gate = |force: bool, json: bool| {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = write_checked(
                failed(),
                b"new",
                &notes,
                &target,
                force,
                json,
                &mut out,
                &mut err,
            );
            (
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        };
        let (code, out, err) = run_gate(false, true);
        assert_eq!((code, out.as_str()), (1, ""), "{err}");
        assert!(
            err.contains("no rules") && err.contains("nothing was written"),
            "{err}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        let (code, out, err) = run_gate(true, true);
        assert_eq!(code, 0, "{err}");
        assert!(err.contains("WARNING") && err.contains("no rules"), "{err}");
        let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(v["check_failed"], "spec: no rules");
        assert_eq!(v["errors"], 1);
        assert_eq!(v["notes"][0], "a note");
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }

    #[test]
    fn builds_without_a_template_need_a_region_and_print_their_notes() {
        let doc = temp("tf_ftx1.json", FTX1_DOC.as_bytes());
        let d = doc.to_str().unwrap();
        let out = temp("tf_out.bin", b"");
        let o = out.to_str().unwrap();
        for to in ["ft3185_image", "ft3185_wire", "ft3185_rt"] {
            // no region: a usage error that names the option and what depends on it
            let (code, _, err) =
                run_args(&["convert", d, "--to-radio", "FT-3185", "--to", to, "-o", o]);
            assert_eq!(code, 2, "{to}: {err}");
            assert!(err.contains("--region USA|Asia|Europe"), "{to}: {err}");
            assert!(err.contains("tot") && err.contains("HOME"), "{to}: {err}");
            // an unknown region lists the known ones
            let (code, _, err) = run_args(&[
                "convert",
                d,
                "--to-radio",
                "FT-3185",
                "--to",
                to,
                "--region",
                "Mars",
                "-o",
                o,
            ]);
            assert_eq!(code, 2, "{to}: {err}");
            assert!(err.contains("USA, Asia, Europe"), "{to}: {err}");
            // with a region: the file is built, every defaulted range is a note, the check is clean
            let (code, _, err) = run_args(&[
                "convert",
                d,
                "--to-radio",
                "FT-3185",
                "--to",
                to,
                "--region",
                "Europe",
                "-o",
                o,
            ]);
            assert_eq!(code, 0, "{to}: {err}");
            assert!(
                err.contains("note: region-dependent defaults taken for Europe"),
                "{err}"
            );
            assert!(
                err.contains("note: settings not in the document were set to the factory defaults"),
                "{err}"
            );
            assert!(err.contains("note: HOME channel defaulted"), "{err}");
            assert!(
                err.contains("zero placeholders (not a calibrated radio)"),
                "{err}"
            );
            assert_eq!(run_args(&["check", o]).0, 0, "{to}");
        }
        // --json: the notes are in the one value on stdout
        let (code, out_json, err) = run_args(&[
            "--json",
            "convert",
            d,
            "--to-radio",
            "FT-3185",
            "--to",
            "ft3185_image",
            "--region",
            "USA",
            "-o",
            o,
        ]);
        assert_eq!((code, err.as_str()), (0, ""));
        let v: serde_json::Value = serde_json::from_str(out_json.trim()).unwrap();
        let notes: Vec<&str> = v["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|n| n.as_str())
            .collect();
        assert!(
            notes.iter().any(|n| n.contains("taken for USA")),
            "{notes:?}"
        );
        // import takes --region, too
        let ft = temp("tf_ft3185.json", br#"{"radio":"FT-3185","channels":[]}"#);
        let (code, _, err) = run_args(&[
            "import",
            ft.to_str().unwrap(),
            "-o",
            o,
            "--to",
            "ft3185_image",
        ]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("--region"), "{err}");
        let (code, _, err) = run_args(&[
            "import",
            ft.to_str().unwrap(),
            "-o",
            o,
            "--region",
            "usa",
            "--to",
            "ft3185_image",
        ]);
        assert_eq!(code, 0, "{err}");
        // the FTX-1 files without a menu are built from the defaults, with notes; no region is needed
        let (code, _, err) = run_args(&["import", d, "-o", o, "--to", "ftx1_adms"]);
        assert_eq!(code, 0, "{err}");
        assert!(
            err.contains("note: HOME bands missing from the document"),
            "{err}"
        );
        assert_eq!(run_args(&["check", o]).0, 0);
        // the RT file and the MENU file need a template, and the message says why
        let (code, _, err) =
            run_args(&["import", d, "-o", o, "--to", "ftx1_rt", "--country", "UK"]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("not documented"), "{err}");
        let menu = temp("tf_menu.json", br#"{"radio":"FTX-1","settings":{"x":1}}"#);
        let (code, _, err) =
            run_args(&["import", menu.to_str().unwrap(), "-o", o, "--to", "ftx1_sd"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains("MENU file") && err.contains("not documented"),
            "{err}"
        );
    }

    #[test]
    fn convert_ft3185_to_ftx1_needs_no_template() {
        let doc = temp(
            "conv_ft3185.json",
            br#"{"radio":"FT-3185","channels":[{"slot":0,"freq_hz":145500000,"mode":"FM"}]}"#,
        );
        let target = temp("conv_out2.json", b"");
        let (code, _, err) = run_args(&[
            "convert",
            doc.to_str().unwrap(),
            "--to-radio",
            "FTX-1",
            "-o",
            target.to_str().unwrap(),
        ]);
        assert_eq!(code, 0, "{err}");
        assert!(err.contains("note: HOME bands the FT-3185 does not have"));
        let v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
        assert_eq!(v["radio"], "FTX-1");
        assert_eq!(v["channels"][0]["number"], "1");
    }

    #[test]
    fn convert_with_to_writes_the_file_of_the_converted_document() {
        let doc = temp("conv_to_ftx1.json", FTX1_DOC.as_bytes());
        let mut image = vec![0u8; 6356];
        image[..6].copy_from_slice(b"AH087N");
        let tpl = temp("conv_to_tpl.bin", &image);
        let out_path = temp("conv_to_out.bin", b"");
        let run_to = |to: &str, extra: &[&str]| {
            let mut a = vec![
                "convert",
                doc.to_str().unwrap(),
                "--to-radio",
                "FT-3185",
                "--template",
                tpl.to_str().unwrap(),
                "--to",
                to,
                "-o",
                out_path.to_str().unwrap(),
            ];
            a.extend_from_slice(extra);
            run_args(&a)
        };
        for to in ["ft3185_image", "ft3185_wire", "ft3185_rt"] {
            let (code, _, err) = run_to(to, &["--force"]);
            // an RT file needs the vendor parts of an RT template; the image template cannot supply them
            if to == "ft3185_rt" {
                assert_eq!(code, 1, "{err}");
                continue;
            }
            assert_eq!(code, 0, "{to}: {err}");
            assert!(err.contains("note:"), "{err}");
            let built = std::fs::read(&out_path).unwrap();
            let parsed = jayt_core::parse(&built).unwrap();
            assert_eq!(parsed.detected().format, to);
            let doc = parsed
                .export(ExportOptions {
                    mode: ExportMode::Lossless,
                    country: None,
                })
                .unwrap();
            assert_eq!(doc["channels"][0]["name"], "ABC", "{to}");
            assert_eq!(doc["channels"][0]["freq_hz"], 145_600_000, "{to}");
        }
        // --json: the notes go into the JSON value, not to stderr; a format jayt cannot build is a usage error
        let (code, out, err) = run_to("ft3185_image", &["--json", "--force"]);
        assert_eq!((code, err.as_str()), (0, ""), "{out}");
        let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        let notes = v["notes"].as_array().unwrap();
        assert!(
            notes.iter().any(|n| n.as_str().unwrap().contains("HOME")),
            "{v}"
        );
        let (code, _, err) = run_to("ftx1_rt", &[]);
        assert_eq!(code, 2, "{err}");
    }

    #[test]
    fn import_builds_the_file_back_from_lossless_and_from_plain_with_a_template() {
        let f = adms();
        let original = std::fs::read(&f).unwrap();
        let (_, lossless, _) = run_args(&["export", "--lossless", f.to_str().unwrap()]);
        let ldoc = temp("imp_lossless.json", lossless.as_bytes());
        let out = temp("imp_out1.FTX-1", b"");
        let (code, _, err) = run_args(&[
            "import",
            ldoc.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(std::fs::read(&out).unwrap(), original);

        let (_, plain, _) = run_args(&["export", f.to_str().unwrap()]);
        let pdoc = temp("imp_plain.json", plain.as_bytes());
        let out = temp("imp_out2.FTX-1", b"");
        let (code, stdout, err) = run_args(&[
            "--json",
            "import",
            pdoc.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
            "--to",
            "ftx1_adms",
            "--template",
            f.to_str().unwrap(),
            "--country",
            "UK",
        ]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(std::fs::read(&out).unwrap(), original);
        let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(v["bytes"], original.len());
        assert_eq!(v["errors"], 0);
        // the bare image
        let img = temp("imp_out3.img", b"");
        let (code, _, err) = run_args(&[
            "import",
            pdoc.to_str().unwrap(),
            "-o",
            img.to_str().unwrap(),
            "--to",
            "ftx1_image",
        ]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(std::fs::read(&img).unwrap().len(), 129_011);
    }

    #[test]
    fn import_builds_an_rt_file_back_and_refuses_a_document_without_a_country() {
        let f = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../conformance/files/synthetic_ftx1_rt_basic_new.FTX1");
        let original = std::fs::read(&f).unwrap();
        let (_, lossless, _) = run_args(&["export", "--lossless", f.to_str().unwrap()]);
        let ldoc = temp("imp_rt_lossless.json", lossless.as_bytes());
        let out = temp("imp_rt_out.FTX1", b"");
        let (code, _, err) = run_args(&[
            "import",
            ldoc.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(std::fs::read(&out).unwrap(), original);
        // without a recorded country the import is refused until the user names it
        let mut doc: serde_json::Value = serde_json::from_str(&lossless).unwrap();
        doc["vendor"]["rtsystems"]
            .as_object_mut()
            .unwrap()
            .remove("conversion");
        let bare = temp("imp_rt_bare.json", doc.to_string().as_bytes());
        let (code, _, err) = run_args(&[
            "import",
            bare.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert_eq!(code, NOT_IMPLEMENTED, "{err}");
        assert!(err.contains("missing-country"), "{err}");
        let (code, _, err) = run_args(&[
            "import",
            bare.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
            "--country",
            "4",
        ]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(std::fs::read(&out).unwrap(), original);
    }

    #[test]
    fn import_refuses_what_it_cannot_build_and_a_result_with_errors() {
        let f = adms();
        let (_, plain, _) = run_args(&["export", f.to_str().unwrap()]);
        let out = temp("imp_out4.FTX-1", b"");
        let o = out.to_str().unwrap();
        // not JSON, missing, bad template, bad country
        let junk = temp("imp_junk.json", b"not json");
        assert_eq!(run_args(&["import", junk.to_str().unwrap(), "-o", o]).0, 1);
        assert_eq!(run_args(&["import", "/no/such", "-o", o]).0, 1);
        let pdoc = temp("imp_plain2.json", plain.as_bytes());
        let p = pdoc.to_str().unwrap();
        assert_eq!(
            run_args(&["import", p, "-o", o, "--template", "/no/such"]).0,
            1
        );
        assert_eq!(
            run_args(&["import", p, "-o", o, "--country", "Atlantis"]).0,
            2
        );
        // a format that is not built is not implemented (2)
        let (code, _, err) = run_args(&["import", p, "-o", o, "--to", "no_such_format"]);
        assert_eq!(code, 2, "{err}");
        // a document without container facts is built from the defaults of the spec, with notes (rule template_free)
        let mut d: serde_json::Value = serde_json::from_str(&plain).unwrap();
        d["vendor"]["adms19"] = serde_json::json!({});
        let bare = temp("imp_bare.json", d.to_string().as_bytes());
        let (code, _, err) = run_args(&["import", bare.to_str().unwrap(), "-o", o]);
        assert_eq!(code, 0, "{err}");
        assert!(
            err.contains("note: ADMS-19 container written from the common facts"),
            "{err}"
        );
        // a document error (1)
        d["channels"][0]["freq_hz"] = serde_json::json!("fast");
        let badv = temp("imp_badv.json", d.to_string().as_bytes());
        assert_eq!(
            run_args(&[
                "import",
                badv.to_str().unwrap(),
                "-o",
                o,
                "--template",
                f.to_str().unwrap()
            ])
            .0,
            1
        );
        // a result with a check error is not written without --force
        let mut d: serde_json::Value = serde_json::from_str(&plain).unwrap();
        d["channels"][0]["mode"] = serde_json::json!(31);
        let enum_bad = temp("imp_enum.json", d.to_string().as_bytes());
        let target = temp("imp_out5.FTX-1", b"");
        std::fs::remove_file(&target).unwrap();
        let t = target.to_str().unwrap();
        let (code, _, err) = run_args(&["import", enum_bad.to_str().unwrap(), "-o", t]);
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("nothing was written"), "{err}");
        assert!(!target.exists());
        let (code, _, err) = run_args(&["import", enum_bad.to_str().unwrap(), "-o", t, "--force"]);
        assert_eq!(code, 0, "{err}");
        assert!(target.exists());
        // an unwritable target
        let (code, _, _) = run_args(&["import", p, "-o", "/no/such/dir/x"]);
        assert_eq!(code, 1);
    }
}

#[cfg(test)]
mod radio_tests;
#[cfg(test)]
mod write_tests;

#[cfg(test)]
mod yaml_tests;
