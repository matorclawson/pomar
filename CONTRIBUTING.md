# Contributing to Pomar

Start with README.md, CUTOVER.md and docs/maintaining.md. Keep the Rust and Swift changes reviewable together. Add regression tests at the affected interface. Update the SDK, help and operator examples for public changes.

## Checks

1. Run `make check` from the source root with Python 3.9+, Bash, Git and shasum. For changes to locked sources follow THIRD-PARTY.md. Run `python3 -B tests/kenn_mock.py` and `python3 -B tests/squad_mock.py` with Python cryptography installed for coordinator changes.
2. On Apple Silicon use the README build environment with Rust 1.91.1 and Swift 6.2. On ENG-UK hold the normal dt host lock, validate POMAR_TEST_TMP_ROOT with gate_parent.py and use a fresh private TMPDIR beneath it. Run `make verify` for offline source checks plus locked Rust and Swift tests. Dependency caches must be populated for disconnected operation.
3. To enable the executable hook in an independent clone, inspect `git config --get core.hooksPath` first. If no hooks policy exists, run `git config --local core.hooksPath .githooks`. This setting also affects linked worktrees. The hook checks the current working tree. Ensure it is clean and matches the branch being pushed. Never substitute a local hook for review of the exact candidate.
4. For release review verify the extraction manifest, build a fresh kit and run the five gates and docs/squad.md. Record versions, pins, counts, failures and teardown evidence. Verify the signed CI body against a separately enrolled venue key, expected pins, passed phase, zero exit, stopped VM and zero workers. The coordinator verdict is unsigned. Keep credentials and guest contents private.

The archive manifest describes a particular extraction. Regenerate it when packaging a reviewed revision. Do not stage a modified extraction with stale hashes.
