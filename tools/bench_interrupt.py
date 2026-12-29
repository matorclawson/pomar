"""Exercise only a newly spawned benchmark daemon, never a PID supplied by a caller."""
import json, os, re, subprocess, time
from bench_guard import check

def interrupted(v, seat, prompt, seats, log, baseline):
    # The dedicated synthetic agent answers this prompt with one nonterminal marker.
    with prompt.open("x") as f:
        f.write('{"jsonrpc":"2.0","id":1,"method":"session/prompt","params":{"prompt":"holdProbe"}}\n')
    record=v.json('turn','start',seat,'--input',str(prompt))
    t,i=record['turn_id'],record['incarnation']
    check(re.fullmatch('t-[a-f0-9]{16}',t) and re.fullmatch('i-[a-f0-9]{16}',i)
          and record['seat']==seat, "scope mismatch")
    journal=v.root/'retained'/seat/i/(t+'.ndjson')
    until=time.monotonic()+10
    while True:
        check(time.monotonic()<until,"no inbound marker")
        with os.fdopen(os.open(journal,os.O_RDONLY|os.O_NOFOLLOW),'rb') as f:
            data=f.read(16385)
        check(len(data)<=16384,"probe too large")
        rows=[json.loads(line) for line in data.split(b'\n')[:-1]]
        if any(r['turn_id']==t and r['direction']=='in' and
               r['data'].get('method')=='probe/holding' for r in rows):
            break
        time.sleep(.02)
    def bound():
        row=v.json('turn','status',t)
        check((row['turn_id'],row['incarnation'],row['seat'])==(t,i,seat),"wrong turn")
        return row
    check(bound()['status']=='running',"turn already ended")
    status=v.json('daemon','status')
    check(status['active_turns']==1 and v.daemon.poll() is None and
          status['pid']==v.daemon.pid,"not owned daemon")
    v.kill()
    status=v.serve(seats,log)
    check(status['pid']==v.daemon.pid and status['incident_coverage']=='incomplete'
          and status['active_turns']==0,"unexpected recovery")
    recovered=bound()
    check(recovered['reason']=='daemon_restart' and recovered['status']=='failed',
          "unexpected lifecycle status")
    # The pinned daemon only retains ended incidents. Reject a transport error as proof.
    res=subprocess.run([v.binary,'turn','incident',t,'--venue-id',baseline['venue'],
                        '--seat',seat,'--incarnation',i],env=v.env,timeout=10,capture_output=True)
    check(res.returncode>0 and not res.stdout and res.stderr.strip().split(b': ')[-1]==b'unavailable',
          "expected explicit unavailable")
    old=v.json('turn','incident',baseline['turn'],'--venue-id',baseline['venue'],
               '--seat',seat,'--incarnation',baseline['incarnation'])
    check(old==baseline,"prior incident changed")
    return dict(marker=True,active_at_kill=True,reason="daemon_restart",
                interrupted_incident="unavailable",coverage="incomplete",prior_unchanged=True)
