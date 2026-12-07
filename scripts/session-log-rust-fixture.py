#!/usr/bin/env python3
"""Drive offline Rust session-log store operations with the Row 6 envelope."""

import argparse
import base64
import json
from pathlib import Path
import re
import secrets
import subprocess
import sys


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--fixture", required=True, type=lambda value: str(Path(value).resolve()))
    args = parser.parse_args()
    raw = sys.stdin.buffer.read((1 << 20) + 1)
    if not raw or len(raw) > 1 << 20:
        raise ValueError("fixture request size is invalid")
    rows = [json.loads(line) for line in raw.splitlines()]
    workspace = Path(rows[0]["workspace"]).resolve(strict=True)
    if workspace.stat().st_mode & 0o077:
        raise ValueError("fixture workspace must be private")
    root = str(workspace / "s")
    label_file = workspace / "log-labels.json"
    labels = json.loads(label_file.read_text()) if label_file.exists() else {}
    # Live names are scoped to one service process. The label file maps
    # fixture labels to immutable IDs across both implementations.
    names = {}
    for row in rows:
        if (row["schema"], row["fixture"], Path(row["workspace"]).resolve()) != (
            "pomar.operator-contract/v1", "session-log-pages-v1", workspace
        ):
            raise ValueError("mismatched fixture request")
        fields = row["input"]
        if row["operation"] == "session.record_bytes":
            label, name = fields["label"], fields["name"]
            if label in labels or name in names or re.fullmatch(r"[a-z]+", label) is None:
                raise ValueError("invalid or repeated fixture label or name")
            data = base64.b64decode(fields["output_base64"], validate=True)
            session_id = secrets.token_hex(16)
            subprocess.run([args.fixture, "record", root, session_id], input=data, check=True)
            labels[label] = names[name] = session_id
            label_file.write_text(json.dumps(labels) + "\n", encoding="utf-8")
            result = {"status": "ok", "data": {"recorded": True}}
        elif row["operation"] == "session.log_page":
            by, target, query = fields["by"], fields["target"], fields["query"]
            if by == "name" and target not in names:
                print(json.dumps({"status": "error", "code": "not_found"}), flush=True)
                continue
            if by == "name":
                session_id = names[target]
            elif by == "label":
                session_id = labels[target]
            elif by == "literal_id":
                session_id = target
            else:
                raise ValueError("unknown fixture selector")
            response = subprocess.check_output([
                args.fixture, "page", root, session_id,
                query.get("from", ""), query.get("limit", ""),
            ])
            result = json.loads(response)
            if result["status"] == "ok":
                data = result["data"]
                data["output_base64"] = base64.b64encode(bytes(data.pop("bytes"))).decode("ascii")
        else:
            raise ValueError("unknown fixture operation")
        print(json.dumps(result), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
