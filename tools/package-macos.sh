#!/bin/bash
# Build a new distribution beside a verified local kit. Never re-sign the source kit.
set -euo pipefail
umask 077
[[ $(uname -sm) == "Darwin arm64" && $# -ge 3 ]] || exit 2
kit=$1 out=$2 mode=$3
shift 3
[[ $kit == /* && $out == /* && ! -e $out && ! -L $out ]] || exit 2
cd "$(dirname "$0")/.."
export COPYFILE_DISABLE=1
app=0 dmg=0 submit=0 brew=0
source tools/stage-release.sh
stage=""
while (($#)); do
    option=$1
    shift
    case $option in
        --stage-dir)
            [[ $# -gt 0 && -z $stage ]] || exit 2
            stage=$1
            shift
            check_stage "$stage" "$out" "$kit"
            ;;
        --app) app=1 ;;
        --dmg) app=1; dmg=1 ;;
        --notarize) submit=1 ;;
        --homebrew) brew=1 ;;
        *) exit 2 ;;
    esac
done
case $mode in
    unsigned|local) [[ $app$submit$brew == 000 ]] || exit 2 ;;
    developer-id) : "${CODESIGN_IDENTITY:?explicit Developer ID Application identity required}" ;;
    *) exit 2 ;;
esac
if ((submit)); then : "${NOTARY_PROFILE:?notarytool keychain profile required}"; fi
if ((brew)); then [[ ${POMAR_RELEASE_URL:-} =~ ^https://[a-zA-Z0-9./_-]+$ ]] || exit 2; fi
name=pomar-slice19-macos-arm64
pin=32ee78bb5de2517600001bb327760b8e0ca94d10389b83c1d3e4585407cb64b2
hash(){ shasum -a 256 "$1" | awk '{print $1}'; }
team(){ codesign -dv --verbose=4 "$1" 2>&1 | sed -n 's/^TeamIdentifier=//p'; }
[[ $(hash "$kit/guestd") == "$pin" ]]
for f in pomar pomar-host guestd launch; do
    [[ -f $kit/$f && ! -L $kit/$f && -x $kit/$f ]]
    grep -Fqx "$(hash "$kit/$f")  $f" "$kit/trial.sha256"
done
[[ $("$kit/pomar" version) == *" slice19" ]]
read -r _ semver _ <<<"$("$kit/pomar" version)"
[[ $semver =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?$ ]]
mkdir "$out"
dest="$out/$name"
mkdir "$dest"
cp "$kit"/{pomar,pomar-host,guestd,launch} "$dest/"
cp -R sdk tools docs examples testdata integrations "$dest/"
cp README.md LICENSE NOTICE DEPS.md THIRD-PARTY.md CARGO-LICENSES.tsv SWIFTPM-LICENSES.tsv ARCHITECT.md CUTOVER.md "$dest/"
check_attribution "$dest"
find "$dest" -type d -name __pycache__ -prune -exec rm -rf {} +
sign(){ sh tools/release-signature.sh "$mode" "$@"; }
id=io.github.rodriveracom.pomar
team_id=""
if [[ $mode == unsigned ]]; then
    sign "$dest/pomar"
    sign "$dest/pomar-host"
else
    sign "$dest/pomar" "$id.pomar"
    sign "$dest/pomar-host" "$id.pomar-host" host/pomar-host.entitlements
    if [[ $mode == developer-id ]]; then
        team_id=$(team "$dest/pomar")
        [[ -n $team_id && $(team "$dest/pomar-host") == "$team_id" ]]
        export CODESIGN_TEAM_ID="$team_id"
    fi
fi
(cd "$dest" && shasum -a 256 guestd launch pomar pomar-host >trial.sha256)
python3 -B - "$dest" "$mode" "$team_id" "$pin" <<'PY'
from pathlib import Path
import hashlib,json,sys
d=Path(sys.argv[1])
meta=dict(version="slice19",architecture="arm64",signing_mode=sys.argv[2],team_id=sys.argv[3] or None,
          guest_sha256=sys.argv[4],virtualization_entitlement=sys.argv[2]!="unsigned")
(d/"kit.json").write_text(json.dumps(meta,sort_keys=True)+"\n")
with (d/"SHA256SUMS").open("x") as f:
    for path in sorted(d.rglob("*")):
        if path.is_symlink():raise SystemExit("symlink in kit")
        if path.is_file() and path!=d/"SHA256SUMS":
            print(hashlib.sha256(path.read_bytes()).hexdigest(),path.relative_to(d),sep="  ",file=f)
PY
(cd "$dest" && shasum -a 256 -c SHA256SUMS >/dev/null)
notarize(){
    xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait --output-format json |
        python3 -c 'import json,sys; sys.exit(0 if json.load(sys.stdin).get("status")=="Accepted" else 1)'
}
staple(){
    xcrun stapler staple "$1"
    xcrun stapler validate "$1"
}
archive="$out/$name.zip"
ditto -c -k --keepParent "$dest" "$archive"
if ((submit)); then notarize "$archive"; fi
if ((app)); then
    bundle="$out/Pomar.app"
    mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
    cp -R "$dest" "$bundle/Contents/Resources/kit"
    check_attribution "$bundle/Contents/Resources/kit"
    xcrun swiftc -parse-as-library -O -target arm64-apple-macosx26.0 tools/PomarApp.swift -o "$bundle/Contents/MacOS/Pomar"
    python3 - "$bundle/Contents/Info.plist" "$semver" <<'PY'
import plistlib,sys
with open(sys.argv[1],"xb") as f:
    plistlib.dump(dict(CFBundleExecutable="Pomar",CFBundleName="Pomar",CFBundlePackageType="APPL",
        CFBundleIdentifier="io.github.rodriveracom.pomar",CFBundleShortVersionString=sys.argv[2].split("-")[0],
        CFBundleVersion="20",PomarVersion=sys.argv[2],LSMinimumSystemVersion="26.0"),f)
PY
    sign "$bundle" "$id"
    (cd "$bundle/Contents/Resources/kit" && shasum -a 256 -c SHA256SUMS >/dev/null)
    if ((submit)); then
        ditto -c -k --keepParent "$bundle" "$out/app-submit.zip"
        notarize "$out/app-submit.zip"
        staple "$bundle"
        rm "$out/app-submit.zip"
    fi
    codesign --verify --deep --strict "$bundle"
fi
if ((dmg)); then
    image="$out/$name.dmg"
    hdiutil create -volname Pomar -srcfolder "$bundle" -format UDZO "$image"
    codesign --sign "$CODESIGN_IDENTITY" --timestamp "$image"
    codesign --verify --strict "$image"
    [[ $(team "$image") == "$team_id" ]]
    if ((submit)); then notarize "$image"; staple "$image"; fi
fi
if ((brew)); then
    cat >"$out/pomar.rb" <<RUBY
class Pomar < Formula
  desc "Local isolated agent seats and disposable CI"
  homepage "https://github.com/rodriveracom/pomar"
  url "${POMAR_RELEASE_URL%/}/$name.zip"
  version "$semver"
  sha256 "$(hash "$archive")"
  depends_on arch: :arm64
  depends_on macos: :tahoe
  def install
    libexec.install Dir["*"]
    bin.install_symlink libexec/"pomar"
  end
  test do
    assert_match "slice19", shell_output("#{bin}/pomar version")
  end
end
RUBY
fi
python3 -B - "$out" "$name" "$submit" <<'PY'
import json,sys,hashlib
from pathlib import Path
d=Path(sys.argv[1])
kit=d/sys.argv[2]
def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
meta=json.loads((kit/"kit.json").read_text())
meta.update(notarized=sys.argv[3]=="1",kit_manifest_sha256=digest(kit/"SHA256SUMS"),
            files={x.name:digest(x) for x in d.iterdir() if x.is_file()},
            app=(d/"Pomar.app").is_dir(),dmg=(d/(kit.name+".dmg")).is_file())
with (d/"release.json").open("x") as f:json.dump(meta,f,sort_keys=True,indent=2)
PY
if [[ -n $stage ]]; then stage_release; fi
echo 'Package completed. Inspect release.json before distribution.'
