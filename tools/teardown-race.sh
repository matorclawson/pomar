#!/bin/bash
# The only supported way to run tools/teardown_race.py: under the ENG-UK host lock.
set -euo pipefail
dt=/opt/zeo/apps/dt-animationstudio/current/bin/dt
[[ $(uname -sm) == 'Darwin arm64' && -x $dt ]] || { echo 'teardown race needs the ENG-UK host lock' >&2; exit 1; }
cd "$(dirname "$0")/.."
exec "$dt" host-lock --job pomar-teardown-race -- env POMAR_RACE_HOST_LOCK=1 python3 -B tools/teardown_race.py "$@"
