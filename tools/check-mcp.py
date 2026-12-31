"""Exercise the stdio server with an isolated test venue and a dummy auth value."""
from pathlib import Path
import json,os,subprocess,sys,tempfile
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"sdk/python"))
from pomar import MCP,Pomar,PomarError

def require(ok):
    if not ok:
        raise RuntimeError("MCP test invariant")

from gate_parent import validate
validate(os.environ["POMAR_TEST_TMP_ROOT"])
with tempfile.TemporaryDirectory(dir=os.environ["POMAR_TEST_TMP_ROOT"]) as td:
    v=Path(td)/"v"
    p=Pomar(sys.argv[1],td)
    p.env.update(POMAR_VENUE=str(v),POMAR_MCP_AUTH_KEYS="GEMINI_API_KEY",GEMINI_API_KEY="offline-canary")
    p.call("venue","init")
    with MCP(p) as m:
        tools=m.request("tools/list",{})["tools"]
        require(len(tools)==22 and all(t["inputSchema"]["additionalProperties"] is False for t in tools))
        for params in [dict(env="GEMINI_API_KEY=raw"), dict(env="PATH"),dict(dir=td),dict(secret="x")]:
            try:
                m.call("cred_put",id="demo",agent="agy",**params)
            except PomarError:
                continue
            raise RuntimeError("unexpected credential acceptance")
        record=m.call("cred_put",id="demo",agent="agy",env="GEMINI_API_KEY")
        require(m.call("cred_ls")==[record] and "offline-canary" not in json.dumps(record))
        m.call("cred_rm",id="demo")
        require(m.call("cred_ls")==[])
        require(m.call("venue_status")["unaccounted"]==0)
        try:
            m.call("turn_incident",turn="t-1",venue_id="v-1",seat="demo",incarnation="i-1")
        except PomarError:
            pass
        else:
            raise RuntimeError("incident served without a daemon")
        try:
            m.call("turn_incidents",venue_id="v-1",limit=2)
        except PomarError:
            pass
        else:
            raise RuntimeError("incidents listed without a daemon")
        for limit in (0, 257):
            m.write({"jsonrpc":"2.0","id":"page","method":"tools/call","params":{
                "name":"pomar_turn_incidents","arguments":{"venue_id":"v-1","limit":limit}}})
            require(json.loads(m.child.stdout.readline())["error"]["code"] == -32602)
        print("PASS MCP handshake, 22 tools, auth restrictions, metadata and cleanup")

# Fresh policy, persisted across processes. These checks need no VM.
with tempfile.TemporaryDirectory(dir=os.environ["POMAR_TEST_TMP_ROOT"]) as td:
    p = Pomar(sys.argv[1], td)
    p.env["POMAR_VENUE"] = str(Path(td) / "v")
    p.call("venue", "init", "--rpc-only")
    require(p.call("venue", "status")["rpc_only"] is True)
    require(p.call("help", "-json")["rpc_only"]["init"] == "--rpc-only")
    for args in (("session","state","demo"), ("session","send","demo"), ("session","paste","demo"),
                 ("session","screen","demo"), ("session","scrollback","demo"), ("seat","attach","demo"),
                 ("seat","live","-actor","rust-seat"), ("seat","trial","-actor","rust-seat")):
        r = subprocess.run([p.binary, *args], input=b"", env=p.env, capture_output=True, timeout=10)
        require(r.returncode != 0 and b"RPC-only venue" in r.stderr)
    with MCP(p) as m:
        listing = {t["name"]: t["inputSchema"] for t in m.request("tools/list", {})["tools"]}
        require(len(listing) == 20 and "pomar_rpc_call" in listing)
        require(not set(listing).intersection(("pomar_session_send","pomar_session_state")))
        for op in ("seat_up","seat_rotate_cred","seat_switch"):
            require(listing["pomar_"+op]["properties"]["mode"]["enum"] == ["rpc"])
        for bad in (0, -1, 120001, True):
            try:
                m.call("rpc_call", name="demo", incarnation="i-stale", timeout_ms=bad,
                       request={"jsonrpc":"2.0","id":1,"method":"test"})
            except PomarError:
                continue
            raise RuntimeError("accepted invalid RPC timeout")
    print("PASS RPC-only discovery, CLI policy and rejected invalid calls")
    # Hold stdin open without supplying a line. The CLI deadline covers this wait too.
    with subprocess.Popen([p.binary, "session", "rpc-call", "demo", "--incarnation", "i-test",
                           "--timeout-ms", "50"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, env=p.env) as child:
        try:
            require(child.wait(timeout=5) != 0 and b"deadline" in child.stderr.read())
        finally:
            if child.poll() is None:
                child.kill()
    print("PASS CLI deadline with blocked input")

# Exercise both new tools on synthetic rows in fresh private venues.
subprocess.run([sys.executable, "-B", str(Path(__file__).with_name("check-recovery.py")),
                sys.argv[1]], check=True)
