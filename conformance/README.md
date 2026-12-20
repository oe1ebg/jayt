# conformance/ — synthetic fixtures and expected results

Everything here is **generated** by `uv run tools/make_fixtures.py` (deterministic; `--check` regenerates into a
temporary directory and compares). No real codeplug, image, capture or vendor file is ever placed here;
`MANIFEST.json` lists every file with its sha256 and a pre-commit/CI check rejects anything not produced by the generator.

Layout (SPEC R8):

```
files/      synthetic_<format>_<case>.<ext>      the bytes
            synthetic_<format>_<case>.json       expected radio document (plain)
            synthetic_<format>_<case>.lossless.json
            synthetic_<format>_<case>.info.json  expected `info` facts
protocol/   <scenario>.transcript.json           one recorded exchange between a host and a fake radio, with its outcome
            frames.json                          byte-exact example frames of both radios
            ftx1_base.bin, ftx1_target.bin       the two synthetic FTX-1 images the transcripts use
check/      <case>.<ext> + <case>.findings.json  mutants of valid fixtures with the expected `check` findings
normalisation/ <case>.json                       nearest-value cases: document fragment, expected fragment, expected notes
MANIFEST.json
```

No expected document or `info` file carries `spec_version`; the version is `spec/dictionary/version.json`, so a version bump rewrites no fixture.
Every entry of the channel lists (`channels`, `pms`, `special.five_mhz`, `special.emg`, `home`) with a receive frequency has the derived `tx_hz` and
`tx_derived_by` (rule `tx_derivation`); they are part of the comparison.

ADMS-19 `.FTX-1` cases (`synthetic_ftx1_adms_<case>`): `empty`, `basic`, `categories`, `values`, `unknown_bits`, `comments`, `extra_bits`
(bits of the used, scan-skip and mgrp bitmaps that no listed channel carries: unlisted slots and the padding bits 1125-1127, document
`vendor.adms19.mem_ch_info.extra_bits`), `band_shifts` (RPT SHIFT settings present in the image's undecoded MENU block, so `tx_derived_by` is
`band-shift` instead of `band-shift:factory`, and a non-zero piece in `unknown_hex`)., `country_uk` (exported with RadioCountry 3: the ARS tags read `ars:UK`; the document does not record the country).

Bare FTX-1 images (`synthetic_ftx1_image_<case>.bin`, rule `ftx1_image_document`): the image inside the ADMS-19 case of the same name (`empty`, `basic`, `categories`, `values`, `unknown_bits`, `extra_bits`, `band_shifts`) as a file of its own; the document is the ADMS-19 document without `model_code`, the container, the comments and the rebuild bytes (`source.format` `ftx1_image`), plain and lossless alike.

RT Systems `.FTX1` cases (`synthetic_ftx1_rt_<case>`, extension `.FTX1`, written by `tools/rt_fixtures.py`):

| Case | Layout | What it covers |
|---|---|---|
| `empty` | new, `NEWIMAGE-` | no channel at all, HOME records zero |
| `basic_old`, `basic_new` | old, new | the same ordinary document in both layouts: simplex, repeater (minus and plus), ARS, USB, a comment, PMS pair, 5 MHz USB channel, EMG, image channels and weather channels, factory repeater shifts |
| `padded_old` | old + 23,027 zero bytes | an old-layout document that the new program re-saved: 559,460 bytes, marker at the old position, layout found by content, not size |
| `categories` | new | channels in every slot category at the category borders (memory, PMS, 5 MHz, EMG), stale unused slots, VFO band-stack records (used and unused), HOME, programmable memory groups, image slots at every border |
| `values` | new | every RT operating mode, tone mode and direction value (and numbers outside the tables), CTCSS/DCS indexes at and beyond the table, DCS high bits, skip values, split, ARS in and out of its table, DUP- and DUP+, every flag and RT-only value, names of 15, 12 and fewer characters, non-ASCII names, comments, per-channel filter records, 5 MHz USB adjustment |
| `settings` | old | the settings copy: 399 of the 403 menu items with a non-default value, non-factory repeater shifts, values the menu cannot show (`settings_raw`, `function_raw`), image values that differ from the copy (`settings_image`, `fields_image`), every field outside the menu |
| `image_blocks` | new | band-stack, PMG, QMB, VFO work and STATUS band-memory records in the image, different RT copies of them, programmable memory groups with filter records, group and skip flags, an unused image slot with stale content, bitmap bits beyond the listed slots |
| `country_us` | new | the document converted with RadioCountry 1 (US): the ARS tables differ from the other cases (EU), so directions and `tx_derived_by` (`ars:US`) differ; every other case records country 4 (made up, the file does not store it) |
| `unknown_bits` | old, `OLDIMAGE-` | every unnamed bit of the document record, of the filter record and of the image record; text after a terminator and an unpaired surrogate (`record_hex`); non-zero bytes in every region that is zero in files seen; non-uniform padding; a non-zero tail |

