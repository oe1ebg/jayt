# jayt (Python)

Python binding of **jayt** (just a Yaesu tool): read, check, convert and build Yaesu FTX-1 and FT-3185 codeplug files, and
drive the read-path radio protocols. The work is done by the Rust core from a machine-readable spec embedded in the wheel;
this package converts types and adds an optional serial transport. Python 3.9 or later, one `abi3` wheel per platform.

## Install

From a wheel (releases are published to GitHub Releases only):

```
uv pip install jayt-0.1.0-cp39-abi3-<platform>.whl            # files and documents
uv pip install "jayt-0.1.0-cp39-abi3-<platform>.whl[serial]"  # plus pyserial, for jayt.serial
```

From a checkout (needs Rust, `uv`):

```
uv run --project crates/jayt-py maturin develop --release -m crates/jayt-py/Cargo.toml
uv run --project crates/jayt-py pytest crates/jayt-py/tests -m "not integration"
```

## Files and documents

Everything is plain data: files are `bytes`, radio documents are `dict` / `list` / scalars (see
`spec/schema/radio.schema.json`), results have the shapes of the schemas in `spec/schema/`: `detect.schema.json`
(`detect`), `check_report.schema.json` (`check`), `diff.schema.json` (`diff`), `dump.schema.json` (`dump`),
`info.schema.json` (`info`) and `build_result.schema.json` (`build`). Errors raise `jayt.JaytError` with
`kind`, `message`, `offset` and `region`; check findings are data. (The values below are made up.)

```python
import jayt

data = open("backup.bin", "rb").read()          # any file jayt knows, found by content
jayt.detect(data)                               # {'format': 'ft3185_image', 'radio': 'FT-3185', ...}
report = jayt.check(data)                       # {'ok': True, 'findings': [], 'notes': [], ...}

doc = jayt.export(data, lossless=True)          # the radio document, as a dict
doc = jayt.channels_set(doc, 7, {"freq_hz": 145500000, "mode": "FM", "name": "SIMPLEX"})["document"]
doc = jayt.settings_set(doc, "apo", "3.0H")["document"]

built = jayt.build(doc, template=data)          # the file again, checked; JaytError("refused") on check errors
open("edited.bin", "wb").write(built["data"])
print(built["notes"])

print(jayt.document_to_yaml(doc)[:60])          # YAML text; jayt.document_from_yaml reads it back
print(jayt.diff(data, built["data"])["named"])  # what changed, by name
print(jayt.dict_search("power off")["hits"][:1])
```

`build(document, template=None, to=None, country=None, region=None, force=False)` is the CLI's `import`: `template` is the
bytes of a file (or a lossless document) that supplies what the document lacks, `region` names the FT-3185 region for a
template-free build, `country` the RadioCountry of an RT Systems file. It returns `{data, bytes, errors, warnings, notes,
findings}`. `convert(document, to_radio, template=None, region=None, to=None, force=False)` also builds the converted
document as a file (`result["file"]`, like `build`) when `to` is given. The other functions: `info`, `export`, `dump`,
`regions`, `spec_version`, `dict_lookup`, `dict_search`, `cat_describe`, `tones`, `channel_lists`, `channels_get`, `channels_set`, `channels_delete`,
`settings_get`, `settings_set`, `document_to_yaml`, `document_from_yaml`, `classify_ports`, `link_settings`. The functions,
their arguments, results and error kinds are those of the contract `spec/dictionary/binding_api.json`, which the JavaScript
package follows as well (the same names in camelCase).

## Protocol machines and the serial transport

`Ftx1Identify`, `Ftx1Read`, `Ft3185Read` and the write machines `Ftx1Write` and `Ft3185Write` do no I/O. You tell them what happened (`start()`, `feed(bytes)`,
`tick(seconds)`, `disconnected()`) and they answer with a list of actions: `send` (a frame, already admitted by the gate of
the path of the machine, with the gate entry), `wait`, `set_baud`, `progress`, `done`, `failed` and, from `Ftx1Write`,
`save_backup`. The read machines can only read. The write machines (`jayt.Ftx1Write(target, live=..., backup_dir_given=...)`,
`jayt.Ft3185Write(target, live=..., backup=...)`) are a **dry run unless `live=True`**, are built on the write-path gate of
the spec (the core refuses an opt-in the write path does not know, and `p105`), and are for tests and tools that drive them
themselves. **`jayt.serial` refuses them on a real port, before the port is opened: live writes to a radio are not
enabled.**

```python
import jayt, jayt.serial          # needs the [serial] extra

for p in jayt.serial.list_ports():   # candidates only, classified from the spec; opens nothing
    print(p["name"], p["role_text"])

port = jayt.serial.open_port("ftx1", "/dev/cu.SLAB_USBtoUART")   # you name the port
result = jayt.serial.run(jayt.Ftx1Read(plan="rt"), port)          # drives the machine; closes the port
if result["type"] == "done":
    open("radio.bin", "wb").write(result["image"])
```

Without hardware, drive a machine by hand or over any object with pyserial's `write`, `read`, `in_waiting`, `timeout`,
`baudrate` and `close` (the tests do this with a fake port on a virtual clock).

## Tests

`tests/unit` needs nothing; `tests/integration` (marker `integration`) runs the conformance corpus in `conformance/` through
the built extension. `python tools/check_python_wheel.py --tests` (from the repository root, with `uv`) builds the wheel and
runs both tiers against it in fresh virtual environments.
