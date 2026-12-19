# Working on Pomar

- Rust owns the CLI, guest, proxies, terminal and admission logic. Swift owns the Apple host and native UI. Keep the tree free of Go source and tmux dependencies. Preserve the guest pin unless a guest change is explicitly in scope.
- Run `make check` for offline source checks and `make verify` on the native builder. Report exactly which tests ran. Keep changes to release pins and attribution together.
- Use private, canonical scratch. Check `tools/gate_parent.py` before allocation and keep the shared parent mode intact. Never reuse a live venue or delete uncertain VM state.
- Keep nonlinear on a fresh `--rpc-only` venue. Fence by incarnation. Never include secrets, prompts or raw sessions in receipts. Require offline CI, independent key verification and confirmed teardown before sparring.
- Read CUTOVER.md before staging. Stage only in an isolated sibling on the pinned base. Never implicitly push, merge or modify production seats.
