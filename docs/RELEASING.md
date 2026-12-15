# Releasing

Private for now (SPEC R19, ADR 0008): a tag `vX.Y.Z` triggers `.github/workflows/release.yml`, which builds on
Linux, macOS and Windows and creates a **draft** GitHub Release. Nothing goes to crates.io, PyPI or npmjs; GitHub
Packages (npm) is published only by a manual run the owner starts. Nobody but the owner publishes anything: the
workflow never makes a release public, and `tools/release.py` never commits, tags or pushes.

Versioning: one version for the whole workspace, in the Cargo workspace (`Cargo.toml`, `Cargo.lock`), the Python package
(`crates/jayt-py/pyproject.toml`, `uv.lock`) and every `package.json` (root, `packages/jayt-js`, `packages/ui`,
`apps/web`, `apps/desktop`). The desktop bundles take their version from the `jayt-desktop` crate (`tauri.conf.json`
has none). `spec_version` is independent and bumps when a parse result changes.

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
   - `desktop` on the three OSes: the Tauri app, **unsigned** (see below): `jayt-desktop-vX.Y.Z-linux-x86_64.AppImage` and
     `.deb`, `jayt-desktop-vX.Y.Z-macos-arm64.dmg`, `jayt-desktop-vX.Y.Z-windows-x86_64.msi` and `-setup.exe` (NSIS), each
     with a `.sha256`;
   - `notices` (once): `THIRD-PARTY-NOTICES.txt`, put into every artifact (see below);
   - `release`: `SHA256SUMS` over all files, and a **draft** release `vX.Y.Z` with the CHANGELOG section as notes
     (`gh release create --draft --verify-tag`). It is the only job with `contents: write`.
6. **Owner checks the draft** (artifacts, checksums, notes; downloads one binary and runs `jayt --version`), then
   **publishes** it in the GitHub UI. Deleting the draft and the tag undoes a bad release.

## Third-party licence notices

MIT, Apache and BSD licences require their notices to travel with every binary, and MPL-2.0 (allowed for every crate; all
used unchanged) requires telling recipients where its source is. `tools/third_party.py` writes `THIRD-PARTY-NOTICES.txt`: for
every third-party Rust crate (normal dependencies of every workspace crate, from `cargo metadata --locked`, all targets) and
npm package (runtime dependencies of every workspace package, read from the installed `node_modules`, plus the packages
named in `tools/third_party.json` that a bundler copies into the web page or the desktop front end, today `svelte`) it gives the name, version,
SPDX expression, source URL (crates.io, npmjs.com) and the full text of every `LICENSE*`, `LICENCE*`, `COPYING*`,
`NOTICE*` and `COPYRIGHT*` file of the package. MPL-2.0 entries add `Source Code Form: <url> (used unchanged)`. A
package without such a file says so and is listed at the end; no text is invented. The file is deterministic (sorted,
no time stamps, no absolute paths). The kit crates (`rigpack-*`, ADR 0020) are the only crates from a git source: the tool
accepts them only when the source is the repository and the commit of `tools/kit_pin.json` (any other git source is refused with
the crate name and the source). Their source URL is `<repository>/tree/<commit>` of the pin, and their licence text is the `LICENSE` file at
the root of the kit checkout when the crate's own directory has none; if the root has none either, the 'ships no licence' text stands.
It lists the packages of all platforms, so it can be longer than one artifact needs.

The tool reads the allowed licences from `deny.toml` (never a second copy) and refuses, with the package name, when an
expression has no allowed option. `tools/ci.sh` runs `third_party.py --check` (licences only, no files; the npm part is
skipped with a note when `node_modules` is missing), so a new dependency with a new licence fails the PR, not the release.
`just notices` writes the file locally (`cargo fetch --locked` and `pnpm install` first).

In the workflow the `notices` job (Ubuntu, after `check`) writes it once and uploads it as `release-notices`. Then:
every CLI archive holds it next to the binary (`release.py archive --extra`); the wheel holds it as
`jayt/THIRD-PARTY-NOTICES.txt` (copied into the package before the build); the npm tarball holds it (listed in `files`);
the web viewer carries it as a comment at the end of `jayt-web-vX.Y.Z.html`; and it is a release asset of its own, so
`SHA256SUMS` covers it. Every desktop bundle holds it as a resource of the app (`THIRD-PARTY-NOTICES.txt` next to the program files: `Contents/Resources/` in the dmg's `.app`, the install folder on Windows, the resource folder of the deb and AppImage); the `desktop` job copies it to `apps/desktop/src-tauri/` (git-ignored) and builds with `--config src-tauri/tauri.release.conf.json`, which only adds the `bundle.resources` entry, so a plain `just build-desktop` needs no notices file. A new workspace crate,
npm package or `apps/*` directory is picked up without a change to the tool; a package that is a devDependency but is
bundled into a shipped file has to be named in `tools/third_party.json` (`npm_bundled`).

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

- **Signed desktop bundles**: the desktop bundles are **not code-signed or notarised**. The workflow has no signing secret and
  uses no third-party action (no `tauri-action`); it runs `pnpm -F desktop tauri build` and `tools/release.py desktop-assets`
  (renames the installers, writes the `.sha256`). macOS Gatekeeper and Windows SmartScreen warn on first start; the
  `SHA256SUMS` of the release is the check. Signing needs certificates and a decision of the owner (ADR). The `desktop` job
  of `integration.yml` still builds the same bundles for PRs and on demand, as workflow artifacts only.
- **Python sdist**: the sdist builds on its own now. The internal crate `jayt-spec` (package root `spec/`, ADR 0018)
  embeds the spec, so the archive holds every file it needs. The sdist step in `release.yml` is still missing
  (`TODO(sdist)`). Adding it is the owner's change. Wheels are complete.
- **Other targets**: Linux arm64 and macOS x86_64 binaries and wheels are not built (runners: x86_64 Linux, arm64 macOS,
  x86_64 Windows).

## Checks that guard the release

`tools/third_party.py --check` (every third-party licence is allowed by `deny.toml`), `tools/check_action_pins.py` (every action SHA-pinned; allowlist: `actions/*`, `astral-sh/setup-uv`), the unit tests of
`tools/release.py` (`tools/tests/test_release.py`, including a test that the workflow calls only existing commands, mentions no signing secret and
holds a single `contents: write` and a single `packages: write`), and `tools/release.py check` on every tag.
