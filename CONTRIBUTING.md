# Contributing to Pomar

## Propose a change

Propose every change, a bug fix or a larger idea, as a pull request to
[the Pomar repository](https://github.com/rodriveracom/pomar/pulls). Describe
the current behavior, the expected behavior, affected callers and how to check
it. For a bug, include a minimal reproduction, as a failing test where you can,
and remove credentials, local paths and private job output. For a change to a
public interface or security boundary, open a small pull request that
describes the interface and compatibility plan first, and agree it with the
maintainers before the implementation.

Contributions can improve diagnostics, replay-safe APIs, bounded logs and
exports, capacity accounting, execution profiles, sessions and documentation.
Preserve explicit sockets and identities, pinned guest inputs, independent
result verification and account separation. A lost start response requires
inspection of the original attempt ID. It never authorizes a replacement job.

## Build and verify

Use an Apple silicon Mac with macOS 26 or later, Go from the 1.27.x line and
Swift 6.2 or later. Fork the repository, create a topic branch from `main`, and
work in a private checkout with sufficient space for compiler and test output.
Keep Go dependencies read-only and the Swift graph locked. Discuss new
dependencies and toolchain changes with the maintainers.

Start with `make help` and the read-only `make doctor`. See the
[source development entry points](#source-development-entry-points) for details.

Run the full gate from the committed tree:

```sh
make verify
```

The gate checks versions and the exact commit, Docker socket absence, tracked
file hygiene, Go formatting, static analysis and race tests, the static Linux
ARM64 guest shim, and the locked Swift build, tests and Virtualization
entitlement. Maintainers can add a private hygiene denylist via
`HYGIENE_DENYLIST` and `HYGIENE_REQUIRE=1`. Keep the denylist outside Git.
Run `make hooks` to install the lightweight guard against direct pushes to
`main`. The full gate runs separately on an admitted Apple silicon builder.

For disk-independent fixtures, use `venue.OpenWithOptions` with explicit fake
`Statfs` counters. Keep fake full-disk and read-error coverage alongside healthy
fixtures, and preserve production's host-wide disk checks. Exercise changed
failure boundaries with tests for mismatched bindings, concurrent requests or
lost acknowledgments as applicable. Keep qualification effects in isolated
fixtures or explicitly authorized development environments.

Preserve the CLI's documented compatibility. For example, `help -json` and
`doctor -json` expose structured output, and `run -wait` and `wait` propagate job
exits. The documented exit codes also distinguish a wait timeout, a class time
limit, an infrastructure failure and a requested stop. Update help and the
relevant guides when behavior changes.

## Submit a pull request

Sign each commit with `git commit -s` to certify the
[Developer Certificate of Origin 1.1](https://developercertificate.org/).
Open a pull request with the problem and behavior change, compatibility and
security implications, documentation changes, and the exact tested commit.
Include the toolchain, commands, outcomes and location of any sanitized gate
evidence. Retain failed results for diagnosis. Keep private logs, credentials
and deployment data outside the repository.

Maintainers review changes to signing, caller authorization, execution custody,
release packaging and service provisioning. Source review does not authorize
an install, account change, release publication or deployment. See
[release preparation](docs/releases.md) for artifact verification and
publication.

Contributions are licensed under the [MIT License](LICENSE).

## Source development entry points

Start with `make help`. It explains Pomar and the five first-time commands;
`make help-all` lists every target from its `##` description. Bare `make` shows
help and does not build, download dependencies or start a manager.

### Prerequisites and diagnostics

`make doctor` is read-only. It reports PASS, FIX or SKIP for command availability,
Apple silicon and macOS 26+, the Go 1.27.x line from `go.mod`, the minimum Swift
tools version from `host/Package.swift`, selected developer tools, the locked
Containerization 0.45.0 dependency, the entitlement input, Docker socket absence,
checkout access and the installed main-push guard. It probes dependency-source
HTTPS with a two-second connect timeout and a five-second total timeout. This
does not fetch packages or establish Git authentication or job admission.

Pomar's diagnostic prints names and status for the environment inputs below.
GNU Make can print an invalid temporary directory path during startup, before
any recipe runs. To diagnose a private or invalid temporary directory without
GNU Make's startup output, use `sh tools/doctor.sh` from the repository root.

| Variable | Purpose |
| --- | --- |
| `HYGIENE_DENYLIST` | Owner-supplied private hygiene input, never committed |
| `HYGIENE_REQUIRE` | `1` requires that input; `0` allows generic contributor checks |
| `POMAR_DEV_ROOT` | Explicit private root for prepare/kernel/run; no volume is assumed |
| `POMAR_KERNEL_SHA256` | Actual prepared kernel digest; required by run |
| `POMAR_SOCKET` | Optional owner-provided manager socket; an installed client checks it if set |
| `TMPDIR` | Optional existing writable temporary-storage binding; values are withheld |
| `VERSION`, `RELEASE_OUT` | Explicit candidate version and new absolute output; checked as a pair if either is set |

No private root, removable volume or service is a prerequisite for reading the
source. Optional runtime checks say SKIP when their binding is unset. A set but
unusable binding is FIX, not silently ignored. An absent manager is never repaired
by installing or starting one. Doctor exits nonzero when a required check fails;
even PASS does not certify VM qualification, sandbox write permission or capacity.

`make setup` installs the lightweight branch guard in this clone and runs doctor.
It installs no toolchain or dependencies, changes no account/socket permissions,
and starts no services. A failed doctor leaves the installed guard in place.
Obtain missing tools through the normal owner route; do not change pins to get
past a failure.

### Build and gate

Heavy work belongs on an admitted builder. The full native gate remains
`make verify`: versions and exact head, no Docker socket, hygiene, documented
targets, Makefile behavior fixtures, gofmt, vet/type checking, all Go race tests,
the verified static ARM64 Linux shim, clean locked Swift build/tests and the
host's Virtualization entitlement. Tests run before signing because Swift tests
relink the host. Make serializes these stages even with `-j`; it does not reserve
host capacity between separate invocations. Retain the committed-head gate log
and digest before submitting the PR as described above.

`make lint` runs hygiene, formatting checks and vet. `make test` runs all Go race
tests. `make makefile-check` exercises discovery, hook behavior and doctor/refusal
paths in temporary fixtures, with fake toolchains and no network or compilation.

`make build` places the Go tools, signed Swift host, Linux shim and guest
supervisor together in `.build/bin`. It does not install or publish them.
`make clean` removes only `.build/bin` and `.build-shim`, refuses redirected
build directories, and retains Swift's dependency cache and all manager and environment data.

### Explicit development manager

After an authorized build, select a new owner-approved private absolute
`POMAR_DEV_ROOT`. `make prepare` prepares the pinned base; `make kernel` fetches
the pinned kernel and prints its actual digest. Set `POMAR_KERNEL_SHA256` to
that digest, then `make run` starts the manager in the foreground. These are
owner operations: they are never dependencies of help, doctor, setup or hooks.
No production root or socket is guessed. Mirror, caller and capacity bindings
remain separate owner configuration; use the CLI's documented manager options
when a custom class is needed.

### Release and Git hooks

`make release-candidate VERSION=vMAJOR.MINOR.PATCH-rc.N RELEASE_OUT=/absolute/new-output`
first requires those inputs, then runs the full native gate and the existing
candidate builder. Use a clean committed source on the admitted release builder.
It does not create a tag, publish assets, sign a distribution with a new key,
deploy or upgrade a service. The normal release/signing owner and both readers
retain their roles; see [release preparation](docs/releases.md).

`make release` currently refuses with a nonzero exit because the reviewed
candidate-to-final publication route is not configured. A final release must
reuse the accepted candidate's bytes; rebuilding with another embedded version
would not satisfy that requirement. Publication remains a separate owner action.

`make hooks` installs `.githooks/pre-push` via local `core.hooksPath`. The hook
refuses any push that updates or deletes `refs/heads/main`, including a push
that also contains other refs. It does no heavy work on the Mac mini or any
other host. The full committed-head `make verify` receipt is still required
before the reviewed PR; hook installation and an allowed branch push are not
verification receipts. Only the authorized merger updates main through the
normal reviewed route.
