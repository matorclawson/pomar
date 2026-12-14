#!/usr/bin/env python3
"""Verify capture transport bytes only; this never certifies teardown or deletes state."""
import argparse, hashlib, json, re, sys, tarfile
from pathlib import PurePosixPath

MAX_MEMBER = 256 * 1024 * 1024
MAX_TOTAL = 1024 * 1024 * 1024
HEX = re.compile(r'^[0-9a-f]{64}$')

def safe_name(name):
    p = PurePosixPath(name)
    return bool(name) and name == str(p) and not p.is_absolute() and all(part not in ('', '.', '..') for part in p.parts)

def digest_member(tar, member):
    f=tar.extractfile(member)
    if f is None: raise ValueError('member is not readable')
    h=hashlib.sha256()
    while True:
        b=f.read(1024*1024)
        if not b: break
        h.update(b)
    return h.hexdigest()

def check_manifest(tar, members, name, prefix):
    m=members.get(name)
    if m is None or not m.isfile() or m.size > 1024*1024: raise ValueError('missing or oversized manifest '+name)
    content=tar.extractfile(m).read().decode('utf-8')
    seen=set()
    for line in content.splitlines():
        match=re.fullmatch(r'([0-9a-f]{64}) [ *](.+)',line)
        if not match: raise ValueError('invalid manifest line in '+name)
        relative=match.group(2)
        if relative.startswith('./'): relative=relative[2:]
        if not safe_name(relative): raise ValueError('unsafe manifest path')
        path=prefix+relative
        if path in seen or path == name: raise ValueError('duplicate or recursive manifest member')
        seen.add(path)
        f=members.get(path)
        if f is None or not f.isfile() or digest_member(tar,f) != match.group(1): raise ValueError('missing or mismatched member '+path)
    if not seen: raise ValueError('empty manifest '+name)
    return seen

def verify(archive, expected):
    if not HEX.fullmatch(expected): raise ValueError('expected digest must be 64 lowercase hex characters')
    h=hashlib.sha256()
    with open(archive,'rb') as f:
        while True:
            b=f.read(1024*1024)
            if not b: break
            h.update(b)
    if h.hexdigest()!=expected: raise ValueError('archive digest mismatch')
    with tarfile.open(archive, 'r:') as tar:
        members={}; total=0
        for m in tar:
            name=m.name[:-1] if m.isdir() and m.name.endswith('/') else m.name
            if not safe_name(name) or name in members or not (m.isfile() or m.isdir()): raise ValueError('unsafe or duplicate archive entry')
            if m.size > MAX_MEMBER: raise ValueError('archive member too large')
            total += m.size
            if total > MAX_TOTAL: raise ValueError('archive too large')
            members[name]=m
        for name in ['DT.exit','STAGE.txt','packet/SHA256SUMS','POST-SCAN.sha256']:
            if name not in members or not members[name].isfile(): raise ValueError('missing required entry '+name)
        packet=check_manifest(tar,members,'packet/SHA256SUMS','packet/')
        scans=check_manifest(tar,members,'POST-SCAN.sha256','')
        required_scans={'POST-PS.txt','POST-PS.err','POST-PS.exit','POST-LSOF.txt','POST-LSOF.err','POST-LSOF.exit'}
        if not required_scans.issubset(scans): raise ValueError('scan manifest does not cover every required scan')
        packet_files={name for name,m in members.items() if name.startswith('packet/') and m.isfile() and name != 'packet/SHA256SUMS'}
        if packet != packet_files: raise ValueError('packet manifest does not cover exactly the packet files')
        return {'archive_sha256':expected,'packet_members_verified':len(packet),'scan_members_verified':len(scans),'claim':'transport integrity only; cleanup and VM departure remain unverified'}

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('archive');p.add_argument('expected_sha256');a=p.parse_args()
    try: result=verify(a.archive,a.expected_sha256)
    except (OSError,ValueError,UnicodeError,tarfile.TarError) as e:
        print('REFUSED:',e,file=sys.stderr);return 1
    print(json.dumps(result,sort_keys=True));return 0
if __name__=='__main__': sys.exit(main())
