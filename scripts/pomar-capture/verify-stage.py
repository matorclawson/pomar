#!/usr/bin/env python3
"""Inspect a provisional stage-evidence archive; never authorizes cleanup."""
import argparse, hashlib, json, sys, tarfile
from pathlib import PurePosixPath
REQUIRED={'ledger.jsonl','manager/table.json','manager/events.jsonl','attempts/warmup/status.json','attempts/hello-1/status.json'}
def inspect(path, expected):
 if len(expected)!=64 or any(c not in '0123456789abcdef' for c in expected): raise ValueError('invalid expected digest')
 h=hashlib.sha256()
 with open(path,'rb') as f:
  for b in iter(lambda:f.read(1024*1024),b''):h.update(b)
 if h.hexdigest()!=expected: raise ValueError('archive digest mismatch')
 seen=set(); regular=set(); total=0
 with tarfile.open(path,'r:') as tar:
  for item in tar:
   name=item.name[:-1] if item.isdir() and item.name.endswith('/') else item.name
   p=PurePosixPath(name)
   if not name or name!=str(p) or p.is_absolute() or '..' in p.parts or name in seen or not (item.isfile() or item.isdir()): raise ValueError('unsafe or duplicate member')
   if not (name in {'ledger.jsonl','manager/table.json','manager/events.jsonl','attempts/warmup','attempts/hello-1'} or name.startswith('attempts/warmup/') or name.startswith('attempts/hello-1/')): raise ValueError('unexpected evidence path')
   if item.size>256*1024*1024: raise ValueError('member too large')
   total+=item.size
   if total>1024*1024*1024: raise ValueError('archive too large')
   seen.add(name)
   if item.isfile(): regular.add(name)
  if not REQUIRED.issubset(regular): raise ValueError('missing required evidence')
 return {'archive_sha256':expected,'members':len(seen),'claim':'provisional transport inspection only; VM departure and cleanup remain unverified'}
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('archive');p.add_argument('sha256');a=p.parse_args()
 try:r=inspect(a.archive,a.sha256)
 except (OSError,ValueError,tarfile.TarError,KeyError) as e: print('REFUSED:',e,file=sys.stderr);return 1
 print(json.dumps(r,sort_keys=True));return 0
if __name__=='__main__':sys.exit(main())
