package sessiond

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/zeroemployeeorg/pomar/internal/localclient"
	"github.com/zeroemployeeorg/pomar/internal/seatterm"
)

// viewOf reads a session's current view by name.
func viewOf(t *testing.T, c *Client, name string) SessionView {
	t.Helper()
	var v SessionView
	if err := c.Do("GET", "/v1/sessions/"+name, nil, &v); err != nil {
		t.Fatal(err)
	}
	return v
}

// rawAttach sends an attach with exactly this query and returns the status
// and refusal it got back, without upgrading.
func rawAttach(t *testing.T, c *Client, name, query string) (int, APIError) {
	t.Helper()
	conn, err := localclient.Dial(context.Background(), filepath.Join(c.Root, SocketName), os.Geteuid())
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	fmt.Fprintf(conn, "POST /v1/sessions/%s/attach?%s HTTP/1.1\r\nHost: sessions\r\nConnection: Upgrade\r\nUpgrade: %s\r\nContent-Length: 0\r\n\r\n", name, query, seatterm.ProtocolV2)
	resp, err := http.ReadResponse(bufio.NewReader(conn), nil)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	var e APIError
	b, _ := io.ReadAll(io.LimitReader(resp.Body, 4<<10))
	json.Unmarshal(b, &e)
	return resp.StatusCode, e
}

// 1. The expected ID is the session's: attach succeeds, as it did without one.
func TestAttachExpectingTheCurrentSessionSucceeds(t *testing.T) {
	_, c := serve(t, root(t))
	if err := c.Do("POST", "/v1/sessions", shell("op-a", "work", "sleep 30"), nil); err != nil {
		t.Fatal(err)
	}
	v := viewOf(t, c, "work")
	st, err := c.AttachExpecting("work", v.ID, true, false)
	if err != nil {
		t.Fatalf("attach expecting the current ID: %v", err)
	}
	st.Close()
	// no ID: unchanged, a legacy client's request
	st, err = c.Attach("work", true, false)
	if err != nil {
		t.Fatalf("attach with no ID: %v", err)
	}
	st.Close()
}

// 2. A name that moved to another session is refused as stale, and the new
// session is never touched: no viewer, no controller, no epoch change.
func TestAttachExpectingAnEarlierSessionTouchesNothingOnTheNewOne(t *testing.T) {
	_, c := serve(t, root(t))
	if err := c.Do("POST", "/v1/sessions", shell("op-a", "work", "sleep 30"), nil); err != nil {
		t.Fatal(err)
	}
	a := viewOf(t, c, "work")
	var out OpResult
	if err := c.Do("POST", "/v1/sessions/work/stop", StopRequest{Operation: "stop-a"}, &out); err != nil {
		t.Fatal(err)
	}
	if err := c.Do("POST", "/v1/sessions", shell("op-b", "work", "sleep 30"), nil); err != nil {
		t.Fatal(err)
	}
	b := viewOf(t, c, "work")
	if b.ID == a.ID {
		t.Fatal("the new session has the old ID")
	}
	for _, view := range []bool{true, false} {
		st, err := c.AttachExpecting("work", a.ID, view, !view)
		if st != nil {
			st.Close()
			t.Fatalf("attached to a session the caller did not expect (view=%v)", view)
		}
		if kindOf(err) != KindStale {
			t.Fatalf("view=%v: %v, want stale", view, err)
		}
	}
	after := viewOf(t, c, "work")
	if after.ID != b.ID || len(after.Viewers) != 0 || after.Controller != "" || after.Epoch != b.Epoch {
		t.Fatalf("the new session was touched: before %+v after %+v", b.SessionInfo, after.SessionInfo)
	}
	// the new ID does attach
	st, err := c.AttachExpecting("work", b.ID, true, false)
	if err != nil {
		t.Fatal(err)
	}
	st.Close()
}

// 3. A stop and a new session racing an attach: every outcome is an attach to
// the expected session, a stale refusal, or a refusal of the stopped one,
// and the new session is never attached.
func TestAttachExpectingRacesAStopAndNew(t *testing.T) {
	_, c := serve(t, root(t))
	for i := 0; i < 20; i++ {
		name := fmt.Sprintf("race%d", i)
		if err := c.Do("POST", "/v1/sessions", shell(fmt.Sprintf("op-a-%d", i), name, "sleep 30"), nil); err != nil {
			t.Fatal(err)
		}
		a := viewOf(t, c, name)
		var wg sync.WaitGroup
		wg.Add(1)
		go func() {
			defer wg.Done()
			var out OpResult
			if err := c.Do("POST", "/v1/sessions/"+name+"/stop", StopRequest{Operation: fmt.Sprintf("stop-%d", i)}, &out); err != nil {
				t.Errorf("stop: %v", err)
				return
			}
			if err := c.Do("POST", "/v1/sessions", shell(fmt.Sprintf("op-b-%d", i), name, "sleep 30"), nil); err != nil {
				t.Errorf("new: %v", err)
			}
		}()
		st, err := c.AttachExpecting(name, a.ID, true, false)
		if st != nil {
			st.Close()
		}
		wg.Wait()
		if err != nil && kindOf(err) == "" {
			t.Fatalf("iteration %d: %v", i, err)
		}
		if now := viewOf(t, c, name); now.ID != a.ID && (len(now.Viewers) != 0 || now.Controller != "") {
			t.Fatalf("iteration %d: the replacement was attached: %+v", i, now.SessionInfo)
		}
		// Stop the replacement so sessions don't pile up against the service's bound.
		var out OpResult
		if err := c.Do("POST", "/v1/sessions/"+name+"/stop", StopRequest{Operation: fmt.Sprintf("stop-b-%d", i)}, &out); err != nil {
			t.Fatalf("iteration %d: stop the replacement: %v", i, err)
		}
	}
}

