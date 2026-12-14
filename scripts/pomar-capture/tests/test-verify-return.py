import atexit, os, shutil, tempfile, hashlib, importlib.util, io, pathlib, tarfile
root=pathlib.Path(__file__).resolve().parent.parent
spec=importlib.util.spec_from_file_location('verifier',root/'verify-return.py'); mod=importlib.util.module_from_spec(spec);spec.loader.exec_module(mod)
out=pathlib.Path(tempfile.mkdtemp(prefix='capture-verify-'));atexit.register(shutil.rmtree,out,ignore_errors=True)
def sha(b):return hashlib.sha256(b).hexdigest()
def fixture(label, corrupt=False, extra=None, omit_scan=False):
 packet={'EXIT.txt':b'3\n','CAPTURE.txt':b'demo\n'}
 scan={n:b'' for n in ['POST-PS.txt','POST-PS.err','POST-LSOF.txt','POST-LSOF.err']}
 scan.update({'POST-PS.exit':b'0\n','POST-LSOF.exit':b'1\n'})
 files={'DT.exit':b'3\n','STAGE.txt':b'kept\n'}
 files.update({'packet/'+k:v for k,v in packet.items()});files.update(scan)
 files['packet/SHA256SUMS']=''.join(f'{sha(v)}  ./{k}\n' for k,v in packet.items()).encode()
 files['POST-SCAN.sha256']=''.join(f'{sha(v)}  {k}\n' for k,v in scan.items() if not (omit_scan and k=='POST-PS.exit')).encode()
 if corrupt: files['packet/CAPTURE.txt']=b'altered'
 if extra: files[extra]=b'bad'
 path=out/(label+'.tar')
 with tarfile.open(path,'w') as tar:
  for name,data in files.items():
   m=tarfile.TarInfo(name);m.size=len(data);tar.addfile(m,io.BytesIO(data))
 return path,sha(path.read_bytes())
p,h=fixture('good');result=mod.verify(p,h);assert result['packet_members_verified']==2 and result['scan_members_verified']==6;print('good PASS')
for label,kw in [('bad-hash',{'corrupt':True}),('unlisted',{'extra':'packet/UNLISTED'}),('traversal',{'extra':'../escape'}),('double-slash',{'extra':'packet//evil'}),('dot-segment',{'extra':'packet/./evil'}),('unbound-scan',{'omit_scan':True})]:
 p,h=fixture(label,**kw)
 try:mod.verify(p,h)
 except ValueError:print(label,'PASS')
 else:raise AssertionError(label+' accepted')
link=out/'symlink.tar'
with tarfile.open(link,'w') as tar:
 m=tarfile.TarInfo('packet/link');m.type=tarfile.SYMTYPE;m.linkname='/etc/passwd';tar.addfile(m)
try:mod.verify(link,sha(link.read_bytes()))
except ValueError:print('symlink PASS')
else:raise AssertionError('symlink accepted')
try: mod.verify(p,'0'*64)
except ValueError:print('archive-digest PASS')
else:raise AssertionError('wrong archive digest accepted')
