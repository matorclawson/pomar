#!/usr/bin/env python3
"""Run the operator JSON-lines contracts against trusted local drivers."""

import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path

SCHEMA = "pomar.operator-contract/v1"
MAX_OUTPUT = 1 << 20
ERROR_CODES = frozenset({
    "binding_mismatch", "conflict", "expired", "forbidden", "integrity_error",
    "invalid_code", "invalid_request", "not_found", "outcome_unknown",
    "resource_exhausted", "stale_generation", "unsupported_operation",
    "unavailable", "visibility_unknown",
})


def validate_reply(value):
    if not isinstance(value, dict):
        raise ValueError("reply is not an object")
    if value.get("status") == "ok" and set(value) == {"status", "data"}:
        if not isinstance(value["data"], dict):
            raise ValueError("success data must be an object")
        return
    if value.get("status") == "error" and set(value) == {"status", "code"}:
        if isinstance(value["code"], str) and value["code"] in ERROR_CODES:
            return
    raise ValueError("invalid response shape or unknown error code")


def load_suite(path):
    suite = json.loads(path.read_text(encoding="utf-8"))
    if suite["schema"] != SCHEMA:
        raise ValueError("unsupported contract schema")
    cases = {}
    for case in suite["cases"]:
        name = case["id"]
        if name in cases or case["scope"] not in {"portable", "native"}:
            raise ValueError(f"invalid or duplicate case {name}")
        modes = {"exercise"} if "exercise" in case else {"writer", "reader"}
        if modes != set(case) & {"exercise", "writer", "reader"}:
            raise ValueError(f"incomplete or ambiguous case {name}")
        for mode in modes:
            if not case[mode]:
                raise ValueError(f"empty phase in {name}")
            for step in case[mode]:
                validate_reply(step["expect"])
                if step["expect"].get("code") == "unsupported_operation":
                    raise ValueError(f"unsupported operation is not a pass in {name}")
        cases[name] = case
    if not cases:
        raise ValueError("empty contract suite")
    return cases


def run_phase(driver, case, phase, workspace, timeout):
    steps = case[phase]
    messages = [
        json.dumps({
            "schema": SCHEMA,
            "fixture": case["fixture"],
            "workspace": workspace,
            "operation": step["operation"],
            "input": step["input"],
        }, ensure_ascii=False)
        for step in steps
    ]
    with tempfile.TemporaryFile() as output:
        subprocess.run(
            driver, input=("\n".join(messages) + "\n").encode(),
            stdout=output, timeout=timeout, check=True,
        )
        output.seek(0)
        raw = output.read(MAX_OUTPUT + 1)
    if len(raw) > MAX_OUTPUT:
        raise ValueError("driver output limit exceeded")
    lines = raw.decode("utf-8").splitlines()
    if len(lines) != len(steps):
        raise ValueError(f"expected {len(steps)} replies, received {len(lines)}")
    for step, line in zip(steps, lines):
        reply = json.loads(line)
        validate_reply(reply)
        if reply != step["expect"]:
            raise ValueError(f"{step['operation']} expected {step['expect']!r}, received {reply!r}")


def command(value):
    if value is None:
        return None
    argv = json.loads(value)
    if not isinstance(argv, list) or not argv or not all(isinstance(a, str) for a in argv):
        raise ValueError("driver must be a JSON argv list")
    return argv


def main():
    parser = argparse.ArgumentParser()
    default = Path(__file__).resolve().parents[1] / "contracts/v1/operator/cases.json"
    parser.add_argument("--cases", type=Path, default=default)
    parser.add_argument("--driver", help="candidate JSON argv")
    parser.add_argument("--reference", help="reference JSON argv for bidirectional cross-open")
    parser.add_argument("--case", action="append", help="explicit case filter")
    parser.add_argument("--workspace-parent", type=Path, help="owner-provided fixture parent")
    parser.add_argument("--timeout", type=int, default=90, help="seconds per driver process")
    parser.add_argument("--list", action="store_true")
    cli = parser.parse_args()
    cases = load_suite(cli.cases)
    selected = cli.case or tuple(cases)
    if len(set(selected)) != len(selected):
        parser.error("duplicate requested case")
    if missing := set(selected) - cases.keys():
        parser.error("unknown cases: " + ", ".join(sorted(missing)))
    if cli.list:
        for name in selected:
            print(name, cases[name]["scope"])
        return 0
    if not cli.driver:
        parser.error("--driver is required when running cases")
    driver, reference = command(cli.driver), command(cli.reference)
    parent = cli.workspace_parent.resolve(strict=True) if cli.workspace_parent else None
    outcomes = []
    for name in selected:
        case = cases[name]
        if "exercise" in case:
            trials = [(driver, None, "candidate")]
            if reference:
                trials.append((reference, None, "reference"))
        elif reference:
            trials = [(driver, reference, "candidate-to-reference"),
                      (reference, driver, "reference-to-candidate")]
        else:
            trials = [(driver, driver, "candidate-self-reopen")]
        for producer, consumer, mode in trials:
            key = {"case": name, "mode": mode, "scope": case["scope"]}
            try:
                with tempfile.TemporaryDirectory(prefix="pomar-contract-", dir=parent) as workspace:
                    run_phase(producer, case, "writer" if consumer else "exercise", workspace, cli.timeout)
                    if consumer:
                        run_phase(consumer, case, "reader", workspace, cli.timeout)
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                outcomes.append(dict(key, disposition="FAIL"))
                print(f"{name} [{mode}]: {error}", file=sys.stderr)
            else:
                outcomes.append(dict(key, disposition="PASS"))
    for name in sorted(cases.keys() - set(selected)):
        outcomes.append({"case": name, "disposition": "NOT_RUN"})
    print(json.dumps({"schema": SCHEMA, "outcomes": outcomes}))
    return int(any(outcome["disposition"] == "FAIL" for outcome in outcomes))


if __name__ == "__main__":
    raise SystemExit(main())
