# Safety rules for anything that talks to a radio

These rules are hard. The authoritative data is in `spec/dictionary/protocol_*.json`
(`read_allowlist`, `write_set`, `deny_list`); this page explains them. `AGENTS.md` repeats them for agents.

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

## microSD MENU files

A MENU file is loaded by the radio itself, not by `jayt`, but a file `jayt` builds or writes can still do harm there. Rules (the spec data is authoritative: `fields.json`, format `ftx1_sd_body`, `assembly.menu`):

- A MENU file built or written by `jayt` always carries the length field `00 00 10 63` at its position (body 0x0FFE to 0x1001), whatever the source image or document held there; the builder says so when the source differed. A file without it makes the radio apply only part of the menu, and a file of an older firmware carries its own bytes there.
- The prefix of a built file is the model word of the source image (the fallback `83 a9` only when the image has none), because the radio refuses a MENU file with another word.
- `check` warns about a wrong length field (rule `sd_menu_length_field`) and, when a radio image is given, about a prefix that differs from its model word (rule `sd_prefix_model_word`), before anyone loads the file. Parsing and re-encoding an existing file never repairs either value.
- Never MENU LOAD a file whose length field is not `00 00 10 63`.

## Before the first live write

The Rust write path produces the same frames as the owner's reference for the same input (conformance), **and** a live write of an unchanged backup reads back byte-identical with the owner present. Until then, changes to real radios go through the owner's existing tools.

## Live sessions

Every session against a real radio needs the owner's go in that session. Log them here: date, radio, firmware, what was sent (read / write of what), outcome.

| Date | Radio | What | Outcome |
|---|---|---|---|
| — | — | — | — |
