package sessiond

import (
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

// Force the durable reader behind while a separate viewer drains the actual
// PTY stream. Compare the entire durable log to the viewer, including ONLCR
// output, after verifying that recovery observed a real gap.
func TestLogForcedGapMatchesViewer(t *testing.T) {
	if os.Getenv("POMAR_SLOW_TESTS") == "" {
		t.Skip("set POMAR_SLOW_TESTS=1: exercises a forced gap and multi-megabyte live PTY")
	}
	r := root(t)
	start := filepath.Join(r, "diag-start")
	ready := filepath.Join(r, "diag-ready")
	proceed := filepath.Join(r, "diag-proceed")
	entered := make(chan struct{})
	release := make(chan struct{})
	var blockOnce, releaseOnce sync.Once
	unblock := func() { releaseOnce.Do(func() { close(release) }) }
	defer func() {
		unblock()
		_ = os.WriteFile(start, []byte("go"), 0600)
		_ = os.WriteFile(proceed, []byte("go"), 0600)
	}()
	t.Cleanup(func() { unblock(); logAppendHook = nil })
	logAppendHook = func(_ uint64, b []byte) {
		if len(b) > 0 {
			blockOnce.Do(func() { close(entered); <-release })
		}
	}
	s, c := serve(t, r)
	script := `while [ ! -f "$POMAR_GAP_START" ]; do sleep .02; done; stty opost onlcr || exit 1; block=$(printf '%01024d' 0); i=0; while [ "$i" -lt 600 ]; do printf %s "$block"; sleep .003; i=$((i+1)); done; printf ready > "$POMAR_GAP_READY"; while [ ! -f "$POMAR_GAP_PROCEED" ]; do sleep .02; done; seq 1 600000; printf END`
	req := shell("op-forced-viewer", "forcedviewer", script)
	req.Env = append(req.Env, "POMAR_GAP_START="+start, "POMAR_GAP_READY="+ready, "POMAR_GAP_PROCEED="+proceed)
	var made Created
	if err := c.Do("POST", "/v1/sessions", req, &made); err != nil {
		t.Fatal(err)
	}
	term, ok := s.host.Session(made.ID)
	if !ok {
		t.Fatal("session unavailable")
	}
	viewer, snap, err := term.AttachHidden("diagnostic-viewer")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(viewer.Detach)
	if snap.From != 0 || snap.To != 0 || len(snap.Data) != 0 {
		t.Fatalf("viewer did not attach before output: %+v", snap)
	}
	type observed struct {
		data []byte
		err  error
	}
	done := make(chan observed, 1)
	go func() {
		data := make([]byte, 0, 8<<20)
		next := snap.To
		for {
			select {
			case e, ok := <-viewer.Events():
				if !ok {
					if viewer.Behind() {
						done <- observed{nil, fmt.Errorf("independent viewer fell behind")}
					} else {
						done <- observed{data, nil}
					}
					return
				}
				if e.Offset != next {
					done <- observed{nil, fmt.Errorf("viewer offset=%d expected=%d", e.Offset, next)}
					return
				}
				data = append(data, e.Data...)
				next += uint64(len(e.Data))
			case <-viewer.Signals():
				if viewer.Behind() {
					done <- observed{nil, fmt.Errorf("independent viewer fell behind")}
					return
				}
			}
		}
	}()
	if err := os.WriteFile(start, []byte("go"), 0600); err != nil {
		t.Fatal(err)
	}
	select {
	case <-entered:
	case <-time.After(10 * time.Second):
		t.Fatal("log reader did not enter")
	}
	for deadline := time.Now().Add(45 * time.Second); ; time.Sleep(30 * time.Millisecond) {
		if _, err := os.Stat(ready); err == nil {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("producer did not reach barrier")
		}
	}
	unblock()
	var gaps int
	for deadline := time.Now().Add(15 * time.Second); ; time.Sleep(30 * time.Millisecond) {
		journal, err := os.ReadFile(filepath.Join(r, journalName))
		if err != nil {
			t.Fatal(err)
		}
		gaps = strings.Count(string(journal), `"action":"log-gap"`)
		if gaps > 0 && len(fullLog(t, c, "forcedviewer")) >= 600*1024 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("gap or first phase not recovered, gaps=%d", gaps)
		}
	}
	if err := os.WriteFile(proceed, []byte("go"), 0600); err != nil {
		t.Fatal(err)
	}
	var got observed
	select {
	case got = <-done:
	case <-time.After(60 * time.Second):
		t.Fatal("independent viewer did not finish")
	}
	if got.err != nil {
		t.Fatal(got.err)
	}
	var logged []byte
	for deadline := time.Now().Add(10 * time.Second); ; time.Sleep(30 * time.Millisecond) {
		logged = fullLog(t, c, "forcedviewer")
		if strings.HasSuffix(string(logged), "600000\r\nEND") {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("log did not drain")
		}
	}
	if string(logged) != string(got.data) {
		t.Fatalf("durable log differs from viewer: log=%d viewer=%d", len(logged), len(got.data))
	}
	var want strings.Builder
	want.WriteString(strings.Repeat("0", 600*1024))
	for n := 1; n <= 600000; n++ {
		want.WriteString(strconv.Itoa(n))
		want.WriteByte('\n')
	}
	want.WriteString("END")
	if strings.ReplaceAll(string(got.data), "\r", "") != want.String() {
		t.Fatal("PTY stream did not contain the complete expected workload")
	}
	t.Logf("forced gaps=%d; viewer and durable log match %d bytes", gaps, len(logged))
}
