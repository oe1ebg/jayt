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
- `source`: one of `cat-manual`, `operating-manual`, `firmware`, `vendor-file`, `vendor-program`, `radio`, `capture`. Nothing else: no paths, file names, batch or probe identifiers, repository names.
  `firmware` means read from the radio's own firmware by static analysis; nothing was sent to a radio.

Promote an item only with evidence. A statement without a mark fails `tools/spec_check.py`.

## Files

```
ksy/        ftx1_adms.ksy  ftx1_image.ksy  ftx1_rt.ksy  ftx1_sd.ksy  ftx1_sd_body.ksy  ft3185_image.ksy  ft3185_rt.ksy  ft3185_wire.ksy  cat_block_frame.ksy
dictionary/ fields.json  enums.json  menu_ftx1.json  menu_ft3185.json  protocol_ftx1.json  protocol_ft3185.json  binding_api.json
            undecoded.json  normalisation.json  check.json
schema/     radio.schema.json  fields.schema.json  enums.schema.json  menu.schema.json  protocol.schema.json
            undecoded.schema.json  normalisation.schema.json  check.schema.json  findings.schema.json
            normalisation_case.schema.json
```

`tables` of `fields.json` (schema `fields.schema.json`) names the lists of the radio document whose entries the kit's edits add, delete and change. A table has a `key` (the radio's prefix and the path, `ftx1.home`), the document `path` (`*` stands for any element), the `record` of its entries, the `identity` (`position`, `slot` or `id`), optional `id_field` or `id_key` (schema 1.5.0: the document key, the lowest and the highest number of a list whose numbers the format gives; a table with identity `id` has one of the two), `live`, `sort`, `min_live`, `capacity` and `name`, and an evidence mark with a generic source. `min_live` of a fixed-size list is its size, so a delete from it is refused. `tools/spec_check.py` refuses a table whose record does not exist, whose path is no list with an entry address in `radio.schema.json`, two tables for one list, a key used twice, and `id_field`, `id_key` or `live` on a position table. The packs' selections keep the tables of their radio. Seven lists have identity `id` with an `id_key` with the key `slot` (FTX-1 `channels`, `pms`, `special.five_mhz`, `special.emg`, `special.wx`; FT-3185 `channels`, `pms`); the ten others are position tables.

A field may have `unset_value` (schema 1.4.0): the one document value outside its `range` that means "not set", so that a stored 0 in a field whose range starts above 0 gives no `value` finding. 14 fields have it, all with the value 0: `cont_freq` and `notch_freq` of the FTX-1 mode groups `ssb`, `cw`, `rtty`, `data` and `am`, `width_freq` of `ssb` and `cw`, and `pag_cdr` and `pag_cdt` of the FT-3185 mode settings. The kit commit that the repository builds against is `332f85b4d907b7f814861df327df81f24d9443d7` (`tools/kit_pin.json`).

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

## The FTX-1 microSD files (`ftx1_sd`, `ftx1_sd_body`)

The files the radio writes itself with MEM LIST SAVE and MENU SAVE (`MemList/*.dat`, `Menu/*.dat`, both 101,592 bytes) and loads with the
matching LOAD. Read and written by `jayt`; a file is a local file, writing one never touches the radio or the card. (The radio's firmware
update files share the container and are out of scope.)

- `ftx1_sd.ksy` is the container: a 576-byte ASCII banner (parsed into name, version and checksum) and the obfuscated body as bytes. Kaitai Struct
  has neither an additive key nor a CRC, so the rules are data: the `codec` of the format `ftx1_sd` in `fields.json` (banner template and padding,
  the 43-byte key, the CRC-32 definition with its four appended bytes, the kind names and body type words). The `.ksy` fields say
  `doc: see dictionary ftx1_sd codec`.
- `ftx1_sd_body.ksy` is the body after the key has been removed: a 16-byte header (type word, version word, eight reserved bytes) and a payload
  that is a copy of regions of the radio image. The regions of `ftx1_sd_body` carry `copy_of` (the image region whose bytes they repeat byte for
  byte, same size); the types of `ftx1_image` apply unchanged. MemList: MEM-CH INFO, HOME, PMG, the 999 Normal and 100 PMS slots and a 177-byte
  zero pad (the 5 MHz, EMG and WX records are not in the file, only their bitmap bits). Menu: two bytes of unknown meaning, the blocks QMB to ADD
  and a 96,805-byte left-over buffer (region kind `unused`, listed in `undecoded.json`).