FTX-1 microSD files (`synthetic_ftx1_sd_<kind>_<case>`, extension `.dat`, written by `tools/sd_fixtures.py`; the lossless document equals the plain
one because the document holds everything the file has, and the document carries no `spec_version`). The expected `info` facts are the banner words,
the body header words and the counts of the kind. The bytes of every case are built from a synthetic radio image: the image is made as for the ADMS-19
cases (channels, HOME, bitmaps), the menu, text and record blocks are filled from the menu dictionary, then the body is assembled by the rule of
`ftx1_sd_body` (`assembly`), obfuscated and given the CRC-32 of the banner. A test shows that decoding and encoding every fixture is the identity.

| Case | Kind | What it covers |
|---|---|---|
| `memlist_empty` | MemList | no channel, HOME at its defaults, every unused slot record `ff`-filled, zero pad |
| `memlist_basic` | MemList | simplex, repeater, tone squelch, a group and a skip flag, Normal and PMS channels, VFO channel numbers |
| `memlist_categories` | MemList | slots at every border of the categories; the 5 MHz, EMG and weather slots are used in the image but the file has no record for them (only `extra_bits.used`); padding bits 1125 to 1127; skip and group bits of unlisted slots; a stale unused slot |
| `memlist_values` | MemList | every operating mode, tone mode, CTCSS and DCS borders, AGC values, narrow bits, repeater directions, split, shifts, widths, contour and notch positions, names of 12 characters, non-ASCII and empty |
| `memlist_blocks` | MemList | non-default HOME records, the five PMG records with count and data bytes, group and skip flags in Normal and PMS, VFO channel numbers at their limits |
| `memlist_unknown_bits` | MemList | every unnamed bit of the channel record, a lone bit, a non-zero pad, non-zero reserved header bytes, a non-zero PMG header byte |
| `menu_empty` | Menu | an image with no menu content (its length field is zero, as in a fresh radio read; the file carries `00 00 10 63`): 21 items are out of range and stay raw (`settings_raw`), zero left-over buffer |
| `menu_settings` | Menu | every menu item with a non-default value, values the menu cannot show (`settings_raw`, `function_raw`), the left-over buffer is the MemList body of the same image (the default of the assembly rule) |
| `menu_blocks` | Menu | QMB records, every named field outside the menu (text, counters, presets, function), BAND_SELECT bytes |
| `menu_firmware` | Menu | a source image like a read of an older firmware: model word set (the prefix follows it, `6b5a`), the previous generation's length field in the image, other bytes at the current position; the file still carries `00 00 10 63` there and the image bytes are not listed as undecoded |
| `menu_unknown_bits` | Menu | unnamed bits of the QMB records, non-zero bytes in the zero ranges (TUNER, text block, menu block bytes), another prefix (`1234`), an arbitrary left-over buffer |

FT-3185 files (`synthetic_ft3185_<kind>_<case>`, written by `tools/ft3185_fixtures.py` and `tools/ft3185_rt_fixtures.py`; extensions `.bin` for images and clone streams, `.FT3185` for RT documents). Plain and lossless documents are equal except for `vendor.rtsystems.rebuild` of an RT document; `source.format` is the format key (`ft3185_image`, `ft3185_rt`, `ft3185_wire`).

