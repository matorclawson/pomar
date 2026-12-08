# Portable port policy

The Rust contract adapter reads one JSON request per line. Its first operation,
`ports.validate`, implements the host-only TCP port policy. Host ports must be
unique. Distinct host ports may map to the same guest port. This adapter runs
offline and does not open any ports or change the running manager.

With the pinned Rust toolchain:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p pomar-contract
python3 scripts/check-cli-contract.py --ports-adapter rust/target/debug/pomar-contract
```

The checker compares the complete response stream byte for byte against the
checked-in contract. See [Pomar conformance](../contracts/README.md) for how
maintainers validate the same vectors against the independently pinned Go probe.
