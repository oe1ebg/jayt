# 9. Name: jayt

**Status:** accepted
**Date:** 2026-11-06

## Context
A short, typeable name for the CLI, the crates and the packages was needed; `ycp` (yaesu codeplug) collided with existing npm/PyPI packages and an old SUSE scripting language.
## Decision drivers
- Free on crates.io, npm and PyPI; no tool of that name on GitHub.
- Pronounceable, a pun the README can explain in one line.
## Considered options
1. `ycp` — crates.io free, npm and PyPI taken, YaST association.
2. `yaest`/`yaesty` — yeast pun; npm name taken (yaest).
3. `jayt` — "just a Yaesu tool"; free everywhere (checked 2026-11-06).
## Decision
Option 3: repository `jayt` (owner's GitHub organisation), binary `jayt`, crates `jayt-core`, `jayt-serial`, `jayt-cli`, `jayt-py`, `jayt-wasm`, Python `jayt`, npm `jayt` and `@jayt/ui`.
## Consequences
- Good: no scope needed on npm; one name across registries.
- Bad: the acronym needs the README's first line.
