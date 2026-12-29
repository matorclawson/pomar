#!/usr/bin/env python3
"""Resolve and hash the pins of the pv-rasa-video base image.

usage: image_pins.py EMPTY_OR_CACHE_DIR PACKAGE_LOCK_JSON OUT.json

Fetches into the cache directory only. Nothing fetched is executed, installed or
unpacked to disk. Needs gpgv. Debian indexes come from a fixed snapshot and must
carry a good signature from the archive keyring inside the pinned base image.
"""
import base64, hashlib, io, json, lzma, pathlib, re, subprocess, sys, tarfile, urllib.request, zipfile

if not __debug__:
    raise SystemExit("run without -O: the checks are assertions")
if len(sys.argv) != 4:
    raise SystemExit(__doc__)
DL = pathlib.Path(sys.argv[1]).resolve()
DL.mkdir(mode=0o700, parents=True, exist_ok=True)
LOCK, OUT = pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
(DL / "package-lock.json").write_bytes(LOCK.read_bytes())
LOCK_SOURCE = "RasaHQ/rasa-video d5f501af2a9726d1e23adf8beb34576d607137e3 package-lock.json"
LOCK_SHA256 = "12eb19fe010dfe1c8a5602632e3bdd54f95a5cba48a598695b835fb3a49455c8"
if hashlib.sha256(LOCK.read_bytes()).hexdigest() != LOCK_SHA256:
    raise SystemExit(f"pin mismatch: the lockfile is not {LOCK_SOURCE}")
NODE = "v24.24.0"
CHROMIUM = "159.0.8154.6"  # playwright-core 1.65.2 browsers.json, revision 1255
MODEL = "c6748b1253a99067ef71f7e26ca71096cd449baefa8f101900ea23016507e0e0"

def get(url, headers=None):
    req = urllib.request.Request(url, headers={"User-Agent": "pin-resolver", **(headers or {})})
    with urllib.request.urlopen(req, timeout=300) as r:
        return r.read()
def cached(name, url, headers=None):
    p = DL / name
    if not p.exists():
        b = get(url, headers)
        t = p.with_suffix(p.suffix + ".part"); t.write_bytes(b); t.rename(p)
    return p.read_bytes()
def sha(b): return hashlib.sha256(b).hexdigest()
def need(ok, what):
    if not ok: raise SystemExit(f"pin mismatch: {what}")

def fetch_base():
    REPO="library/golang"; DIG="sha256:ded31c68586d2e49e760acc2e65a884b23d032e9bbbed0ae0c55abd3fcaf4452"
    tok=json.loads(get(f"https://auth.docker.io/token?service=registry.docker.io&scope=repository:{REPO}:pull"))["token"]
    H={"Authorization":"Bearer "+tok,"Accept":"application/vnd.oci.image.manifest.v1+json,application/vnd.docker.distribution.manifest.v2+json,application/vnd.oci.image.index.v1+json"}
    m=cached("base-manifest.json",f"https://registry-1.docker.io/v2/{REPO}/manifests/{DIG}",H)
    assert "sha256:"+sha(m)==DIG
    m=json.loads(m)
    ARM=[x["digest"] for x in m["manifests"] if x["platform"]["architecture"]=="arm64"]
    assert len(ARM)==1
    raw=cached("base-arm64.json",f"https://registry-1.docker.io/v2/{REPO}/manifests/{ARM[0]}",H); assert "sha256:"+sha(raw)==ARM[0]
    m=json.loads(raw); print("type",m.get("mediaType"),len(m.get("layers",[])),sum(l["size"] for l in m.get("layers",[])))
    status=None
    for i,d in enumerate([m["config"]]+m["layers"]):
        b=cached(f"base-blob-{i}",f"https://registry-1.docker.io/v2/{REPO}/blobs/{d['digest']}",{"Authorization":"Bearer "+tok})
        assert "sha256:"+sha(b)==d["digest"]
        if i==0: c=json.loads(b); print(c["os"],c["architecture"]); continue
        with tarfile.open(fileobj=io.BytesIO(b),mode="r:*") as t:
            for n in t:
                if n.name.lstrip("./")=="var/lib/dpkg/status": status=t.extractfile(n).read()
    (DL/"base-dpkg-status").write_bytes(status)

