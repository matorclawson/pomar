# Provision an offline venue

Slice 27 provisions stopped seats. Plan reads the current ledger without invoking
owner recovery, opening a listener, creating a directory or launching a VM.
Apply recomputes the diff, acquires the venue lock for existing resources and
uses the normal admission and workspace clone checks. Run both as the owner.

```sh
chmod 600 pomar.yaml
pomar plan -f pomar.yaml --json
pomar apply -f pomar.yaml --json
pomar plan -f pomar.yaml --json
```

The last plan should have zero changes. The following example needs real absolute
paths, the OCI SHA-256 digests of your approved seed images and the commit
advertised by your bundle under a branch ref. No shell expansion occurs.

```yaml
schema: pomar.manifest/v1
venue:
  path: /Volumes/Work/pv
  rpc_only: true
  idle_ttl: 900
  max_active_seats: 4
  disk_percent: 85
defaults:
  seed: /Volumes/Work/seed
  kernel: /Volumes/Work/kernel.arm64
  init_ref: init:local
  init_digest: "sha256:REPLACE_WITH_64_LOWERCASE_HEX"
  image_ref: worker:local
  image_digest: "sha256:REPLACE_WITH_64_LOWERCASE_HEX"
  source_bundle: /Volumes/Work/source.bundle
  source_sha: "REPLACE_WITH_40_HEX"
  cpus: 2
  memory_bytes: 2147483648
  network_tier: restricted
harnesses:
  agy: /Volumes/Work/agy/lock.json
volumes: []
seats:
  reviewer:
    agent: agy
    mode: rpc
    extra_hosts: []
```

Use an owner 0600 or 0644 regular manifest (64 KiB maximum), canonical paths,
a private 0700 venue, and a short path for all Unix sockets (under 104 bytes).
The private seed contains only store/, base.img (0400) and a read-only
.pomar-disposable-trial SHA-256 pin. Use the same filesystem as the venue.
The kernel and branch-advertised source bundle are regular files.

Use the lock from `pomar harness fetch` or a map like
`{"archive":"/Volumes/Work/agy.tar.gz","sha256":"...","version":"1.6.0"}`.
Explicit archive pins verify bytes only. Qualify their contents separately.
A seat needs a pin for its agent. The optional credential is an existing vault
ID for that agent. Initialize the venue first and provision secrets through
`pomar cred put`. Never embed them here. Omitting the credential clears a
previous binding when reconciling a managed seat.

Seat lists with explicit name fields also work. Override cpus (1–4),
memory_bytes (512 MiB–8 GiB), source_bundle, source_sha and network_tier
per seat. Use pty mode only on a venue initialized with rpc_only false.
RPC-only defaults to true for manifests. Venue limits are initialization
settings. Serve reads idle_ttl in seconds and max_active_seats as defaults
unless explicit flags override them. Volume entries take id, size_mib
(64–1048576) and class (attempt or cache). APFS creation requires macOS.
Volumes are independent of host directory mounts.

## Reconciliation

JSON includes ordered actions, changes, blocked, warnings and applied. An
active or uncertain seat needing a switch blocks the whole apply before
mutation. Stop it explicitly with an incarnation fence and verify cleanup.
Changing a stopped seat publishes a new profile and binding for the next wake.
The workspace inode and session stay intact. Changing the base, kernel, image
pins or source requires a new seat. Unlisted seats generate warnings and
remain intact. Missing or drifted private .profiles copies are repaired
from the manifest. Tampered ledger-bound profiles fail verification.

Apply converges one resource at a time. Inspect a fresh plan after an I/O
failure. Preserve uncertain or partially created resources for investigation.
Use the same release for the owner and daemon. See [serve](serve.md) for
starting the service, waking a seat and checking teardown.

## Disk synchronization

A retained seat may set `disk_sync: full`. The default, `fsync`, attaches the
root disk so that a guest flush becomes a host `fsync`. On macOS that can leave
data in the drive cache. `full` requests the full barrier for the root disk,
at a cost in flush latency. It covers only that disk (including `/work`), not
directory shares, and does not change what a mounted folder guarantees. The
plan reports the value. Disposable jobs and CI refuse it. Latency is not proof
of power-loss durability.

## Network policy

- restricted defaults to api.anthropic.com for Claude, api.openai.com and
  chatgpt.com for Codex, or cloudcode-pa.googleapis.com,
  daily-cloudcode-pa.googleapis.com, oauth2.googleapis.com and
  www.googleapis.com for agy.
- balanced adds api.github.com, codeload.github.com, github.com,
  objects.githubusercontent.com, crates.io, index.crates.io, static.crates.io,
  registry.npmjs.org, pypi.org, files.pythonhosted.org, proxy.golang.org and
  sum.golang.org. Both tiers accept explicit DNS extra_hosts.
- airgapped permits no external hosts and refuses additions. The local module
  health probe still succeeds. Module downloads require proxy.golang.org in
  the resolved list. Manifest module fetches refuse upstream redirects.

