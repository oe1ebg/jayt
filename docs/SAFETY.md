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