| Case | What it covers |
|---|---|
| `image_empty` | no used slot, every slot the default record, names `ff`, reserved ranges at the values seen |
| `image_basic` | channels 0-8 and 199 and two PMS slots: simplex, minus and plus repeater, 1 MHz offset, narrow, split, every tone mode class (ENC, TSQ, REV TONE, DCS with decode code and invert, PAGER, D CODE, T DCS, D TONE), power levels, steps, show-name, priority, skip, bell, names padded with blanks and with `ff`, an empty name |
| `image_values` | edge values: the largest and smallest BCD frequency and offset, every step, raw tone, power, step and tone-index values outside the tables, names of blanks, six characters, leading blanks |
| `image_unknown_bits` | the unnamed bits of a record and of a flag byte, non-zero bytes in every reserved, adjustment and BackupData range, the operating mode byte 59 with a value that is no named mode (a plain number), extra flag bytes |
| `image_settings` | every menu value non-default, DTMF memories (full, short, empty, all `-`, text after a NUL), function list HOME/RPT.REV/TX PWR |
| `image_settings_raw` | values the menu cannot show (raw numbers), pager codes out of range, an unclean function list (`raw_enable_menus`) |
| `image_blocks` | PMS slots, HOME with name and flags, VFO, the programmable memory group with count and current, weather names |
| `wire_basic` | the clone stream (start, one 16-byte frame, 32-byte frames from 0x30, end) of the `image_basic` image with bytes 0x10-0x2F zero |
| `rt_basic`, `rt_new` | the same document with the image state `READIMAGE` and `NEWIMAGE-`: simplex, repeater minus and plus, split, a PMS entry, HOME, DTMF memory, comments |
| `rt_values` | every lossy map of the `ft3185_rt_*` rules: power, step, tone, DCS polarity, direction and the 0-offset substitution, names (long, empty, non-ASCII, lower case), skip, every RT-only flag and integer, unnamed record bits, a stale unused record, split PMG records, the grid row of a PMG special memory (`rt.pmg_source_row`) and four bytes that are not a row (`rt.rpt_freq`) |
| `rt_settings` | the settings copy of the document: values, function list, DTMF memories, the ARTS flag of the document, the operating mode of the embedded image (PMG), busy-carrier lockout, PMG image copy, weather names |

Cross-radio normalisation cases (`normalisation/cross_ftx1_to_ft3185_*`, `cross_ft3185_to_ftx1_*`, SPEC R6) apply the rules `cross_*` of `normalisation.json`; the optional case fields `template` and `refusal` are in `normalisation_case.schema.json`.

The expected radio document of an RT file is the document channel run through the vendor program's conversion into the
radio's encoding (SPEC R4); the rules are in `spec/dictionary/normalisation.json` (`tools/rt_convert.py` evaluates them). The program's
`RadioCountry` setting is not stored in the file: the user names it and the document records it in `vendor.rtsystems.conversion.radio_country`
(the corpus uses a made-up 4 except in `country_us`).

Check fixtures (`check/`, SPEC R8, R10): mutants of `synthetic_ftx1_adms_basic`, `synthetic_ftx1_rt_basic_new`, `synthetic_ftx1_sd_memlist_basic`, `synthetic_ftx1_sd_menu_settings`, `synthetic_ft3185_image_basic`, `synthetic_ft3185_rt_basic` and `synthetic_ft3185_wire_basic`, each with the findings that
`check` must report (`spec/schema/findings.schema.json`; code, severity, rule, offset, region and path are compared, not the message).

