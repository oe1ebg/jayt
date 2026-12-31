# menu-dictionary Specification

## Purpose

The menu dictionaries (SPEC R3): every FTX-1 EX item and the non-EX function settings in menu_ftx1.json, and the FT-3185 set-mode block in menu_ft3185.json.

## Requirements

### Requirement: R3.1 FTX-1 menu items
`spec/dictionary/menu_ftx1.json` SHALL list every `EX` item with its key `P1-P2-P3`, group, subgroup and item, a parsed value spec `{type,min,max,step,unit}` or an enum, the digit count, the storage encoding and offsets in the RT settings copy and the image, which program carries it, the radio document key and the evidence, and SHALL include the non-`EX` function settings.

Tests: tools/tests/test_spec_check.py

#### Scenario: A menu item has its value spec
- **WHEN** an `EX` item is read from `menu_ftx1.json`
- **THEN** it has a key, a well-formed value spec or enum, a digit count and a storage encoding

### Requirement: R3.2 FT-3185 set-mode block
`spec/dictionary/menu_ft3185.json` SHALL describe the FT-3185 set-mode block.

Tests: tools/tests/test_spec_check.py

#### Scenario: The set-mode list is complete
- **WHEN** `menu_ft3185.json` is compared with the operating manual's set-mode list
- **THEN** the row count is equal

### Requirement: R3.3 Row counts and uniqueness
The row count of each menu dictionary SHALL equal the CAT manual's menu chart (FTX-1) and the operating manual's set-mode list (FT-3185), the schema SHALL pass, every item SHALL have a well-formed value spec, and every document key SHALL be unique.

Tests: tools/tests/test_spec_check.py

#### Scenario: A duplicate document key fails
- **WHEN** two menu items share a radio document key
- **THEN** the spec check fails and names the key
