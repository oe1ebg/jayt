# Releasing

Private for now (SPEC R19): tags `vX.Y.Z` trigger `.github/workflows/release.yml`, which builds on
Linux/macOS/Windows and publishes to the repository's **GitHub Releases** (binaries, wheels, npm tarball,
Tauri bundles) and **GitHub Packages** (npm). Nothing goes to crates.io, PyPI or npmjs without the
owner's explicit go; when that comes, the registry is switched in the publish job and recorded in an ADR.

Versioning: one version for the whole workspace (Cargo workspace version, `pyproject`, `package.json`),
bumped by a `chore(release): vX.Y.Z` commit; `spec_version` is independent and bumps when a parse result changes.

Checklist: `tools/ci.sh --integration` green on all three OSes; ADR index clean; `CHANGELOG.md` updated;
tag signed; release notes generated from Conventional Commits.