| Case (`ftx1_adms_*` / `ftx1_rt_*`) | Mutation | Findings |
|---|---|---|
| `*_version_bumped` | the version in the ADMS-19 library name is 1.0.2.0 / the saving program version of the RT file is 6.1.71 | `unknown-version` (error) |
| `*_zero_region_nonzero` | one byte of a zero range (image TUNER / RT DTMF) is non-zero | `unknown-bytes` (error) |
| `*_unknown_range_nonzero` | one byte of a listed unknown range (image MANAGEMENT / RT BAND SELECT copy) is non-zero | `known-undecoded` (warning) |
| `*_enum_out_of_range` | the operating mode of a channel (RT: of an image channel) is a code ftx1.mode does not define | `value` (error) |
| `ftx1_adms_trailing_bytes` | four bytes after the end of the stream | `structure` (error) |
| `ftx1_rt_tail_nonzero` / `ftx1_rt_tail_zero` | four non-zero / 100 zero bytes after the layout (the tail is a zero region of any length) | `unknown-bytes` (error) / none |
| `*_truncated` | the file ends inside the radio image | `structure` (error): ADMS-19 declared length, RT no layout |
| `*_bitmap_padding` | padding bit 1125 of the used bitmap is set | `value` (warning) |
| `ftx1_adms_bitmap_mag_unused` | the derived mag_all bitmap has the bit of an unused slot | `value` (warning) |
| `*_newer_version` | version bumped and one byte of a zero range new (a hypothetical newer program) | `unknown-version` and `unknown-bytes`, both named |
| `ftx1_rt_country_missing` | (a radio document, `.json`) `vendor.rtsystems.conversion.radio_country` removed | `missing-country` (warning) |

SD mutants (`ftx1_sd_*`; a change inside the body is made in the plain body and the file is obfuscated again with the checksum recomputed, so the file differs from its base in the changed byte and in the eight checksum digits; findings carry file offsets, regions of `ftx1_sd_body` for body bytes):

| Case | Mutation | Findings |
|---|---|---|
| `memlist_crc_bad` | one digit of the checksum word on banner line 9 | `structure` (error) `sd_crc` |
| `menu_banner_kind` | the banner of a Menu file says MemList | `structure` (error) `sd_kind` |
| `memlist_banner_name` | the banner name is `Memlist` | `unknown-version` (error) `sd_banner_name`, ends the check |
| `menu_banner_version` | the banner version is 81 | `unknown-version` (error) `sd_banner_version` |
| `menu_length_field` | the length field is `00 00 00 00` (as in a radio read) | `value` (warning) `sd_menu_length_field` |
| `menu_length_field_older` | the field stands at the position of an older firmware, zero at the current one | `value` (warning) `sd_menu_length_field` |
| `memlist_banner_spacing` | banner line 9 has single spaces between the words | `value` (warning) `sd_banner_spacing`; the file still decodes |
| `memlist_banner_text` | a letter in banner line 2 | `unknown-bytes` (error) `sd_banner_blank` |
| `memlist_truncated` / `menu_trailing_bytes` | 100 bytes fewer / four bytes more than 101,592 | `structure` (error) `sd_size`, offset 0, ends the check |
| `memlist_body_version` | the body version word is 81 | `unknown-version` (error) `sd_body_version` |
| `memlist_zero_region_nonzero` / `menu_zero_region_nonzero` | one byte of the pad / of the TUNER copy is non-zero | `unknown-bytes` (error) |
| `menu_unknown_range_nonzero` | one byte of the BAND_SELECT copy is non-zero | `known-undecoded` (warning) |
| `memlist_enum_out_of_range` | the operating mode of channel 1 is code 15 | `value` (error) |
| `memlist_bitmap_padding` | padding bit 1125 of the used bitmap is set | `value` (warning) |
| `memlist_newer_version` | body version bumped and one pad byte new | `unknown-version` and `unknown-bytes`, both named |

FT-3185 mutants (`ft3185_image_*`, `ft3185_rt_*`, `ft3185_wire_*`, 44 cases). The constant unknown ranges of the image (header bytes 7 to 15, the `ff` ranges at 0x1124, 0x180C and 0x1874) list their content in `values_seen` (`undecoded.json`), so a valid image, document or stream has no findings. Offsets are those of the format: image offsets, RT file offsets = image offset + 67,757, wire file offsets of the byte inside its frame. A fatal finding ends the check and is alone. In a clone stream a change inside a frame also changes the checksum byte of that frame, which is recomputed unless the case is about the checksum.

