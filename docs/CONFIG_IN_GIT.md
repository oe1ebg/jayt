# Radio configs in git

A radio document is the readable form of a codeplug (channels, settings, the vendor parts needed to rebuild the
file). `jayt export --format yaml` writes it as YAML so that a configuration can live in a git repository of your own
and `git diff` shows what changed between two versions.

```
jayt export my-radio.FTX-1 --format yaml --lossless -o my-radio.yaml
git add my-radio.yaml && git commit -m "Radio config after the club trip"
```

## Why YAML, and how it is written

* One key per line, block style, two-space indent, lists indented under their key, no anchors, aliases or tags. A
  changed frequency or name is a one-line diff.
* The key order is fixed (the same as in the JSON export), so the same radio always gives the same text. Re-exporting an
  unchanged file gives an unchanged document.
* Text that a reader could take for a number, a boolean or a date is quoted (`"08"`, `"0x12"`, `"OFF"`, `"254.1"`), so
  hex strings, tone codes and frequencies are never changed by a YAML tool. Integers are plain decimal.
* The file name does not matter. jayt recognises a document by its content (a `radio:` key), whatever its extension,
  and `-o notes.yaml` does not switch the format: use `--format`.
* `--lossless` keeps what the plain document leaves out (unknown byte ranges, container bytes), which is what you want
  for a backup that must rebuild the exact file. Without it the document holds the decoded values only and needs a
  template file (or the spec defaults) to become a file again.

## Working with it

| Task | Command |
|---|---|
| Export | `jayt export FILE --format yaml [--lossless] [--country CC] [-o OUT]` |
| Rebuild the file | `jayt import my-radio.yaml -o rebuilt.FTX-1` (lossless documents need no template; add `--template FILE` for a plain one) |
| Check a document | `jayt check my-radio.yaml` |
| Convert to the other radio | `jayt convert my-radio.yaml --to-radio FT-3185 --format yaml -o fragment.yaml` |
| Compare two versions | `git diff` on the YAML, or `jayt diff OLD NEW` on the files (byte-level, with names) |

`import`, `convert`, `check` and templates read JSON and YAML alike. An MCP client gets the same through the `format`
argument of `file_export`.

## What not to put in a public repository

A real codeplug holds your callsign, names and frequencies. Keep such a repository private unless you mean to publish
it. The jayt repository itself refuses YAML or JSON radio documents (`tools/check_no_radio_data.py`); only synthetic
documents live in `conformance/`.

## Reading the diff

```
 channels:
   - name: R1
-    freq_hz: 145600000
+    freq_hz: 145625000
```

Slots are listed in slot order, so a moved channel shows as two changed entries; `jayt diff` on the files names the
slot and field.
