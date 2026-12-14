# Pomar

**Run any Linux command in a fresh, throwaway VM on your Mac, and get back a result you can check.**

Builds, test suites and AI coding agents run code you would rather keep off your
laptop. Pomar gives every job its own Linux micro-VM on Apple silicon, booted
from pinned inputs, with none of your credentials and only the network you
allow. The VM is deleted when the job ends, and a manager set up for signing
signs a record of what ran.

![Terminal capture on Apple silicon. Pomar prints its development version and the first eight lines of its JSON help.](docs/images/pomar-quickstart.svg)

## Try it in five minutes

With Go 1.27 on an Apple silicon Mac, clone the repository and run the CLI:

<!-- quickstart:begin -->
```sh
git clone https://github.com/rodriveracom/pomar.git
cd pomar
go run ./cmd/pomar version
help_json=$(go run ./cmd/pomar help -json)
printf '%s\n' "$help_json" | sed -n '1,8p'
```
<!-- quickstart:end -->

The last command previews the machine-readable command catalog that scripts and
agents use. [`tools/quickstart-check.sh`](tools/quickstart-check.sh) runs exactly
these lines from a fresh clone with empty caches, and fails if they take longer
than five minutes.

To boot VMs, [build and install from source](docs/install.md#build-and-install-from-source)
and start the [development manager](docs/operations.md#development-manager).
A job then looks like this:

```sh
pomar run -wait -id hello-1 -class ci -- uname -a   # exits with the job's own code
pomar logs -id hello-1                             # its output, checked against its record
pomar attempt result -id hello-1 > result.json     # the signed result
pomar result verify -reply result.json -public-key "$OWNER_KEY"
```

## What makes Pomar different

- **A new VM for every job, fast.** In 20 cold boots on one shared Apple
  silicon Mac, a bare VM printed its first output a median of 327 ms after the
  start call (95th percentile 356 ms). A full job also clones its base and sets
  up its workspace; that total is not measured yet. See [how it was measured](docs/verification.md#measured-results).
- **Nothing of yours inside.** Guests get pinned images and inputs and no host
  credentials. A job's VM has no network device: its only way out is a Go
  module proxy or a hash-locked npm registry, and only if its class turns one
  on. See [manager classes](docs/manager-classes.md).
- **Results you can check.** A signing manager signs each result; you verify it
  and the log against the owner's public key, obtained separately. See the
  [signed job workflow](docs/operations.md#submit-inspect-and-verify-a-job).
- **Made for scripts and agents.** Every command documents its JSON output and
  exit codes (`pomar help -json`). Job IDs are chosen by the caller and never
  reused, so a lost reply is checked, not retried. See [AGENTS.md](AGENTS.md).
- **No Docker.** Pomar boots VMs through Apple's Virtualization framework and
  its containerization library; the build gate checks that no Docker socket is
  in use.
- **Long-lived environments too.** Interactive environments keep their state
  between connections. See [agent environments](docs/agent-environments.md).

## How it works

![Pomar architecture. A CLI sends jobs over a Unix socket to a Go manager and Swift VM host, which run each batch job in a fresh Linux micro-VM.](docs/images/pomar-architecture.svg)

The `pomar` CLI talks to a manager over a Unix socket. The manager, written in
Go, admits each job against its class's CPU, memory and disk limits, and asks a
signed Swift helper to boot a micro-VM through Apple's Virtualization framework.
The job's output, exit code and pins (kernel, image, source, command) go into a
result the manager can sign.

## Status and roadmap

Pomar is experimental. There is [no binary release](https://github.com/rodriveracom/pomar/releases)
yet: build from source. See the [project status](docs/verification.md#project-status).

- **Works today:** batch jobs in fresh VMs, signed and verifiable results,
  bounded logs and outputs, retained interactive environments, and terminal
  sessions that outlive their client.
- **Measured:** the full build and test gate (133 to 136 s) and VM boot to first
  output (median 327 ms). Not yet measured: job throughput, how many
  environments one Mac holds, and memory per VM.
- **Next:** a small guest agent of Pomar's own, pausing and resuming
  environments, and moving an environment to another Mac. These are plans, not
  promises, and carry no dates.

![Two successful native build and test runs took 133 and 136 seconds on Apple silicon.](docs/images/pomar-verification.svg)

## Contribute

```sh
make help      # common workflows
make doctor    # read-only checks of Go, Swift, macOS and the repository
go test ./...  # the Go tests
make verify    # the full gate: formatting, vet, race tests, Swift build and tests
```

Good first contributions:

- Run `tools/quickstart-check.sh` on your Mac and report how long it took.
- Fix a guide that confused you, or add a missing example to one.
- Add a test for a documented exit code in `pomar help -json` that has none.

Propose changes as pull requests. Read [CONTRIBUTING.md](CONTRIBUTING.md) before
a larger change: it explains how to propose it and what the gate checks.

## Guides

- [Install, upgrade, and roll back](docs/install.md)
- [Run and verify jobs](docs/operations.md)
- [CLI use from scripts and agents](AGENTS.md)
- [Health and diagnostics](docs/health-and-diagnostics.md)
- [Switch harnesses in retained environments](docs/harness-switching.md)
- [Develop Pomar](CONTRIBUTING.md#source-development-entry-points) and [prepare releases](docs/releases.md)

Pomar is licensed under the [MIT License](LICENSE).
