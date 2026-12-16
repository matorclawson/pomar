//go:build darwin

package serviceupgrade

import (
	"context"
	"fmt"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
)

func TestReadBuildPeerUsesCheckedConnection(t *testing.T) {
	root, err := os.MkdirTemp(os.TempDir(), "bp-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	root, err = filepath.EvalSymlinks(root)
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(root, "s")
	ln, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	if err := os.Chmod(path, 0600); err != nil {
		t.Fatal(err)
	}
	sha := strings.Repeat("a", 40)
	var requests atomic.Int32
	srv := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests.Add(1)
		if r.Method != "GET" || r.URL.Path != "/v1/build" {
			http.NotFound(w, r)
			return
		}
		fmt.Fprintf(w, `{"schema":"pomar.manager-build/v1","version":"v1.2.3","source":"%s"}`, sha)
	})}
	go srv.Serve(ln)
	defer srv.Close()
	if err := readBuildPeer(context.Background(), path, os.Geteuid(), os.Getpid(), "v1.2.3", sha); err != nil {
		t.Fatal(err)
	}
	if readBuildPeer(context.Background(), path, os.Geteuid(), os.Getpid()+1, "v1.2.3", sha) == nil {
		t.Fatal("wrong peer accepted")
	}
	if got := requests.Load(); got != 1 {
		t.Fatalf("wrong PID reached HTTP handler: %d requests", got)
	}
	if readBuildPeer(context.Background(), path, os.Geteuid()+1, os.Getpid(), "v1.2.3", sha) == nil {
		t.Fatal("wrong peer UID accepted")
	}
	if got := requests.Load(); got != 1 {
		t.Fatalf("wrong UID reached HTTP handler: %d requests", got)
	}
	if readBuildPeer(context.Background(), path, os.Geteuid(), os.Getpid(), "v1.2.4", sha) == nil {
		t.Fatal("wrong version accepted")
	}
}
