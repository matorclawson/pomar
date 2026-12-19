"""Linux SDK integration test. Requires Python cryptography. CLI and VM simulated. No guest command is run."""
import os,sys,json,tempfile,subprocess as sp,hashlib
from pathlib import Path
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding,PublicFormat,PrivateFormat,NoEncryption
os.umask(0o077)
with tempfile.TemporaryDirectory(dir=os.environ.get('POMAR_TEST_TMP_ROOT')) as td:
 t=Path(td).resolve();td=str(t)
 key=Ed25519PrivateKey.generate()
 (t/'sk').write_bytes(key.private_bytes(Encoding.Raw,PrivateFormat.Raw,NoEncryption()))
 (t/'pk').write_bytes(key.public_key().public_bytes(Encoding.Raw,PublicFormat.Raw))
 cli=t/'pomar'
 cli.write_text('#!'+sys.executable+'\n'+'''import json,sys,os,hashlib
from pathlib import Path
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey,Ed25519PublicKey
root=Path(os.environ['POMAR_VENUE'])
mode=os.environ['CASE']
def enc(x):return json.dumps(x,sort_keys=True,separators=(',',':')).encode()
def sha(x):return hashlib.sha256(x).hexdigest()
a=sys.argv[1:]
if a==['version']:print('pomar test slice19')
elif a[0]=='seat':pass
elif a==['mcp']:
 for line in sys.stdin:
  msg=json.loads(line)
  if 'id' not in msg:continue
  res={}
  if msg['method']=='tools/call':
   params=msg['params'];name=params['name'];args=params['arguments']
   if name=='pomar_ci_run':
    cfg=json.loads(Path(args['config']).read_bytes())
    assert cfg['allowedHosts']==[] and args['argv']==['/bin/echo','DO_NOT_LOG']
    pins=json.loads((root/'pins').read_bytes())
    for k in ['kernel','initRef','imageRef']:del pins[k]
    pins.update(sourceSHA=cfg['sourceSHA'],bundleSHA256=sha(Path(cfg['sourceBundle']).read_bytes()),guestSHA256='32ee78bb5de2517600001bb327760b8e0ca94d10389b83c1d3e4585407cb64b2',specSHA256=sha(enc(dict(seconds=args['timeout'],argv=args['argv'],outputs=[]))))
    if mode in pins:pins[mode]='0'*64
    body=dict(id='ci-test',schema='pomar.ci/v1',phase='passed',exit=0,remaining=int(mode=='remaining'),vm_stopped=True,pins=pins)
    sig=Ed25519PrivateKey.from_private_bytes((root/'sk').read_bytes()).sign(enc(body)).hex()
    doc=dict(body=body,signature=sig if mode!='tamper' else '00'*64)
    (root/'doc').write_bytes(enc(doc))
    value=dict(id='ci-test')
   elif name=='pomar_ci_wait':value=dict(phase='failed' if mode=='failed' else 'passed')
   elif name=='pomar_ci_result':value=doc
   else:sys.exit(1)
   res=dict(content=[dict(text=json.dumps(value))])
  print(json.dumps(dict(jsonrpc='2.0',id=msg['id'],result=res)),flush=True)
elif a[:2]==['attempt','result']:print((root/'doc').read_text())
elif a[:2]==['result','verify']:
 d=json.loads(Path(a[2]).read_bytes())
 Ed25519PublicKey.from_public_bytes(Path(a[4]).read_bytes()).verify(bytes.fromhex(d['signature']),enc(d['body']))
 print(json.dumps(dict(verified=True,id='ci-test',phase='passed')))
else:sys.exit(1)
''')
 cli.chmod(0o700)
 (t/'repo').mkdir()
 def git(*args):sp.run(['git',*args],cwd=t/'repo',check=True)
 git('init','-q','-b','main')
 git('-c','user.name=Fixture','-c','user.email=a@b.invalid','commit','-qm','test','--allow-empty')
 (t/'seed/store').mkdir(parents=True)
 (t/'kernel').write_bytes(b'x')
 h=hashlib.sha256(b'x').hexdigest()
 (t/'seed/.pomar-disposable-trial').write_text(h)
 (t/'seed/base.img').write_bytes(b'x')
 (t/'pins').write_text(json.dumps(dict(kernel=str(t/'kernel'),kernelSHA256=h,baseSHA256=h,initRef='init',imageRef='image',initDigest='sha256:'+h,imageDigest='sha256:'+h,cpus=1,memoryBytes=536870912)))
 for case in ('ok','tamper','remaining','failed','specSHA256','kernelSHA256','guestSHA256','bundleSHA256','sourceSHA'):
  out=t/(case+'.json')
  args=[sys.executable,'-B',Path(__file__).resolve().parents[1]/'examples/kenn_verify_commit.py','--pomar',cli,'--repo',t/'repo','--seed',t/'seed','--pins',t/'pins','--key',t/'pk','--output',out,'--','/bin/echo','DO_NOT_LOG']
  r=sp.run(args,env=dict(os.environ,POMAR_VENUE=td,POMAR_TEST_TMP_ROOT=td,CASE=case),capture_output=True)
  assert b'DO_NOT_LOG' not in r.stdout+r.stderr
  if case=='ok':
   assert r.returncode==0 and json.loads(r.stdout)['receiptSHA256']==hashlib.sha256(out.read_bytes()).hexdigest(),r
  else:assert r.returncode and not r.stdout,r
  print('PASS',case, 'accepted' if case=='ok' else 'refused')
