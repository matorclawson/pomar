#!/bin/sh
# The generic capture tool must not encode a host-specific absolute root.
set -eu
dir=${1:-scripts/pomar-capture}
[ -d "$dir" ] && [ ! -L "$dir" ] || { echo 'capture path check: tool directory missing or linked' >&2; exit 1; }
links=$(find "$dir" -type l -print)
[ -z "$links" ] || { echo 'capture path check: links in tool are refused' >&2; exit 1; }
rc=0
LC_ALL=C grep -R -n -E '/(Users|Volumes|srv)(/|$)' "$dir" || rc=$?
case "$rc" in 1) echo 'PASS capture path check' ;; 0) echo 'capture path check: host-specific absolute path' >&2; exit 1 ;; *) echo 'capture path check: scan failed' >&2; exit 1 ;; esac
