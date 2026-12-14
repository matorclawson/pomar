#!/bin/sh
# No identity argument is accepted: only unsigned and local ad-hoc are allowed.
set -eu
mode=${1:-}; file=${2:-}
[ -n "$file" ] && [ -f "$file" ] || exit 2
case "$mode" in
 unsigned)
  [ "$#" -eq 2 ] || exit 2
  detail=$(codesign -dv "$file" 2>&1) && status=0 || status=$?
  if [ "$status" -eq 0 ]; then
   printf '%s\n' "$detail" | grep -qx 'Signature=adhoc' || { echo 'Refusing non-ad-hoc signature' >&2; exit 1; }
   codesign --remove-signature "$file"
  else
   printf '%s\n' "$detail" | grep -q 'code object is not signed at all' || { echo 'Cannot determine signature state' >&2; exit 1; }
  fi
  detail=$(codesign -dv "$file" 2>&1) && { echo 'Signature remains' >&2; exit 1; } || :
  printf '%s\n' "$detail" | grep -q 'code object is not signed at all' || exit 1
  ;;
 local)
  [ "$#" -eq 3 ] || [ "$#" -eq 4 ] || exit 2
  identifier=$3
  if [ "$#" -eq 4 ]; then
   codesign --force --sign - --identifier "$identifier" --entitlements "$4" "$file"
  else
   codesign --force --sign - --identifier "$identifier" "$file"
  fi
  codesign --verify --strict "$file"
  codesign -dv "$file" 2>&1 | grep -qx 'Signature=adhoc'
  if [ "$#" -eq 4 ]; then codesign -d --entitlements - --xml "$file" 2>/dev/null | grep -q com.apple.security.virtualization; fi
  ;;
 *) echo 'Only unsigned or local ad-hoc mode is allowed' >&2; exit 2 ;;
esac
