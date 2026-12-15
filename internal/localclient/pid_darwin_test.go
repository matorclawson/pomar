//go:build darwin

package localclient

import (
	"context"
	"net"
	"os"
	"path/filepath"
	"testing"
)

func TestDialPIDChecksKernelPeer(t *testing.T) {
	root, err := os.MkdirTemp(os.TempDir(), "lp-")
	if err != nil {
		t.Fatal(err)
	}
	root, err = filepath.EvalSymlinks(root)
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	path := filepath.Join(root, "socket")
	ln, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	if err := os.Chmod(path, 0600); err != nil {
		t.Fatal(err)
	}
	c, err := DialPID(context.Background(), path, os.Geteuid(), os.Getpid())
	if err != nil {
		t.Fatal(err)
	}
	c.Close()
	if c, err := DialPID(context.Background(), path, os.Geteuid(), os.Getpid()+1); err == nil {
		c.Close()
		t.Fatal("wrong peer PID accepted")
	}
	if c, err := DialPID(context.Background(), path, os.Geteuid(), 1); err == nil {
		c.Close()
		t.Fatal("invalid expected PID accepted")
	}
	if c, err := DialPID(context.Background(), path, os.Geteuid()+1, os.Getpid()); err == nil {
		c.Close()
		t.Fatal("wrong owner accepted")
	}
}