A seat may set `envelope: reviewer` to refuse anything wider than a blind review
needs. See [capability envelopes](capability-envelope.md).

Inspect allowed_hosts in the plan. HTTPS CONNECT controls destinations on
port 443. It cannot enforce HTTP read-only access inside encrypted traffic.
Use scoped read-only credentials or a separately controlled mirror where
write prevention is required. The dedicated module endpoint accepts GET/HEAD.

## Syntax and compatibility

Use two-space mappings, dash lists, # comments, simple quoted or plain
strings, unsigned integers, booleans and JSON arrays/objects. Quote hashes
made entirely of digits. Duplicate keys, aliases, anchors, tags, tabs,
unknown fields and excessive nesting fail. The alpha spelling uses
`apiVersion: pomar.dev/v1alpha1` and `kind: PomarConfig` in place of schema,
with the same venue, defaults and harness pins. It accepts seat harness
antigravity (agy), claude or codex, network.tier, network.extraAllowHosts,
and idleTtlSecs. Per-seat TTL overrides the daemon default, including zero.
See the share policy below. Per-task ephemeralClone true is refused.
Use disposable jobs for fresh workspaces. Retained seats preserve work.

## Retained directory shares and host browser metadata

A retained seat may request both features independently. This example belongs
under one seat in either schema. Replace the absolute path with a dedicated
directory owned by your login. Review the source, destination and mode in
`pomar plan` before applying.

```yaml
    mounts:
      - source: /Users/alex/pomar-data
        target: /mnt/data
        mode: ro
    cdp:
      endpoint: "http://127.0.0.1:9222"
      allowed_hosts: ["127.0.0.1"]
```

Up to eight shares are allowed. Use exactly one of source or hostPath, and
either target or name (data expands to /mnt/data). Names match
`[a-z0-9][a-z0-9_-]{0,31}`. Source trees must be disjoint, even for identical
modes. Supply an existing canonical directory below HOME or below a named
/Volumes disk. The root cannot be group or world writable. The ACL excludes
system, shared, temporary, credential and Pomar state locations, Git hooks,
aliases via symlinks, hard-linked files, special files and device crossings.
Each scan is limited to 100,000 entries and 64 directory levels. Check the
whole tree for other secrets before sharing. Use a separate export directory.

Credential locations include `.ssh`, `.gnupg`, `.aws`, `.kube`, `.docker`, the
`gcloud`, `gh` and `hcloud` directories under `.config`, `.cloudflare`,
`.cloudflared` and `.wrangler`, among others. This is a check on path names, at
any depth: a key copied to an ordinary file name is not detected.

Guests get no host SSH or cloud provider credentials. The intended route for
remote tests and deploys is a job lease from Nonlinear with access brokered by
OpenPassword, so that the guest holds no host name, user name or key. Pomar
does not implement that route yet.

Read-only is the default. Explicit rw grants the guest direct access to
modify host data, subject to filesystem permissions. A writable Git tree
requires allow_git_write true on the mount. Existing .git/hooks always
causes rejection, including with that flag. A writer can create new files
including hooks after admission. Never run host code from an untrusted share.
Keep sources and ancestors stable and exclusive during boot and use. Apple
accepts paths, so checks cannot lock the entire tree against concurrent changes.

Profiles pin device and inode. Rust checks again on seat activation and Swift
checks before attachment and VM creation. A guest probe requires virtiofs,
the requested mode, nosuid, nodev and noexec before launch. A mismatch aborts
the boot at share-check. The flags confer no UID mapping. Verify access as
the guest worker. Changes to bindings follow stopped-seat switching. Removing
a mount preserves the host directory. CI and disposable trials reject shares.

Apple's guest mount applies nosuid, nodev and noexec to a read-only share
only; a live canary on Containerization 0.45.0 showed a writable share as
`rw,relatime`. The share-check therefore runs as guest root before the
worker starts, remounts a writable share with `rw,nosuid,nodev,noexec` and
re-reads /proc/mounts, and aborts the boot unless the mode and all three
flags are present. Nothing is relaxed. Read-only shares are not remounted.

Mounted files are not protected by their host permissions. Apple VirtioFS
maps guest file operations to the host owner, so the guest sees every file as
uid 0 and gid 0, and a 0600 host file inside a mounted folder was readable by
guest UID 1000 in the same canary. The whole mounted tree is exposed
according to its ro or rw mode, and only that mode and the mount flags
limit what the worker can do. Share only a directory you are willing to
expose in full.

CDP is host-adapter metadata in the private profile. It never creates a
listener, browser session, guest network interface or proxy exception.
Use http, https, ws or wss, an exact allowlisted DNS name or IP and a port
from 1 through 65535. Bracket IPv6 in both fields. No wildcards, userinfo,
escaped authorities, backslashes, unspecified or link-local IPs. A literal
@ after the authority is ordinary path/query data. Keep credentials out of
URLs. Adapters must enforce their own resolved-address and redirect policy
at connection time. The plan suppresses the endpoint.
