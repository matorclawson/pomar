import atexit, os, shutil, tempfile, hashlib,importlib.util,io,pathlib,tarfile
os.environ['POMAR_CAPTURE_STAGE']=str(pathlib.Path(os.environ['TMPDIR'])/'capture-stage');r=pathlib.Path(__file__).resolve().parent.parent;spec=importlib.util.spec_from_file_location('stage',r/'verify-stage.py');m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
out=pathlib.Path(tempfile.mkdtemp(prefix='capture-stage-'));atexit.register(shutil.rmtree,out,ignore_errors=True)
files={'ledger.jsonl':b'{}\n','manager/table.json':b'{}','manager/events.jsonl':b'{}\n','attempts/warmup/status.json':b'{}','attempts/hello-1/status.json':b'{}'}
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def build(label, data, mode='w:', link=False):
 p=out/(label+'.tar')
 with tarfile.open(p,mode) as t:
  for name,b in data.items():
   i=tarfile.TarInfo(name);i.size=len(b);t.addfile(i,io.BytesIO(b))
  if link:
   i=tarfile.TarInfo('attempts/warmup/link');i.type=tarfile.SYMTYPE;i.linkname='/etc/passwd';t.addfile(i)
 return p
p=build('good',files);assert m.inspect(p,sha(p))['members']==5;print('good PASS')
for label,data,mode,link in [('missing',{k:v for k,v in files.items() if k!='ledger.jsonl'},'w:',False),('traversal',{**files,'attempts/warmup/../escape':b'x'},'w:',False),('extra',{**files,'manager/private':b'x'},'w:',False),('symlink',files,'w:',True),('compressed',files,'w:gz',False)]:
 p=build(label,data,mode,link)
 try:m.inspect(p,sha(p))
 except (ValueError,tarfile.TarError):print(label,'PASS')
 else:raise AssertionError(label+' accepted')
try:m.inspect(p,'0'*64)
except ValueError:print('digest PASS')
else:raise AssertionError('bad digest accepted')
