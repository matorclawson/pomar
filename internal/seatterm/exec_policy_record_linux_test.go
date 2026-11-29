package seatterm

import (
	"encoding/json"
	"io/fs"
	"os"
	"strings"
	"syscall"
	"testing"
	"testing/fstest"
)

func TestSnapshotPolicyRecord(t *testing.T) {
	host := fstest.MapFS{
		linuxBootIDPath: {Data: []byte("test-boot\n")},
		linuxLSMPath:    {Data: []byte("capability,ima\n")},
		imaPolicyPath:   {Data: []byte("measure func=BPRM_CHECK\n")},
	}
	t.Run("missing record", func(t *testing.T) {
		if err := acceptSnapshotPolicyRecord(host, func() ([]byte, error) { return nil, fs.ErrNotExist }); err == nil {
			t.Fatal("missing policy record was accepted")
		}
	})
	t.Run("clean appraisal policy", func(t *testing.T) {
		record, err := reviewSnapshotExecPolicy(host)
		if err != nil {
			t.Fatal(err)
		}
		raw, err := json.Marshal(record)
		if err != nil {
			t.Fatal(err)
		}
		if err := acceptSnapshotPolicyRecord(host, func() ([]byte, error) { return raw, nil }); err != nil {
			t.Fatal(err)
		}
		host[linuxBootIDPath] = &fstest.MapFile{Data: []byte("new-boot\n")}
		t.Cleanup(func() { host[linuxBootIDPath] = &fstest.MapFile{Data: []byte("test-boot\n")} })
		if err := acceptSnapshotPolicyRecord(host, func() ([]byte, error) { return raw, nil }); err == nil {
			t.Fatal("record from a previous boot was accepted")
		}
	})
	t.Run("executable appraisal", func(t *testing.T) {
		host[imaPolicyPath] = &fstest.MapFile{Data: []byte("appraise func=BPRM_CHECK\n")}
		record, err := reviewSnapshotExecPolicy(host)
		if err == nil {
			t.Fatal("executable appraisal was not refused")
		}
		if len(record.IMASHA256) != 64 {
			t.Fatal("refusal lacks the reviewed policy digest")
		}
		raw, err := json.Marshal(record)
		if err != nil {
			t.Fatal(err)
		}
		if err := acceptSnapshotPolicyRecord(host, func() ([]byte, error) { return raw, nil }); err == nil || !strings.Contains(err.Error(), "IMA appraises executables") {
			t.Fatalf("expected the recorded appraisal refusal, got %v", err)
		}
	})
}

type policyFileInfo struct {
	fs.FileInfo
	uid uint32
}

func (i policyFileInfo) Sys() any { return &syscall.Stat_t{Uid: i.uid, Nlink: 1} }

func TestSnapshotPolicyRecordOwnership(t *testing.T) {
	path := t.TempDir() + "/record"
	if err := os.WriteFile(path, nil, 0o644); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if !trustedPolicyFile(policyFileInfo{FileInfo: info, uid: 0}) || trustedPolicyFile(policyFileInfo{FileInfo: info, uid: 1000}) {
		t.Fatal("only a root-owned record may be trusted")
	}
	if err := os.Chmod(path, 0o666); err != nil {
		t.Fatal(err)
	}
	info, err = os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if trustedPolicyFile(policyFileInfo{FileInfo: info, uid: 0}) {
		t.Fatal("a world-writable record may not be trusted")
	}
}

type restrictedIMAFS struct{ fs.FS }

func (host restrictedIMAFS) Open(name string) (fs.File, error) {
	if name == imaPolicyPath {
		return nil, fs.ErrPermission
	}
	return host.FS.Open(name)
}

func TestServiceSnapshotExecPolicy(t *testing.T) {
	active := fstest.MapFS{
		linuxBootIDPath: {Data: []byte("test-boot\n")},
		linuxLSMPath:    {Data: []byte("capability,ima\n")},
		imaPolicyPath:   {Data: []byte("measure func=BPRM_CHECK\n")},
	}
	record, err := reviewSnapshotExecPolicy(active)
	if err != nil {
		t.Fatal(err)
	}
	clean, err := json.Marshal(record)
	if err != nil {
		t.Fatal(err)
	}
	activeMissingPolicy := fstest.MapFS{
		linuxBootIDPath: active[linuxBootIDPath],
		linuxLSMPath:    active[linuxLSMPath],
	}
	inactive := fstest.MapFS{
		linuxBootIDPath: active[linuxBootIDPath],
		linuxLSMPath:    {Data: []byte("capability\n")},
	}

	tests := []struct {
		name     string
		host     fs.FS
		bytes    []byte
		finalErr string
	}{
		{name: "known inactive without record", host: inactive},
		{name: "missing security probes", host: fstest.MapFS{}, finalErr: "cannot establish active IMA state"},
		{name: "active policy unavailable without record", host: activeMissingPolicy, finalErr: "review record is unusable"},
		{name: "denied policy without record", host: restrictedIMAFS{active}, finalErr: "review record is unusable"},
		{name: "denied policy with invalid record", host: restrictedIMAFS{active}, bytes: []byte("{}"), finalErr: "record does not match"},
		{name: "denied policy with matching record", host: restrictedIMAFS{active}, bytes: clean},
	}
	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			err := checkServiceSnapshotExecPolicy(test.host, func() ([]byte, error) {
				if test.bytes == nil {
					return nil, fs.ErrNotExist
				}
				return test.bytes, nil
			})
			if test.finalErr == "" {
				if err != nil {
					t.Fatal(err)
				}
			} else if err == nil || !strings.Contains(err.Error(), test.finalErr) || !strings.Contains(err.Error(), snapshotPolicyRefresh) {
				t.Fatalf("expected refusal with %q and refresh command, got %v", test.finalErr, err)
			}
		})
	}
}