def node_and_npm():
    lock=json.loads((DL/"package-lock.json").read_bytes())
    def fits(v):
        for key,want in (("os","linux"),("cpu","arm64"),("libc","glibc")):
            l=v.get(key)
            if l and (("!"+want) in l or (any(not x.startswith("!") for x in l) and want not in l)): return False
        return True
    out=[]
    for k,v in sorted(lock["packages"].items()):
        if not k or not v.get("integrity") or not fits(v): continue
        url=v["resolved"]; assert url.startswith("https://registry.npmjs.org/"), url
        alg,b64=v["integrity"].split("-",1); assert alg=="sha512"
        name="npm-"+hashlib.sha256(url.encode()).hexdigest()[:24]+".tgz"
        b=cached(name,url); assert hashlib.sha512(b).digest()==base64.b64decode(b64), url
        out.append({"path":k,"url":url,"sha256":sha(b),"size":len(b),"file":name})
    (DL/"npm.json").write_text(json.dumps(out))
    print(len(out),"npm tarballs verified", sum(x["size"] for x in out))
    sums = cached("node-shasums.txt", f"https://nodejs.org/dist/{NODE}/SHASUMS256.txt").decode()
    f = f"node-{NODE}-linux-arm64.tar.xz"
    want = next(l.split()[0] for l in sums.splitlines() if l.split()[1] == f)
    need(sha(cached(f, f"https://nodejs.org/dist/{NODE}/{f}")) == want, "node tarball")

