#!/bin/bash
# One admission attempt. An existing or uncertain job must be reconciled.
set -euo pipefail
umask 077
[ "$#" -eq 11 ] || { echo 'usage: submit.sh INPUT MANIFEST_SHA SSH_CONFIG TARGET REMOTE_ROOT STAGE_ID JOB_ID DT HOST_ID HEAD SOURCE_REF' >&2; exit 2; }
input=$1; expected=$2; ssh_config=$3; target=$4; root=$5; stage_id=$6; job_id=$7; dt=$8; host_id=$9; head=${10}; source_ref=${11}
: "${ZEO_ROOT:?set local ZEO_ROOT}"
case "$ZEO_ROOT:$input:$ssh_config:$root:$dt" in /*:/*:/*:/*:/*) ;; *) echo 'paths must be absolute' >&2; exit 2 ;; esac
for value in "$ZEO_ROOT" "$input" "$ssh_config" "$root" "$dt" "$host_id" "$head" "$source_ref"; do
    case "$value" in ''|*[!a-zA-Z0-9_./:-]*) echo 'unsupported character in input' >&2; exit 2 ;; esac
done
for value in "$stage_id" "$job_id"; do case "$value" in ''|*[!a-zA-Z0-9_.-]*|.|..) echo 'invalid identity' >&2; exit 2 ;; esac; done
case "$target" in ''|-*|*[!a-zA-Z0-9_.@-]*) echo 'invalid SSH target' >&2; exit 2 ;; esac
case "$expected" in *[!0-9a-f]*|'') echo 'invalid manifest digest' >&2; exit 2 ;; esac
[ "${#expected}" -eq 64 ] || { echo 'invalid manifest digest' >&2; exit 2; }
case "$head" in *[!0-9a-f]*|'') echo 'invalid source head' >&2; exit 2 ;; esac
[ "${#head}" -eq 40 ] || { echo 'invalid source head' >&2; exit 2; }
case "$source_ref" in refs/heads/*) ;; *) echo 'source ref must be a branch' >&2; exit 2 ;; esac
git check-ref-format "$source_ref" >/dev/null
[ "$(cd "$ZEO_ROOT" && pwd -P)" = "$ZEO_ROOT" ] && [ "$(cd "$input" && pwd -P)" = "$input" ] || { echo 'local paths must be physical canonical directories' >&2; exit 2; }
case "$input/" in "$ZEO_ROOT/jobs/"*) ;; *) echo 'input must be under local root jobs' >&2; exit 2 ;; esac
case "$ssh_config" in "$ZEO_ROOT/"*) ;; *) echo 'SSH config must be under local root' >&2; exit 2 ;; esac
[ -f "$ssh_config" ] && [ ! -L "$ssh_config" ] || { echo 'SSH config unavailable or linked' >&2; exit 2; }
for name in SENT.sha256 source.bundle host.sh run.sh GO_DIR.txt; do
    [ -f "$input/$name" ] && [ ! -L "$input/$name" ] || { echo "missing or linked input: $name" >&2; exit 2; }
done
actual=$(shasum -a 256 "$input/SENT.sha256" | awk '{print $1}')
[ "$actual" = "$expected" ] || { echo 'manifest digest mismatch' >&2; exit 2; }
# Permit only the four fixed transport names, each once, and lowercase SHA256.
awk 'NF!=2 || length($1)!=64 || $1 ~ /[^0-9a-f]/ || ($2!="source.bundle" && $2!="host.sh" && $2!="run.sh" && $2!="GO_DIR.txt") {bad=1} {n[$2]++} END {if (bad || NR!=4 || n["source.bundle"]!=1 || n["host.sh"]!=1 || n["run.sh"]!=1 || n["GO_DIR.txt"]!=1) exit 1}' "$input/SENT.sha256"
(cd "$input" && shasum -a 256 -c SENT.sha256)
# Go toolchain directory is an owner input, kept in the staged job input.
[ -f "$input/GO_DIR.txt" ] && [ ! -L "$input/GO_DIR.txt" ] || { echo 'missing owner GO_DIR.txt' >&2; exit 2; }
go_dir=$(cat "$input/GO_DIR.txt")
case "$go_dir" in /*) ;; *) echo 'Go directory must be absolute' >&2; exit 2 ;; esac
case "$go_dir" in *[!a-zA-Z0-9_./-]*) echo 'unsupported Go directory' >&2; exit 2 ;; esac
remote='set -euo pipefail
umask 077
root=$1; stage_id=$2; job_id=$3; dt=$4; host_id=$5; head=$6; source_ref=$7; expected=$8; go_dir=$9
stage=$root/tmp/$stage_id; job=$root/jobs/$job_id
[ "$(cd "$root" && pwd -P)" = "$root" ]
[ "$(hostname -s):$(uname -m)" = "$host_id" ]
if ! mkdir "$job"; then echo EXISTING-JOB-RECONCILE >&2; exit 73; fi
if ! mkdir "$stage"; then echo STAGE-EXISTS-RECONCILE >&2; exit 73; fi
[ "$(cd "$stage" && pwd -P)" = "$stage" ] && [ "$(cd "$job" && pwd -P)" = "$job" ]
tar -xf - -C "$stage"
[ "$(shasum -a 256 "$stage/SENT.sha256" | awk "{print \$1}")" = "$expected" ]
(cd "$stage" && shasum -a 256 -c SENT.sha256)
date -u +%FT%TZ > "$job/STAGING-VERIFIED.txt"
cp "$stage/run.sh" "$job/run.sh"
date -u +%FT%TZ > "$job/LAUNCH-INTENT.txt"
nohup /bin/bash "$job/run.sh" "$root" "$stage" "$job" "$dt" "$host_id" "$head" "$source_ref" "$go_dir" > "$job/run.out" 2>&1 < /dev/null &
pid=$!
printf "%s\n" "$pid" > "$job/LAUNCHED.pid"
echo "LAUNCHED pid=$pid"'
printf -v command 'bash -c %q -- ' "$remote"
for value in "$root" "$stage_id" "$job_id" "$dt" "$host_id" "$head" "$source_ref" "$expected" "$go_dir"; do
    printf -v quoted '%q' "$value"; command+="$quoted "
done
mkdir "$input/SUBMISSION" || { echo 'local submission exists; reconcile before retry' >&2; exit 73; }
rc=0
COPYFILE_DISABLE=1 tar -cf - -C "$input" source.bundle host.sh run.sh GO_DIR.txt SENT.sha256 |
    ssh -F "$ssh_config" -o BatchMode=yes -o StrictHostKeyChecking=yes -o UpdateHostKeys=no -o ForwardAgent=no -o ClearAllForwardings=yes "$target" "$command" > "$input/SUBMISSION/SUBMIT.log" 2>&1 || rc=$?
printf '%s\n' "$rc" > "$input/SUBMISSION/SUBMIT.exit"
cat "$input/SUBMISSION/SUBMIT.log"
exit "$rc"
