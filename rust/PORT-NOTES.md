# Portable port policy

The Rust contract adapter reads one JSON request per line. It validates host-only TCP publication. Distinct host ports may map to the same guest port.

On ENG-UK build with `cd rust && cargo build --locked -p pomar-contract`.
From the repository root run `python3 scripts/check-cli-contract.py --ports-adapter rust/target/debug/pomar-contract`.
Run the same checker against the separate Go oracle pinned in contracts/README.md. All ten frozen port replies must match byte for byte.
