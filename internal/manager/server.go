package manager

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"time"

	"github.com/rodriveracom/pomar/internal/capacity"
)

// SocketPath is where the manager listens, inside its ledgered directory.
func SocketPath(root string) string { return filepath.Join(root, managerDir, "manager.sock") }

// StartRequest is the body of POST /v1/attempts.
type StartRequest struct {
	ID      string   `json:"id"`
	Command []string `json:"command"`
	Source  *Source  `json:"source,omitempty"`
	Inputs  []Input  `json:"inputs,omitempty"`
	// Class names the job class; empty is the manager's default.
	Class string `json:"class,omitempty"`
	// Outputs names the files the command leaves at /pomar/outputs/NAME, to
	// be copied into the record when it exits. They need a source.
	Outputs []string `json:"outputs,omitempty"`
}

// Serve listens on the Unix socket until ctx ends: the owner's socket with every
// route, and, when configured, the stream's control socket with the stream's
// routes only. A stale socket left by a dead manager is replaced; the lock taken
// in Open guarantees it is stale.
func (m *Manager) Serve(ctx context.Context) error {
	ln, err := listen(SocketPath(m.cfg.Venue.Root()), 0o600)
	if err != nil {
		return err
	}
	servers := []*http.Server{{Handler: m.mux(true), ConnContext: connContext(true)}}
	listeners := []net.Listener{ln}
	if m.cfg.CtlSocket != "" {
		if err := checkCtlDir(filepath.Dir(m.cfg.CtlSocket)); err != nil {
			ln.Close()
			return err
		}
		cl, err := listen(m.cfg.CtlSocket, 0o660)
		if err != nil {
			ln.Close()
			return err
		}
		servers = append(servers, &http.Server{Handler: m.mux(false), ConnContext: connContext(false)})
		listeners = append(listeners, cl)
	}
	go func() {
		<-ctx.Done()
		for _, s := range servers {
			s.Close()
		}
	}()
	errs := make(chan error, len(servers))
	for i := range servers {
		go func(s *http.Server, l net.Listener) { errs <- s.Serve(l) }(servers[i], listeners[i])
	}
	// The first server to stop stops the others; ctx ending stops them all.
	err = <-errs
	for _, s := range servers {
		s.Close()
	}
	for range servers[1:] {
		<-errs
	}
	if errors.Is(err, http.ErrServerClosed) {
		return nil
	}
	return err
}

// listen replaces a stale socket at path, listens, and sets its mode.
func listen(path string, mode fs.FileMode) (net.Listener, error) {
	if fi, err := os.Lstat(path); err == nil {
		if fi.Mode()&fs.ModeSocket == 0 {
			return nil, fmt.Errorf("manager: %s exists and is not a socket", path)
		}
		if err := os.Remove(path); err != nil {
			return nil, err
		}
	}
	ln, err := net.Listen("unix", path)
	if err != nil {
		return nil, err
	}
	if err := os.Chmod(path, mode); err != nil {
		ln.Close()
		return nil, err
	}
	return ln, nil
}

// checkCtlDir refuses a control-socket directory that others can enter: the
// socket's reach is its directory's owner and group, and nobody else.
func checkCtlDir(dir string) error {
	fi, err := os.Stat(dir)
	if err != nil {
		return fmt.Errorf("manager: control socket directory: %w", err)
	}
	if !fi.IsDir() {
		return fmt.Errorf("manager: control socket directory %s is not a directory", dir)
	}
	if fi.Mode().Perm()&0o007 != 0 {
		return fmt.Errorf("manager: control socket directory %s is open to others (mode %o); want 0750", dir, fi.Mode().Perm())
	}
	return nil
}

