#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../rust"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export RUSTFLAGS="--remap-path-prefix=$PWD=. --remap-path-prefix=$HOME=. -C relocation-model=static -C strip=symbols"
cargo +1.91.1 build --locked --offline --release -p pomar-guest-pty --bin pomar-guestd --target aarch64-unknown-linux-musl
shasum -a 256 "$CARGO_TARGET_DIR/aarch64-unknown-linux-musl/release/pomar-guestd"
