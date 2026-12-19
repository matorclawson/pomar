"""Inspect locally cached upstream metadata. Never update or resolve new pins."""
import csv
import json
import subprocess
from attribution import ROOT, check, require, sha

def alternatives(label):
    return sorted(label.replace("/", " OR ").split(" OR "))


check()
drift = []
meta = json.loads(subprocess.check_output(
    ["cargo", "+1.91.1", "metadata", "--locked", "--offline", "--format-version", "1",
     "--manifest-path", str(ROOT/"rust/Cargo.toml")], cwd=ROOT))
packages = {(p["name"],p["version"]):p for p in meta["packages"] if p["source"]}
with (ROOT/"CARGO-LICENSES.tsv").open() as f:
    for row in csv.DictReader(f, delimiter="\t"):
        key = row["package"],row["version"]
        p = packages.pop(key)
        label = p["license"] or p["license_file"]
        require(label, "missing license metadata " + key[0])
        if key[0] == "ring":
            require(p["license_file"] or p["license"], "review composite license")
        elif alternatives(label) != alternatives(row["license_reference"]):
            drift.append(key[0])
        print(*key, label, row["license_reference"], sep="\t")
require(not packages, "unexpected Cargo entries")
with (ROOT/"SWIFTPM-LICENSES.tsv").open() as f:
    for row in csv.DictReader(f, delimiter="\t"):
        path = ROOT/"host/.build/checkouts"/row["package"]
        revision = subprocess.check_output(["git","rev-parse","HEAD"],cwd=path,text=True).strip()
        require(revision == row["commit"], "checkout drift " + str(path))
        license_path = path/row["upstream_license"].split("/")[-1]
        require(sha(license_path.read_bytes()) == row["sha256"], "license drift " + str(path))
require(not drift, "review Cargo license declarations " + str(drift))
print("PASS Swift root texts and Rust metadata coverage. Review Rust declarations above.")
