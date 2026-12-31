# generated-documentation Specification

## Purpose

The generated HTML documentation (SPEC R7): tools/spec_docs.py renders spec/ into a static site with byte maps, diagrams, tables, search and links.

## Requirements

### Requirement: R7.1 What the site holds
`tools/spec_docs.py` SHALL render `spec/` into a static HTML site with an index; per format a proportional, clickable byte map (SVG, coloured by region kind), the block table, per record a packet diagram (Mermaid `packet-beta`, bit-level diagrams for flag bytes) and a field table, the enums, the menu as a collapsible tree, protocol sequence diagrams and frame diagrams, and a relationship page (file, image, document, radio; FTX-1 and FT-3185 shared fields).

Tests: tools/tests/test_spec_docs.py

#### Scenario: A format page has its byte map
- **WHEN** the site is built
- **THEN** each format page has a byte map and a block table

### Requirement: R7.2 Navigation and style
The site SHALL have sidebar navigation, anchors per region, record and field, cross-links between diagram, table, schema and menu, evidence badges, client-side search and a light and a dark theme, and SHALL be concise: tables and diagrams, not prose.

Tests: tools/tests/test_spec_docs.py

#### Scenario: Search and badges
- **WHEN** the site is built
- **THEN** it has a client-side search and evidence badges

### Requirement: R7.3 Offline and Mermaid
Offline reading of the built site SHALL be preferred, not required; an offline build is not required, and Mermaid SHALL be a pinned build-time dependency fetched when building, never vendored (ADR 0012).

Tests: tools/tests/test_fetch_build_deps.py

#### Scenario: Mermaid is fetched, not vendored
- **WHEN** the build-time dependencies are fetched
- **THEN** Mermaid comes from the pinned version and sha256 into the git-ignored cache

### Requirement: R7.4 Build, anchors and links
`tools/spec_docs.py` SHALL build from the spec plus the pinned build-time dependencies, and a test SHALL assert that every region, record, field and menu item has an anchor and every internal link resolves.

Tests: tools/tests/test_spec_docs.py

#### Scenario: A link is checked
- **WHEN** the site is built with `--check-links`
- **THEN** every internal link resolves

### Requirement: R7.5 Owner sign-off on readability
The owner SHALL sign off on the readability of one format page before the others are styled the same.

Tests: no test

#### Scenario: Sign-off before the others
- **WHEN** one format page is built
- **THEN** the owner reviews it before the other pages are styled
