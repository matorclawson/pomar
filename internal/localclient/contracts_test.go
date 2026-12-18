package localclient

import (
	"bytes"
	"context"
	"encoding/json"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
)

// TestContractDial runs contracts/v1/local/dial.json.
func TestContractDial(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/local/dial.json")
	if err != nil {
		t.Fatal(err)
	}
	var contract struct {
		About string
		Cases []struct {
			Name   string
			Parent struct {
				Mode string
				Link bool
			}
			Socket struct {
				Kind, Mode string
				Listening  bool
			}
			UID  string
			Want string
		}
	}
	d := json.NewDecoder(bytes.NewReader(raw))
	d.DisallowUnknownFields()
	if err := d.Decode(&contract); err != nil {
		t.Fatal(err)
	}
	if len(contract.Cases) == 0 {
		t.Fatal("no cases")
	}
	mode := func(t *testing.T, s string) os.FileMode {
		t.Helper()
		m, err := strconv.ParseUint(s, 8, 32)
		if err != nil {
			t.Fatal(err)
		}
		return os.FileMode(m)
	}
	rule := func(err error) string {
		switch {
		case err == nil:
			return "ok"
		case strings.Contains(err.Error(), "socket custody unavailable"):
			return "custody_unavailable"
		case strings.Contains(err.Error(), "ownership or privacy refused"):
			return "ownership_or_privacy"
		case strings.Contains(err.Error(), "connection failed"):
			return "connect_failed"
		}
		return "unnamed: " + err.Error()
	}
	for _, c := range contract.Cases {
		t.Run(c.Name, func(t *testing.T) {
			// short, so the socket's path fits its limit
			root, err := os.MkdirTemp("", "lc")
			if err != nil {
				t.Fatal(err)
			}
			root, _ = filepath.EvalSymlinks(root)
			t.Cleanup(func() { os.RemoveAll(root) })
			dir := filepath.Join(root, "d")
			if err := os.Mkdir(dir, 0o700); err != nil {
				t.Fatal(err)
			}
			path := filepath.Join(dir, "s")
			target := path
			if c.Socket.Kind == "link" {
				target = filepath.Join(dir, "t")
			}
			switch c.Socket.Kind {
			case "socket", "link":
				l, err := net.Listen("unix", target)
				if err != nil {
					t.Fatal(err)
				}
				if err := os.Chmod(target, mode(t, c.Socket.Mode)); err != nil {
					t.Fatal(err)
				}
				if c.Socket.Listening {
					t.Cleanup(func() { l.Close() })
				} else {
					l.(*net.UnixListener).SetUnlinkOnClose(false)
					l.Close()
				}
				if c.Socket.Kind == "link" {
					if err := os.Symlink(target, path); err != nil {
						t.Fatal(err)
					}
				}
			case "file":
				if err := os.WriteFile(path, nil, mode(t, c.Socket.Mode)); err != nil {
					t.Fatal(err)
				}
			case "missing":
			default:
				t.Fatalf("no socket kind %q", c.Socket.Kind)
			}
			if err := os.Chmod(dir, mode(t, c.Parent.Mode)); err != nil {
				t.Fatal(err)
			}
			if c.Parent.Link {
				linked := filepath.Join(root, "l")
				if err := os.Symlink(dir, linked); err != nil {
					t.Fatal(err)
				}
				path = filepath.Join(linked, "s")
			}
			uid := os.Geteuid()
			switch c.UID {
			case "self":
			case "other":
				uid++
			default:
				t.Fatalf("no user %q", c.UID)
			}
			conn, err := Dial(context.Background(), path, uid)
			if conn != nil {
				conn.Close()
			}
			if got := rule(err); got != c.Want {
				t.Errorf("got %s (%v), want %s", got, err, c.Want)
			}
		})
	}
}
