# Safety rules for anything that talks to a radio

These rules are hard. The authoritative data is in `spec/dictionary/protocol_*.json`
(`read_allowlist`, `write_set`, `deny`); this page explains them. `AGENTS.md` repeats them for agents.

## Tiers

| Tier | May send | Enabled by |
|---|---|---|
| **read** | only `read_allowlist` (identification, image block reads, menu reads, channel reads) | always |
| **write** | only `write_set`: the image block writes, the post-write save command, the menu set items the vendor program sends (FTX-1); the clone transfer (FT-3185) | CLI `--live --backup-dir DIR`; MCP `--allow-write --backup-dir DIR` (plan token; a live write to a real port is off in this build, see "The MCP server in this build"); desktop: plan, backup folder, typed model name, `write` (refused on a real port in this build, see "The desktop application in this build"); web: none (the write flow is shown as refused on every real port; no write member, see "The web tool's read path") |
| **operate** | reserved; no allowlist defined | not implemented; needs an owner decision (SPEC Q3) |
| **deny** | never, whatever the tier: transmit, power off, reset, firmware, VOX on | — |

## The read path of the command-line tool

`jayt ports`, `identify`, `read` and `capture decode` (SPEC R11). What each does, and what it cannot do:

- `ports` lists the serial ports that can be a radio's programming port: the USB vendor and product id match a radio of the spec and, where the OS reports the USB interface number, the interface is a `programming: true` port of `link.transport.ports` (the FTX-1's CAT-1, not CAT-2). `--all` lists every port with its class (`candidate`, `interface_unknown`, `not_programming`, `other`) and the reason. It opens nothing and picks nothing; on macOS only the `/dev/cu.*` device of a pair is listed. A USB id match is a candidate, never proof (the CP2105 id is shared by other devices).
- `identify --port P [--baud auto|N]` and `read --port P -o FILE [--plan rt|adms|none] [--opt-in cat_settings|p105]... [--ex PP-QQ-RR]... [--capture FILE]` (FTX-1), `read --radio ft3185 --port P -o FILE` (clone receive) send only what the machines build on a **read-path gate** of the embedded dictionary: a frame outside `read_allowlist`, and every set form, is refused inside the machine and ends the sequence (exit 4); it never reaches the transport. The FT-3185 receive sends only the acknowledgements its read entries admit.
- `identify` without `--port` probes, one after the other, only the FTX-1 ports that `ports` offers (class `candidate` or `interface_unknown`), with the same identify machine on a read-path gate (the read allowlist only; no baud search unless `--baud auto`). Ports of class `not_programming` or `other` are never opened. FT-3185 ports are listed, not probed: the radio starts the clone. A port that answers is reported with the `jayt read --port ...` command to use; the user still has to type it. `--capture` needs `--port`.
- `read` and `identify --port` need an explicit `--port`; `read` has no automatic choice and no default port. The only inputs are the flags: no environment variable and no configuration file is read, so none can open an opt-in or change a list. The opt-ins are the `--opt-in` flags the user types, limited to the two the read path implements (`cat_settings`, `p105`); the write opt-ins (`link_change`, `rt_extra`) are rejected as unknown values.
- Before the port is opened, the command refuses an output file (`-o`, `--capture`) that already exists (exit 1) unless `--force` is given. The location is the user's choice, a repository included; keeping real radio data out of this repository is the job of its commit hooks (`tools/check_no_radio_data.py`), not of the tool. Without `-o`, `read` writes the image to stdout, but only when stdout is not a terminal (on a terminal it refuses with exit 2); all messages then go to stderr, and `--json` needs `-o`. The image file is created only after the read ended as `completed`; a failed read leaves none. `--capture` is written in every case, so a failed session can be examined.
- `read --progress` shows how far the sequence is on stderr (one updating line on a terminal, else a line per phase and per 10 %); it changes nothing that is sent.
- The image file is the raw radio image as the radio holds it (FTX-1 `memory_usage` bytes; for the FT-3185 the image assembled from the clone frames), not the ADMS-19, RT Systems or wire container; the command prints what `jayt detect` makes of it.
- Exit codes: 0 completed, 1 the sequence aborted (no answer, bad frame, disconnect, timeout, ...) or the port could not be opened, 2 usage, 4 a gate or identity check refused.
- `write FILE` (SPEC R11): **a dry run unless `--live`**. FILE is the radio image itself (found by content: `ftx1_image` or `ft3185_image`, as `read` writes it); any other format (a vendor, RT Systems, ADMS or wire file) is refused with exit 4, because an image built from such a file without the radio's current content would carry defaults, and a write never uses defaults. `check` (R10) runs on the image first; **any error refuses the write (exit 4) and no option overrides that** (there is no `--force`; `--all-blocks` writes every planned block, `--force-capture` only replaces a capture file). The dry run plans every frame (blocks, EX sets from `--ex PP-QQ-RR=VALUE`, CAT sets from `--cat FRAME`) and runs each through the **write-path gate** (`write_set`); it opens no port, also when `--port` is given, sends nothing and exits 0 with the plan (counts, address ranges, the gate verdict; `--json` adds the machine's details), or 4 when the machine or the gate refuses it (for example `link_change`, a wrong size or model). `--opt-in` takes only the write path's keys of the spec (`cat_settings`, `link_change`, `rt_extra` for the FTX-1; `p105` and unknown keys are rejected; the FT-3185 has none).
- A **live** write (`--live`) refuses in this order, each before any port is opened: `--port` missing (exit 2); `--backup-dir` missing, not an existing directory, or not writable (exit 4); a capture file that exists (exit 1); the file's format or its check (exit 4); the machine's refusal of the plan (exit 4); then the plan is shown and the **typed confirmation** is asked (SAFETY step 7): the radio's model name, exactly (`FTX-1` or `FT-3185`; typed on a terminal, else `--confirm TEXT`); a wrong or missing text is exit 4 and nothing is sent.
- **Live writes to a real port are enabled for the FT-3185 and the FTX-1** in the command line and the MCP write tier (owner: the FT-3185 2026-11-12, the FTX-1 2026-11-13, each after both conditions of "Before the first live write" were met for it). The radios are listed in one place, `LIVE_WRITE_RADIOS` in `jayt-core` (`protocol::gate`); three independent checks ask it: `live_writes_enabled` in `crates/jayt-cli/src/radio_cmds.rs` (a radio not in the list ends with exit 4, "live writes to a radio are not enabled in this build for this radio", and nothing opened), the entry of `jayt-serial` that opens a port (`LiveError::WritesNotEnabled` before anything is opened) and the driver (a write-path machine of a radio not in the list, or one that names no radio, is refused on a transport that reaches a radio). Before the first open, `write` also checks the port: it must be in the list the operating system gives now, offered by the classification (a programming port; not the FTX-1's CAT-2) and, where the classification knows the radio, a port of the image's radio (`port_not_offered`, exit 4, nothing opened). The desktop app, the web tool and the Python and JavaScript transports still refuse every write on a real port. The whole live flow runs on the scripted transport of the test builds (and in CI); no test opens a port: backup read immediately before the write, stored in `--backup-dir` as a **new file** (`jayt-backup-<radio>-<UTC time stamp>-<sha256 start>.bin`, never overwriting, fsynced before the first write frame; the FTX-1 also gets a `.json` with the identity and the EX and CAT values), identity and firmware checks, the block writes, PS9 and restart (FTX-1), read-back and compare. The FT-3185 flow reads the radio with the clone receive first and writes with the clone transfer afterwards; both need the radio put into the right mode by hand.
- `write` exit codes: 0 written and read back equal (or the dry run), 1 the sequence aborted (timeout, disconnect: the radio may be half written; the message names the backup) or an I/O failure, 2 usage, 3 written but the read-back differs, 4 refused before anything was written. `--progress` and `--capture` work as in `read`; the capture of a live write holds the write run only.
- The scripted transport and the made-up port list used by the tests are selected by options that exist only in test builds; the unit tier checks on the real binary that the option is rejected and absent from the executable.
- A capture records every frame both ways with time stamps, including the radio's identity answers; treat it like the image: never commit it to this repository (`.gitignore` covers `captures/` and the extensions; the pre-commit hook `tools/check_no_radio_data.py` blocks radio files by content).

- The serial driver refuses a write-path machine on a transport that reaches a radio unless its radio is in `LIVE_WRITE_RADIOS` (today the FT-3185 and the FTX-1); a machine that names no radio counts as not enabled.

## The desktop application in this build (`apps/desktop`)

The Tauri application (SPEC R17, ADR 0007) reads from a radio and has the write flow of R17: `write_plan` and `write`.
**Live writes to a real radio follow the comms library**, as for `jayt write`: a radio of `LIVE_WRITE_RADIOS` (`jayt-core`;
today the FT-3185 and the FTX-1) may be written after the full flow below, any other radio ends at the refusal "live writes
are not enabled in this build", before any port is opened. The crate has no switch of its own. `Service::write` asks the
`Radios` it runs on whether a write of the image's radio may run (`Radios::writes_enabled(radio)`); the trait's default is the
core's `live_writes_allowed`, the serial radio (`SerialRadios`) keeps it, and only the scripted radios of the test builds
override it. Two independent refusals sit below that, as for the command line: the entry of `jayt-serial` that opens a real
port (`run_on_port_with_sink`, the trait's default `run_write`) asks the same list before it opens anything
(`LiveError::WritesNotEnabled`), and the serial driver refuses a write machine of any other radio on a transport that reaches
a radio. No test opens a port: the tests use the scripted radios.
Adding a radio to the list is a change that needs the owner's approval and the conditions of "Before the first live write";
it cannot be done from the web view, a setting, an environment variable or a command argument. `tests/config.rs` proves that
the trait's default is the core's answer and the serial radio does not override it, that every `true` is inside the cfg-gated scripted radio, that no file but
`commands/write.rs` names a `WriteRequest`, and that nothing in the crate builds a write machine or a gate (they come from
`jayt_serial::live`, from the embedded `write_set`).

### The write flow of the desktop application

- **`write_plan {port, all_blocks?, opt_ins?, ex?, cat?}`** is the dry run of `jayt write`. The image comes from the native "open"
  dialog, shown by Rust: the web view never supplies a path, bytes or a file name. The front end of this build sends only the
  port; `all_blocks`, `opt_ins`, `ex` and `cat` are the command line's options and are checked the same way (the front end
  offers no way to send them). Checks, in this order, with nothing opened and nothing sent: the arguments; the port (in the
  current list, offered by `jayt_serial::classify`, and when its classification knows the radio, the radio of the image);
  the image by content (only `ftx1_image` and `ft3185_image`; any other format is refused, as `jayt write` does);
  `WriteRequest::validate` (size, model, write-path opt-ins, EX items and CAT frames); `check` (R10: **any error refuses, and
  nothing overrides it**); then the plan: every frame through the write-path gate on a transport that cannot send. A plan the
  gate or the machine refuses (for example `link_change`) is returned with status `refused` and no plan id. A plan that
  passes returns the facts to show (image name, format, size and sha256, radio, address ranges, planned blocks, the options,
  the steps of a live write, the text to type, whether this build can write at all) and a **plan id**.
- **Plan id.** Random (64 hex digits after `jayt-plan-`, from the operating-system-seeded keyed hash of `std`, the way the MCP
  plan token is made), in memory only, **single use**, valid for 10 minutes (`PLAN_LIFETIME`), at most 16 open at a time. It is
  bound to the port, the radio, the sha256 of the image bytes and every option: the plan holds the bytes themselves, so the
  bytes written are the bytes planned, and a digest check runs again before the write.
- **`choose_backup_dir`** shows the native "choose a folder" dialog; the folder must exist and accept a new file (probed with a
  file that is removed again). The web view never names the folder: `write` uses the one the user chose.
- **`write {plan_id, confirmation}`** is the only way to a write. It refuses, each before any port is opened, in this order:
  another radio operation runs (`busy`, shared with identify and read: the plan is kept); the plan id is unknown, used or
  expired (an expired plan is dropped); the port is no longer offered or no longer the radio's; no backup folder was chosen, or
  it is no longer usable; the **typed confirmation** is missing or not the radio's model name, exactly (`FTX-1` or `FT-3185`,
  the name in the spec's link description, as `jayt write --confirm` takes it: no blanks, no case folding). Up to here the plan
  is kept, so a typing mistake does not use it up. Then the plan is taken out of the table (single use, whatever happens next),
  its digest is checked and the request validated again, and then `Radios::writes_enabled` is asked for the image's radio: for a radio
  outside `LIVE_WRITE_RADIOS` the call ends with "live writes are not enabled in this build ... Nothing was opened or sent". A
  radio that may be written goes on to the live flow of `jayt write --live`: FT-3185: the radio is read with the
  clone receive first and the image is the backup; FTX-1: the machine asks for its backup. Either way the backup is stored as a
  **new file** in the chosen folder (`jayt-backup-<radio>-<UTC time stamp>-<sha256 start>.bin`, never overwriting, fsynced
  before the first write frame; the FTX-1 also gets a `.json` with the identity and the EX and CAT values) by the same module
  as the command line (`jayt_serial::backup`). Then identity and firmware checks, block writes, restart, read-back and compare.
  The answer is the machine's ending (`completed`, `written_different`, `aborted`, `refused`) with the backup path and, for
  a read-back that differs or a write that stopped, the words that name the backup.
- **The confirmation phrase** is the radio's model name, as on the command line. The Radio tab shows it ("Type FTX-1 to
  confirm") and enables the Write button only when the text is exact and a plan and a backup folder exist; Rust checks the text
  again, so the check does not depend on the front end.
- The tab says, next to the plan, that live writes are not enabled in this build whenever the plan reports it, and what a live
  write would do. The write section exists only on a host that provides the three members (`planWrite`, `chooseBackupDir`,
  `write`): the web tool does not and keeps refusing every write.
- Tests (both tiers): unit tests of the order of the checks (with a radio that fails the test when it is reached), the plan
  id (single use, expiry, binding to the bytes, port and radio, the limit), the confirmation, the refusal on a radio without
  write support and on the serial radio's own `run_write`, the busy lock, the FT-3185 backup read; configuration tests
  (exactly the eight commands, the capability, no other switch); integration tests that replay the write transcripts of
  `conformance/protocol/` through `write_plan` and `write` on the scripted radio (plan, outcome, frames, progress, the backup
  file and its sidecar, the messages, single use) and the TypeScript side with a fake bridge. `tests/no_test_hook.rs` proves on
  the built executable that the scripted radio is not in it and that the refusal text is.

What the web view may ask for, and what the Rust side checks (`src-tauri/src/commands.rs`):

- `list_ports` lists and classifies the ports; it opens nothing. `identify` and `read` take a port **name** that must be in
  the list the operating system gives at that moment and be one that `jayt_serial::classify` offers (class `candidate` or
  `interface_unknown`); a made-up name, a CAT-2 port or a non-USB port is refused before it is opened (`port_not_offered`).
- The request is validated by `jayt_serial::live` before the port is opened (unknown radio, unknown plan, an FT-3185 read with
  FTX-1 options). The machines are built on **read-path** gates of the embedded dictionary: a frame outside `read_allowlist`
  and every set form is refused inside the machine, before the transport. The two read opt-ins (`cat_settings`, `p105`) are
  offered as unticked checkboxes in the Radio tab and travel **by key** in `opt_ins` of `read`; the command hands the keys
  unchanged to `ReadRequest.opt_ins`, and `Request::validate` refuses any key the read path does not have (a write-path key
  such as `link_change` or `rt_extra`, an unknown word, any key for the FT-3185) before the port is opened. The TypeScript
  side refuses a `cat`/`p105` flag that disagrees with the keys, so no opt-in is ever made up from a flag, and no UI or
  platform code builds a frame. The text next to each checkbox is the `label` and `doc` of the `read_allowlist` entry it opens,
  generated from the dictionary. `read` accepts optional EX menu keys like `jayt read --ex`, which the machine and the gate
  check; the front end sends none. `identify` has a button too (FTX-1 only; the identity reads of the read allowlist).
- One radio operation at a time: a second `identify`, `read` or `write` while one runs is refused (`busy`). Planning opens no port and takes no lock.
- The application does nothing at start-up: no port is listed, opened or probed until the user presses a button of the Radio
  tab. No environment variable and no configuration file is read, and nothing can widen a list.
- Files: the web view never supplies a path. `open_file` and `save_file` show the operating system's own dialogs from Rust and
  read or write only the file the user picks there; the capture of a read (optional: the Radio tab's "Record the exchange"
  checkbox, off by default, sets `capture`) is saved the same way, to a place the user chooses, also for a read that failed. Treat a capture like an image: do not commit it.
- The scripted radio the tests use (`ScriptedRadios`) exists only under `cfg(test)` or the `integration` feature; the unit tier
  checks on the built executable that it is not in it, and that the write commands, the refusal text for a real port and no test-only text are.
- Window hardening: a Content-Security-Policy (`default-src 'self'`, scripts from `'self'` plus `'wasm-unsafe-eval'` for the
  core, no `unsafe-eval`, no remote origin), no global Tauri object, a frozen prototype, no asset protocol, one capability for
  the one window that grants the eight commands and no plugin or core permission. `tests/config.rs` proves that the commands
  registered, declared and permitted are the same eight and that only `write_plan` and `write` can write.
- Every live session with a real radio (a read included) needs the owner's go in that session. The tests never open a port. Until the
  Rust write path has been shown to produce the oracle's frames and a live write of an unchanged backup has read back byte-identical
  with the owner present, every change to a real radio goes through the owner's existing tools.

## The write machines in the language bindings

The Python package (`jayt.Ftx1Write`, `jayt.Ft3185Write`) and the JavaScript package (`Ftx1Write`, `Ft3185Write`) have the write machines of the core (SPEC R13, R14, ADR 0015). **They exist so that tests and later tools can drive them; they are not enabled on real radios.**

- One implementation: `jayt_core::api::machine::Machine::ftx1_write` and `::ft3185_write` build the machine; the bindings only convert arguments. The constructor loads the **write-path gate** of the embedded spec (`write_set` of `protocol_*.json`) with the opt-ins the caller names. The opt-ins a caller may name are derived from the `write_set` (`cat_settings`, `link_change`, `rt_extra`); an unknown key, and `p105`, which stays closed on the write path, are refused before a machine exists. Nothing in a binding builds a `send` action, takes a frame, or widens a list: no option, environment variable or file does.
- A write machine is a **dry run unless `live` is set**: it plans and gates every frame and sends nothing. A live FTX-1 write is refused (`backup_dir_missing`) unless the caller says it has a place for the backup (`backup_dir_given`), then hands the full backup over as a `save_backup` action and sends nothing more until `backup_saved()`. The checks of the core (model, firmware, image size, read-back and compare) are the core's and are the same in both languages. The FT-3185 write is refused without a backup image of the same radio.
- The block keys are supplied by the caller (`keys`, then `key_seed`): a key only obscures the payload, it is no secret and no frame is admitted or refused by it.
- **Real ports refuse every write machine, in every transport, before a port is opened or a byte is sent.** Python: `jayt.serial.run` and `run_on_port` refuse a machine whose `path` is not `read` and, separately, an instance of a write class; `run_on_port` does so before `open_port` is called. JavaScript: `runMachine` refuses a write-path machine on a transport that `reachesRadio`, and calls the optional `checkMachine` of the transport; `WebSerialTransport` and `NodeSerialTransport` each refuse a write-path machine in their own `checkMachine` and in `open(..., machine)`, which refuses before the port object or port is touched. `apps/web` additionally refuses a machine whose `path` is not `read` before it opens a port, and `Platform.radio` has no write member. The tests prove each refusal with a port object that fails the test when it is opened, written or read.
- Only the simulated and scripted transports of the tests run a write machine: the conformance transcripts of `conformance/protocol` (20 write transcripts) are replayed through both bindings, frame for frame, with the outcome and the backup the transcript records. A live session against a radio, through a binding or otherwise, still needs the owner's go in that session, and until the condition of "Before the first live write" is met every change to a real radio goes through the owner's existing tools.

## The MCP server in this build (`jayt mcp`)

`jayt mcp` serves MCP on stdio (SPEC R12). **By default it has the read-only tier**: 23 tools, files (`file_detect`, `file_check`, `file_info`, `file_export`, `file_import`, `file_diff`, `file_dump`, `channels_get`, `channels_set`, `channels_delete`, `settings_get`, `settings_set`, `convert`), lookup (`dict_lookup`, `dict_search`, `cat_describe`, `tones`, `spec_version`) and radio read (`radio_list_ports`, `radio_identify`, `radio_read`, `radio_get_setting`, `radio_get_channel`). **With `--allow-write --backup-dir DIR` it registers exactly three more**: `radio_write_plan`, `radio_write` and `radio_set_setting`. Each tool description starts with its tier:

| Tier text | Tools | What they may do |
|---|---|---|
| `[read-only, file]` | `file_detect`, `file_check`, `file_info`, `file_diff`, `file_dump`, `channels_get`, `settings_get` | read files by path |
| `[read-only, file; writes a new output file]` | `file_export`, `file_import`, `channels_set`, `channels_delete`, `settings_set`, `convert` | write a NEW file at a path the caller gives; an existing file is refused unless `force: true`; `channels_set`/`channels_delete`/`settings_set` build the file from the input (as template), run the check (R10) and write nothing when it finds an error; the input is never an output; never a radio |
| `[read-only, lookup]` | `dict_lookup`, `dict_search`, `cat_describe`, `tones`, `spec_version` | read the embedded spec; `cat_describe` only asks the gates about a frame, it sends nothing |
| `[read-only, radio]` | `radio_list_ports`, `radio_identify`, `radio_read`, `radio_get_setting`, `radio_get_channel` | the read path of the CLI, with the same gates: frames of `read_allowlist` only; an explicit `port` (only `radio_identify` without a port probes the FTX-1 candidate ports, like `jayt identify`); opt-ins only `cat_settings` and `p105` |
| `[write, radio]` | `radio_write_plan`, `radio_write`, `radio_set_setting` | plan a write (a dry run) and write with the plan token; only with `--allow-write --backup-dir`; each description says that a live write to a real serial port is not enabled in this build |

### The write tier

- **Flags.** `--allow-write` and `--backup-dir DIR` go together: one without the other is refused at start (exit 2). `DIR` must be an existing directory that accepts a new file (checked at start with a probe file that is removed again; exit 2 otherwise). The default (`--read-only`, or no flag) registers no write tool; a call to one is a protocol error. `--allow-operate` stays refused (reserved, empty allowlist). A tool's input schema has no property that opens a tier, names the backup directory or confirms a write, and tools refuse arguments they do not declare.
- **`radio_write_plan {port, file, all_blocks?, ex?, cat?, opt_ins?}`** runs the dry run of `jayt write` on a private copy of `file`: image formats only (`ftx1_image`, `ft3185_image`, by content), any error of `check` (R10) refuses, write-path opt-ins only, every planned frame through the write-path gate (`write_set`). It opens no port and sends nothing (not even when `port` is a real port). A refusal is a tool error and issues no token. A passing plan returns the plan and a **plan token**.
- **`radio_set_setting {port, file, key, value}`** plans the set of one FTX-1 EX menu item (`key` is `PP-QQ-RR`; the item must be in the write set) the same way and returns a plan token; the write is `radio_write`. It is plan-then-token, not one call, because ADR 0005 requires a plan token from a preceding dry run for every write. It takes `file` because the write machine always takes the image it writes: the blocks of that image that differ from the backup read at write time are written together with the EX item, so the file should be the image read from that radio just before.
- **Plan token.** An opaque random value (64 hex digits after `jayt-plan-`, from the operating-system-seeded keyed hash of `std`), held in the server process only and never stored. It is bound to the port, the radio, the sha256 of the image bytes that were planned and every write option (`all_blocks`, EX items, CAT frames, opt-ins). It is single use, expires after 10 minutes (`TOKEN_LIFETIME`), and is gone when used, refused or expired. At most 16 plans wait at the same time.
- **`radio_write {token}`** is the only way to a write. It refuses (nothing opened, nothing sent) when another write runs on the server (checked first, the token is kept), when the token is unknown, used or expired, and when the file no longer has the planned sha256. Then it runs the live flow of `jayt write --live` on a private copy of the bytes it just hashed, so the bytes written are the bytes planned, with the **server's** `--backup-dir` and the model name of the plan as the confirmation: **the token is the confirmation** (step 7 of the write procedure); the typed confirmation of the command line is not asked. It is the command line's flow, not a second copy: full backup read into the backup directory (a new file, fsynced) before the first write frame, identity and firmware checks, write, restart, read-back and compare. A model mismatch, a firmware too old, a failed backup, a missing acknowledgement or a read-back that differs end it with the command line's exit code and text as a tool error.
- **A live write to a real serial port is enabled for the FT-3185 and the FTX-1.** `radio_write` runs the command line's flow, so it asks the same switch and port check (`live_writes_enabled`, `port_for_write`, then the two checks in `jayt-serial`, all from `LIVE_WRITE_RADIOS`): a write with a valid token runs on the real port of the plan after the backup read, and `radio_set_setting` (an FTX-1 EX item) writes that item the same way. A port that is not listed and offered at write time ends the call (exit code 4) with nothing opened. The tests run the flow over the scripted transport only.
- **`radio_set_channels` is not built.** It needs partial block writes (ADR 0006, still proposed); it is absent from the tool list and a call to it is a protocol error.
- The values of a tool reach the command as `--option=value` and the file after `--`, so a value that starts with a dash cannot become an option; the scratch directory that holds the copy is private (mode 0700 on Unix) and removed afterwards. One write runs at a time per server.
- Tested before any frame reaches the transport (the port list's only port fails the test when opened): no token, a wrong, used, expired or voided token, a changed or missing file, a file that is not a radio image, an image with check errors, an image with the wrong model code, an EX item or CAT frame outside `write_set`, an opt-in of the read path. A server without `--backup-dir` does not start. The recorded write transcripts (`ftx1_write_ok`, `ft3185_write_ok`, `ftx1_write_cat_settings` and the refusals and aborts) run through the three tools with the backup stored in the backup directory (`tests/mcp.rs`); `tests/no_test_hook.rs` proves on the normal build that the three tools are listed and that `radio_write` with a valid token ends at the not-enabled message without a port error.

### Everything else

- Nothing at run time widens the gates: no environment variable or file is read, the allowlists come from the embedded dictionary, and the MCP client can give a tool only the arguments of its schema. A live read through a tool is a live session against a radio: it needs the owner's go in that session like any other (AGENTS.md); CI uses the scripted transport.
- The scripted transport used by the tests reaches the tools only through the test-only options `--test-ports`, `--test-transcript` and `--test-backup-transcript`; they do not exist in a normal build.

## The web tool's read path (`apps/web`, WebSerial)

The web tool (SPEC R18, phase 2) reads from a radio over WebSerial in Chromium-based browsers. **It has no write path**: `Platform.radio` has no write member, the web tool never builds the write machines the `jayt` package now has, and the driver and the WebSerial transport refuse a write-path machine on a transport that reaches a radio (WebSerial reaches one). `apps/web` also refuses to start a machine whose `path` is not `read`, before it opens the port.

- The Radio tab shows the write flow as a refused state on every real WebSerial port: the message says that writing is not available in the web tool and that nothing was sent. No port is opened and no byte is written for it. The web host still has no `write`, `planWrite` or `chooseBackupDir` member. The other write states are reached in tests only, through a fake host built by a factory under `packages/ui/tests/support`, which no production code imports (ADR 0017). No environment variable, setting or run-time flag enables writes; the write switch stays `LIVE_WRITE_RADIOS` in the comms library. A web write path is deferred.
- The frames are the CLI's: the read machines of the core with their gates (`read_allowlist` of the embedded dictionary). Opt-ins are passed by key and the core refuses any key the read path does not know (a write-path key included; tested before the port is opened). The Radio tab offers the two read opt-ins (`cat_settings`, `p105`) as unticked checkboxes with the spec's own text, an Identify button (FTX-1), and a "Record the exchange" checkbox: the recording is made by the `Recorder` of the `jayt` package from the driver's `onSent`/`onReceived` hooks (it listens, it sends nothing), offered for download as a transcript file in the format of `jayt read --capture`, also after a read that failed. A recording holds the radio's identity answers: treat it like an image and do not commit it.
- The port is always the user's choice: `navigator.serial.requestPort` runs only from a click on "Choose port", filtered to the USB ids of the two radios. There is no auto-connect, no `getPorts` and nothing at page load (tested). One radio operation runs at a time.
- WebSerial needs a secure context: a page opened from `file://` does not get it (the viewer still works there, without radio); serve the tool over https or from `http://localhost` (`apps/web/README.md`). The browser asks for the port again in every page session.
- A live read through the web tool is a live session against a radio and needs the owner's go in that session like any other; CI and the tests use mock `SerialPort` objects only. R18's acceptance (a live read equal to `jayt read`) is still to be done with the owner.

## Write procedure (every implementation, no exceptions)

1. Dry run is the default: the plan (frames, blocks, addresses, counts) is produced and shown; nothing is sent.
2. A live write needs the explicit flag and a backup directory (any location the user chooses, a git repository included).
3. Identify the radio; refuse on model, image size or firmware mismatch with the file being written.
4. Full backup read immediately before the write, saved to the backup directory.
5. Write only what `write_set` allows; a frame outside it is a bug and aborts before the transport.
6. Read back and compare; report differences; non-zero exit on any difference.
7. Typed confirmation (CLI/desktop/web) or plan token (MCP) is required between plan and write.

Nothing at run time (configuration, environment, MCP client input, UI) can widen a tier. Widening is a spec change with the owner's explicit approval.

## Files built from defaults

A file `jayt` builds without a template (rule `template_free`) holds the documented factory defaults, constants and zero placeholders (adjustment values, working state), not a calibrated radio. A radio write never uses these defaults: it always starts from the full backup read immediately before the write.

## microSD MENU files

A MENU file is loaded by the radio itself, not by `jayt`, but a file `jayt` builds or writes can still do harm there. Rules (the spec data is authoritative: `fields.json`, format `ftx1_sd_body`, `assembly.menu`):

- A MENU file built or written by `jayt` always carries the length field `00 00 10 63` at its position (body 0x0FFE to 0x1001), whatever the source image or document held there; the builder says so when the source differed. A file without it makes the radio apply only part of the menu, and a file of an older firmware carries its own bytes there.
- The prefix of a built file is the model word of the source image (the fallback `83 a9` only when the image has none), because the radio refuses a MENU file with another word.
- `check` warns about a wrong length field (rule `sd_menu_length_field`) and, when a radio image is given, about a prefix that differs from its model word (rule `sd_prefix_model_word`), before anyone loads the file. Parsing and re-encoding an existing file never repairs either value.
- Never MENU LOAD a file whose length field is not `00 00 10 63`.

## How the fake radios enforce the lists

CI never talks to a radio. The data-free fake radios of `tools/fake_radio.py` (FTX-1 and FT-3185, SPEC R8/R22) sit behind a virtual-clock
transport and check **every frame they receive** against the reference gate (`tools/protocol_gate.py`, built from `spec/dictionary/protocol_*.json`)
for the path and opt-ins under test. A frame the lists do not admit is recorded in `radio.violations` and raises `RadioViolation` where it was
sent, so a host driver that widens a list, forgets an opt-in or sends on the wrong path fails the test at once. The fakes also check what a list
cannot say: PS9 after a missing acknowledgement, any write frame to a radio configured as the wrong model, usage or firmware (`forbid_writes`),
an FT-3185 host byte that is not an acknowledgement or the requested slice of the target, and any answer to an invalid or gap request.
The error injections (`conformance/protocol/`, `tools/fake_radio.py` fault modes) cover a missing answer, `?;`, a stray or late answer, a short or
truncated frame, a bad checksum, a missing acknowledgement, a disconnect mid-write, a restart after PS9, and a wrong model, usage or firmware.
The recorded exchanges are replayed in the integration tier; a test proves that every host frame of every transcript is admitted by its gate
and that no PS9 follows a block without an acknowledgement. The radio's real reaction to most injections is unknown, so the fakes model what a host
must survive, not what the radio does.

## Before the first live write

The Rust write path produces the same frames as the owner's reference for the same input (conformance), **and** a live write of an unchanged backup reads back byte-identical with the owner present. Until then, changes to real radios go through the owner's existing tools.

Status per radio:

- **FT-3185: both conditions are met (2026-11-12).** The frames equal the owner's reference implementation's for the same input, and a live write of an unchanged backup read back byte-identical with the owner present (see "Live sessions").
- **FTX-1: both conditions are met (2026-11-12).** Same frames as the reference implementation after the identity step (payloads compared; the block key byte differs by design), and a live write of the unchanged image read back with 0 differences, with the owner present (see "Live sessions").
- The switch is on for both radios (`LIVE_WRITE_RADIOS` in `jayt-core`: the FT-3185 since 2026-11-12, the FTX-1 since 2026-11-13); the command line, the MCP write tier and the desktop application follow it. The bindings' drivers still refuse every write machine on a real port (they have no backup storage yet), and the web tool has no write flow (R18).

## Live sessions

Every session against a real radio needs the owner's go in that session. Log them here: date, radio, firmware, what was sent (read / write of what), outcome.

| Date | Radio | What | Outcome |
|---|---|---|---|
| 2026-11-08 | FTX-1 | Unplanned: a builder agent ran `jayt identify` (no `--port`) while testing; it probed the one candidate port with the identify sequence (ID, VE0..VE5, A2, A1; read allowlist only, read-path gate). Not authorised by the owner beforehand; reported to the owner the same day. | The radio answered its identity; nothing was set or written. Briefs now forbid running radio commands outside the simulated transport. |
| 2026-11-08 | FTX-1 | Owner's go: `jayt ports`, `jayt identify --port`, two `jayt read` (full image, RT plan), read allowlist only. | Two reads identical; image passes `check` without errors; export → import byte-identical; every host frame admitted by the gate. |
| 2026-11-08 | FT-3185 | Owner's go: clone receive with `jayt read --radio ft3185` (first attempt: no byte in 300 s, the port was opened before the radio re-enumerated; second: the radio repeated its start frame, jayt stopped), a diagnostic receive sending only the acknowledgement `06 01 07` after 50 ms (complete; the radio repeated its start frame once), then `jayt read` with repeated start frames answered. | Complete image, byte-identical to the diagnostic receive; `check` without errors; export → import byte-identical; only `06 01 07` sent. New quirk start_repeat recorded. |
| 2026-11-08 | FTX-1, FT-3185 | Owner's go: comparison reads with the owner's existing tool (FTX-1 full image, plan rt; FT-3185 clone receive), read allowlist only. | Both images byte-identical to the jayt reads of the same session (M2 criterion "live read equals the owner's existing read"). |
| 2026-11-12 | FT-3185, FTX-1 | Owner's go, reads only. FT-3185: `jayt read --radio ft3185`, the desktop application and the web tool (Chromium, WebSerial). FTX-1: `jayt read` twice and the desktop application. | FT-3185: the three images are byte-identical; only the acknowledgement `06 01 07` was sent (205 times in the CLI read); `check` finds 0 errors. FTX-1: the images are identical outside the volatile bytes (the management counter and the MAIN working-channel record, now marked `volatile` in the spec); frames sent: `ID;` 1, `VE0;` to `VE5;` 6, 128 block reads, all admitted by the read gate; `check` finds 0 errors. Findings: the Save image button vanished after the switch to the Overview (fixed), the FT-3185 needs the knob held until the transfer starts (hint added to the CLI and the Radio tab), and the volatile bytes. R17 and R18 live-read acceptance: met (the FTX-1 web read was not done; the owner judged the desktop result enough). |
| 2026-11-12 | FT-3185 | Owner's go: the first live write with jayt, an unchanged backup. Frame conformance first: for the reference request sequence (start, 0+16, 48..6339 in 32-byte steps, 6340+16, end) and the same target, jayt's write machine and the owner's reference implementation sent byte-identical frames (201). Then `jayt write --live` of the image read the same evening, with a local, uncommitted build in which the write refusals were lifted for this session only: clone receive as the backup (stored as a new file, byte-identical to the target), clone transfer answering 203 radio requests (sent: 2 × `06 01 07`, 203 data frames, each equal to the target slice, none touching 0x10-0x2F), then a read-back with the unmodified `jayt read`. | The read-back is byte-identical to the target. Both conditions of "Before the first live write" are met for the FT-3185. |
| 2026-11-12 | FTX-1 | Owner's go: the first live write with jayt, an unchanged image. Frame conformance first (no radio): for the same simulated radio and target, jayt's write machine and the owner's reference implementation sent the same frames in order and content after the identity step (backup: 126 block reads and 402 EX reads; 102 block writes; PS9; restart probe; 102 read-back block reads); the block frames differ only in the key byte, which obscures the payload (the reference draws it at random), so the decoded payloads were compared; the identity step differs by design (jayt reads ID/VE0-VE5 once, the reference twice; all read-allowlist reads). Then `jayt write --live --all-blocks` of the unchanged image (an unchanged image writes no block without --all-blocks), with a local, uncommitted build in which the write refusals were lifted for this session only: 743 frames sent (1 ID, 7 VE incl. the restart probe, A2/A1, 402 EX reads, 228 block reads, 102 block writes, 1 PS9), every one admitted by the write gate; backup stored as a new file before the first write. | Read-back 0 differences. A separate read with the unmodified `jayt read` afterwards: the written ranges (0x2079-0x2A7C, 0x70D6-0x1F7F2) are byte-identical to the target and the backup; outside them only the volatile bytes (management counter, MAIN working-channel record) differ, as between two reads without a write. Both conditions of "Before the first live write" are met for the FTX-1. |