// 4. A malformed expected ID, empty, over-long, repeated or not an ID, is a
// usage refusal before any lookup, and the session is untouched.
func TestAttachWithAMalformedExpectedIDIsRefused(t *testing.T) {
	_, c := serve(t, root(t))
	if err := c.Do("POST", "/v1/sessions", shell("op-a", "work", "sleep 30"), nil); err != nil {
		t.Fatal(err)
	}
	v := viewOf(t, c, "work")
	long := ""
	for i := 0; i < 100; i++ {
		long += "a"
	}
	for _, q := range []string{
		"session=",
		"session=an-older-one",
		"session=" + long,
		"session=" + v.ID + "0",
		"session=" + v.ID[:idLen-1],
		"session=" + v.ID + "&session=" + v.ID,
		"session=ABCDEF0123456789ABCDEF0123456789",
	} {
		status, e := rawAttach(t, c, "work", q)
		if status != http.StatusBadRequest || e.Kind != KindUsage {
			t.Fatalf("%q: status %d kind %q, want 400 usage", q, status, e.Kind)
		}
	}
	// a well-formed ID that is simply not this session's is stale, not usage
	status, e := rawAttach(t, c, "work", "session=00000000000000000000000000000000")
	if status != http.StatusConflict || e.Kind != KindStale {
		t.Fatalf("a well-formed other ID: status %d kind %q, want 409 stale", status, e.Kind)
	}
	// a name that does not exist is not found, ID or not
	status, e = rawAttach(t, c, "nothing", "session="+v.ID)
	if status != http.StatusNotFound || e.Kind != KindNotFound {
		t.Fatalf("no such name: status %d kind %q", status, e.Kind)
	}
	after := viewOf(t, c, "work")
	if len(after.Viewers) != 0 || after.Controller != "" || after.Epoch != v.Epoch {
		t.Fatalf("the session was touched: %+v", after.SessionInfo)
	}
}

// 6. A service that does not advertise the check must not be sent an ID it
// would ignore: the client refuses as unsupported, and never attaches.
func TestAttachExpectingRefusesAServiceThatCannotEnforceIt(t *testing.T) {
	r := root(t)
	if err := PrepareRoot(r); err != nil {
		t.Fatal(err)
	}
	sock := filepath.Join(r, SocketName)
	l, err := net.Listen("unix", sock)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(sock, 0o600); err != nil {
		t.Fatal(err)
	}
	var attaches atomic.Int32
	mux := http.NewServeMux() // an earlier service: no /v1/capabilities
	mux.HandleFunc("POST /v1/sessions/{name}/attach", func(w http.ResponseWriter, r *http.Request) {
		attaches.Add(1)
		http.Error(w, "an earlier service would have attached", http.StatusInternalServerError)
	})
	srv := &http.Server{Handler: mux}
	go srv.Serve(l)
	t.Cleanup(func() { srv.Close() })
	c := NewClient(r)
	st, err := c.AttachExpecting("work", "00000000000000000000000000000000", true, false)
	if st != nil {
		st.Close()
		t.Fatal("attached through a service that cannot enforce the ID")
	}
	if kindOf(err) != KindUnsupported {
		t.Fatalf("got %v, want unsupported", err)
	}
	if n := attaches.Load(); n != 0 {
		t.Fatalf("the earlier service was sent %d attach request(s)", n)
	}
}

// countListener counts the connections a service accepts.
type countListener struct {
	net.Listener
	n atomic.Int32
}

func (l *countListener) Accept() (net.Conn, error) {
	c, err := l.Listener.Accept()
	if err == nil {
		l.n.Add(1)
	}
	return c, err
}

// The capability question and the attach go over one connection, so the
// receiver that said yes is the one that handles the attach.
func TestAttachExpectingAsksAndAttachesOnOneConnection(t *testing.T) {
	r := root(t)
	if err := PrepareRoot(r); err != nil {
		t.Fatal(err)
	}
	sock := filepath.Join(r, SocketName)
	ul, err := net.Listen("unix", sock)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(sock, 0o600); err != nil {
		t.Fatal(err)
	}
	l := &countListener{Listener: ul}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /v1/capabilities", func(w http.ResponseWriter, r *http.Request) {
		reply(w, http.StatusOK, Capabilities{AttachIdentity: true})
	})
	mux.HandleFunc("POST /v1/sessions/{name}/attach", func(w http.ResponseWriter, r *http.Request) {
		refuse(w, http.StatusConflict, KindStale, "stale on purpose")
	})
	srv := &http.Server{Handler: mux}
	go srv.Serve(l)
	t.Cleanup(func() { srv.Close() })
	st, err := NewClient(r).AttachExpecting("work", "00000000000000000000000000000000", true, false)
	if st != nil {
		st.Close()
		t.Fatal("attached")
	}
	if kindOf(err) != KindStale {
		t.Fatalf("got %v, want the receiver's stale refusal", err)
	}
	if n := l.n.Load(); n != 1 {
		t.Fatalf("%d connections: the capability answer and the attach must share one", n)
	}
}
