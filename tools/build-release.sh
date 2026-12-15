#!/bin/sh
# Maintainer-only: build a clean, explicit commit into a complete distribution.
# Run through the host's normal bounded native reservation, after make verify.
set -eu
version=${1:-}
out=${2:-}
mode=${3:-unsigned}
case "$mode" in unsigned|local) ;; *) echo 'mode must be unsigned or local' >&2; exit 2 ;; esac
[ "$#" -le 3 ] || exit 2
[ -n "$version" ] && [ -n "$out" ] || { echo 'usage: sh tools/build-release.sh vMAJOR.MINOR.PATCH[-prerelease] ABSOLUTE_OUTPUT_DIR [unsigned|local]' >&2; exit 2; }
printf '%s\n' "$version" | awk '/^v[0-9]+\.[0-9]+\.[0-9]+(-[a-z0-9]+([.-][a-z0-9]+)*)?$/ {ok=1} END {exit !ok}' || { echo 'Use an explicit semantic release version.' >&2; exit 2; }
case "$out" in /*) ;; *) echo 'output must be absolute' >&2; exit 2;; esac
[ "$(uname -s)" = Darwin ] && [ "$(uname -m)" = arm64 ] || { echo 'Build on an Apple silicon Mac.' >&2; exit 2; }
root=$(git rev-parse --show-toplevel)
cd "$root"
[ -z "$(git status --porcelain)" ] || { echo 'Refusing a dirty source checkout.' >&2; exit 1; }
commit=$(git rev-parse HEAD)
# Keep scratch/output outside the source checkout so VCS stamping stays clean.
[ ! -e "$out" ] || { echo 'Output already exists; use a new path.' >&2; exit 1; }
parent=$(dirname "$out")
[ -d "$parent" ] || { echo 'Output parent must exist.' >&2; exit 1; }
case "$out/" in "$root/"*) echo 'Output must be outside the source checkout.' >&2; exit 1;; esac
scratch=$(mktemp -d "$parent/pomar-build.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT HUP INT TERM
export GOTOOLCHAIN=local GOFLAGS=-mod=readonly GOMAXPROCS=2
mkdir "$scratch/bin"
for command in pomar pomar-agent-owner pomar-ci-caller pomar-agent-host pomar-agent-login pomar-agent-export; do
 flags='-s -w'
 if [ "$command" = pomar ]; then flags="$flags -X main.version=$version -X main.sourceCommit=$commit"; fi
 CGO_ENABLED=0 GOOS=darwin GOARCH=arm64 go build -p 2 -trimpath -buildvcs=true -ldflags "$flags" -o "$scratch/bin/$command" "./cmd/$command"
done
CGO_ENABLED=0 GOOS=linux GOARCH=arm64 go build -p 2 -trimpath -buildvcs=true -ldflags '-s -w' -o "$scratch/bin/pomar-shim-linux-arm64" ./cmd/pomar-shim
CGO_ENABLED=0 GOOS=linux GOARCH=arm64 go build -p 2 -trimpath -buildvcs=true -ldflags '-s -w' -o "$scratch/bin/pomar-agent-guest-linux-arm64" ./cmd/pomar-agent-guest
# C/C++ dependencies also embed __FILE__; Swift-only maps leave those paths.
swift_release() {
 swift build --package-path host --force-resolved-versions --configuration release --jobs 2 \
  -Xswiftc -file-prefix-map -Xswiftc "$root=." \
  -Xswiftc -debug-prefix-map -Xswiftc "$root=." \
  -Xcc "-ffile-prefix-map=$root=." \
  -Xcc "-fdebug-prefix-map=$root=." "$@"
}
swift_release
host_bin=$(swift_release --show-bin-path)/pomar-host
cp "$host_bin" "$scratch/bin/pomar-host"
/usr/bin/strip -S -x "$scratch/bin/pomar-host"
# Public-candidate inputs must have no code signatures, including the ad-hoc
# signatures emitted by some toolchains. Local execution explicitly opts in.
if [ "$mode" = local ]; then
 sh tools/release-signature.sh local "$scratch/bin/pomar" io.github.rodriveracom.pomar.pomar
 sh tools/release-signature.sh local "$scratch/bin/pomar-host" io.github.rodriveracom.pomar.pomar-host host/pomar-host.entitlements
else
 for executable in pomar pomar-agent-owner pomar-ci-caller pomar-agent-host pomar-agent-login pomar-agent-export pomar-host; do
  sh tools/release-signature.sh unsigned "$scratch/bin/$executable"
 done
fi
[ -z "$(git status --porcelain)" ] || { echo 'Source changed during build.' >&2; exit 1; }
[ "$(git rev-parse HEAD)" = "$commit" ] || { echo 'Source HEAD changed during build.' >&2; exit 1; }
# The manifest binds exactly the source and bundled tools; it is not a CI receipt.
go build -p 2 -o "$scratch/pomar-dist" ./cmd/pomar-dist
"$scratch/pomar-dist" -version "$version" -commit "$commit" -bin-dir "$scratch/bin" -source "$root" -out "$out"
if [ "$mode" = unsigned ]; then
 python3 - "$out" "$version" "$commit" <<'PYMANIFEST'
import hashlib, json, pathlib, sys
out = pathlib.Path(sys.argv[1]); version, commit = sys.argv[2:]
archive = out / ('pomar-' + version + '-darwin-arm64.tar.gz')
manifest = {'schema': 'pomar.unsigned-input/v1', 'version': version, 'source_commit': commit,
            'artifact': archive.name, 'sha256': hashlib.sha256(archive.read_bytes()).hexdigest()}
(out / 'unsigned-input.json').write_text(json.dumps(manifest, sort_keys=True, indent=2) + '\n')
PYMANIFEST
fi
printf 'Prepared %s at %s; no tag, release, installation or service created.\n' "$version" "$out"
