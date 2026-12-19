"""Run one offline verification through the local MCP server. See docs/integrations.md."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sdk/python"))
from pomar import MCP, Pomar


def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def review(binary, profile, key, output, revision, argv):
    os.umask(0o077)
    p = Pomar(binary, os.environ["POMAR_VENUE"])
    cfg = json.loads(Path(profile).read_bytes())
    if cfg["sourceSHA"] != revision or cfg["allowedHosts"] or not argv:
        raise ValueError("expected a pinned offline profile and command")
    pins = {"sourceSHA": revision, "bundleSHA256": digest(cfg["sourceBundle"]),
            "specSHA256": hashlib.sha256(json.dumps(
                dict(argv=argv, outputs=[], seconds=90), sort_keys=True,
                separators=(",", ":"), ensure_ascii=False).encode()).hexdigest()}
    with Path(output).open("xb") as out:
        with MCP(p) as m:
            job = m.call("ci_run", config=profile, argv=argv, timeout=90)["id"]
            if m.call("ci_wait", id=job)["phase"] != "passed":
                raise RuntimeError("job did not pass: " + job)
            signed = m.call("ci_result", id=job)
        # Preserve the CLI's canonical bytes for offline verification.
        subprocess.run([p.binary, "attempt", "result", job], env=p.env, stdout=out, check=True)
    verified = p.call("result", "verify", output, "--key", key)
    body = signed["body"]
    if (not verified["verified"] or verified["id"] != job or verified["phase"] != "passed"
            or signed != json.loads(Path(output).read_bytes()) or body["exit"] != 0
            or body["vm_stopped"] is not True or body["remaining"] != 0
            or any(body["pins"][k] != v for k, v in pins.items())):
        raise RuntimeError("receipt disagrees with request or teardown")
    return body


if __name__ == "__main__":
    result = review(*sys.argv[1:6], sys.argv[6:])
    print(result["id"], result["pins"]["sourceSHA"], "verified")
