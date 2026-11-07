# 12. Format documentation: stdlib Python generator, own SVG byte maps, Mermaid as a pinned build-time dependency

**Status:** proposed
**Date:** 2026-11-07

## Context
SPEC R7 asks for a static HTML site generated from `spec/`: proportional byte maps, Mermaid `packet-beta` diagrams for records, sequence diagrams for the protocols, search, light/dark. Owner guidance (2026-11-07): an offline build is not a requirement; docs and reports that can be read offline are preferred but not a knock-out criterion; third-party code is not vendored into the repository.
## Decision drivers
- No third-party build artefacts committed to the repository.
- Reproducible output: pinned versions, verified downloads.
- Preferred, not required: the built site reads offline (from `file://`).
- No new dependency beyond the stack (Python via uv, Mermaid pinned, Kaitai Struct).
- Diagrams must stay readable for 129 KB images and 89-byte records alike.
## Considered options
1. A static-site framework (MkDocs, Sphinx): extra dependencies and theme churn for a handful of generated pages.
2. `tools/spec_docs.py` with the standard library only; byte maps and record grids drawn as inline SVG by the generator; record diagrams also emitted as Mermaid `packet-beta` source, rendered in the browser by `mermaid.min.js`, which is a **build-time dependency**: pinned by version, URL and sha256 in `tools/build_deps.json`, fetched by `tools/fetch_build_deps.py` into the git-ignored `.cache/`, and copied into the built site by `spec_docs.py --mermaid FILE` (`just docs`, `tools/ci.sh` and the docs workflow do this).
3. Vendor `mermaid.min.js` into the repository (rejected by the owner).
4. Pre-render Mermaid to SVG with `mermaid-cli` (Node + a headless browser in every build).
## Decision
Option 2. The same pin file carries the other build-time downloads (the Kaitai Struct compiler package CI installs). The first sha256 of each pin is taken from the download that introduced it (trust on first use); updating a pin is a reviewed change.
## Consequences
- Good: nothing third-party in the repository; the built site is self-contained, so the offline preference is met without making it a requirement.
- Bad: building the docs needs network access once per pin (then the cache is used); diagrams need JavaScript in the browser.
- If a future need conflicts with offline reading (e.g. a hosted search or diagram service), offline reading may give way; that is a new decision, not a breach of this one.
- Follow-ups: the owner's sign-off on the first page's readability (R7) before the other pages are styled the same way.
