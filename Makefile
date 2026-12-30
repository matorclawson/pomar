.PHONY: check verify rust-test swift-test scratch upstream
check:
	bash tools/check-tree.sh
	python3 -B tools/test_slice19.py
	python3 -B tools/test_bench.py
	python3 -B tools/test_race.py
	python3 -B tools/test_envelope_review.py
	python3 -B tools/test_envelope_review_gate.py

scratch:
	@if [ -n "$${POMAR_TEST_TMP_ROOT:-}" ]; then \
		set -eu; python3 -B tools/gate_parent.py; \
		POMAR_TEST_TMP_ROOT="$$(cd "$${TMPDIR:?set private TMPDIR}" && pwd -P)" python3 -B tools/gate_parent.py; \
	fi

rust-test: scratch
	cargo +1.91.1 test --locked --release --workspace --manifest-path rust/Cargo.toml

swift-test: scratch
	@if [ "$$(uname -s)" = Darwin ] && [ -z "$${DEVELOPER_DIR+x}" ] && \
	    [ -d /Applications/Xcode.app/Contents/Developer ] && \
	    [ "$$(xcode-select -p 2>/dev/null)" = /Library/Developer/CommandLineTools ]; then \
	    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer; \
	fi; \
	swift test --package-path host --force-resolved-versions

verify: scratch check rust-test swift-test

upstream:
	python3 -B tools/upstream.py
