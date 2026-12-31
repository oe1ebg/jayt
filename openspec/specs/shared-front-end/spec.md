# shared-front-end Specification

## Purpose

The shared front end (SPEC R15): packages/ui, the Svelte UI used by the web viewer, the desktop app and the web tool.

## Requirements

### Requirement: R15.1 Open and check
The shared front end `packages/ui` SHALL open a file with detection by content and show the `check` findings first.

Tests: packages/ui/tests/unit/FindingsTable.component.test.ts, packages/ui/tests/integration/app.files.component.test.ts

#### Scenario: Findings first
- **WHEN** a file with findings is opened
- **THEN** the findings table is shown before the other views

### Requirement: R15.2 Views
The front end SHALL show a channel grid for all slot categories, HOME, PMS and special, a settings form generated from the menu dictionary, a hex and region view coloured like the byte map with a coverage legend, and a diff view.

Tests: packages/ui/tests/unit/ChannelGrid.component.test.ts, packages/ui/tests/unit/SettingsForm.component.test.ts, packages/ui/tests/unit/BytesView.component.test.ts, packages/ui/tests/unit/DiffView.component.test.ts, packages/ui/tests/unit/genMenu.test.ts

#### Scenario: The form follows the dictionary
- **WHEN** the menu dictionary is loaded
- **THEN** the settings form has a field for each menu item

### Requirement: R15.3 Export, import and conversion
The front end SHALL provide export and import and cross-radio conversion with its notes, and all edits SHALL go through the radio document.

Tests: packages/ui/tests/unit/ExportImport.component.test.ts, packages/ui/tests/unit/ConvertPanel.component.test.ts

#### Scenario: An edit goes through the document
- **WHEN** a channel is edited
- **THEN** the radio document changes and the view follows it

### Requirement: R15.4 Component and end-to-end tests
The front end SHALL have component tests, and a fixture-driven end-to-end test SHALL open every fixture, edit one channel and one setting, export, and the core SHALL report the expected document.

Tests: packages/ui/tests/integration/flow.test.ts, packages/ui/tests/e2e/flow.spec.ts, packages/ui/tests/unit/App.component.test.ts

#### Scenario: The flow passes
- **WHEN** every fixture is opened, one channel and one setting are edited and the document is exported
- **THEN** the core reports the expected document
