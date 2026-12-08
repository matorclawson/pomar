package main

import (
	"bytes"
	"encoding/json"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/rodriveracom/pomar/integrations/host/seatapi"
	"github.com/rodriveracom/pomar/integrations/host/seatdecl"
)

// seatHost serves the real seat routes on a host-shaped owner socket.
func seatHost(t *testing.T, mount bool) string {
	t.Helper()
	root, scratchErr := os.MkdirTemp(os.TempDir(), "seats")
	if scratchErr != nil {
		t.Fatal(scratchErr)
	}
	canonicalScratch, scratchErr := filepath.EvalSymlinks(root)
	if scratchErr != nil {
		os.RemoveAll(root)
		t.Fatal(scratchErr)
	}
	root = canonicalScratch
	t.Cleanup(func() { os.RemoveAll(root) })
	store := seatapi.Store{Root: filepath.Join(root, "seats")}
	os.Mkdir(store.Root, 0o700)
	mux := http.NewServeMux()
	if mount {
		mux.Handle("/v1/seats", store.Handler())
		mux.Handle("/v1/seats/", store.Handler())
	}
	ln, err := net.Listen("unix", filepath.Join(root, "host.sock"))
	if err != nil {
		t.Fatal(err)
	}
	os.Chmod(filepath.Join(root, "host.sock"), 0o600)
	srv := &http.Server{Handler: mux}
	go srv.Serve(ln)
	t.Cleanup(func() { srv.Close() })
	if mount {
		pin := strings.Repeat("c", 40)
		d := seatdecl.Declaration{Schema: seatdecl.Schema, Seat: "example-seat", Project: "example-seat",
			Sources: []seatdecl.Source{
				{Role: "work", Repository: "example-org/example-app", Fork: "example-fork/example-app", Branch: "main", Commit: pin, Tree: pin, Destination: "work", Writable: true},
				{Role: "records", Repository: "owner/records", Fork: "example-fork/records", Branch: "records/example-seat", Commit: pin, Tree: pin, Destination: "records", Writable: true}},
			Class: "seat-linux-arm64-v1", Resources: seatdecl.Resources{CPUs: 2, MemoryGiB: 4, DiskGiB: 16},
			Provider: seatdecl.Provider{Agent: "claude", Version: "2.1.280", Account: seatdecl.NotEstablished},
			Resume:   seatdecl.Resume{Policy: "fresh-from-sow", HandoverSOW: "x"},
			Identity: seatdecl.Identity{Role: seatdecl.NotEstablished, Forks: []string{"example-fork/example-app", "example-fork/records"},
				Push: []string{"refs/heads/example-seat/*"}, Permissions: map[string]string{"contents": "write", "metadata": "read"}}}
		raw, _ := json.Marshal(d)
		if _, err := store.Declare("example-seat", "", raw); err != nil {
			t.Fatal(err)
		}
	}
	return root
}

func TestSeatsListsTheDeclaredSeats(t *testing.T) {
	root := seatHost(t, true)
	var out, errb bytes.Buffer
	if code := seatsCmd([]string{"-root", root}, nil, false, &out, &errb); code != 0 {
		t.Fatalf("%d %s", code, errb.String())
	}
	if !strings.Contains(strings.Join(strings.Fields(out.String()), " "), "1 example-seat NOT_ESTABLISHED NOT_ESTABLISHED none recorded rev 1") {
		t.Fatalf("list:\n%s", out.String())
	}
	if strings.Contains(out.String(), "Pick a seat") {
		t.Fatal("a menu was offered off a terminal")
	}
}

func TestTheMenuSaysWhatIsntAvailableYet(t *testing.T) {
	root := seatHost(t, true)
	var out, errb bytes.Buffer
	if code := seatsCmd([]string{"-root", root, "-menu"}, strings.NewReader("1\n"), true, &out, &errb); code != 0 {
		t.Fatalf("%d %s", code, errb.String())
	}
	if !strings.Contains(out.String(), "aren't available on this host yet") || !strings.Contains(out.String(), "pomar seat status example-seat") {
		t.Fatalf("menu:\n%s", out.String())
	}
	if code := seatsCmd([]string{"-root", root, "-menu"}, strings.NewReader("7\n"), true, &out, &errb); code != 2 {
		t.Fatal("a bad number was accepted")
	}
}

func TestSeatStatusPrintsTheRecord(t *testing.T) {
	root := seatHost(t, true)
	var out, errb bytes.Buffer
	if code := seatCmd([]string{"status", "-root", root, "example-seat"}, &out, &errb); code != 0 {
		t.Fatalf("%d %s", code, errb.String())
	}
	var got map[string]any
	if json.Unmarshal(out.Bytes(), &got) != nil || got["seat"] == nil || got["declaration"] == nil {
		t.Fatalf("status %s", out.String())
	}
	if code := seatCmd([]string{"status", "-root", root, "nobody"}, &out, &errb); code != 1 {
		t.Fatal("an undeclared seat was reported")
	}
}

func TestAHostWithoutSeatRoutesSaysSo(t *testing.T) {
	root := seatHost(t, false)
	var out, errb bytes.Buffer
	if code := seatsCmd([]string{"-root", root}, nil, false, &out, &errb); code != 1 || !strings.Contains(errb.String(), "no seatRoot") {
		t.Fatalf("%d %s", code, errb.String())
	}
	if code := seatsCmd(nil, nil, false, &out, &errb); code != 1 {
		t.Fatal("no root was accepted")
	}
}

// On a terminal, seats never prompts unless asked: an agent on a PTY gets
// the listing and its exit code. -json is the listing as JSON.
func TestSeatsNeverPromptsUnasked(t *testing.T) {
	root := seatHost(t, true)
	var out, errb bytes.Buffer
	if code := seatsCmd([]string{"-root", root}, strings.NewReader("1\n"), true, &out, &errb); code != 0 || strings.Contains(out.String(), "Pick a seat") {
		t.Fatalf("a terminal was prompted unasked: %d\n%s", code, out.String())
	}
	if code := seatsCmd([]string{"-root", root, "-menu"}, nil, false, &out, &errb); code != 2 {
		t.Fatal("-menu off a terminal was accepted")
	}
	out.Reset()
	if code := seatsCmd([]string{"-root", root, "-json"}, nil, true, &out, &errb); code != 0 {
		t.Fatalf("%d %s", code, errb.String())
	}
	var got struct {
		Seats []map[string]any `json:"seats"`
	}
	if json.Unmarshal(out.Bytes(), &got) != nil || len(got.Seats) != 1 || got.Seats[0]["seat"] != "example-seat" {
		t.Fatalf("json %s", out.String())
	}
}
