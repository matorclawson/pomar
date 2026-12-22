# Generate an isolated agent configuration

The generator works offline. It reads paths and metadata and writes only the
requested new file, or stdout. It does not contact vendors, provision a seat,
read the vault, or change any client's configuration.

Use a short initialized 0700 RPC-only venue. Replace the example venue with
its canonical path. Use a fresh private output directory.

```sh
set -eu
umask 077
V="$(cd "$HOME/pv" && pwd -P)"
D="$(mktemp -d "$HOME/pomar-config.XXXXXXXX")"
P="$(command -v pomar)"
"$P" integrate openclaw --seat pilot --venue "$V" --cred pilot-key --out "$D/acpx.json"
"$P" integrate hermes --seat pilot --venue "$V" --cred pilot-key --out "$D/hermes.json"
```

Merge only the desired agents.pomar entry into the gateway user's
~/.acpx/config.json. In Hermes, load the descriptor with
`ACPClient(**json.loads(path.read_text()))`. See [ACP setup](acp-bridge.md)
for the client imports and permission model. Each example uses the same
seat for separate trials. Give concurrent clients different seats.
Both descriptors point to the canonical running Pomar binary by default.
Use --pomar-bin with a trusted absolute executable path for a future install.
The override is a path string and is never executed or checked for existence.
Arguments are passed individually, without shell interpolation.

## NanoClaw

From a Pomar checkout or packaged distribution, install the two-file skill in
a review checkout. The command fails if a skill already exists.

```sh
mkdir -p "$NANOCLAW/.claude/skills"
mkdir "$NANOCLAW/.claude/skills/add-pomar"
cp integrations/nanoclaw/add-pomar/{SKILL.md,pomar.yaml.in} "$NANOCLAW/.claude/skills/add-pomar/"
STATE="$(cd "$HOME" && pwd -P)/pilot-state"
mkdir -m 700 "$STATE"
"$P" integrate nanoclaw --seat pilot --venue "$V" --agent agy \
    --state-dir "$STATE" --cred pilot-key --out "$D/pomar.yaml"
```

Invoke /add-pomar in that checkout. The [skill](../integrations/nanoclaw/add-pomar/SKILL.md)
guides the checkout-specific runner change. Installing it alone leaves
the running scheduler untouched. Use one private directory and one seat per
trusted group. Keep credentials exclusively in the vault. Never share a
NanoClaw checkout, home directory or host credentials. Only guest /mnt/state
persists group data via the writable host share. /work is a separate retained
workspace. The generator scans for sensitive paths and links. Plan, apply and
launch perform further checks including the approved share roots and identity.
A path scan cannot detect a secret in an innocently named file.

Replace every REPLACE placeholder using the reviewed pins in [the manifest
guide](manifest.md). Default limits are two virtual CPUs and 2 GiB per running
seat. Adjust for the harness before admission. The network tier is restricted.
Use agy for ACP. Select --agent claude or --agent codex for native NDJSON
turns. See the skill for fenced execution, cancellation, diff and park.
Keep real writable shares disabled until the native VirtioFS canary passes.

## Offline checks and packaging

Run `python3 -B tools/check-integrations.py "$KIT/pomar"` with a validated
POMAR_TEST_TMP_ROOT. The gate renders all three descriptors and supplies
inert input pins to the real planner. No agent runs.

On Apple Silicon use an unused absolute output path and, optionally, a second
new absolute path below a trusted canonical parent.

```sh
bash tools/package-macos.sh "$KIT" "$OUT" local --stage-dir "$STAGE"
```

Staging copies the complete packaged output, verifies kit hashes and attribution,
and copies release.json last. It never switches the active installation. Treat
a directory without release.json as incomplete. Use the normal developer-id
and --app path for a signed GUI distribution. The app includes the skill,
LICENSE and NOTICE under Contents/Resources/kit.
