#!/bin/bash
# Run against an already built CLI. No VM, network or actual host helper.
set -euo pipefail
umask 077
p=${1:?absolute path to Rust pomar}
t=$(mktemp -d)
t=$(cd "$t" && pwd -P)
trap 'rm -rf "$t"' EXIT
export POMAR_VENUE=$t/root
"$p" venue init -disk-percent 99 >/dev/null
"$p" doctor -json >/dev/null
"$p" health >/dev/null
"$p" status >"$t/status"
"$p" attempt capacity >"$t/attempt"
grep -q '"cpu_slots"' "$t/attempt"
touch "$POMAR_VENUE/bases/untracked"
code=0
"$p" venue status >"$t/report" || code=$?
test "$code" = 3 && grep -q '"unaccounted":1' "$t/report" || exit 1
rm "$POMAR_VENUE/bases/untracked"
echo 'PASS venue init, doctor, health, status, attempt capacity and unaccounted exit 3'
sha(){ shasum -a 256 "$1" | awk '{print $1}'; }
blob(){
 local h n
 h=$(sha "$1")
 n=$(wc -c <"$1" | tr -d ' ')
 cp "$1" "$t/layout/blobs/sha256/$h"
 printf '{"mediaType":"application/vnd.oci.image.%s","digest":"sha256:%s","size":%s}' "$2" "$h" "$n"
}
mkdir -p "$t/layout/blobs/sha256" "$t/tree"
printf '{"imageLayoutVersion":"1.0.0"}' >"$t/layout/oci-layout"
printf abc >"$t/tree/file"
COPYFILE_DISABLE=1 tar --format=ustar -C "$t/tree" -cf "$t/layer" file
gzip -c "$t/layer" >"$t/layer.gz"
printf '{"architecture":"arm64","os":"linux","rootfs":{"type":"layers","diff_ids":["sha256:%s"]}}' "$(sha "$t/layer")" >"$t/config"
printf '{"schemaVersion":2,"config":%s,"layers":[%s]}' "$(blob "$t/config" config.v1+json)" "$(blob "$t/layer.gz" layer.v1.tar+gzip)" >"$t/manifest"
printf '{"schemaVersion":2,"manifests":[%s]}' "$(blob "$t/manifest" manifest.v1+json)" >"$t/layout/index.json"
pin=sha256:$(sha "$t/manifest")
printf '%s  /file\n' "$(sha "$t/tree/file")" >"$t/files"
opts=(-layout "$t/layout" -digest "$pin" -files "$t/files")
"$p" image check "${opts[@]}" |grep -q '"verified":true'
cat >"$t/helper" <<'STUB'
#!/bin/sh
set -eu
case "$1" in
load-image)
 test "$2" = --store && test "$4" = --layout && test -f "$5/index.json" && test "$6" = --manifest && test "$8" = --reference || exit 1
 echo "$7" >"$3/pin"
 echo "reference=$9"
 echo "index=sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
 echo "arm64_manifest=$7";;
build-base)
 test "$6" = --image-digest && test "$7" = sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa && test "$8" = --out || exit 1
 printf 'synthetic' >"$9"
 echo "arm64_manifest=$(cat "$3/pin")";;
*) exit 1;;
esac
STUB
chmod 700 "$t/helper"
cp "$t/helper" "$t/bad"
printf 'exit 1\n' >>"$t/bad"
if "$p" image load "${opts[@]}" -name demo:v1 -host-bin "$t/bad" 2>/dev/null;then exit 1;fi
"$p" image load "${opts[@]}" -name demo:v1 -host-bin "$t/helper" >"$t/load"
if "$p" image load "${opts[@]}" -name demo:v1 -host-bin "$t/helper" 2>/dev/null;then exit 1;fi
"$p" base build -size-mib 64 -host-bin "$t/helper" >"$t/base"
grep -q '"baseSHA256"' "$t/base"
id=$(basename "$POMAR_VENUE"/bases/*)
"$p" venue classify -kind base -id "$id" -class attempt |grep -q '"class":"attempt"'
"$p" venue status |grep -q '"unaccounted":0'
echo 'PASS gzip OCI check, file hash, failed load rollback, mock Swift load, duplicate refusal, pinned base build and classification'
