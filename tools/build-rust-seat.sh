#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
rustc +1.91.1 --edition=2021 --target aarch64-unknown-linux-musl --remap-path-prefix="$PWD=." -C linker=rust-lld -C target-feature=+crt-static -C relocation-model=static -C strip=symbols -O tools/rust-seat-launch.rs -o "$1"
shasum -a 256 "$1"
