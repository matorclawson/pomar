"""Read-only APFS capacity check and build provenance for isolated review kits."""
import argparse, hashlib, json, os, subprocess, sys
from pathlib import Path

def check(ok, why):
    if not ok:
        raise ValueError(why)

def space(total, free, stage, peak, margin):
    check(all(type(n) is int and n >= 0 for n in (total, free, stage, peak, margin))
          and total > 0 and free <= total, "invalid capacity")
    # Strictly less than 85 percent occupied after all planned allocations.
    floor = total * 15 // 100 + 1
    need = floor + stage + peak + margin
    return dict(total_bytes=total, available_bytes=free, minimum_free_after_bytes=floor,
                stage_bytes=stage, peak_bytes=peak, margin_bytes=margin,
                shortfall_bytes=max(0, need-free), fits=free >= need)

def digest(p):
    check(p.is_file() and not p.is_symlink(), "expected regular kit file")
    return hashlib.sha256(p.read_bytes()).hexdigest()

def identity():
    def git(*args):
        return subprocess.check_output(['git', *args], cwd=Path(__file__).resolve().parents[1],
                                       text=True).strip()
    check(not git("status","--porcelain","--untracked-files=all"),"clean checkout required")
    return dict(socket_probe=digest(Path(__file__).with_name('bench_socket.py')),commit=git('rev-parse','HEAD'),tree=git('rev-parse','HEAD^{tree}'),
                harness=digest(Path(__file__).with_name('bench-live.py')),
                guard=digest(Path(__file__)), interrupt=digest(Path(__file__).with_name('bench_interrupt.py')))

def metadata(kit, source):
    return dict(schema='pomar.bench.build/v1',source=source,
                qualification=os.getenv('POMAR_QUALIFICATION_BUILD')=='1',
                binaries={k:digest(kit/k) for k in ('pomar','pomar-host','guestd','launch')})

def verify(kit, commit):
    source=identity()
    check(source['commit']==commit,"commit mismatch")
    p=kit/'bench-build.json'
    check(not p.is_symlink() and p.stat().st_size<4096,"invalid build record")
    expected=metadata(kit,source)
    check(p.read_bytes()==encode(expected),"build metadata or binary drift")
    return expected

def encode(obj):
    return (json.dumps(obj,sort_keys=True)+'\n').encode()

if __name__=='__main__':
    if sys.argv[1:]==['source']:
        print(json.dumps(identity(),sort_keys=True))
    elif sys.argv[1:2]==['stamp']:
        kit=Path(sys.argv[2])
        before=json.loads(sys.argv[3])
        check(before==identity(),"checkout changed during build")
        with (kit/'bench-build.json').open('xb') as f:
            f.write(encode(metadata(kit,before)))
    else:
        ap=argparse.ArgumentParser()
        ap.add_argument("existing_parent",type=Path)
        for k in ("stage","peak","margin"):
            ap.add_argument("--"+k+"-bytes",type=int,required=True)
        a=ap.parse_args()
        check(a.existing_parent.is_dir() and not a.existing_parent.is_symlink(),"bad parent")
        s=os.statvfs(a.existing_parent)
        result=space(s.f_blocks*s.f_frsize,s.f_bavail*s.f_frsize,a.stage_bytes,a.peak_bytes,a.margin_bytes)
        print(json.dumps(result,sort_keys=True))
        sys.exit(0 if result["fits"] else 2)
