package seatterm

import (
	"bytes"
	"compress/gzip"
	"encoding/json"
	"errors"
	"strings"
	"testing"
	"testing/fstest"
)

func TestSnapshotPolicyKernelOrigin(t *testing.T) {
	const appraiseOff = "# CONFIG_IMA_APPRAISE is not set\n"
	const archOff = "# CONFIG_IMA_ARCH_POLICY is not set\n"
	for _, tc := range []struct {
		name   string
		config string
		want   string
	}{
		{name: "running config unavailable", want: "open the running kernel config"},
		{name: "measurement only", config: appraiseOff + archOff},
		{name: "appraisal enabled", config: "CONFIG_IMA_APPRAISE=y\n" + archOff, want: "CONFIG_IMA_APPRAISE disabled"},
		{name: "architecture policy enabled", config: appraiseOff + "CONFIG_IMA_ARCH_POLICY=y\n", want: "CONFIG_IMA_ARCH_POLICY disabled"},
		{name: "appraisal option missing", config: archOff, want: "CONFIG_IMA_APPRAISE disabled"},
		{name: "conflicting option", config: appraiseOff + archOff + "CONFIG_IMA_APPRAISE=y\n", want: "repeats CONFIG_IMA_APPRAISE"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			host := fstest.MapFS{
				linuxBootIDPath: {Data: []byte("test-boot\n")},
				linuxLSMPath:    {Data: []byte("capability,ima\n")},
			}
			if tc.config != "" {
				var buf bytes.Buffer
				w := gzip.NewWriter(&buf)
				if _, err := w.Write([]byte(tc.config)); err != nil {
					t.Fatal(err)
				}
				if err := w.Close(); err != nil {
					t.Fatal(err)
				}
				host[runningKernelConfig] = &fstest.MapFile{Data: buf.Bytes()}
			}
			// Both the administrator and the service lack policy readback.
			view := restrictedIMAFS{host}
			record, err := reviewSnapshotExecPolicy(view)
			if record.IMABasis != "origin-inferred" {
				t.Fatalf("expected origin-based verdict, got %+v", record)
			}
			if tc.want != "" {
				if err == nil || !strings.Contains(err.Error(), tc.want) || record.Decision != "refuse" {
					t.Fatalf("expected refusal naming %q, got %+v, %v", tc.want, record, err)
				}
				return
			}
			if err != nil || record.Decision != "allow" || record.IMASHA256 != "" || !validSnapshotPolicyDigest(record.KernelConfigSHA256) {
				t.Fatalf("expected a successful reviewed kernel-origin receipt, got %+v, %v", record, err)
			}
			raw, err := json.Marshal(record)
			if err != nil {
				t.Fatal(err)
			}
			readRecord := func() ([]byte, error) { return raw, nil }
			if err := checkServiceSnapshotExecPolicy(view, readRecord); err != nil {
				t.Fatal(err)
			}
			host[seLinuxModePath] = &fstest.MapFile{Data: []byte("1\n")}
			if err := checkServiceSnapshotExecPolicy(view, readRecord); err == nil || !strings.Contains(err.Error(), "SELinux") {
				t.Fatalf("a valid IMA record must not override visible SELinux enforcement, got %v", err)
			}
			delete(host, seLinuxModePath)
			record.KernelOptions["CONFIG_IMA_APPRAISE"] = "y"
			raw, err = json.Marshal(record)
			if err != nil {
				t.Fatal(err)
			}
			if err := checkServiceSnapshotExecPolicy(view, readRecord); err == nil || !strings.Contains(err.Error(), "CONFIG_IMA_APPRAISE") {
				t.Fatalf("an appraisal-capable kernel receipt should refuse, got %v", err)
			}
		})
	}
}

func TestSnapshotPolicyRejectsMalformedModules(t *testing.T) {
	for _, modules := range []string{"", "capability,", "capability,,ima", "capability/cache"} {
		host := fstest.MapFS{
			linuxBootIDPath: {Data: []byte("test-boot\n")},
			linuxLSMPath:    {Data: []byte(modules)},
		}
		err := checkServiceSnapshotExecPolicy(host, func() ([]byte, error) {
			return nil, errors.New("inactive probe may not read a record")
		})
		if err == nil || !strings.Contains(err.Error(), "module list is empty or malformed") {
			t.Fatalf("module list %q should refuse, got %v", modules, err)
		}
	}
}
