#!/usr/bin/env python3
"""Check offline CLI and port policy contracts against trusted Pomar executables."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile


CASES = Path(__file__).resolve().parents[1] / "contracts" / "v1" / "cases"


def run(binary, argv, request=b""):
    with tempfile.TemporaryDirectory(prefix="pomar-cli-") as scratch:
        directory = Path(scratch)
        result = subprocess.run(
            [str(binary), *argv],
            cwd=directory,
            env={"LC_ALL": "C", "POMAR_SOCKET": str(directory / "absent.sock")},
            input=request,
            capture_output=True,
            timeout=10,
            check=False,
        )
        if any(directory.iterdir()):
            raise ValueError("offline command created files in its working directory")
        return result


def check_stream(data, mode):
    if mode == "empty":
        if data:
            raise ValueError("expected an empty stream")
        return None
    if mode == "text":
        if not data.decode("utf-8").strip():
            raise ValueError("expected nonempty text")
        return None
    if mode == "catalogue":
        value = json.loads(data)
        if not isinstance(value, dict):
            raise ValueError("catalogue must be a JSON object")
        return value
    raise ValueError(f"unknown stream expectation {mode!r}")


def check_result(result, expected, previous):
    if result.returncode != expected["exit"]:
        raise ValueError(f"expected exit {expected['exit']}, got {result.returncode}")
    for stream in ("stdout", "stderr"):
        try:
            value = check_stream(getattr(result, stream), expected[stream])
        except ValueError as error:
            raise ValueError(f"{stream}: {error}") from error
        if stream == "stdout" and expected[stream] == "catalogue" and "schema" in expected:
            if value.get("schema") != expected["schema"]:
                raise ValueError("incorrect catalogue schema")
            names = [command["name"] for command in value["commands"]]
            if len(names) != len(set(names)) or set(expected["commands"]) - set(names):
                raise ValueError("missing or duplicate catalogue commands")
            if set(expected["exit_codes"]) - set(value["exit_codes"]):
                raise ValueError("missing catalogue exit codes")
    if "stderr_exact" in expected and result.stderr != expected["stderr_exact"].encode("utf-8"):
        raise ValueError("stderr differs from frozen diagnostic bytes")
    if "same_stdout_as" in expected:
        alias = expected["same_stdout_as"]
        if result.stdout != previous[alias]:
            raise ValueError(f"stdout bytes differ from {alias}")


def check_case(path, candidate, reference):
    steps = json.loads(path.read_bytes())["steps"]
    if not steps:
        raise ValueError(f"{path.stem}: no steps")
    passed = {}
    reference_passed = {}
    for step in steps:
        name = step["id"]
        try:
            if name in passed:
                raise ValueError("duplicate step")
            result = run(candidate, step["argv"])
            expected = step["expect"]
            check_result(result, expected, passed)
            if reference is not None:
                original = run(reference, step["argv"])
                check_result(original, expected, reference_passed)
                reference_passed[name] = original.stdout
                if expected["exit"] == 0 and result.stdout != original.stdout:
                    raise ValueError("successful stdout bytes differ from reference")
            passed[name] = result.stdout
        except (KeyError, OSError, TypeError, ValueError, subprocess.TimeoutExpired) as error:
            raise ValueError(f"{path.stem}/{name}: {error}") from error
    return len(passed)


def json_line(value):
    return json.dumps(value, separators=(",", ":")).encode() + b"\n"


def check_ports(path, adapter, argv=()):
    cases = json.loads(path.read_bytes())
    ids = [case["id"] for case in cases]
    if not ids or len(ids) != len(set(ids)):
        raise ValueError("missing or duplicate port policy cases")
    requests = []
    expected_replies = []
    for case in cases:
        name = case["id"]
        if case.get("operation") != "ports.validate":
            raise ValueError(f"{name}: expected ports.validate operation")
        expected = case.get("expected")
        if not isinstance(expected, dict) or expected.keys() != {"accepted"}:
            raise ValueError(f"{name}: expected exactly one accepted field")
        if type(expected["accepted"]) is not bool:
            raise ValueError(f"{name}: expected a boolean accepted field")
        requests.append(json_line({"operation": "ports.validate", "input": case["input"]}))
        expected_replies.append(json_line(expected))

    result = run(adapter, argv, b"".join(requests))
    if result.returncode != 0:
        raise ValueError(f"ports adapter returned {result.returncode}")
    if result.stderr:
        raise ValueError("ports adapter wrote to stderr")
    replies = result.stdout.splitlines(keepends=True)
    if len(replies) != len(cases):
        raise ValueError(f"ports adapter returned {len(replies)} reply lines, expected {len(cases)}")
    for name, actual, expected in zip(ids, replies, expected_replies):
        if actual != expected:
            raise ValueError(f"{name}: ports reply differs from the frozen bytes")
    return len(cases)


REQUIRED_PORTS = {
    "ports.valid", "ports.shared", "ports.empty", "ports.privileged", "ports.zero-guest",
    "ports.overflow", "ports.negative", "ports.duplicate", "ports.too-many", "ports.inclusive-boundaries",
}


def check_port_suite(adapter, argv=()):
    path = CASES / "ports.json"
    missing = REQUIRED_PORTS - {c["id"] for c in json.loads(path.read_bytes())}
    if missing:
        raise ValueError(f"missing required port cases: {sorted(missing)}")
    count = check_ports(path, adapter, argv)
    vectors = json.loads((CASES / "ports-decoder.json").read_bytes())
    required = {"duplicate", "variant", "nested-duplicate", "unicode-variant", "bad-utf8", "recovery"}
    ids = [v["id"] for v in vectors]
    if required - set(ids) or len(ids) != len(set(ids)) or ids[-1] != "recovery":
        raise ValueError("incomplete decoder recovery sequence")
    lines = [bytes.fromhex(v["line_hex"]) for v in vectors]
    if any(b"\n" in line for line in lines):
        raise ValueError("decoder fixture spans multiple lines")
    expected = [json_line({"error": "invalid_request"}) for _ in lines[:-1]]
    expected.append(json_line({"accepted": True}))
    result = run(adapter, argv, b"\n".join(lines) + b"\n")
    if result.returncode or result.stderr or result.stdout != b"".join(expected):
        raise ValueError("decoder refusal/recovery stream differs")
    print(f"PASS ports ({count} policy cases, {len(lines)} decoder lines)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", type=Path)
    parser.add_argument("--reference", type=Path)
    parser.add_argument("--ports-adapter", type=Path)
    parser.add_argument("--ports-oracle", type=Path, help="pinned Go probe behind its gate-only input boundary")
    options = parser.parse_args()
    if options.candidate is None and options.ports_adapter is None and options.ports_oracle is None:
        parser.error("provide --candidate, --ports-adapter, or both")
    if options.reference and options.candidate is None:
        parser.error("--reference requires --candidate")
    paths = sorted(CASES.glob("cli-*.json"))
    if options.candidate and not paths:
        parser.error("no offline CLI contracts found")
    try:
        if options.candidate:
            candidate = options.candidate.resolve(strict=True)
            reference = options.reference.resolve(strict=True) if options.reference else None
            for path in paths:
                print(f"PASS {path.stem} ({check_case(path, candidate, reference)} steps)")
        if options.ports_adapter:
            adapter = options.ports_adapter.resolve(strict=True)
            check_port_suite(adapter)
        if options.ports_oracle:
            boundary = Path(__file__).resolve().with_name("ports-oracle-boundary.py")
            check_port_suite(sys.executable, [str(boundary), str(options.ports_oracle.resolve(strict=True))])
    except (KeyError, OSError, TypeError, ValueError, subprocess.TimeoutExpired) as error:
        print(f"FAIL {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
