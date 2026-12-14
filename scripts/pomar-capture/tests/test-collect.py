#!/usr/bin/env python3
import os, pathlib, subprocess, tempfile
script = pathlib.Path('scripts/pomar-capture/collect.sh').resolve()
for mode in ('packet', 'stage'):
 for case in ('good', 'corrupt', 'missing'):
  with tempfile.TemporaryDirectory(prefix='capture-collect-') as temp:
   root = pathlib.Path(temp) / 'root'; job = root/'jobs/job'; stage = root/'tmp/stage'; dest = root/'jobs/dest'; fake = root/'bin'
   for p in (job/'packet', stage/'data/manager', stage/'data/attempts/warmup', stage/'data/attempts/hello-1', dest, fake): p.mkdir(parents=True)
   (root/'config').write_text('')
   (job/'packet/EXIT.txt').write_text('3\n')
   with (job/'packet/SHA256SUMS').open('w') as f: subprocess.run(['shasum','-a','256','./EXIT.txt'],cwd=job/'packet',stdout=f,check=True)
   scans=['POST-PS.txt','POST-PS.err','POST-PS.exit','POST-LSOF.txt','POST-LSOF.err','POST-LSOF.exit']
   for n in scans: (job/n).write_text('fixture\n')
   with (job/'POST-SCAN.sha256').open('w') as f: subprocess.run(['shasum','-a','256',*scans],cwd=job,stdout=f,check=True)
   for n in ('DT.exit','DT.log','STAGE.txt'): (job/n).write_text('fixture\n')
   for n in ('ledger.jsonl','manager/table.json','manager/events.jsonl','attempts/warmup/status.json','attempts/hello-1/status.json'): (stage/'data'/n).write_text('{}\n')
   if case == 'missing': (job/'POST-SCAN.sha256' if mode == 'packet' else stage/'data/manager/table.json').unlink()
   ssh = fake/'ssh'; ssh.write_text('''#!/usr/bin/env python3
import os, subprocess, sys
p = subprocess.run(['/bin/bash','-c',sys.argv[-1]],stdout=subprocess.PIPE,stderr=subprocess.PIPE)
out=p.stdout
if os.environ.get('CORRUPT')=='1' and sys.argv[-1].endswith('.tar'): out+=b'corrupt'
sys.stdout.buffer.write(out); sys.stderr.buffer.write(p.stderr); sys.exit(p.returncode)
'''); ssh.chmod(0o755)
   env=dict(os.environ,ZEO_ROOT=str(root),PATH=str(fake)+':'+os.environ['PATH'],CORRUPT='1' if case=='corrupt' else '0')
   args=[str(script),mode,str(dest),str(root/'config'),'fixture',str(root),'stage','job']
   p=subprocess.run(args,env=env,capture_output=True)
   assert (p.returncode==0)==(case=='good'), (mode,case,p.stdout,p.stderr)
   assert job.exists() and stage.exists()
   if case=='good':
    assert (dest/('COLLECT-'+mode)/'VERIFY.json').exists()
    assert subprocess.run(args,env=env,capture_output=True).returncode==73
   else: assert not (dest/('COLLECT-'+mode)/'VERIFY.json').exists()
print('PASS capture collection fixtures')
