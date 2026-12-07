package tools

import (
	"crypto/sha256"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// Run the real installer against a local fixture release. curl and the platform
// probes are stubs, so there is no network, and the bundled "pomar" only records
// where it was run from and what it was asked to do.
func TestInstallScriptLocations(t *testing.T) {
	script, err := filepath.Abs("install.sh")
	if err != nil {
		t.Fatal(err)
	}
	const version = "v0.0.1"
	const name = "pomar-" + version + "-darwin-arm64"

	fixture := t.TempDir()
	write := func(path, body string) {
		t.Helper()
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(body), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	write(filepath.Join(fixture, "tree", name, "bin", "pomar"), "#!/bin/sh\nprintf '%s\\n' \"$0\" \"$@\" > \"$RECORD\"\n")
	archive := filepath.Join(fixture, name+".tar.gz")
	if out, err := exec.Command("tar", "-czf", archive, "-C", filepath.Join(fixture, "tree"), name).CombinedOutput(); err != nil {
		t.Fatalf("tar: %v: %s", err, out)
	}
	data, err := os.ReadFile(archive)
	if err != nil {
		t.Fatal(err)
	}
	write(filepath.Join(fixture, "SHA256SUMS"), fmt.Sprintf("%x  %s.tar.gz\n", sha256.Sum256(data), name))

	stubs := t.TempDir()
	write(filepath.Join(stubs, "uname"), "#!/bin/sh\ncase \"$1\" in -s) echo Darwin ;; -m) echo arm64 ;; esac\n")
	write(filepath.Join(stubs, "sw_vers"), "#!/bin/sh\necho 26.0\n")
	write(filepath.Join(stubs, "id"), "#!/bin/sh\necho 501\n")
	write(filepath.Join(stubs, "curl"), `#!/bin/sh
url= out=
while [ $# -gt 0 ]; do
  case "$1" in https://*) url=$1 ;; -o) out=$2; shift ;; esac
  shift
done
cp "$FIXTURE/${url##*/}" "$out"
`)

	home, tmp, root, explicit := t.TempDir(), t.TempDir(), t.TempDir(), t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "tmp"), 0o700); err != nil {
		t.Fatal(err)
	}
	for _, c := range []struct {
		name, zeoRoot, prefixArg, wantPrefix, wantScratch string
	}{
		{"no shared root", "", "", filepath.Join(home, ".local", "share", "pomar"), tmp},
		{"shared root", root, "", filepath.Join(root, "bin", "pomar"), filepath.Join(root, "tmp")},
		{"explicit prefix wins", root, explicit, explicit, filepath.Join(root, "tmp")},
		{"relative shared root", "relative", "", "", ""},
	} {
		t.Run(c.name, func(t *testing.T) {
			record := filepath.Join(t.TempDir(), "record")
			args := []string{script, version}
			if c.prefixArg != "" {
				args = append(args, c.prefixArg)
			}
			cmd := exec.Command("/bin/sh", args...)
			cmd.Env = []string{"PATH=" + stubs + ":/usr/bin:/bin", "HOME=" + home, "TMPDIR=" + tmp,
				"ZEO_ROOT=" + c.zeoRoot, "FIXTURE=" + fixture, "RECORD=" + record}
			out, err := cmd.CombinedOutput()
			got, readErr := os.ReadFile(record)
			if c.wantPrefix == "" {
				if err == nil || readErr == nil || !strings.Contains(string(out), "ZEO_ROOT must be an absolute path") {
					t.Fatalf("not refused: %v: %s", err, out)
				}
				return
			}
			if err != nil || readErr != nil {
				t.Fatalf("install: %v, %v: %s", err, readErr, out)
			}
			lines := strings.Split(strings.TrimSpace(string(got)), "\n")
			if !strings.HasPrefix(lines[0], filepath.Join(c.wantScratch, "pomar-install.")) {
				t.Errorf("scratch: ran from %q, want under %q", lines[0], c.wantScratch)
			}
			if lines[len(lines)-1] != c.wantPrefix {
				t.Errorf("prefix = %q, want %q", lines[len(lines)-1], c.wantPrefix)
			}
			if left, _ := filepath.Glob(filepath.Join(c.wantScratch, "pomar-install.*")); len(left) != 0 {
				t.Errorf("scratch left behind: %v", left)
			}
		})
	}
}
