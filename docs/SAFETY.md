# Safety rules for anything that talks to a radio

These rules are hard. The authoritative data is in `spec/dictionary/protocol_*.json`
(`read_allowlist`, `write_set`, `deny`); this page explains them. `AGENTS.md` repeats them for agents.

## Tiers

| Tier | May send | Enabled by |
|---|---|---|
| **read** | only `read_allowlist` (identification, image block reads, menu reads, channel reads) | always |
| **write** | only `write_set`: the image block writes, the post-write save command, the menu set items the vendor program sends (FTX-1); the clone transfer (FT-3185) | CLI `--live --backup-dir DIR`; MCP `--allow-write --backup-dir DIR`; desktop/web: explicit write flow |
| **operate** | reserved; no allowlist defined | not implemented; needs an owner decision (SPEC Q3) |
| **deny** | never, whatever the tier: transmit, power off, reset, firmware, VOX on | — |

## The read path of the command-line tool

`jayt ports`, `identify`, `read` and `capture decode` (SPEC R11). What each does, and what it cannot do:

- `ports` lists the serial ports the operating system knows, with USB vendor and product id and description. It opens nothing and picks nothing; the ids of the radios' bridges are shown only as a hint.
- `identify --port P [--baud auto|N]` and `read --port P -o FILE [--plan rt|adms|none] [--opt-in cat_settings|p105]... [--ex PP-QQ-RR]... [--capture FILE]` (FTX-1), `read --radio ft3185 --port P -o FILE` (clone receive) send only what the machines build on a **read-path gate** of the embedded dictionary: a frame outside `read_allowlist`, and every set form, is refused inside the machine and ends the sequence (exit 4); it never reaches the transport. The FT-3185 receive sends only the acknowledgements its read entries admit.
- Every live command needs an explicit `--port`; there is no automatic choice, no default port, no scan. The only inputs are the flags: no environment variable and no configuration file is read, so none can open an opt-in or change a list. The opt-ins are the `--opt-in` flags the user types, limited to the two the read path implements (`cat_settings`, `p105`); the write opt-ins (`link_change`, `rt_extra`) are rejected as unknown values.
- Before the port is opened, the command refuses an output file (`-o`, `--capture`) that is inside a git working tree (exit 4: real radio data stays out of repositories) or that already exists (exit 1: a backup is never overwritten). The image file is created only after the read ended as `completed`; a failed read leaves none. `--capture` is written in every case, so a failed session can be examined.
- The image file is the raw radio image as the radio holds it (FTX-1 `memory_usage` bytes; for the FT-3185 the image assembled from the clone frames), not the ADMS-19, RT Systems or wire container; the command prints what `jayt detect` makes of it.
- Exit codes: 0 completed, 1 the sequence aborted (no answer, bad frame, disconnect, timeout, ...) or the port could not be opened, 2 usage, 4 a gate or identity check refused.
- `write` is declared and refuses with exit 4 whatever it is given. No write machine is built in `jayt-cli`, and `jayt-serial` offers no live entry point for one. The write path stays off real ports until the condition of "Before the first live write" is met and the owner enables it in a spec/code change.
- The scripted transport used by the tests is selected by an option that exists only in test builds; the unit tier checks on the real binary that the option is rejected and absent from the executable.
- A capture records every frame both ways with time stamps, including the radio's identity answers; treat it like the image: never commit it (`.gitignore` covers `captures/` and the extensions, the CLI refuses repository paths).

- The serial driver refuses any write-path machine on a transport that reaches a radio; live writes are not enabled in this build (only the simulated transport of the tests runs a write).

## Write procedure (every implementation, no exceptions)

1. Dry run is the default: the plan (frames, blocks, addresses, counts) is produced and shown; nothing is sent.
2. A live write needs the explicit flag and a backup directory outside any repository.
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

## Live sessions

Every session against a real radio needs the owner's go in that session. Log them here: date, radio, firmware, what was sent (read / write of what), outcome.

| Date | Radio | What | Outcome |
|---|---|---|---|
| — | — | — | — |
