# spec/ — the machine-readable specification

Everything the software knows about the formats and protocols is defined here, once (SPEC R1-R6).
Code embeds or loads these files; it never carries a second copy of a table.

## Layers

| Layer | Files | Describes | Consumers |
|---|---|---|---|
| Byte layout | `ksy/*.ksy` (Kaitai Struct) | containers, images, records, bit fields, frames | parser generators (any language), the doc generator, cross-checks |
| Semantics | `dictionary/*.json` | fields (type, unit, enum, range, applicability), enums, menu items, protocol sequences, allowlists, undecoded ranges, normalisation rules | `jayt-core` (embedded), UI forms, docs |
| Interchange | `schema/radio.schema.json` and the schemas of the dictionary files | the radio document every library exports/imports; the shape of each dictionary file | type generation (TypeScript, Python), validation, conformance |

Kaitai Struct is parse-only by design; writers are implemented from the same layout in the core.
Whatever Kaitai cannot express (layout-dependent offsets, derived addresses, conversion rules) is stated in the dictionary and the `.ksy` field says `doc: see dictionary <key>`.

## Evidence marks and sources

Every `seq`/`instances` entry in a `.ksy`, and every object in a dictionary file, carries:

- `evidence`: **C** (confirmed: byte-exact check or vendor-program behaviour reproduced), **E** (empirical: seen in files or on the radio, not proven complete), **?** (guess).
- `source`: one of `cat-manual`, `operating-manual`, `vendor-file`, `vendor-program`, `radio`, `capture`. Nothing else: no paths, file names, batch or probe identifiers, repository names.

Promote an item only with evidence. A statement without a mark fails `tools/spec_check.py`.

## Files

```
ksy/        ftx1_adms.ksy  ftx1_image.ksy  ftx1_rt.ksy  ft3185_image.ksy  ft3185_rt.ksy  ft3185_wire.ksy  cat_block_frame.ksy
dictionary/ fields.json  enums.json  menu_ftx1.json  menu_ft3185.json  protocol_ftx1.json  protocol_ft3185.json
            undecoded.json  normalisation.json  check.json
schema/     radio.schema.json  fields.schema.json  enums.schema.json  menu.schema.json  protocol.schema.json
            undecoded.schema.json  normalisation.schema.json  check.schema.json  findings.schema.json
            normalisation_case.schema.json
```

`spec_version` (in `dictionary/version.json`) is bumped on every change that alters a parse result; the libraries report it.

## The RT Systems document (`ftx1_rt`)

`ftx1_rt.ksy` and the `ftx1_rt.*` entries of `fields.json` describe the `.FTX1` file: header, 295-byte document records, the
RadioSpecific structure, the image-state marker and the embedded radio image (format `ftx1_image`, parsed by the same type).
The layout (old, new) is found by the position of the marker, never by the file size; an old-layout file padded to the
new size is the old layout with a `tail` region.

- `ftx1_rt.radio_specific` is the base of every `storage.rt_copy` offset of the menu dictionaries. Its children repeat
  blocks of the image at a fixed shift (`copy_of` names the image region; offset = image offset + 0xBDDE); the radio
  document takes its values from the copy and keeps differing image values under `vendor.rtsystems`.
- A field with `doc_part` is one part of a document value that several fields form (the version numbers of the common data).
- `doc_name` on a region is the `name` of the `unknown_hex` entries that list its undecoded bytes; the entries of the
  embedded image are named `image:` plus the block's vendor name.
- The document channels (memory, limit, HOME, 5 MHz, EMG) are exported in the radio's encoding. The conversion is not byte
  layout; its rules are in `normalisation.json` (ARS tables, band shifts, direction rules, maps, crossings); `tools/rt_convert.py` evaluates them.
- The RadioCountry the conversion used is not in the file: the user names it, the document records it in `vendor.rtsystems.conversion.radio_country`
  (rule `rt_country`), and `check` warns when a document lacks it.

## Derived values, nearest values and the check

- `tx_hz` / `tx_derived_by` on the entries of the channel lists are derived on export and ignored on import (rule `tx_derivation` of `normalisation.json`).
- A rule of kind `nearest_value` lists the values one program cannot represent and the nearest value it accepts, with the note text
  (`tools/normalise.py` evaluates it; the cases are `conformance/normalisation/`).
- `dictionary/check.json` lists the codes of strict check mode (SPEC R10) and, per rule, the severity and the spec data the rule reads;
  `schema/findings.schema.json` is the shape of the expected findings of the mutants in `conformance/check/`. Conformance documents carry no
  `spec_version` (the version is in `dictionary/version.json`), so a version bump does not rewrite them.

## Checks and generated output

- `uv run tools/spec_check.py` — schema validation, uniqueness of keys and `ksy` ids, cross-reference resolution, evidence marks present, `.ksy` compilation (when `kaitai-struct-compiler` is installed) and decoding of the conformance fixtures with the generated parser (`--kaitai`).
- The same check verifies `dictionary/undecoded.json` against the regions and fields (every unknown or zero byte range is listed exactly once, nothing overlaps) and that the `doc_key` of every field of a document-root record exists in `schema/radio.schema.json`.
- The same check validates `check.json` (rules name existing codes, severities, formats and spec data) and the conformance findings and nearest-value cases against their schemas and the spec.
- The same check validates the menu dictionaries (`dictionary/menu_<radio>.json`, schema `schema/menu.schema.json`): item and document keys are unique across both radios, the row count equals the manual's (`manual_rows`), value specs are well formed, every document key resolves in `schema/radio.schema.json` and every `settings` leaf of that schema has an item, and the storage cells of an item agree with `fields.json` (a field names its item in the `menu` attribute and the item lists the field).
- `uv run tools/spec_docs.py -o site/` — the HTML documentation (SPEC R7): byte maps, packet diagrams, field tables, menu tree, sequence diagrams, relationship page.