def resolve_debs():
    STAMP="20261229T000000Z"; S="https://snapshot.debian.org/archive"
    SUITES=[("bookworm",f"{S}/debian/{STAMP}","bookworm"),("updates",f"{S}/debian/{STAMP}","bookworm-updates"),
            ("security",f"{S}/debian-security/{STAMP}","bookworm-security")]
    ROOTS="""ffmpeg tesseract-ocr tesseract-ocr-eng fonts-noto-color-emoji fonts-unifont libfontconfig1 libfreetype6 xfonts-scalable
    fonts-liberation fonts-ipafont-gothic fonts-wqy-zenhei fonts-tlwg-loma-otf fonts-freefont-ttf libasound2 libatk-bridge2.0-0
    libatk1.0-0 libatspi2.0-0 libcairo2 libcups2 libdbus-1-3 libdrm2 libgbm1 libglib2.0-0 libnspr4 libnss3 libpango-1.0-0 libx11-6
    libxcb1 libxcomposite1 libxdamage1 libxext6 libxfixes3 libxkbcommon0 libxrandr2""".split()
    def stanzas(text):
        for block in text.split("\n\n"):
            d={}; k=None
            for l in block.splitlines():
                if l[:1] in " \t": d[k]+="\n"+l
                elif l: k,v=l.split(":",1); d[k]=v.strip()
            if d: yield d
    # dpkg version order
    def order(c): return 0 if c.isdigit() else ord(c) if c.isalpha() else -1 if c=="~" else ord(c)+256
    def part(a,b):
        while a or b:
            na=re.match(r"\D*",a).group(); nb=re.match(r"\D*",b).group(); a=a[len(na):]; b=b[len(nb):]
            for i in range(max(len(na),len(nb))):
                x=order(na[i]) if i<len(na) else 0; y=order(nb[i]) if i<len(nb) else 0
                if x!=y: return -1 if x<y else 1
            da=re.match(r"\d*",a).group(); db=re.match(r"\d*",b).group(); a=a[len(da):]; b=b[len(db):]
            x=int(da or 0); y=int(db or 0)
            if x!=y: return -1 if x<y else 1
        return 0
    def vcmp(a,b):
        def split(v):
            e,v=v.split(":",1) if ":" in v else ("0",v)
            u,r=v.rsplit("-",1) if "-" in v else (v,"")
            return int(e),u,r
        a=split(a); b=split(b)
        if a[0]!=b[0]: return -1 if a[0]<b[0] else 1
        return part(a[1],b[1]) or part(a[2],b[2])
    def ok(have,op,want):
        if op is None: return True
        if have is None: return False
        c=vcmp(have,want); return {"<<":c<0,"<=":c<=0,"=":c==0,">=":c>=0,">>":c>0}[op]
    # archive keyring from the pinned base, taken again from the verified layers on every run
    ring=DL/"debian-archive-keyring.gpg"
    ring.unlink(missing_ok=True)
    i=1
    while (DL/f"base-blob-{i}").exists():
        with tarfile.open(DL/f"base-blob-{i}",mode="r:*") as t:
            for n in t:
                if n.name.lstrip("./")=="usr/share/keyrings/debian-archive-keyring.gpg" and n.isfile(): ring.write_bytes(t.extractfile(n).read())
        i+=1
    need(ring.exists() and ring.stat().st_size>0, "no archive keyring in the base image")
    avail={}; prov={}; indexes=[]
    for tag,root,suite in SUITES:
        cached(f"{tag}-InRelease",f"{root}/dists/{suite}/InRelease")
        p=subprocess.run(["gpgv","--status-fd","2","--keyring",str(ring),"--output","-",str(DL/f"{tag}-InRelease")],capture_output=True)
        status=[l.split()[1] for l in p.stderr.decode(errors="replace").splitlines() if l.startswith("[GNUPG:] ")]
        good=status.count("VALIDSIG")
        need(p.returncode==0 and good>=1 and not {"BADSIG","ERRSIG","EXPSIG","EXPKEYSIG","REVKEYSIG"}&set(status), f"{suite} signature (gpgv {p.returncode}): {status}")
        sums={}; section=None
        for l in p.stdout.decode().splitlines():
            if l[:1]!=" ": section=l
            elif section=="SHA256:": digest,_,name=l.split(); sums[name]=digest
        b=cached(f"{tag}-Packages.xz",f"{root}/dists/{suite}/main/binary-arm64/Packages.xz")
        assert sha(b)==sums["main/binary-arm64/Packages.xz"]
        indexes.append({"suite":suite,"snapshot":root,"inrelease_sha256":sha((DL/f"{tag}-InRelease").read_bytes()),"packages_xz_sha256":sha(b),"good_signatures":good})
        print(suite,"signatures",good)
        for s in stanzas(lzma.decompress(b).decode()):
            s["_root"]=root
            cur=avail.get(s["Package"])
            if cur is None or vcmp(s["Version"],cur["Version"])>0: avail[s["Package"]]=s
    def provides(s):
        for x in filter(None,(x.strip() for x in s.get("Provides","").split(","))):
            m=re.match(r"([^ (]+)(?: \(= ([^)]+)\))?",x); yield m[1],m[2]
    base={s["Package"]:s for s in stanzas((DL/"base-dpkg-status").read_text()) if s.get("Status","").endswith(" installed")}
    for n,s in avail.items():
        for v,ver in provides(s): prov.setdefault(v,[]).append((n,ver))
    baseprov={}
    for n,s in base.items():
        for v,ver in provides(s): baseprov.setdefault(v,[]).append((n,ver))
    def parse(field):
        for group in filter(None,(g.strip() for g in field.split(","))):
            alts=[]
            for a in group.split("|"):
                m=re.match(r"\s*([^ :(\[]+)(?::\w+)?\s*(?:\((<<|<=|=|>=|>>)\s*([^)]+)\))?",a)
                alts.append((m[1],m[2],m[3]))
            yield alts
    chosen={}; queue=[[(r,None,None)] for r in ROOTS]
    def satisfied(n,op,v):
        for table in (chosen,base):
            if n in table:
                if table is base and n in chosen: continue
                if ok(table[n]["Version"],op,v): return True
        for m,ver in baseprov.get(n,[]):
            if m not in chosen and ok(ver,op,v): return True
        return any(x==n and ok(ver,op,v) for s in chosen.values() for x,ver in provides(s))
    while queue:
        alts=queue.pop(0)
        if any(satisfied(*a) for a in alts): continue
        for n,op,v in alts:
            if n in avail and ok(avail[n]["Version"],op,v): pick=n; break
            c=[m for m,ver in prov.get(n,[]) if ok(ver,op,v)]
            if c: pick=sorted(c)[0]; break
        else: raise SystemExit(f"unsatisfiable {alts}")
        s=avail[pick]; chosen[pick]=s
        for f in ("Pre-Depends","Depends"): queue.extend(parse(s.get(f,"")))
    # base packages the new set would break must be upgraded with it
    print(len(chosen),"debs,",sum(int(s["Size"]) for s in chosen.values()),"bytes;",len([n for n in chosen if n in base]),"upgrade a base package")
    bad=[]; installed={**base,**chosen}
    for n,s in installed.items():
        for f in ("Pre-Depends","Depends"):
            for alts in parse(s.get(f,"")):
                if not any(satisfied(*a) for a in alts): bad.append((n,alts))
        for f in ("Breaks","Conflicts"):
            for alts in parse(s.get(f,"")):
                for m,op,v in alts:
                    t=installed.get(m)
                    if m!=n and t and ok(t["Version"],op,v): bad.append((n,f,m,op,v))
                    for other,o in installed.items():
                        if other!=n and any(x==m and ok(ver,op,v) for x,ver in provides(o)): bad.append((n,f,m,op,v,"provided by",other))
    need(not bad, f"unmet or conflicting dependencies: {bad}")
    out=[]
    for n,s in sorted(chosen.items()):
        name=s["Filename"].rsplit("/",1)[1]
        url=s["_root"]+"/"+s["Filename"]
        b=cached(name,url.replace("+","%2b")); assert sha(b)==s["SHA256"], n
        assert b[:8]==b"!<arch>\n"
        o=8; members=[]
        while o+60<=len(b):
            m=b[o:o+16].decode().strip().rstrip("/"); size=int(b[o+48:o+58]); members.append(m); o+=60+size+(size&1)
        data=next(m for m in members if m.startswith("data.tar"))
        out.append({"package":n,"version":s["Version"],"arch":s["Architecture"],"url":url,"sha256":s["SHA256"],"size":len(b),"data":data,"upgrades_base":base[n]["Version"] if n in base else None})
    print("data members",sorted({x["data"] for x in out}))
    (DL/"deb.json").write_text(json.dumps({"indexes":indexes,"roots":ROOTS,"debs":out}))

