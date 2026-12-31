# byte-layout-spec Specification

## Purpose

The Kaitai Struct byte layouts in spec/ksy (SPEC R1): one file per container, image and wire format, each entry documented with an evidence mark and a generic source.

## Requirements

### Requirement: R1.1 Kaitai files for every format
The byte-layout spec SHALL consist of the Kaitai Struct files `spec/ksy/ftx1_adms.ksy` (ADMS-19 `.FTX-1` container), `ftx1_image.ksy` (FTX-1 image, both layouts, every block, the 89-byte record, the info bitmaps), `ftx1_rt.ksy` (RT document), `ftx1_sd.ksy` (FTX-1 microSD MEM LIST and MENU files: banner and obfuscated body) with `ftx1_sd_body.ksy` (their decoded body; the key, checksum and banner template are data in `fields.json`, `codec`), `ft3185_image.ksy`, `ft3185_rt.ksy`, `ft3185_wire.ksy` and `cat_block_frame.ksy`.

Tests: tools/tests/test_spec_check.py

#### Scenario: Every named layout exists
- **WHEN** the spec directory `spec/ksy` is listed
- **THEN** it holds each of the nine layout files named by the requirement

### Requirement: R1.2 Every entry has an evidence mark and a source
Every `seq` and `instances` entry of every layout file SHALL have `doc` with an evidence mark and a generic source.

Tests: tools/tests/test_spec_check.py

#### Scenario: An entry without doc fails the spec check
- **WHEN** a `seq` or `instances` entry has no `doc` with an evidence mark and a generic source
- **THEN** `tools/spec_check.py` reports it

### Requirement: R1.3 The compiler accepts every layout
`kaitai-struct-compiler` SHALL compile every layout file to Python and JavaScript without error.

Tests: tools/tests/test_spec_check.py

#### Scenario: The spec check compiles all layouts
- **WHEN** `tools/spec_check.py --kaitai` runs with the compiler installed
- **THEN** every `.ksy` file compiles to Python and JavaScript without error

### Requirement: R1.4 The generated parser decodes every fixture
The generated Python parser SHALL decode every conformance fixture to the values in its expected JSON (`tools/spec_check.py --kaitai`).

Tests: tools/tests/test_spec_check.py, tools/tests/test_make_fixtures.py

#### Scenario: A fixture decodes to its expected values
- **WHEN** the generated Python parser decodes a conformance fixture
- **THEN** the decoded values equal the expected JSON of that fixture
