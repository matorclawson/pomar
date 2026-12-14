#!/bin/bash
# Collect once; never remove worker data or infer departure from transport.
set -euo pipefail
umask 077
[ "$#" -eq 7 ] || { echo 'usage: collect.sh packet|stage DEST SSH_CONFIG TARGET REMOTE_ROOT STAGE_ID JOB_ID' >&2; exit 2; }
mode=$1; dest=$2; config=$3; target=$4; root=$5; stage_id=$6; job_id=$7
: "${ZEO_ROOT:?set local ZEO_ROOT}"
case "$mode" in packet|stage) ;; *) exit 2 ;; esac
for value in "$ZEO_ROOT" "$dest" "$config" "$root"; do case "$value" in /*) ;; *) exit 2 ;; esac; case "$value" in *[!a-zA-Z0-9_./-]*) exit 2 ;; esac; done
for value in "$stage_id" "$job_id"; do case "$value" in ''|*[!a-zA-Z0-9_.-]*|.|..) exit 2 ;; esac; done
case "$target" in ''|-*|*[!a-zA-Z0-9_.@-]*) exit 2 ;; esac
[ "$(cd "$ZEO_ROOT" && pwd -P)" = "$ZEO_ROOT" ] && [ "$(cd "$dest" && pwd -P)" = "$dest" ] || exit 2
case "$dest/" in "$ZEO_ROOT/jobs/"*) ;; *) exit 2 ;; esac
case "$config" in "$ZEO_ROOT/"*) ;; *) exit 2 ;; esac
[ -f "$config" ] && [ ! -L "$config" ] || exit 2
script_dir=$(cd "$(dirname "$0")" && pwd -P)
ssh_opts=(-F "$config" -o BatchMode=yes -o StrictHostKeyChecking=yes -o UpdateHostKeys=no -o ForwardAgent=no -o ClearAllForwardings=yes "$target")
mkdir "$dest/COLLECT-$mode" || { echo 'collection exists; reconcile' >&2; exit 73; }
output=$dest/COLLECT-$mode
remote='set -euo pipefail
umask 077
root=$1; stage_id=$2; job_id=$3; mode=$4
job=$root/jobs/$job_id; stage=$root/tmp/$stage_id
[ "$(cd "$root" && pwd -P)" = "$root" ] && [ "$(cd "$job" && pwd -P)" = "$job" ] && [ "$(cd "$stage" && pwd -P)" = "$stage" ]
archive=$job/return-$mode.tar
[ -f "$job/DT.exit" ]
[ ! -e "$archive" ] && [ ! -e "$archive.tmp" ] && [ ! -e "$archive.sha256" ] && [ ! -e "$archive.sha256.tmp" ]
if [ "$mode" = packet ]; then
 [ -f "$job/packet/SHA256SUMS" ] && [ -f "$job/POST-SCAN.sha256" ]
 COPYFILE_DISABLE=1 tar -cf "$archive.tmp" -C "$job" packet DT.exit DT.log STAGE.txt POST-SCAN.sha256 POST-PS.txt POST-PS.err POST-PS.exit POST-LSOF.txt POST-LSOF.err POST-LSOF.exit
else
 [ -f "$stage/data/ledger.jsonl" ] && [ -f "$stage/data/manager/table.json" ] && [ -f "$stage/data/manager/events.jsonl" ]
 COPYFILE_DISABLE=1 tar -cf "$archive.tmp" -C "$stage/data" ledger.jsonl manager/table.json manager/events.jsonl attempts/warmup attempts/hello-1
fi
mv "$archive.tmp" "$archive"
shasum -a 256 "$archive" > "$archive.sha256.tmp"
mv "$archive.sha256.tmp" "$archive.sha256"'
printf -v command 'bash -c %q -- ' "$remote"
for value in "$root" "$stage_id" "$job_id" "$mode"; do printf -v q '%q' "$value"; command+="$q "; done
ssh "${ssh_opts[@]}" "$command" > "$output/REMOTE.log" 2>&1
archive=$root/jobs/$job_id/return-$mode.tar
printf -v hash_command 'cat %q' "$archive.sha256"
ssh "${ssh_opts[@]}" "$hash_command" > "$output/REMOTE-HASH.txt"
expected=$(awk 'NR==1 && length($1)==64 && $1 !~ /[^0-9a-f]/ {print $1; ok=1} END {if (NR!=1 || !ok) exit 1}' "$output/REMOTE-HASH.txt")
printf -v archive_command 'cat %q' "$archive"
ssh "${ssh_opts[@]}" "$archive_command" > "$output/return.tar.part"
python3 "$script_dir/verify-$([ "$mode" = packet ] && echo return || echo stage).py" "$output/return.tar.part" "$expected" > "$output/VERIFY.json.part"
mv "$output/return.tar.part" "$output/return.tar"
mv "$output/VERIFY.json.part" "$output/VERIFY.json"
echo 'Transport verified only; stage and job retained for independent departure review.'
