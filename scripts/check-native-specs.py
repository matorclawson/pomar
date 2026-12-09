"""Compare the portable Go and Rust specification adapters on the frozen stream."""
import argparse
import json
from pathlib import Path
import subprocess


def line(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode() + b"\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--suite", choices=["native-specs", "project-plan"], default="native-specs")
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    fixtures = Path(__file__).resolve().parents[1] / f"contracts/v1/cases/{args.suite}.json"
    cases = json.loads(fixtures.read_bytes())
    names = [case["id"] for case in cases]
    if not names or len(names) != len(set(names)):
        raise SystemExit("duplicate or missing specification cases")
    requests = b"".join(line({"operation": c["operation"], "input": c["input"]}) for c in cases)
    expected = b"".join(line(dict(sorted(c["expected"].items()))) for c in cases)
    for executable in (args.reference, args.candidate):
        proc = subprocess.run([executable.resolve(strict=True)], input=requests,
                              capture_output=True, check=True, timeout=10)
        if proc.stdout != expected or proc.stderr:
            raise SystemExit(f"{executable}: reply stream differs")
    print(f"PASS {args.suite} ({len(cases)} cases, both adapters)")


if __name__ == "__main__":
    main()