// mux serves the API. The owner's socket gets every route (full); the stream's
// control socket gets start, stop and reads, and never a route that removes a
// record, evicts a cache or changes configuration (DESIGN-02 approach A).
func (m *Manager) mux(full bool) *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /v1/attempts", func(w http.ResponseWriter, r *http.Request) {
		// Only the attempts of classes the caller may use.
		c := callerOf(r)
		list := []Entry{}
		for _, e := range m.List() {
			if m.mayUse(c, e.claimClass().Name) {
				list = append(list, e)
			}
		}
		reply(w, http.StatusOK, list)
	})
	// One attempt: a read, on both sockets, so a client need not page the list.
	mux.HandleFunc("GET /v1/attempts/{id}", m.attemptGuard(func(w http.ResponseWriter, r *http.Request) {
		id := r.PathValue("id")
		if !validID.MatchString(id) {
			reply(w, http.StatusBadRequest, map[string]string{"error": "invalid attempt id"})
			return
		}
		e, ok := m.Get(id)
		if !ok {
			reply(w, http.StatusNotFound, map[string]string{"error": "no attempt " + id})
			return
		}
		e.Progress = m.progressOf(e, time.Now())
		reply(w, http.StatusOK, e)
	}))
	mux.HandleFunc("POST /v1/attempts", func(w http.ResponseWriter, r *http.Request) {
		var req StartRequest
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			reply(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
			return
		}
		// The class is authorised before anything else: before the source is
		// fetched or capacity claimed.
		c := callerOf(r)
		name := req.Class
		if name == "" {
			name = m.cfg.Classes[0].Class.Name
		}
		if !m.mayUse(c, name) {
			m.event("start-refused", req.ID, 0, ReasonClassNotAllowed+": "+name)
			refuseClass(w, c, name)
			return
		}
		var by *uint32
		if c.known {
			uid := c.uid
			by = &uid
		}
		e, err := m.startBy(by, req.Class, req.ID, req.Command, req.Source, req.Outputs, req.Inputs...)
		if errors.Is(err, ErrExists) {
			reply(w, http.StatusConflict, map[string]string{"error": err.Error()})
			return
		}
		var ref *capacity.Refusal
		if errors.As(err, &ref) {
			reply(w, http.StatusServiceUnavailable, map[string]any{"error": err.Error(), "reason": ref.Reason, "failures": ref.Failures})
			return
		}
		if err != nil {
			reply(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
			return
		}
		reply(w, http.StatusCreated, e)
	})
	mux.HandleFunc("POST /v1/attempts/{id}/stop", m.attemptGuard(func(w http.ResponseWriter, r *http.Request) {
		e, err := m.Stop(r.PathValue("id"))
		if err != nil {
			reply(w, http.StatusConflict, map[string]string{"error": err.Error()})
			return
		}
		reply(w, http.StatusOK, e)
	}))
	if full {
		mux.HandleFunc("DELETE /v1/attempts/{id}", func(w http.ResponseWriter, r *http.Request) {
			if err := m.Remove(r.PathValue("id")); err != nil {
				reply(w, http.StatusConflict, map[string]string{"error": err.Error()})
				return
			}
			w.WriteHeader(http.StatusNoContent)
		})
	}
	m.resultRoutes(mux)  // reads: on both sockets
	m.closureRoutes(mux) // authorized evidence read, never an imported signing request
	m.outputRoutes(mux)  // reads: on both sockets
	m.pinsRoutes(mux)    // reads: on both sockets
	m.logRoutes(mux)     // reads: on both sockets
	mux.HandleFunc("GET /v1/vm-orphans", m.hostWide(func(w http.ResponseWriter, r *http.Request) {
		reply(w, http.StatusOK, m.VMOrphans())
	}))
	mux.HandleFunc("GET /v1/reconcile", m.hostWide(func(w http.ResponseWriter, r *http.Request) {
		reply(w, http.StatusOK, m.Report())
	}))
	caches := func(apply bool) http.HandlerFunc {
		return func(w http.ResponseWriter, r *http.Request) {
			rep, err := m.Caches(apply)
			if err != nil {
				reply(w, http.StatusInternalServerError, map[string]string{"error": err.Error()})
				return
			}
			reply(w, http.StatusOK, rep)
		}
	}
	mux.HandleFunc("GET /v1/caches", m.hostWide(caches(false)))
	if full {
		// A claim made by the running manager, not a signed attestation.
		// The owner must independently bind this socket to the service process.
		mux.HandleFunc("GET /v1/build", func(w http.ResponseWriter, r *http.Request) {
			reply(w, http.StatusOK, map[string]string{"schema": "pomar.manager-build/v1", "version": m.cfg.BuildVersion, "source": m.cfg.BuildSource})
		})
		mux.HandleFunc("POST /v1/caches/evict", caches(true))
		// The drain: the owner's alone, like every route that changes what
		// the manager will do. The control socket can read it in capacity.
		mux.HandleFunc("POST /v1/drain", func(w http.ResponseWriter, r *http.Request) {
			var req struct {
				Drain *bool `json:"drain"`
			}
			if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.Drain == nil {
				reply(w, http.StatusBadRequest, map[string]string{"error": `want {"drain": true} or {"drain": false}`})
				return
			}
			c, err := m.Drain(*req.Drain)
			if err != nil {
				reply(w, http.StatusInternalServerError, map[string]string{"error": err.Error()})
				return
			}
			reply(w, http.StatusOK, c)
		})
	}
	mux.HandleFunc("GET /v1/capacity", func(w http.ResponseWriter, r *http.Request) {
		c, err := m.Capacity()
		if err != nil {
			reply(w, http.StatusInternalServerError, map[string]string{"error": err.Error()})
			return
		}
		// Only the classes the caller may use.
		cl := callerOf(r)
		var classes []capacity.Class
		for _, k := range c.Classes {
			if m.mayUse(cl, k.Name) {
				classes = append(classes, k)
			}
		}
		c.Classes = classes
		var current []ClassCapacity
		for _, k := range c.Current {
			if m.mayUse(cl, k.Name) {
				current = append(current, k)
			}
		}
		c.Current = current
		// Aggregate reserved/free is host-wide, like live, but demand and class
		// failures must be taken from an authorised configured class.
		if len(current) > 0 {
			c.Allocation = current[0].Allocation
		} else {
			c.Allocation.Demand = capacity.Resources{}
			c.Allocation.Failures = nil
			c.Allocation.FitsCurrent = 0
		}
		reply(w, http.StatusOK, c)
	})
	return mux
}

