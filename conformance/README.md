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

Every implementation (Rust, Python, JavaScript, and the Kaitai-generated parser) runs the same harness over
this directory. Agreement with the owner's reference is recorded below as counts only.

## Agreement log

| Date | Fixtures | Agree | Notes |
|---|---|---|---|
| 2026-11-07 | 6 (ADMS-19 `.FTX-1`) | 12 / 12 | plain and lossless documents compared key for key; derived `tx_hz`/`tx_derived_by` not yet specified, excluded; lossless rebuild check 6 / 6 |
