#!/bin/sh
set -eu
case "${TMPDIR:-}" in /*) ;; *) exit 2 ;; esac
d=$(mktemp -d "$TMPDIR/pomar-signature.XXXXXXXX")
trap 'rm -rf "$d"' EXIT HUP INT TERM
mkdir "$d/bin"
printf x > "$d/binary"
cat > "$d/bin/codesign" <<'MOCK'
#!/bin/sh
case "$1" in
 -dv) case "$(cat "$SIGN_STATE")" in
  unsigned) echo 'code object is not signed at all' >&2; exit 1 ;;
  adhoc) echo 'Signature=adhoc' >&2 ;;
  developer) echo 'Authority=Developer ID Application' >&2 ;;
  unknown) echo 'unexpected error' >&2; exit 1 ;;
 esac ;;
 --remove-signature) printf unsigned > "$SIGN_STATE" ;;
 --force) [ "$2" = --sign ] && [ "$3" = - ] || exit 1; printf adhoc > "$SIGN_STATE" ;;
 --verify) exit 0 ;;
 *) exit 1 ;;
esac
MOCK
chmod +x "$d/bin/codesign"
export PATH="$d/bin:$PATH" SIGN_STATE="$d/state"
for state in developer unknown; do
 printf '%s' "$state" > "$SIGN_STATE"
 if sh tools/release-signature.sh unsigned "$d/binary" >/dev/null 2>&1; then echo "accepted $state signature" >&2; exit 1; fi
 [ "$(cat "$SIGN_STATE")" = "$state" ] || exit 1
done
printf adhoc > "$SIGN_STATE"
sh tools/release-signature.sh unsigned "$d/binary"
[ "$(cat "$SIGN_STATE")" = unsigned ]
sh tools/release-signature.sh unsigned "$d/binary"
sh tools/release-signature.sh local "$d/binary" test.local
[ "$(cat "$SIGN_STATE")" = adhoc ]
if sh tools/release-signature.sh DeveloperID "$d/binary" >/dev/null 2>&1; then exit 1; fi
echo 'PASS release signature state fixtures'
