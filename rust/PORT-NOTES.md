# Portable port policy

The Rust contract adapter reads one JSON request per line. It validates host-only TCP publication. Distinct host ports may map to the same guest port.

On ENG-UK build with `cd rust && cargo build --locked -p pomar-contract`.
From the repository root run `python3 scripts/check-cli-contract.py --ports-adapter rust/target/debug/pomar-contract`.
Run the same checker against the separate Go oracle pinned in contracts/README.md. All ten frozen port replies must match byte for byte.

## Offline CLI

Build the private candidate with `cd rust && cargo build --locked -p pomar-cli`.
From the repository root build the Go reference with `go build -o "$TMPDIR/pomar-go" ./cmd/pomar` and compare both via
`python3 scripts/check-cli-contract.py --candidate rust/target/debug/pomar --reference "$TMPDIR/pomar-go"`.
Use matching version and source metadata. Rust reads POMAR_BUILD_VERSION and POMAR_BUILD_SOURCE at compile time. The defaults match an unversioned Go build.

The compiled-in help resources mirror the Go CLI on the contract base. The catalogue preserves Go map ordering, struct field ordering and escaping. The CLI exposes only offline help and version in this slice. Production commands still use Go.
