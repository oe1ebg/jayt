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
            undecoded.json  normalisation.json
schema/     radio.schema.json  fields.schema.json  enums.schema.json  menu.schema.json  protocol.schema.json
            undecoded.schema.json  normalisation.schema.json
```

`spec_version` (in `dictionary/version.json`) is bumped on every change that alters a parse result; the libraries report it.

## Checks and generated output

- `uv run tools/spec_check.py` — schema validation, uniqueness of keys and `ksy` ids, cross-reference resolution, evidence marks present, `.ksy` compilation (when `kaitai-struct-compiler` is installed) and decoding of the conformance fixtures with the generated parser (`--kaitai`).
- The same check verifies `dictionary/undecoded.json` against the regions and fields (every unknown or zero byte range is listed exactly once, nothing overlaps) and that the `doc_key` of every field of a document-root record exists in `schema/radio.schema.json`.
- The same check validates the menu dictionaries (`dictionary/menu_<radio>.json`, schema `schema/menu.schema.json`): item and document keys are unique across both radios, the row count equals the manual's (`manual_rows`), value specs are well formed, every document key resolves in `schema/radio.schema.json` and every `settings` leaf of that schema has an item, and the storage cells of an item agree with `fields.json` (a field names its item in the `menu` attribute and the item lists the field).
- `uv run tools/spec_docs.py -o site/` — the HTML documentation (SPEC R7): byte maps, packet diagrams, field tables, menu tree, sequence diagrams, relationship page.
