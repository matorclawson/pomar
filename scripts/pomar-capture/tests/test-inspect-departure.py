import atexit, os, shutil, tempfile, hashlib,importlib.util,io,json,pathlib,tarfile
os.environ['POMAR_CAPTURE_STAGE']=str(pathlib.Path(os.environ['TMPDIR'])/'capture-stage');r=pathlib.Path(__file__).resolve().parent.parent;spec=importlib.util.spec_from_file_location('i',r/'inspect-departure.py');mod=importlib.util.module_from_spec(spec);spec.loader.exec_module(mod)
out=pathlib.Path(tempfile.mkdtemp(prefix='capture-departure-'));atexit.register(shutil.rmtree,out,ignore_errors=True);head='a'*40;start='Mon Dec 14 04:00:00 2026'
def sha(b):return hashlib.sha256(b).hexdigest()
def archive(name,files):
 p=out/(name+'.tar')
 with tarfile.open(p,'w') as t:
  for n,b in files.items():
   info=tarfile.TarInfo(n);info.size=len(b);t.addfile(info,io.BytesIO(b))
 return p,sha(p.read_bytes())
def data(fault):
 packet={'EXIT.txt':b'3\n','SOURCE.txt':(head+'\n').encode(),'CAPTURE-BEFORE-CLEANUP.exit':b'0\n','MANAGER-EXIT.txt':b'0\n','MONITOR-EXIT.txt':b'0\n','CLEANUP-attempts.exit':b'0\n','WARMUP-INTENT.txt':b't\n','CAPTURE-INTENT.txt':b't\n','MONITOR-READY.txt':b't\n','MANAGER-IDENTITY.txt':('200 501 '+start+' '+mod.STAGE+'/bin/pomar server\n').encode()}
 stage={'ledger.jsonl':b'','manager/table.json':b'{}','manager/events.jsonl':b'{}\n'}; rows=[]
 for i,aid in enumerate(['warmup','hello-1']):
  pid=300+i;vpid=400+i
  e={'attempt':aid,'state':'exited','exit_code':0,'pid':pid,'start':start,'peaks':{'vm_pid':vpid,'vm_start':start}}
  if fault=='missing-vm' and i==0: e['peaks']={}
  packet['CLEANUP-'+aid+'.json']=json.dumps(e).encode();packet['CLEANUP-'+aid+'.exit']=b'0\n';packet['CLEANUP-'+aid+'-wait.exit']=b'0\n'
  st={'attempt':aid,'phase':'exited','cleanup_schema':'pomar.vm-cleanup/v1','cleanup_helper_pid':str(pid),'cleanup_stop_acknowledged':'true','cleanup_delete_acknowledged':'true'}
  if fault=='no-ack' and i==0:st['cleanup_delete_acknowledged']='false'
  stage['attempts/'+aid+'/status.json']=json.dumps(st).encode()
  rows += [{'seq':2*i+1,'kind':'vm','id':aid,'op':'created','path':'store/containers/'+aid},{'seq':2*i+2,'kind':'vm','id':aid,'op':'removed','path':'store/containers/'+aid}]
 if fault=='venue-open':rows[-1]['op']='created'
 stage['ledger.jsonl']=(''.join(json.dumps(x)+'\n' for x in rows)).encode()
 ps=('999 501 '+start+' 0:00 unrelated\n').encode()
 if fault=='live-helper':ps+=('300 501 '+start+' 0:00 '+mod.STAGE+'/bin/pomar-host helper\n').encode()
 if fault=='live-manager':ps+=('200 501 '+start+' 0:00 '+mod.STAGE+'/bin/pomar server\n').encode()
 if fault=='unmatched-vm':ps+=('777 501 '+start+' 0:00 '+mod.VM+'\n').encode()
 if fault=='invalid-birth':ps=ps.replace(b'Mon Dec 14 04:00:00 2026',b'Mon Dec 14 bad-time 2026')
 if fault=='invalid-cpu':ps=ps.replace(b'0:00',b'bad-cpu')
 scans={'POST-PS.txt':ps,'POST-PS.err':b'','POST-PS.exit':b'0\n','POST-LSOF.txt':b'','POST-LSOF.err':b'','POST-LSOF.exit':b'1\n'}
 if fault=='lsof-error':scans['POST-LSOF.err']=b'error\n'
 files={'DT.exit':b'3\n','STAGE.txt':b'kept\n'};files.update({'packet/'+k:v for k,v in packet.items()});files.update(scans)
 files['packet/SHA256SUMS']=''.join(f'{sha(v)}  ./{k}\n' for k,v in packet.items()).encode()
 files['POST-SCAN.sha256']=''.join(f'{sha(v)}  {k}\n' for k,v in scans.items()).encode()
 pp,ph=archive(fault+'-packet',files);sp,sh=archive(fault+'-stage',stage);return pp,ph,sp,sh
assert mod.inspect(*data('good'),head)['result']=='MANUAL_HOLD';print('good-still-hold PASS')
for fault in ['missing-vm','no-ack','venue-open','live-helper','live-manager','unmatched-vm','invalid-birth','invalid-cpu','lsof-error']:
 try:mod.inspect(*data(fault),head)
 except ValueError:print(fault,'PASS')
 else:raise AssertionError(fault+' accepted')
