#!/bin/sh
set -eu
case "${TMPDIR:-}" in /*) ;; *) exit 2 ;; esac
d=$(mktemp -d "$TMPDIR/pomar-sign-check.XXXXXXXX")
trap 'rm -rf "$d"' EXIT HUP INT TERM
printf '%s\n' 'codesign --force --sign - --identifier id "$file"' > "$d/good"
python3 tools/release-signature-check.py "$d/good" >/dev/null
for command in 'codesign --force --sign DeveloperID "$file"' 'codesign -s DeveloperID "$file"' 'codesign --sign=DeveloperID "$file"' 'codesign --force --sign - --identifier id --sign DeveloperID "$file"'; do
 printf '%s\n' "$command" > "$d/bad"
 if python3 tools/release-signature-check.py "$d/bad" >/dev/null 2>&1; then echo 'accepted forbidden signing' >&2; exit 1; fi
done
echo 'PASS release signing guard fixtures'
