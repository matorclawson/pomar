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

## Offline CLI

Build the private candidate with `cd rust && cargo build --locked -p pomar-cli`.
From the repository root build the Go reference with `go build -o "$TMPDIR/pomar-go" ./cmd/pomar` and compare both via
`python3 scripts/check-cli-contract.py --candidate rust/target/debug/pomar --reference "$TMPDIR/pomar-go"`.
Use matching version and source metadata. Rust reads POMAR_BUILD_VERSION and POMAR_BUILD_SOURCE at compile time. The defaults match an unversioned Go build.

The compiled-in help resources mirror the Go CLI on the contract base. The catalogue preserves Go map ordering, struct field ordering and escaping. The CLI exposes only offline help and version in this slice. Production commands still use Go.

## Combined portable rehearsal

On the build lane, run `scripts/check-rust-portable.sh GO_ORACLE_CHECKOUT` from the committed candidate with the lane scratch directory in TMPDIR. The script builds both Go references and the Rust workspace, checks the portable CLI and adapter replies, and exercises the Go and Rust library tests. It prints source identities and leaves binaries in scratch for the lane owner. Retain the command, exit status, log and digest alongside the separate committed-tree make verify receipt. Native VM boot, service adoption, cross-open and rollback require their own qualifications.
