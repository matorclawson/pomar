#!/usr/bin/env python3
"""Ensure invalid capture inputs are refused before starting the host lock."""
import os, pathlib, subprocess, tempfile
script=pathlib.Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory(prefix='capture-entry-') as directory:
 root=pathlib.Path(directory);stage=root/'tmp'/'stage';job=root/'jobs'/'job';go=root/'go';stage.mkdir(parents=True);job.mkdir(parents=True);go.mkdir()
 dt=root/'fake-dt'; marker=root/'started';dt.write_text('#!/bin/sh\ntouch "'+str(marker)+'"\n');dt.chmod(0o700)
 env=os.environ.copy();env['ZEO_ROOT']=str(root)
 def run(args):return subprocess.run(args,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=10)
 for head,ref in [('bad','refs/heads/main'),('a'*40,'--upload-pack=bad')]:
  p=run(['bash',str(script/'run.sh'),str(root),str(stage),str(job),str(dt),'host:arm64',head,ref,str(go)])
  assert p.returncode!=0 and not marker.exists()
  p=run(['bash',str(script/'host.sh'),str(stage),str(job),'host:arm64',head,ref,str(go)])
  assert p.returncode!=0 and not (stage/'packet').exists()
 link=root/'tmp'/'link';link.symlink_to(stage,target_is_directory=True)
 p=run(['bash',str(script/'run.sh'),str(root),str(link),str(job),str(dt),'host:arm64','a'*40,'refs/heads/main',str(go)])
 assert p.returncode!=0 and not marker.exists()
 print('PASS capture entry refusals')
