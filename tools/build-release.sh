#!/bin/bash
# Native, ad-hoc signed review kit. No system install or VM launch.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -sm) == 'Darwin arm64' ]] || { echo 'Requires macOS on Apple Silicon' >&2; exit 2; }
if [[ -z ${DEVELOPER_DIR+x} && -d /Applications/Xcode.app/Contents/Developer &&
      $(xcode-select -p 2>/dev/null) == /Library/Developer/CommandLineTools ]]; then
    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi
out=${1:?New absolute output directory required}
[[ "$out" == /* && ! -e "$out" && ! -L "$out" ]] || exit 2
umask 077
export CARGO_TARGET_DIR="$PWD/rust/target"
# Check the actual Rust fixture ancestor before compiling on managed hosts.
if [[ -n ${POMAR_TEST_TMP_ROOT:-} ]]; then
    python3 -B tools/gate_parent.py
    POMAR_TEST_TMP_ROOT="$(cd "${TMPDIR:?set a private fixture directory}" && pwd -P)" python3 -B tools/gate_parent.py
fi
if [[ ${POMAR_BENCH_BUILD:-0} == 1 ]]; then
    source_pin=$(python3 -B tools/bench_guard.py source)
fi
bash tools/check-tree.sh
guest=32ee78bb5de2517600001bb327760b8e0ca94d10389b83c1d3e4585407cb64b2
echo "$guest  artifacts/pomar-guestd-aarch64" | shasum -a 256 -c -
cargo +1.91.1 test --locked --release --workspace --manifest-path rust/Cargo.toml
swift test --package-path host --force-resolved-versions
if [[ ${POMAR_QUALIFICATION_BUILD:-0} == 1 ]]; then
    [[ ${POMAR_BENCH_BUILD:-0} == 1 && "$out" == *-qualification ]] || exit 2
    export CARGO_TARGET_DIR="$PWD/rust/target/qualification"
    cargo +1.91.1 test --locked --release -p pomar-cli --features qualification-rendezvous --manifest-path rust/Cargo.toml rendezvous
    cargo +1.91.1 build --locked --release -p pomar-cli --features qualification-rendezvous --manifest-path rust/Cargo.toml
else
    cargo +1.91.1 build --locked --release -p pomar-cli --manifest-path rust/Cargo.toml
fi
swift build --package-path host --force-resolved-versions -c release --jobs 2
bin=$(swift build --package-path host --force-resolved-versions -c release --show-bin-path)
mkdir "$out"
cp LICENSE NOTICE "$out/"
source tools/stage-release.sh
check_attribution "$out"
cp "$CARGO_TARGET_DIR/release/pomar" "$out/pomar"
cp "$bin/pomar-host" "$out/pomar-host"
cp artifacts/pomar-guestd-aarch64 "$out/guestd"
bash tools/build-rust-seat.sh "$out/launch"
chmod 700 "$out/"{guestd,launch,pomar,pomar-host}
sh tools/release-signature.sh local "$out/pomar" ac.zeo.pomar
sh tools/release-signature.sh local "$out/pomar-host" ac.zeo.pomar.pomar-host host/pomar-host.entitlements
(cd "$out"
 ./pomar version
 [[ $(./pomar version) == *" slice19" ]] || exit 1
 ./pomar help -json
 ./pomar-host version
 shasum -a 256 guestd launch pomar pomar-host >trial.sha256
 shasum -a 256 -c trial.sha256)
if [[ ${POMAR_BENCH_BUILD:-0} == 1 ]]; then
    python3 -B tools/bench_guard.py stamp "$out" "$source_pin"
fi
echo "Slice 19 local kit verified. No trial started."
