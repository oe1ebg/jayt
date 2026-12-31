# Architecture Decision Records

MADR format, one file per decision, numbered, never edited after acceptance (supersede instead).
`tools/check_adr_index.py` checks this index. Template: `0000-template.md`.

| No. | Title | Status | Date |
|---|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions as ADRs | accepted | 2026-11-06 |
| [0002](0002-one-rust-core-with-bindings.md) | One Rust core with generated bindings | accepted | 2026-11-06 |
| [0003](0003-two-layer-machine-readable-spec.md) | Two-layer machine-readable spec: Kaitai Struct + JSON dictionaries | accepted | 2026-11-06 |
| [0004](0004-sans-io-protocol-core.md) | Sans-IO protocol core | accepted | 2026-11-06 |
| [0005](0005-safety-tiers-and-mcp-gating.md) | Safety tiers as spec data; MCP write tools gated | accepted | 2026-11-06 |
| [0006](0006-channel-updates-by-partial-block-writes.md) | Channel updates on the radio by partial image block writes | proposed | 2026-11-06 |
| [0007](0007-tauri-desktop-shared-web-frontend.md) | Tauri desktop app with a front end shared with the web viewer | accepted | 2026-11-06 |
| [0008](0008-private-release-targets.md) | Private release targets until the owner decides otherwise | superseded by 0022 | 2026-11-06 |
| [0009](0009-name-jayt.md) | Name: jayt | accepted | 2026-11-06 |
| [0010](0010-oracle-never-referenced.md) | The oracle is consulted, never referenced | accepted | 2026-11-06 |
| [0011](0011-repo-tooling-uv-pre-commit-just.md) | Repository tooling: uv scripts, pre-commit hooks, a Justfile | accepted | 2026-11-07 |
| [0012](0012-docs-generator-and-diagrams.md) | Format documentation: stdlib generator, own SVG byte maps, Mermaid as a pinned build-time dependency | accepted | 2026-11-07 |
| [0013](0013-core-consumes-spec-data.md) | How the Rust core consumes the spec: embedded dictionaries, a spec-driven decoder, hand-written state machines reading the lists | superseded by 0014 | 2026-11-08 |
| [0014](0014-core-documents-as-json-values.md) | The Rust core keeps radio documents as JSON values (supersedes 0013) | accepted | 2026-11-08 |
| [0015](0015-binding-api-shape.md) | Binding API shape: plain data in and out, the core's sans-IO machines exposed as objects | proposed | 2026-11-08 |
| [0016](0016-actions-lockfile-and-zizmor.md) | Workflow lockfile (gh-actions-lock) next to SHA pins, and the zizmor workflow linter | accepted | 2026-11-12 |
| [0017](0017-test-only-injection-of-write-hosts.md) | Test-only injection of write-capable hosts: a factory under tests/support, no production path | accepted | 2026-11-17 |
| [0018](0018-internal-spec-crate-jayt-spec.md) | An internal crate `jayt-spec` embeds the spec | accepted | 2026-11-17 |
| [0019](0019-frozen-paths-shared-with-rigpack.md) | Paths shared with rigpack are frozen per layer, with a Kit-Port trailer | accepted | 2026-11-22 |
| [0020](0020-jayt-is-a-rigpack-product.md) | jayt is a rigpack product | accepted | 2026-11-29 |
| [0021](0021-yaesu-packs-crates-and-layout.md) | Yaesu packs: crates and layout | accepted | 2026-12-17 |
| [0022](0022-mit-licence-and-public-repository.md) | MIT licence and public repository (supersedes 0008) | accepted | 2026-12-31 |
| [0023](0023-requirements-in-openspec.md) | The requirements live in OpenSpec | proposed | 2026-12-31 |
