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

# Durable session-log fixture

The Row 6 fixture exercises two independent processes against the same
sessiond store. The native Go driver records through a live test session and
reads through its API. The Rust fixture creates private raw log files and
reads the same format by immutable ID. It models live name lookup in memory
for the lifetime of the fixture process. This slice covers disk compatibility,
with live Rust capture and process handover still to qualify.

Build the pinned Rust example with
`cargo build --locked --manifest-path rust/Cargo.toml -p pomar-contract --example session_log_fixture`.
Run `scripts/conformance.py` with
`--cases contracts/v1/operator/session-log-cases.json`,
`--driver '["python3","scripts/session-log-rust-fixture.py","--fixture","rust/target/debug/examples/session_log_fixture"]'`,
and `--reference '["python3","scripts/session-log-go-reference.py","--pomar","/path/to/pomar"]'`.
The runner creates a fresh private workspace per case and direction.
