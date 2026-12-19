#!/bin/bash
# Inputs are a maintainer-approved offline seed and a pinned kernel, never a live venue.
set -euo pipefail
umask 077
[[ $# == 3 || $# == 6 ]] || { echo 'usage: prepare-offline-profile.sh KIT/pomar SEED APPROVED_INPUTS.json [STAGED_BUNDLE BUNDLE_SHA256 COMMIT]' >&2; exit 2; }
p=$1
[[ $p == /* && $("$p" version) == *" slice19" ]] || exit 2
source "$(dirname "$0")/gate-root.sh"
t=$(gate_root "$p")
export TMPDIR="$t" TMP="$t" TEMP="$t" COPYFILE_DISABLE=1
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
git init -q -b fixture "$t/source"
if [[ $# == 6 ]]; then
    [[ $4 == /* && ! -L $4 && -f $4 && $5 =~ ^[a-f0-9]{64}$ && $6 =~ ^[a-f0-9]{40}$ ]]
    python3 -B - "$4" "$t/source.bundle" <<'PY'
import os,sys,shutil
src=sys.argv[1]
if os.path.realpath(src)!=src or os.stat(src).st_uid != os.geteuid() or os.stat(src).st_mode & 0o022:
    raise SystemExit("invalid staged bundle")
with open(src,"rb") as inp, open(sys.argv[2],"xb") as out:
    shutil.copyfileobj(inp,out)
PY
    [[ $(shasum -a 256 "$t/source.bundle" | awk '{print $1}') == "$5" ]]
    git -C "$t/source" bundle verify "$t/source.bundle" >/dev/null 2>&1
    git bundle list-heads "$t/source.bundle" | awk -v pin="$6" '$1==pin && $2~/^refs\/heads\// {found=1} END{exit !found}'
    commit=$6
else
    echo 'Pomar offline qualification' >"$t/source/README"
    git -C "$t/source" add README
    git -C "$t/source" -c user.name=Fixture -c user.email=fixture@example.invalid -c core.hooksPath=/dev/null commit -qm fixture
    git -C "$t/source" bundle create "$t/source.bundle" refs/heads/fixture
    git bundle list-heads "$t/source.bundle" | grep -q ' refs/heads/fixture$'
    commit=$(git -C "$t/source" rev-parse HEAD)
fi
bash "$(dirname "$0")/build-agy-fixture.sh" "$t/payload" >/dev/null
python3 -B - "$t" "$2" "$3" "$commit" <<'PY'
from pathlib import Path
import sys,hashlib,json,re,os
root,seed,approved=map(Path,sys.argv[1:4])
def need(ok):
    if not ok: raise SystemExit("offline input mismatch")
def digest(f):
    h=hashlib.sha256()
    with f.open("rb") as src:
        for chunk in iter(lambda:src.read(1<<20),b""): h.update(chunk)
    return h.hexdigest()
pins=json.loads(approved.read_bytes())
need(set(pins)==set("kernel kernelSHA256 baseSHA256 imageRef imageDigest initRef initDigest cpus memoryBytes".split()))
kernel=Path(pins["kernel"])
need(kernel.resolve(strict=True)==kernel and kernel.is_file() and digest(kernel)==pins.pop("kernelSHA256"))
need(seed.resolve(strict=True)==seed and (seed/".pomar-disposable-trial").read_text().strip()==pins["baseSHA256"])
need(all(re.fullmatch("sha256:[a-f0-9]{64}",pins[k]) for k in ["imageDigest","initDigest"]))
need(all(isinstance(pins[k],str) and pins[k] for k in ["imageRef","initRef"]))
need(1<=pins["cpus"]<=4 and 536870912<=pins["memoryBytes"]<=8589934592)
archive=root/"payload/synthetic-agy.tar.gz"
profile=dict(pins,base=str(seed/"base.img"),store=str(seed/"store"),agent="agy",agentVersion="1.5.32",
             sourceBundle=str(root/"source.bundle"),sourceSHA=sys.argv[4],
             codexArchive=str(archive),codexArchiveSHA256=digest(archive),allowedHosts=[])
(root/"profile.json").write_text(json.dumps(profile,sort_keys=True))
PY
"$p" seat seal -actor rust-seat --config "$t/profile.json" >/dev/null
printf '%s\n' "$t/profile.json"
