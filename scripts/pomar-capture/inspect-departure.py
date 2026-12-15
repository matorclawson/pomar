#!/usr/bin/env python3
"""Check preliminary capture identities; always retain a manual cleanup hold."""
import argparse, datetime, importlib.util, io, json, os, pathlib, re, sys, tarfile
ROOT=pathlib.Path(__file__).resolve().parent
STAGE=os.environ.get('POMAR_CAPTURE_STAGE','')
VM='/System/Library/Frameworks/Virtualization.framework/Versions/A/XPCServices/com.apple.Virtualization.VirtualMachine.xpc/Contents/MacOS/com.apple.Virtualization.VirtualMachine'

def load(name,filename):
 spec=importlib.util.spec_from_file_location(name,ROOT/filename);mod=importlib.util.module_from_spec(spec);spec.loader.exec_module(mod);return mod

def read(t,name):
 m=t.getmember(name)
 if not m.isfile() or m.size>16*1024*1024: raise ValueError('missing or oversized '+name)
 f=t.extractfile(m)
 if f is None:raise ValueError('unreadable '+name)
 return f.read()
def string(t,name):return read(t,name).decode('utf-8').strip()
def obj(t,name):return json.loads(read(t,name))
def birth(value):
 try: datetime.datetime.strptime(value, '%a %b %d %H:%M:%S %Y')
 except (TypeError, ValueError): raise ValueError('invalid process birth time')
 return value

def parse_ps(data):
 out=[]
 for line in data.decode('utf-8').splitlines():
  p=line.split(None,8)
  if len(p)<9:raise ValueError('incomplete process inventory')
  pid,uid=int(p[0]),int(p[1]); start=birth(' '.join(p[2:7]))
  if pid<=0 or uid<0 or not re.fullmatch(r'(?:[0-9]+-)?[0-9]+:[0-9]+(?::[0-9]+)?(?:\.[0-9]+)?',p[7]):raise ValueError('invalid process identity or CPU time')
  out.append((pid,uid,start,p[8]))
 if not out:raise ValueError('empty process inventory')
 return out

def inspect(packet_path,packet_hash,stage_path,stage_hash,expected_head,stage_root=None):
 stage_root=stage_root or STAGE
 if not stage_root.startswith('/') or stage_root=='/' or str(pathlib.PurePosixPath(stage_root)) != stage_root or '..' in pathlib.PurePosixPath(stage_root).parts:raise ValueError('stage root must be canonical and absolute')
 load('packet','verify-return.py').verify(packet_path,packet_hash)
 load('stage','verify-stage.py').inspect(stage_path,stage_hash)
 with tarfile.open(packet_path,'r:') as p, tarfile.open(stage_path,'r:') as s:
  if string(p,'packet/SOURCE.txt')!=expected_head:raise ValueError('source mismatch')
  for n,want in [('DT.exit','3'),('packet/EXIT.txt','3'),('packet/CAPTURE-BEFORE-CLEANUP.exit','0'),('packet/MANAGER-EXIT.txt','0'),('packet/MONITOR-EXIT.txt','0'),('packet/CLEANUP-attempts.exit','0'),('POST-PS.exit','0'),('POST-LSOF.exit','1')]:
   if string(p,n)!=want:raise ValueError('unexpected result in '+n)
  for n in ['POST-LSOF.txt','POST-LSOF.err','POST-PS.err']:
   if read(p,n):raise ValueError('nonempty scan result '+n)
  for n in ['packet/WARMUP-INTENT.txt','packet/CAPTURE-INTENT.txt','packet/MONITOR-READY.txt']:
   if not string(p,n):raise ValueError('missing observation '+n)
  identity=string(p,'packet/MANAGER-IDENTITY.txt').split(None,7)
  if len(identity)<8 or stage_root not in identity[7]:raise ValueError('manager identity not stage-bound')
  mgr=(int(identity[0]),int(identity[1]),birth(' '.join(identity[2:7]))); procs=parse_ps(read(p,'POST-PS.txt'))
  if mgr[0]<=0 or mgr[1]<=0:raise ValueError('invalid manager identity')
  if any((pid,uid,start)==mgr for pid,uid,start,cmd in procs):raise ValueError('manager remains live')
  if any(stage_root in cmd for pid,uid,start,cmd in procs):raise ValueError('stage-bound process remains live')
  entries=[]
  for aid in ['warmup','hello-1']:
   for name in ['packet/CLEANUP-'+aid+'.exit','packet/CLEANUP-'+aid+'-wait.exit']:
    if string(p,name)!='0':raise ValueError('attempt observation failed '+aid)
   e=obj(p,'packet/CLEANUP-'+aid+'.json'); peak=e.get('peaks') or {}
   if e.get('attempt')!=aid or e.get('state')!='exited' or e.get('exit_code')!=0:raise ValueError('attempt not successful and terminal '+aid)
   pid=e.get('pid');start=e.get('start');vpid=peak.get('vm_pid');vstart=peak.get('vm_start')
   if not isinstance(pid,int) or pid<=0 or not start or not isinstance(vpid,int) or vpid<=0 or not vstart:raise ValueError('missing process identity '+aid)
   birth(start);birth(vstart)
   if any((xpid==pid and xuid==mgr[1] and xstart==start) or (xpid==vpid and xuid==mgr[1] and xstart==vstart) for xpid,xuid,xstart,cmd in procs):raise ValueError('attempt process remains live '+aid)
   status=obj(s,'attempts/'+aid+'/status.json')
   if status.get('attempt')!=aid or status.get('phase') not in ('exited','stopped','failed') or status.get('cleanup_schema')!='pomar.vm-cleanup/v1' or status.get('cleanup_helper_pid')!=str(pid) or status.get('cleanup_stop_acknowledged')!='true' or status.get('cleanup_delete_acknowledged')!='true' or status.get('cleanup_stop_error') or status.get('cleanup_delete_error'):raise ValueError('cleanup acknowledgments incomplete '+aid)
   entries.append(aid)
  if any(uid==mgr[1] and cmd==VM for pid,uid,start,cmd in procs):raise ValueError('unmatched same-user VM service remains')
  rows=[json.loads(line) for line in read(s,'ledger.jsonl').decode('utf-8').splitlines() if line.strip()]
  seq=[row.get('seq') for row in rows]
  if any(not isinstance(x,int) for x in seq) or any(a>=b for a,b in zip(seq,seq[1:])):raise ValueError('invalid venue ledger sequence')
  for aid in entries:
   vm=[row for row in rows if row.get('kind')=='vm' and row.get('id')==aid]
   if not vm or not any(row.get('op')=='created' for row in vm) or vm[-1].get('op')!='removed' or vm[-1].get('path')!='store/containers/'+aid:raise ValueError('VM venue not closed '+aid)
 return {'result':'MANUAL_HOLD','preliminary_checks':'passed','reason':'independent validation of journal/table admission, monitor coverage and current stage quiescence is still required; no deletion is authorized'}

def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('packet');p.add_argument('packet_sha256');p.add_argument('stage');p.add_argument('stage_sha256');p.add_argument('head');p.add_argument('stage_root');a=p.parse_args()
 try:r=inspect(a.packet,a.packet_sha256,a.stage,a.stage_sha256,a.head,a.stage_root)
 except (OSError,ValueError,KeyError,UnicodeError,json.JSONDecodeError,tarfile.TarError) as e:print('HOLD:',e,file=sys.stderr);return 1
 print(json.dumps(r,sort_keys=True));return 0
if __name__=='__main__':sys.exit(main())
