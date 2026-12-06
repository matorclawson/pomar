#!/bin/sh
# Run on an admitted build lane. Pass the separate retained Go oracle checkout.
set -eu
if [ "$#" -ne 1 ]; then
    echo "usage: check-rust-portable.sh GO_ORACLE_CHECKOUT" >&2
    exit 2
fi
root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
oracle=$(cd "$1" && pwd -P)
expected=09ee274ad1b7f26d676e15570d2dba8b1bb18ba3
tree=5ad77b68ec428bbc3ed793d9f3af0aac183e862f
test "$(git -C "$oracle" rev-parse HEAD)" = "$expected"
test "$(git -C "$oracle" rev-parse 'HEAD^{tree}')" = "$tree"
for checkout in "$root" "$oracle"; do
    test -z "$(git -C "$checkout" status --porcelain --untracked-files=all)"
done
head=$(git -C "$root" rev-parse HEAD)
printf 'head: %s\nGo oracle: %s\n' "$head" "$expected"
work=$(mktemp -d "${TMPDIR:?set the lane scratch directory}/pomar-rust-contracts.XXXXXXXX")
# Keep the outputs in the lane scratch directory for inspection after success or failure.
printf 'outputs: %s\n' "$work"
cd "$root"
go version
(cd rust && cargo --version && rustc --version)
(cd "$oracle" && go build -mod=readonly -o "$work/go-oracle" ./cmd/pomar-contract)
go build -mod=readonly -o "$work/go-cli" ./cmd/pomar
go test -mod=readonly ./internal/capacity ./internal/hostpolicy ./internal/ocilayout ./internal/seatterm ./cmd/pomar-shim
export CARGO_TARGET_DIR="$work/target"
unset POMAR_BUILD_SOURCE POMAR_BUILD_VERSION
(cd rust && cargo build --locked --workspace && cargo test --locked --workspace)
python3 scripts/check-cli-contract.py --candidate "$work/target/debug/pomar" --reference "$work/go-cli" --ports-adapter "$work/target/debug/pomar-contract"
python3 scripts/check-cli-contract.py --ports-adapter "$work/go-oracle"
for suite in native-specs project-plan; do
    python3 scripts/check-native-specs.py --suite "$suite" "$work/go-oracle" "$work/target/debug/pomar-contract"
done
test "$(git -C "$root" rev-parse HEAD)" = "$head"
test "$(git -C "$oracle" rev-parse HEAD)" = "$expected"
for checkout in "$root" "$oracle"; do
    test -z "$(git -C "$checkout" status --porcelain --untracked-files=all)"
done
printf 'PASS portable Rust slices at %s\n' "$head"
