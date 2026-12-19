"""Review locked source identity offline. No package manager, network or checkout writes by default."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def cargo(data):
    # Cargo's generated v4 subset, also usable with stock Python 3.9.
    header, *blocks = data.decode().split("[[package]]")
    require([s for s in header.splitlines() if s and not s.startswith("#")] == ["version = 4"]
            and blocks, "unsupported Cargo lock format")
    packages = []
    for block in blocks:
        item = {}
        deps = False
        for line in block.splitlines():
            if not line:
                continue
            if deps:
                if line == "]":
                    deps = False
                else:
                    require(re.fullmatch(r' "[^"]+",', line), "unexpected dependency entry")
                continue
            if line == "dependencies = [":
                deps = True
                continue
            m = re.fullmatch(r'(name|version|source|checksum) = "([^"]+)"', line)
            require(m and m[1] not in item, "unexpected Cargo package field")
            item[m[1]] = m[2]
        require(not deps and "name" in item and "version" in item, "incomplete package")
        packages.append(item)
    try:
        import tomllib
    except ImportError:
        pass
    else:
        parsed = tomllib.loads(data.decode())["package"]
        require(packages == [{k:v for k,v in p.items() if k != "dependencies"} for p in parsed],
                "TOML disagreement")
    return packages


def render(root):
    lock = (root/"rust/Cargo.lock").read_bytes()
    resolved = (root/"host/Package.resolved").read_bytes()
    rust = cargo(lock)
    swift = json.loads(resolved)["pins"]
    catalog = (root/"SWIFTPM-LICENSES.tsv").read_bytes()
    crates = (root/"CARGO-LICENSES.tsv").read_bytes()
    lines = ["# Pomar dependency inventory", "",
             "Generated with `python3 -B tools/attribution.py --write`. Review license changes first.",
             "Includes workspace, transitive, build and target-specific entries. A lock entry alone does not prove linkage.",
             "", "## Input SHA-256", ""]
    for name, data in [("rust/Cargo.lock",lock), ("host/Package.resolved",resolved),
                       ("CARGO-LICENSES.tsv",crates), ("SWIFTPM-LICENSES.tsv",catalog)]:
        lines.append(f"- `{name}`  `{sha(data)}`")
    rows = list(csv.reader(crates.decode().splitlines(), delimiter="\t"))
    require(rows.pop(0) == ["package","version","sha256","license_reference"], "Cargo columns")
    licenses = {(n,v,h): label for n,v,h,label in rows if label.strip()}
    require(len(licenses) == len(rows), "duplicate or empty crate attribution")
    lines += ["", f"## Cargo ({len(rust)} packages)", "",
              "| Package | Version | License reference | Archive SHA-256 or local path |",
              "|---|---|---|---|"]
    seen = set()
    for p in rust:
        n,v = p["name"],p["version"]
        require((n,v) not in seen, "duplicate Cargo package")
        seen.add((n,v))
        if "source" in p:
            h = p.get("checksum","")
            require(p["source"] == REGISTRY and re.fullmatch("[a-f0-9]{64}",h)
                    and (n,v,h) in licenses, f"review attribution for {n} {v}")
            label = licenses.pop((n,v,h))
            link = f"https://docs.rs/crate/{n}/{v}/source/"
        else:
            require(re.fullmatch("pomar-[a-z-]+",n) and "checksum" not in p, "unknown local crate")
            h = f"rust/{n}"
            link = h + "/Cargo.toml"
            require((root/link).is_file(), f"missing {link}")
            label = "MIT (workspace)"
        lines.append(f"| [{n}]({link}) | {v} | {label} | `{h}` |")
    require(not licenses, "stale Cargo attribution")
    rows = list(csv.reader(catalog.decode().splitlines(), delimiter="\t"))
    require(rows.pop(0) == ["package","version","commit","root_license_text","sha256","upstream_license"],
            "Swift columns")
    refs = {n:(v,r,label,h,url) for n,v,r,label,h,url in rows}
    require(len(refs) == len(rows) == len(swift) > 0, "Swift inventory count")
    lines += ["", f"## SwiftPM ({len(swift)} pins)", "",
              "| Package | Version | Root license | Revision |", "|---|---|---|---|"]
    for p in swift:
        n = p["identity"]
        require(n in refs, f"missing Swift attribution for {n}")
        v,r,label,h,url = refs.pop(n)
        repo = p["location"].removesuffix(".git")
        base = repo.replace("https://github.com/", "https://raw.githubusercontent.com/") + "/" + r + "/"
        require(p["state"] == {"version":v,"revision":r} and p["kind"] == "remoteSourceControl"
                and re.fullmatch("[0-9a-f]{40}",r) and re.fullmatch("[0-9a-f]{64}",h)
                and label.strip() and url in (base+"LICENSE",base+"LICENSE.txt"), f"Swift pin mismatch {n}")
        lines.append(f"| [{n}]({repo}) | {v} | [{label}]({url}) | `{r}` |")
    return "\n".join(lines) + "\n"


def check(root=ROOT):
    require(render(root).encode() == (root/"DEPS.md").read_bytes(),
            "DEPS.md drift, review pins and regenerate")
    for path in ("NOTICE","THIRD-PARTY.md"):
        data = (root/path).read_text()
        require(all(s in data for s in ("DEPS.md","CARGO-LICENSES.tsv","SWIFTPM-LICENSES.tsv")),
                "missing attribution links in " + path)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write",action="store_true")
    if parser.parse_args().write:
        (ROOT/"DEPS.md").write_text(render(ROOT))
    check()
    print("PASS locked dependency inventory")