- A reader decodes in this order: check the size, parse the banner, apply the key to the body (`codec.obfuscation`), check the CRC
  (`codec.checksum`: over the obfuscated bytes plus the appended bytes), parse the body with `ftx1_sd_body.ksy`. A writer builds the plain body
  from an image by the `assembly` rule of the format `ftx1_sd_body` (header values, copies in body order, pad, Menu prefix, left-over
  buffer; the Menu prefix is the image's model word and the length field is always `00 00 10 63`), obfuscates it, computes the CRC and writes the banner. `tools/sd_fixtures.py` implements both directions from this data and
  `uv run tools/spec_check.py --kaitai` decodes every SD fixture with the generated parsers, taking the key and the CRC from the spec data.
- The radio document of a file has no section of its own for the container: `vendor.sd_memlist` / `vendor.sd_menu` (`container`, the derived
  MEM-CH INFO bitmaps and bits of slots the file has no record for, unused slot records, the pad / the Menu prefix and left-over buffer,
  the length field for information, stored values the menu cannot show); the rest is the common document (`channels`, `pms`, `home`, `memory_info`, `pmg`, `settings`, `qmb`,
  `other`, `unknown_hex` with image offsets).

## Bare FTX-1 image (`ftx1_image`)

A 129,011-byte (new layout) or 117,248-byte (old layout) file that is only the radio image, such as the default image of the ADMS-19
installer, has a document (rule `ftx1_image_document`): the document of the ADMS-19 file of the same image without what the container holds. It has
`channels`, `pms`, `special`, `home`, `memory_info`, `layout`, `unknown_hex` and `vendor.adms19.mem_ch_info` / `unused_slot_records`, no
`model_code` (the stream holds it, the image does not) and none of `vendor.adms19.container`, `comments` or `rebuild`; `source.format` is
`ftx1_image`. The plain and the lossless export are equal. An import builds the image bytes; the layout is the document's, else the
template image's.

## Import: what a builder merges (rule `import_merge`)

`import_merge` in `normalisation.json` states the rules the import builders (SPEC R9) follow beyond the byte layout, as data: `template_kinds`
(what may be a template), `template_keys` (the keys a template supplies, per format; a unit test of each builder compares its list with this data)
and `items`, one rule each with its own evidence mark and `formats`: what a template fills in (only keys the document lacks), what an unlisted
slot becomes (`unused_slot_records`, else the blank record: 0xFF for FTX-1 image slots), when raw container values (`rebuild`, `header_b64`,
`record_hex`) are reused (only while they still describe the document), when `overrides` apply (only while `radio_digest` matches), the
`unknown_hex` rules (a bit inside a named field is an error), the RadioCountry (user, else recorded, else refused), the MENU length field
(always `00 00 10 63` on import) and the keys ignored on import (`tx_hz`, `tx_derived_by`, `source`). `uv run tools/spec_check.py` checks the
rule's formats, evidence marks and sources.

## Builds without a template (rule `template_free`)

Without a template an import builds from the spec alone, for the formats `template_free` allows (FTX-1 ADMS-19 file, bare image, MEM LIST file; the three FT-3185 formats). The factory defaults of settings are `default` on the menu items (`default_evidence` / `default_source` when they differ from the item's marks, `default_by_region` where the value depends on the region the operating manual distinguishes, `default_doc` for the function list); the container constants, the fillers of the undecoded ranges that hold one constant in every file seen, and one statement per range kind (what it is filled with, evidence mark, note text) are in the rule. The method is the merge of `import_merge`: the builder makes a default template from this data and merges the document into it. A document that carries the container facts of its format is complete and not touched. The FTX-1 RT and MENU files are `allowed: false` with the reason: most of their menu defaults are not documented.

## Derived values, nearest values and the check

- `tx_hz` / `tx_derived_by` on the entries of the channel lists are derived on export and ignored on import (rule `tx_derivation` of `normalisation.json`).
- A rule of kind `nearest_value` lists the values one program cannot represent and the nearest value it accepts, with the note text
  (`tools/normalise.py` evaluates it; the cases are `conformance/normalisation/`).
- `dictionary/check.json` lists the codes of strict check mode (SPEC R10) and, per rule, the severity and the spec data the rule reads;
  `schema/findings.schema.json` is the shape of the expected findings of the mutants in `conformance/check/`. Conformance documents carry no
  `spec_version` (the version is in `dictionary/version.json`), so a version bump does not rewrite them.

## The API contract of the bindings

`schema/radio.schema.json` marks the arrays of addressable entries with `x-entry-address` (`slot`, `index` or `position`): the lists `channels_get/set/delete` and `channel_lists` of the bindings address are exactly these, and `minItems` = `maxItems` makes a list fixed in size (no entry can be removed from it).

`dictionary/binding_api.json` (schema `schema/binding_api.schema.json`) is the contract the Python package and the JavaScript package are both built and tested against (ADR 0015): every function with its arguments (name, type, optional, default, an example), the shape of its result (keys and types), the error kinds (one list, each with a call that provokes it or the place that raises it), the record shapes of the machine actions and the machine classes with their constructor options. Its inputs are named samples (`samples`) that each test suite builds from a recipe. The contract is not about files or radios, so it carries no evidence marks. `spec_check.py` validates it (every `$Shape` exists, every error a function lists is an error kind, every example names real arguments and samples). The tests of `crates/jayt-py` and `packages/jayt-js` check function presence, arguments, result keys, error kinds and machine options against it; the TypeScript result types, action records and option objects of `packages/jayt-js` are generated from it.

## Checks and generated output

- `uv run tools/spec_check.py` — schema validation, uniqueness of keys and `ksy` ids, cross-reference resolution, evidence marks present, `.ksy` compilation (when `kaitai-struct-compiler` is installed) and decoding of the conformance fixtures with the generated parser (`--kaitai`).
- The same check verifies `dictionary/undecoded.json` against the regions and fields (every unknown or zero byte range is listed exactly once, nothing overlaps) and that the `doc_key` of every field of a document-root record exists in `schema/radio.schema.json`.
- The same check validates the container rules of a format (`codec`: banner size from lines x width, key, kinds and layouts; `assembly`: the regions of a body built from an image are exact copies of the regions they name) and `check.json` (rules name existing codes, severities, formats and spec data) and the conformance findings and nearest-value cases against their schemas and the spec.
- The same check validates the menu dictionaries (`dictionary/menu_<radio>.json`, schema `schema/menu.schema.json`): item and document keys are unique across both radios, the row count equals the manual's (`manual_rows`), value specs are well formed, every document key resolves in `schema/radio.schema.json` and every `settings` leaf of that schema has an item, and the storage cells of an item agree with `fields.json` (a field names its item in the `menu` attribute and the item lists the field).
- `uv run tools/spec_docs.py -o site/` — the HTML documentation (SPEC R7): byte maps, packet diagrams, field tables, menu tree, sequence diagrams, relationship page.
