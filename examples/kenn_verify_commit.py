"""Run an offline check on one committed revision. Only the guest runs the given argv."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from verified_review import digest, review
ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
from gate_parent import validate


def bundle(repo, revision, work):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_NO_REPLACE_OBJECTS="1",
               GIT_TERMINAL_PROMPT="0", GIT_ALLOW_PROTOCOL="file", GIT_NO_LAZY_FETCH="1")

    def git(cwd, *args):
        return subprocess.check_output(["git", "-c", "core.hooksPath=/dev/null", *args],
                                       cwd=cwd, env=env, stderr=subprocess.PIPE).decode().strip()

    sha = git(repo, "rev-parse", "--verify", "--end-of-options", revision + "^{commit}")
    if not re.fullmatch("[a-f0-9]{40}", sha):
        raise ValueError("a full SHA-1 repository is required")
    bare = work / "export.git"
    git(work, "init", "--bare", "-q", str(bare))
    ref = "refs/heads/pomar-review"
    git(bare, "fetch", "-q", "--no-tags", "--no-recurse-submodules", str(repo), sha + ":" + ref)
    out = work / "source.bundle"
    git(bare, "bundle", "create", str(out), ref)
    if git(bare, "bundle", "list-heads", str(out)) != sha + " " + ref:
        raise ValueError("unexpected advertised commit")
    return out, sha


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("repo", "seed", "pins", "key", "pomar", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--rev", default="HEAD")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    a = parser.parse_args()
    if a.command[:1] != ["--"] or len(a.command) < 2:
        parser.error("supply -- followed by the guest command")
    os.umask(0o077)
    parent = os.environ["POMAR_TEST_TMP_ROOT"]
    validate(parent)
    binary = str(a.pomar.resolve(strict=True))
    key = str(a.key.resolve(strict=True))
    fingerprint = digest(key)
    pins = a.pins.resolve(strict=True)
    approved = json.loads(pins.read_bytes())
    output = str(a.output.absolute())
    if os.path.lexists(output):
        raise FileExistsError("choose a new receipt path")
    with tempfile.TemporaryDirectory(dir=parent, prefix="k.") as tmp:
        path, sha = bundle(a.repo.resolve(strict=True), a.rev, Path(tmp))
        bundle_pin = digest(path)
        profile = subprocess.check_output([
            "bash", str(ROOT / "tools/prepare-offline-profile.sh"), binary,
            str(a.seed.resolve(strict=True)), str(pins), str(path), bundle_pin, sha
        ], stderr=subprocess.PIPE).decode().strip()
    body = review(binary, profile, key, output, sha, a.command[1:])
    expected = {k: v for k, v in approved.items() if k not in ("kernel", "initRef", "imageRef")}
    expected.update(bundleSHA256=bundle_pin,
                    guestSHA256="32ee78bb5de2517600001bb327760b8e0ca94d10389b83c1d3e4585407cb64b2")
    if digest(key) != fingerprint or any(body["pins"][k] != v for k, v in expected.items()):
        raise RuntimeError("unexpected verification inputs")
    print(json.dumps({**{k: body[k] for k in ("schema", "id", "phase", "exit", "remaining", "vm_stopped")},
                      "pins": body["pins"], "keySHA256": fingerprint, "receiptSHA256": digest(output)},
                     sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        sys.exit("Verification failed (" + type(error).__name__ + "). Inspect private venue jobs and inputs.")
