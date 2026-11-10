# Releasing

Private for now (SPEC R19, ADR 0008): a tag `vX.Y.Z` triggers `.github/workflows/release.yml`, which builds on
Linux, macOS and Windows and creates a **draft** GitHub Release. Nothing goes to crates.io, PyPI or npmjs; GitHub
Packages (npm) is published only by a manual run the owner starts. Nobody but the owner publishes anything: the
workflow never makes a release public, and `tools/release.py` never commits, tags or pushes.

Versioning: one version for the whole workspace, in the Cargo workspace (`Cargo.toml`, `Cargo.lock`), the Python package
(`crates/jayt-py/pyproject.toml`, `uv.lock`) and every `package.json` (root, `packages/jayt-js`, `packages/ui`,
`apps/web`). `spec_version` is independent and bumps when a parse result changes.

## Procedure

1. **Bump** (any machine, clean tree on the branch that is to be released):
   `uv run tools/release.py bump X.Y.Z` (add `--dry-run` to see the changelog section first). It refuses a version
   that is not higher than the current one, or when the version files disagree. It sets the version everywhere and
   writes the `CHANGELOG.md` section `## vX.Y.Z - date` from the Conventional Commits since the last tag, grouped
   (Features, Fixes, Spec, ..., Other; `!` and `BREAKING CHANGE` are marked; merge and `chore(release)` commits are
   left out). It commits nothing.
2. **Owner reviews** the diff and edits the changelog text if wanted, runs `bash tools/ci.sh --integration`
   (the full tier on all three OSes: the weekly run, a manual run of `integration`, or a PR labelled `full-ci`), and checks the ADR index.
3. **Owner commits and signs**: `git commit -S -m "chore(release): vX.Y.Z"` (agents commit unsigned, the owner re-signs).
4. **Owner tags (signed) and pushes**: `git tag -s vX.Y.Z -m "vX.Y.Z"`, then `git push origin main vX.Y.Z`.
5. **The workflow runs** (nothing to do):
   - `check`: `tools/release.py check vX.Y.Z` fails the run unless every version file equals the tag and
     `CHANGELOG.md` has the section;
   - `build` on the three OSes: the `jayt` binary (`jayt-vX.Y.Z-<os>-<arch>.tar.gz`, `.zip` on Windows, each with a `.sha256`);
     the abi3 wheel (built, then imported in fresh venvs on Python 3.9 and 3.12); on Linux also the npm tarball of
     `packages/jayt-js` (`pnpm pack`) and the static web viewer (`jayt-web-vX.Y.Z.html`, one file);
   - `release`: `SHA256SUMS` over all files, and a **draft** release `vX.Y.Z` with the CHANGELOG section as notes
     (`gh release create --draft --verify-tag`). It is the only job with `contents: write`.
6. **Owner checks the draft** (artifacts, checksums, notes; downloads one binary and runs `jayt --version`), then
   **publishes** it in the GitHub UI. Deleting the draft and the tag undoes a bad release.

## GitHub Packages (npm), only on the owner's go

Run the workflow by hand (Actions, `release`, "Run workflow", choose the **tag** as ref) and tick `publish_npm`
(default off). The `npm` job (the only one with `packages: write`) takes the tarball built from that tag, rewrites it
with `tools/release.py npm-retarget` (name `@<owner>/jayt`, not private, `publishConfig` registry
`https://npm.pkg.github.com`, which GitHub Packages requires) and runs `npm publish` with the job's `GITHUB_TOKEN`.
The run builds again but creates no release (`release` runs on tag pushes only). To require an approval click as
well, put the `npm` job in a GitHub Environment with required reviewers.

Switching to a public registry later is a decision for the owner: it needs an ADR and a new job; the allowlist of
actions stays as it is.

## Not in the release yet

- **Desktop bundles** (Tauri): the desktop app is not merged. `TODO(desktop)` in the build job; the bundles join the
  matrix when `apps/desktop` lands.
- **Python sdist**: `maturin sdist` works, but the archive cannot be built on its own because `jayt-core` embeds
  `spec/` with `include_str!` from outside the crate. Once the spec is vendored into the sdist (a maturin `include`
  plus a path the code can use) the step is added (`TODO(sdist)`). Wheels are complete.
- **Other targets**: Linux arm64 and macOS x86_64 binaries and wheels are not built (runners: x86_64 Linux, arm64 macOS,
  x86_64 Windows).

## Checks that guard the release

`tools/check_action_pins.py` (every action SHA-pinned; allowlist: `actions/*`, `astral-sh/setup-uv`), the unit tests of
`tools/release.py` (`tools/tests/test_release.py`, including a test that the workflow calls only existing commands and
holds a single `contents: write` and a single `packages: write`), and `tools/release.py check` on every tag.