| Case | Mutation | Findings |
|---|---|---|
| `image_truncated` / `image_trailing_bytes`, `rt_truncated` / `rt_trailing_bytes` | 100 bytes fewer / four more than 6,356 (image) or 74,113 (RT) | `structure` (error) `ft3185_image_size` / `ft3185_rt_layout`, offset 0, ends the check |
| `image_model_code`, `rt_image_model_code`, `wire_model_code` | model code `AH097N` (image, embedded image, first data frame) | `unknown-version` (error) `ft3185_image_model_code` |
| `*_zero_region_nonzero` | byte 5 of the reserved range at 0x1085 is 0x5a (all three formats) | `unknown-bytes` (error) |
| `*_unknown_range_nonzero` | byte 3 of the BackupData block 60..175 is 0x21 (all three formats) | `known-undecoded` (warning) |
| `*_enum_out_of_range` | tone mode of channel 1 is the code 15 | `value` (error) |
| `image_field_range` | the PMG count is 6 | `value` (error) `field_range` |
| `image_header_reserved_other_content`, `image_reserved_1124_other_content`, `image_reserved_180c_other_content`, `image_reserved_1874_other_content`, `rt_header_reserved_other_content`, `wire_header_reserved_other_content` | one byte of a constant unknown range differs from every value in `values_seen` | `known-undecoded` (warning) `unknown_range_nonzero`, at the first non-zero byte of the range |
| `image_region_template` | the region byte is 0x10 (factory template) | none: a valid image |
| `rt_header_checksum` | header checksum byte wrong | `structure` (error) |
| `rt_header_constants` | radio number `AH087M` (checksum recomputed) | `unknown-version` (error) |
| `rt_version_bumped` / `rt_newer_version` | saving program 6.1.20 / and one byte of a zero range new | `unknown-version` (error) `ft3185_rt_program_versions` / and `unknown-bytes` |
| `rt_struct_version` | StructVersion 7 | `unknown-version` (error) |
| `rt_image_marker` | marker `WRITIMAGE` | `unknown-version` (error) |
| `rt_marker_newimage` / `rt_marker_oldimage` | marker `NEWIMAGE-` / `OLDIMAGE-` | none: valid documents |
| `wire_start_bad` | first byte 0x52 | `structure` (error) `ft3185_wire_start`, ends the check |
| `wire_parse_kind` / `wire_truncated` | a frame kind 0x55 / the stream ends inside a data frame | `structure` (error) `ft3185_wire_parse`, ends the check |
| `wire_end_bad` / `wire_no_end` / `wire_trailing_bytes` | end frame `45 01 47` / no end frame / four bytes after it | `structure` (error) `ft3185_wire_end` / `ft3185_wire_end` (offset = file size) / `ft3185_wire_trailing` |
| `wire_checksum_bad` | checksum byte of the 11th data frame | `structure` (error) `ft3185_wire_frame_checksum` |
| `wire_frame_beyond_image` | the last frame carries one data byte more (address 6352 + 5 > 6356) | `structure` (error) `ft3185_wire_frame_range` and `ft3185_wire_coverage` (the frame is not placed) |
| `wire_overlap` / `wire_never_sent` | a copy of the 6th frame / a frame at 0x10 added before the end frame | `structure` (error) `ft3185_wire_overlap` / `ft3185_wire_never_sent` |
| `wire_coverage` | the 11th data frame (0x150-0x16F) is missing | `structure` (error) `ft3185_wire_coverage`, at the end frame |
| `wire_plan_mixed` | the same image in frames of 32, 16, 5, 7 and 24 data bytes | none: a valid stream |

Normalisation cases (`normalisation/`, SPEC R6): `rt_contour_below`, `rt_contour_above`, `rt_notch_above`, `rt_zero_stays`, `rt_in_range`,
`rt_counted` apply the rule `rt_filter_limits` (values the RT program cannot show become its nearest value, with a note).

Every implementation (Rust, Python, JavaScript, and the Kaitai-generated parser) runs the same harness over
this directory. Agreement with the owner's reference is recorded below as counts only.

## Agreement log

