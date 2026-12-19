#!/bin/sh
# Never choose a certificate implicitly. Sign nested executables before their bundle.
set -eu
mode=${1:-}; file=${2:-}
[ -n "$file" ] && { [ -f "$file" ] || [ -d "$file/Contents" ]; } && [ ! -L "$file" ] || exit 2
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
 local|developer-id)
  [ "$#" -eq 3 ] || [ "$#" -eq 4 ] || exit 2
  identifier=$3
  ent=${4:-}
  if [ "${file##*/}" = pomar-host ] && [ -z "$ent" ]; then exit 2; fi
  if [ "$mode" = developer-id ]; then
   identity=${CODESIGN_IDENTITY:?explicit Developer ID Application identity required}
   [ "$identity" != - ] && [ -n "$identity" ] || exit 2
   set -- --force --sign "$identity" --identifier "$identifier" --options runtime --timestamp
  else
   set -- --force --sign - --identifier "$identifier"
  fi
  if [ -n "$ent" ]; then set -- "$@" --entitlements "$ent"; fi
  codesign "$@" "$file"
  codesign --verify --deep --strict "$file"
  detail=$(codesign -dv --verbose=4 "$file" 2>&1) || exit 1
  printf '%s\n' "$detail" | grep -Fxq "Identifier=$identifier" || exit 1
  if [ "$mode" = local ]; then
   printf '%s\n' "$detail" | grep -qx 'Signature=adhoc' || exit 1
  else
   printf '%s\n' "$detail" | grep -q '^Authority=Developer ID Application:' || exit 1
   printf '%s\n' "$detail" | grep -q '^Timestamp=' || exit 1
   printf '%s\n' "$detail" | grep -q 'flags=.*runtime' || exit 1
   team=$(printf '%s\n' "$detail" | sed -n 's/^TeamIdentifier=//p')
   printf '%s\n' "$team" | grep -Eq '^[A-Z0-9]{10}$' || exit 1
   [ "$team" = "${CODESIGN_TEAM_ID:-$team}" ] || exit 1
  fi
  if [ -n "$ent" ]; then
   entitlements=$(codesign -d --entitlements - --xml "$file" 2>/dev/null) || { echo 'Entitlement inspection failed' >&2; exit 1; }
   printf "%s" "$entitlements" | /usr/bin/swift -e '
     import Foundation
     import CoreFoundation
     let data = FileHandle.standardInput.readDataToEndOfFile()
     let object = try PropertyListSerialization.propertyList(from: data, options: [], format: nil)
     guard let dict = object as? [String: Any],
           let v = dict["com.apple.security.virtualization"] as? NSNumber,
           CFGetTypeID(v) == CFBooleanGetTypeID(), v.boolValue else { exit(1) }
   '
  fi
  ;;
 *) echo 'Expected unsigned, local or developer-id' >&2; exit 2 ;;
esac