func reply(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	json.NewEncoder(w).Encode(v)
}

// Client talks to a manager over its socket.
type Client struct{ http *http.Client }

// NewClient returns a client for the manager of the data root.
func NewClient(root string) *Client { return NewSocketClient(SocketPath(root)) }

// NewSocketClient talks to a manager over the socket at sock: the stream uses
// it for the permanent manager's control socket.
func NewSocketClient(sock string) *Client {
	return &Client{http: &http.Client{Transport: &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			return (&net.Dialer{}).DialContext(ctx, "unix", sock)
		},
	}}}
}

// CallBound bounds every control call Do makes, reply included, so a
// manager that accepts a connection and never answers can't hold a caller
// forever.
const CallBound = 60 * time.Second

// BulkCallBound bounds a call that streams a whole log or output (up to
// MaxOutputsBytes or maxLogRead), too generous a transfer for CallBound: a
// manager that stops answering mid-stream still can't hold the caller
// forever, just for longer than an ordinary control call gets.
const BulkCallBound = 10 * time.Minute

// ErrNoReply is a request that may have reached the manager, whose reply
// never came: its effect is unknown. A caller looks the effect up by the
// request's own ID, and never sends a fresh one in its place.
var ErrNoReply = errors.New("the manager didn't reply; the request's effect is unknown")

// Do sends a request, bounded by CallBound, and decodes a JSON reply into
// out (if non-nil).
func (c *Client) Do(method, path string, body, out any) error {
	ctx, cancel := context.WithTimeout(context.Background(), CallBound)
	defer cancel()
	return c.DoContext(ctx, method, path, body, out)
}

// DoContext is Do bounded by ctx instead.
func (c *Client) DoContext(ctx context.Context, method, path string, body, out any) error {
	var req *http.Request
	var err error
	if body != nil {
		b, _ := json.Marshal(body)
		req, err = http.NewRequestWithContext(ctx, method, "http://manager"+path, bytes.NewReader(b))
		if err == nil {
			req.Header.Set("Content-Type", "application/json")
		}
	} else {
		req, err = http.NewRequestWithContext(ctx, method, "http://manager"+path, nil)
	}
	if err != nil {
		return err
	}
	resp, err := c.http.Do(req)
	if err != nil {
		var op *net.OpError
		if errors.As(err, &op) && op.Op == "dial" {
			return fmt.Errorf("manager not reachable: %w", err) // nothing was sent
		}
		return fmt.Errorf("%w: %w", ErrNoReply, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode >= 300 {
		var e map[string]string
		json.NewDecoder(resp.Body).Decode(&e)
		return fmt.Errorf("manager: %s: %s", resp.Status, e["error"])
	}
	if out != nil && resp.StatusCode != http.StatusNoContent {
		return json.NewDecoder(resp.Body).Decode(out)
	}
	return nil
}

// raw GETs path and returns the reply's bytes unchanged, for documents whose
// exact bytes matter. Bounded by CallBound: every caller today fetches a
// small, already-bounded document (a result or pins record), not a bulk
// transfer; rawBulk is for those.
func (c *Client) raw(path string) ([]byte, error) {
	return c.rawBound(path, CallBound)
}

// rawBulk is raw, bounded by BulkCallBound instead, for a call that streams
// a whole log or output.
func (c *Client) rawBulk(path string) ([]byte, error) {
	return c.rawBound(path, BulkCallBound)
}

func (c *Client) rawBound(path string, bound time.Duration) ([]byte, error) {
	ctx, cancel := context.WithTimeout(context.Background(), bound)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, "GET", "http://manager"+path, nil)
	if err != nil {
		return nil, err
	}
	resp, err := c.http.Do(req)
	if err != nil {
		return nil, fmt.Errorf("manager not reachable: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		var e map[string]string
		json.NewDecoder(resp.Body).Decode(&e)
		return nil, fmt.Errorf("manager: %s: %s", resp.Status, e["error"])
	}
	return io.ReadAll(resp.Body)
}
