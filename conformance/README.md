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
MANIFEST.json
```

ADMS-19 `.FTX-1` cases (`synthetic_ftx1_adms_<case>`): `empty`, `basic`, `categories`, `values`, `unknown_bits`, `comments`.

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
| `unknown_bits` | old, `OLDIMAGE-` | every unnamed bit of the document record, of the filter record and of the image record; text after a terminator and an unpaired surrogate (`record_hex`); non-zero bytes in every region that is zero in files seen; non-uniform padding; a non-zero tail |

The expected radio document of an RT file is the document channel run through the vendor program's conversion into the
radio's encoding (SPEC R4); the rules are in `spec/dictionary/normalisation.json` (`tools/rt_convert.py` evaluates them). The program's
`RadioCountry` setting is not stored in the file; the corpus assumes the EU table (`vendor.rtsystems.conversion`).

Every implementation (Rust, Python, JavaScript, and the Kaitai-generated parser) runs the same harness over
this directory. Agreement with the owner's reference is recorded below as counts only.

## Agreement log

| Date | Fixtures | Agree | Notes |
|---|---|---|---|
| 2026-11-07 | 6 (ADMS-19 `.FTX-1`) | 12 / 12 | plain and lossless documents compared key for key; derived `tx_hz`/`tx_derived_by` not yet specified, excluded; lossless rebuild check 6 / 6 |
| 2026-11-07 | 9 (RT `.FTX1`) + 6 (ADMS-19) | 18 / 18 + 12 / 12 | RT plain and lossless documents compared key for key; derived `tx_hz`/`tx_derived_by` excluded; ARS tables in `normalisation.json` identical |
