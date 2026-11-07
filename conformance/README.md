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
protocol/   <radio>_<sequence>.frames.json       request/answer frame sequences incl. error-injection cases
            fake_radio_<radio>.json              state the fake radio answers from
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

The expected radio document of an RT file is the document channel run through the vendor program's conversion into the
radio's encoding (SPEC R4); the rules are in `spec/dictionary/normalisation.json` (`tools/rt_convert.py` evaluates them). The program's
`RadioCountry` setting is not stored in the file: the user names it and the document records it in `vendor.rtsystems.conversion.radio_country`
(the corpus uses a made-up 4 except in `country_us`).

Check fixtures (`check/`, SPEC R8, R10): mutants of `synthetic_ftx1_adms_basic` and `synthetic_ftx1_rt_basic_new`, each with the findings that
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
