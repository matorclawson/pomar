.PHONY: check verify rust-test swift-test scratch upstream
check:
	bash tools/check-tree.sh
	python3 -B tools/test_slice19.py

scratch:
	@if [ -n "$${POMAR_TEST_TMP_ROOT:-}" ]; then \
		set -eu; python3 -B tools/gate_parent.py; \
		POMAR_TEST_TMP_ROOT="$$(cd "$${TMPDIR:?set private TMPDIR}" && pwd -P)" python3 -B tools/gate_parent.py; \
	fi

rust-test: scratch
	cargo +1.91.1 test --locked --release --workspace --manifest-path rust/Cargo.toml

swift-test: scratch
	swift test --package-path host --force-resolved-versions

verify: scratch check rust-test swift-test

upstream:
	python3 -B tools/upstream.py
