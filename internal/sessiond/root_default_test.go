package sessiond

import (
	"os"
	"os/user"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
)

func TestDefaultRootFollowsTheSharedRootWithoutStrandingSessions(t *testing.T) {
	home, shared := t.TempDir(), t.TempDir()
	inHome := filepath.Join(home, ".local", "state", "pomar", "sessions")
	account, err := user.LookupId(strconv.Itoa(os.Geteuid()))
	if err != nil {
		t.Fatal(err)
	}
	inShared := filepath.Join(shared, "state", "pomar", account.Username, "sessions")
	t.Setenv("USER", "someone-else")
	t.Setenv("HOME", home)
	t.Setenv(EnvRoot, "")

	check := func(zeoRoot, want string) {
		t.Helper()
		t.Setenv("ZEO_ROOT", zeoRoot)
		if got, err := DefaultRoot(); err != nil || got != want {
			t.Fatalf("ZEO_ROOT=%q: %q, %v; want %q", zeoRoot, got, err, want)
		}
	}
	check("", inHome)
	check(shared, inShared)

	if err := os.MkdirAll(inHome, 0o700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("ZEO_ROOT", shared)
	if got, err := DefaultRoot(); err == nil || !strings.Contains(err.Error(), inHome) {
		t.Fatalf("an existing home root was abandoned: %q, %v", got, err)
	}
	check("", inHome)

	if err := os.MkdirAll(inShared, 0o700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("ZEO_ROOT", shared)
	if got, err := DefaultRoot(); err == nil || !strings.Contains(err.Error(), inHome) || !strings.Contains(err.Error(), inShared) {
		t.Fatalf("one of two roots was chosen silently: %q, %v", got, err)
	}
	if err := os.Rename(inHome, inHome+".moved"); err != nil {
		t.Fatal(err)
	}
	check(shared, inShared)

	t.Setenv("ZEO_ROOT", "relative")
	if got, err := DefaultRoot(); err == nil {
		t.Fatalf("relative ZEO_ROOT accepted: %q", got)
	}
	t.Setenv(EnvRoot, home)
	check("relative", home)
}