| Date | Fixtures | Agree | Notes |
|---|---|---|---|
| 2026-11-07 | 6 (ADMS-19 `.FTX-1`) | 12 / 12 | plain and lossless documents compared key for key; derived `tx_hz`/`tx_derived_by` not yet specified, excluded; lossless rebuild check 6 / 6 |
| 2026-11-07 | 9 (RT `.FTX1`) + 6 (ADMS-19) | 18 / 18 + 12 / 12 | RT plain and lossless documents compared key for key; derived `tx_hz`/`tx_derived_by` excluded; ARS tables in `normalisation.json` identical |
| 2026-11-07 | 10 (RT `.FTX1`) + 9 (ADMS-19) | 38 / 38 | plain and lossless documents compared key for key, now including derived `tx_hz`/`tx_derived_by` (one RT and one ADMS-19 case with a named non-default country); FTX-1 menu values in 120 random-byte RT images 48,360 / 48,360 |
| 2026-11-07 | 11 (microSD `.dat`) + 10 (RT) + 9 (ADMS-19) | 60 / 60 | plain and lossless documents key for key (`b64z` compared decompressed); a decoder written from the spec data alone checks the CRC, removes the key and maps the body to the image identically to the reference for 11 / 11 fixtures |
| 2026-11-07 | 11 (microSD `.dat`) + 10 (RT) + 9 (ADMS-19) | 60 / 60 | reference at its first stable release; spec 0.7.0; FTX-1 menu values in 120 random-byte RT images 48,360 / 48,360; the menu dictionary's radio keys (27), presence marks (8) and EX answer widths (26) agree with the reference |
| 2026-11-07 | 12 (FT-3185: 7 image, 4 RT `.FT3185`, 1 wire stream) + 30 (FTX-1) + 26 cross-radio cases | 24 / 24 + 60 / 60 + 26 / 26 | FT-3185 plain and lossless documents key for key; FTX-1 corpus unchanged and still agreeing; FTX-1 <-> FT-3185 conversion cases: converted sections and the full note list (texts and counts) agree with the reference converter; FTX-1 menu values 48,360 / 48,360 |
| 2026-11-08 | 33 protocol transcripts (FTX-1 23, FT-3185 10) | 5,310 / 5,310 host frames | every frame the reference host sends in the transcripts is admitted by the reference's own read and write gates; the full FTX-1 write plan (102 blocks) equals the reference writer's in order, address and data; FT-3185 24/24, FTX-1 60/60 documents still agree |

## Protocol corpus (`protocol/`)

35 transcripts of the reference host (`tools/protocol_host.py`) running the `jayt_read` and `jayt_write` sequences of `spec/dictionary/protocol_*.json` against the
fake radios of `tools/fake_radio.py` (SPEC R8, R22; schema `spec/schema/protocol_transcript.schema.json`). A transcript lists, in order, every frame the host sent
(`h2r`, with the id of the gate entry that admitted it) and every frame the radio put on the wire (`r2h`), the opt-ins in force, the images, and the outcome:
`completed`, `aborted` (with a reason), `refused` (with a reason; for a write before any write frame), `dry_run` (planned and gated, nothing sent) or
`written_different` (written, read-back differs), plus the sha256 of the host's image and of the radio's image afterwards and the facts the host reports.
No time appears in a transcript. An implementation replays one by running its host driver against a scripted radio: a radio event is released once every host
event before it has been sent; it must send exactly the host events in order and reach the outcome. A timeout is a host that finds nothing released; a late answer is a radio
event listed after a later host event; a disconnect is a radio event `disconnect` (no bytes) after which every read and write fails (`lost` marks the failed host write).
A 1035-byte block is not written out: `block` names the frame (`a0r_answer`, `a0w_request`), address, length, key and the image whose bytes are the data (padded with `0xFF`
past the end of the image for an answer); the reader rebuilds the frame with the keyed-frame rules of `cat_block_frame.ksy`. `frames_sha256` is the digest of all host and of
all radio bytes (blocks expanded), a byte-exact check for that rebuilding.

