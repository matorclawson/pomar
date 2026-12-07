# Pomar conformance

The first Rust migration row freezes the observable behavior of Pomar's offline CLI dispatch. The current Go executable is the reference. Run the same cases against any candidate executable:

```sh
python3 scripts/check-cli-contract.py --candidate /absolute/path/to/go-pomar
python3 scripts/check-cli-contract.py --candidate /absolute/path/to/rust-pomar --reference /absolute/path/to/go-pomar
```

Use binaries built with matching version and source metadata for the second command. The checker runs on macOS and Linux under Python 3.9 or later with no third-party modules. Run it against trusted local build outputs in an admitted test environment.

The named JSON files in `v1/cases/` have ordered steps. Each step supplies an argument vector, an expected exit code and expectations for both streams. The checker captures stdout and stderr separately. The catalogue case checks the schema, required command names and documented exit-code keys. Alias steps compare the raw stdout bytes with the canonical step in the same case. With a reference binary, successful stdout is also compared byte for byte across implementations. Failed commands are compared by exit code and stream placement. Their diagnostic wording may vary.

Each invocation gets an empty temporary working directory, a fixture socket that does not exist, and no inherited Pomar settings. It must leave that directory empty. These cases use no manager, runtime store or long-lived process, so there is no upgrade or rollback step for this row. Stateful rows will specify which store the second implementation opens after a switch in each direction, and the observations required after reopening.

## Host-only port validation vectors

`v1/cases/ports.json` records the first operation for the Rust conformance adapter. Anyone can check an adapter against the expected reply bytes in this repository.

Maintainers independently validate those expectations with a retained Go probe. Its source is commit `09ee274ad1b7f26d676e15570d2dba8b1bb18ba3`, tree `5ad77b68ec428bbc3ed793d9f3af0aac183e862f`. That experimental source is outside Pomar's public history. On the admitted gate host, verify both pins in the retained source before building `./cmd/pomar-contract`. The probe calls `portpolicy.Policy.Validate`. The public checker needs only the candidate adapter and the checked-in vectors.

Run the checker with `--ports-adapter /absolute/path/to/adapter`. The checker starts the adapter once and sends a JSON request line for each case with `operation` set to `ports.validate` and `input` holding the mode and port pairs. The adapter emits one compact JSON object per line on stdout with the boolean `accepted` and exits 0 after end of input. The checker requires the exact expected bytes and empty stderr. A rejected policy is represented by `false`. Diagnostic prose is outside this interface. Maintainer qualification uses `--ports-adapter RUST_BINARY --ports-oracle GO_BINARY`. The latter option applies an independent gate-only decoder before forwarding accepted lines, byte for byte, to the pinned Go probe. The operation has no store or persistent effects.

Run `python3 scripts/test-check-cli-contract.py` to check that the runner rejects invalid port fixture protocols, missing replies and divergent output bytes.

### Port request framing and member names

Each line contains one UTF-8 JSON value. Member names are compared after JSON escape decoding. Every object must have unique member names. The reserved names `operation`, `input`, `mode`, `ports`, `host`, and `guest` require their exact lowercase spelling wherever they occur. A Unicode simple-fold equivalent spelling is ambiguous and is refused. Other unique member names retain their original spelling.

The portable decoder accepts at most 127 nested containers, Unicode scalar strings, finite-range JSON numbers, and fewer than 1 MiB of payload before LF. A final line may end at EOF. For each malformed, ambiguous, or oversized record the boundary emits exactly `{"error":"invalid_request"}` plus LF, consumes the whole record and continues with the next. A well-formed port policy still produces the existing boolean reply. The checker requires all ten named policy cases and separately streams the raw decoder fixtures through each boundary.

## Agent lifecycle evidence vectors

`v1/agent/lifecycle-evidence.json` records the lifecycle evidence an agent session keeps for each provider notification: the projected parameter bytes and their SHA-256 digest. Each case gives a method, the original parameters as UTF-8 JSON, and the exact expected projection. The digest covers the original bytes, whitespace included. An empty digest marks an item event, whose bytes pass through unchanged. Every input carries a `SYNTHETIC` marker for a private diagnostic, and no projected error or turn event may retain it. `go_reference` pins the Go reference by commit, tree and the blob of `internal/agentenv/evidence_projection.go`. If that file changes, review the vectors and update the pin. `TestContractLifecycleEvidence` checks every case against the Go projection. `TestContractLifecycleEvidenceReopens` records two of the cases through the broker. It then reopens the journal as a second incarnation and requires the same events, cursors and terminal result. No private marker may appear in the HTTP replies or on disk. Run both with `go test ./internal/agentenv -run 'TestContractLifecycleEvidence'`. The fixture has no store of its own.
