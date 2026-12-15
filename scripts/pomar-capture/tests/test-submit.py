#!/usr/bin/env python3
import hashlib, os, pathlib, subprocess, tempfile

script = pathlib.Path('scripts/pomar-capture/submit.sh').resolve()
with tempfile.TemporaryDirectory(prefix='capture-submit-') as temp:
    root = pathlib.Path(temp) / 'root'
    for path in ('jobs/input', 'tmp', 'bin'):
        (root / path).mkdir(parents=True)
    inp = root / 'jobs/input'
    config = root / 'config'
    config.write_text('')
    ssh = root / 'bin/ssh'
    ssh.write_text('#!/bin/bash\ncommand=${!#}\nexec /bin/bash -c "$command"\n')
    ssh.chmod(0o755)
    (inp / 'source.bundle').write_text('fixture')
    (inp / 'host.sh').write_text('fixture')
    (inp / 'run.sh').write_text('#!/bin/bash\nprintf ran > "$3/ran"\n')
    (inp / 'GO_DIR.txt').write_text(str(root / 'bin') + '\n')
    names = ('source.bundle', 'host.sh', 'run.sh', 'GO_DIR.txt')
    (inp / 'SENT.sha256').write_text(''.join(hashlib.sha256((inp / n).read_bytes()).hexdigest() + '  ' + n + '\n' for n in names))
    digest = hashlib.sha256((inp / 'SENT.sha256').read_bytes()).hexdigest()
    host = subprocess.check_output(['hostname', '-s'], text=True).strip() + ':' + subprocess.check_output(['uname', '-m'], text=True).strip()
    args = [str(script), str(inp), digest, str(config), 'fixture', str(root), 'stage', 'job', str(root / 'bin/dt'), host, 'a' * 40, 'refs/heads/test']
    env = dict(os.environ, ZEO_ROOT=str(root), PATH=str(root / 'bin') + ':' + os.environ['PATH'])
    def run(a): return subprocess.run(a, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    bad = args.copy(); bad[2] = '0' * 64
    assert run(bad).returncode != 0 and not (inp / 'SUBMISSION').exists()
    bad = args.copy(); bad[6] = 'stage;bad'
    assert run(bad).returncode != 0 and not (inp / 'SUBMISSION').exists()
    saved = (inp / 'GO_DIR.txt').read_text(); (inp / 'GO_DIR.txt').write_text('/bad\n')
    assert run(args).returncode != 0 and not (inp / 'SUBMISSION').exists()
    (inp / 'GO_DIR.txt').write_text(saved)
    result = run(args)
    assert result.returncode == 0, (result.stdout, result.stderr)
    assert (root / 'jobs/job/LAUNCHED.pid').exists()
    assert run(args).returncode == 73
    assert (inp / 'SUBMISSION/SUBMIT.exit').read_text().strip() == '0'
print('PASS capture one-shot submission fixtures')