| Scenario | Path, opt-ins | What it covers and how it ends |
|---|---|---|
| `ftx1_read_ok` | read | Optima read: identity, 126 blocks, four EX reads (one key the radio does not have); completed, image equal to the radio's, variant agrees |
| `ftx1_read_cat_settings` | read, `cat_settings` | the 22 settings reads; completed |
| `ftx1_read_p105` / `_p105_gated` | read, `p105` / none | the ten P1 05 reads (width-0 items answer `?;`) completed; without the opt-in the gate refuses the first one: refused `not_admitted` |
| `ftx1_read_resync` | read | a stray answer, a late answer and a `?;` among EX reads: completed, each costs at most one value |
| `ftx1_read_wrong_radio`, `_no_answer` | read | ID is not 0840: aborted `wrong_radio`; baud search at five rates unanswered: aborted `no_answer` |
| `ftx1_read_block_timeout`, `_short_answer`, `_bad_checksum` | read | no answer to block 5: `block_timeout`; a complete answer of 512 bytes to a request for 1024: `block_echo`; bad checksum: `block_bcc` (a read does not retry) |
| `ftx1_write_dry_run` | write | no live flag: `dry_run`, no event |
| `ftx1_write_ok` | write | identity, full backup (126 blocks and all 402 EX reads of the read allowlist), 4 changed blocks, PS9 after the last acknowledgement, restart with a stray `?;`, read-back (the radio-owned EMG used bit is ignored), two EX sets read back: completed |
| `ftx1_write_cat_settings` | write, `cat_settings` | target equals the backup: no block, no PS9; full backup including the 22 CAT reads, two CAT sets with read-back: completed |
| `ftx1_write_force_unchanged` | write | the write of an unchanged backup (force): all 102 blocks, PS9, restart, read-back: completed |
| `ftx1_write_rt_extra` | write, `rt_extra` | the two ranges only RT writes are planned and written: completed |
| `ftx1_write_no_ack`, `_disconnect` | write | no acknowledgement / a disconnect instead of it for block 2: aborted `no_ack` / `disconnect`, PS9 never sent |
| `ftx1_write_restart_timeout` | write | no VE0 answer after PS9 within the (shortened) probe limit: aborted `restart_timeout` |
| `ftx1_write_readback_differs` | write | block 1 acknowledged but not kept: `written_different` |
| `ftx1_write_refused_model`, `_refused_firmware` | write | A2 model code wrong / VE0 older than V01-10: refused `model_mismatch` / `firmware_too_old` before the backup, no write frame |
| `ftx1_write_refused_firmware_mismatch` | write | the backup passed in records VE0 0110, the radio now answers 0113: refused `firmware_mismatch` before the backup, no write frame |
| `ftx1_write_refused_backup_dir_missing`, `_refused_link_change` | write | no backup directory given / a link item (03-01-05) without `link_change`: refused, no frame at all |
| `ft3185_read_ok` | read | start, 203 data frames (16, 32, 5, 7, 24 byte units), end, each acknowledged: completed, image equal but for 0x10-0x2F |
| `ft3185_read_bad_checksum`, `_truncated`, `_write_mode_request` | read | bad checksum: aborted `bad_checksum`, not acknowledged; a cut frame: `truncated`; a request in a read: `unexpected_frame`, not answered |
| `ft3185_write_ok` | write | start, 203 requests answered from the target, end: completed, the radio ends with the target (but for 0x10-0x2F) |
| `ft3185_write_request_in_gap`, `_still_transmit`, `_disconnect` | write | a request for 0x10: aborted `request_in_gap`, not answered; the radio still in transmit mode (data instead of a request): `radio_in_transmit_mode`; a disconnect: `disconnect` |
| `ft3185_write_refused_model` | write | the target lacks the model code: refused `wrong_model`, no frame |

The order of the 5-, 7- and 24-byte units of the FT-3185 plan, the radio's real reaction to every injection, the restart time and every timeout value are made up (nothing in a recording fixes
them); the 60 s restart probe limit is shortened to 6 s in one scenario. `frames.json` holds the byte-exact example frames (the examples of the protocol facts and corrupted
variants) with the fields a Kaitai parser must read from them (`tools/spec_check.py --kaitai` reads each with the generated `cat_block_frame` or `ft3185_wire` parser) and the gate
entry that admits each on the read and write path. Unit tests prove that every host frame is admitted by the gate of its transcript's path and opt-ins, that no PS9 follows a block without an
acknowledgement, that a refused write sends no write frame and that the small transcripts replay; the integration tier replays all of them and re-runs each against the fake radio.
