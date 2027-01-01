"""One scoped, read-only request per connection, matching the daemon protocol."""
import json, socket, time

def receive(s,deadline):
    buf=bytearray()
    while len(buf)<=8192:
        left=deadline-time.monotonic()
        if left<=0:raise TimeoutError()
        s.settimeout(left)
        part=s.recv(8193-len(buf))
        if not part:break
        buf.extend(part)
        if b'\n' in part:
            if buf.index(10)!=len(buf)-1:break
            return bytes(buf)
    raise ValueError("invalid incident envelope")

def direct(path,request):
    deadline=time.monotonic()+3
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(3)
        s.connect(str(path))
        s.sendall(request)
        return receive(s,deadline)

def paired(venue,scope,samples,count,timed):
    params=dict(schema='pomar.incident/v2',turn=scope[2],venue=scope[4],seat=scope[6],incarnation=scope[8])
    req=json.dumps(dict(method='turn.incident',params=params)).encode()+b'\n'
    for i in range(count):
        actions=[('incident_read',lambda:venue.run(*scope)),
                 ('incident_socket',lambda:direct(venue.root/'pomar.sock',req))]
        if i%2:actions.reverse()
        pair={k:timed(samples,k,f) for k,f in actions}
        cli=pair['incident_read'].encode()
        if cli!=pair['incident_socket'] or any(json.loads(cli).get(k)!=v for k,v in params.items()):
            raise ValueError('incident paths disagree')
