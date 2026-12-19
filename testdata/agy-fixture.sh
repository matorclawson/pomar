#!/bin/sh
set -eu
test "$(id -u)" = 1000
test "$PWD" = /work
test "$HOME" = /pomar/job
test "$HTTPS_PROXY" = http://127.0.0.1:7072
test "$AGY_CLI_DISABLE_AUTO_UPDATE" = true
test "$(command -v agy)" = /opt/pomar-agy/bin/agy
case "$PATH" in /opt/pomar-agy/bin:/opt/pomar-agy:*) ;; *) exit 1 ;; esac
test -w "$HOME/.gemini/antigravity-cli"
test ! -w /opt/pomar-agy/bin/agy
printf '\033[?1049hSYNTHETIC_SCREEN\n'
exec cat