def model():
    u = "https://storage.googleapis.com/mediapipe-models/image_segmenter/selfie_multiclass_256x256/float32/latest/selfie_multiclass_256x256.tflite"
    b = cached("selfie.tflite", u)
    need(sha(b) == MODEL, "selfie model")
    return {"url": u, "sha256": sha(b), "size": len(b)}

def browser():
    u = f"https://cdn.playwright.dev/builds/cft/{CHROMIUM}/linux-arm64/chrome-headless-shell-linux-arm64.zip"
    b = cached("headless-shell.zip", u)
    need(zipfile.ZipFile(io.BytesIO(b)).testzip() is None, "browser archive")
    return {"version": CHROMIUM, "url": u, "sha256": sha(b), "size": len(b)}

fetch_base()
node_and_npm()
resolve_debs()
deb = json.loads((DL / "deb.json").read_text())
npm = [{k: v for k, v in x.items() if k != "file"} for x in json.loads((DL / "npm.json").read_text())]
node_file = f"node-{NODE}-linux-arm64.tar.xz"
OUT.write_text(json.dumps({
    "version": 1,
    "platform": "linux/arm64",
    "base": {"ref": "docker.io/library/golang:1.27.0-bookworm",
             "index": "sha256:ded31c68586d2e49e760acc2e65a884b23d032e9bbbed0ae0c55abd3fcaf4452",
             "manifest": "sha256:" + sha((DL / "base-arm64.json").read_bytes())},
    "debian": deb,
    "node": {"version": NODE, "url": f"https://nodejs.org/dist/{NODE}/{node_file}",
             "sha256": sha((DL / node_file).read_bytes()), "size": (DL / node_file).stat().st_size},
    "npm": {"lock_source": LOCK_SOURCE, "lock_sha256": sha(LOCK.read_bytes()), "packages": npm},
    "chromium_headless_shell": browser(),
    "person_outline_model": model(),
}, indent=1, sort_keys=True) + "\n")
