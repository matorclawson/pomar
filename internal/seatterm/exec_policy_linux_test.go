package seatterm

import (
	"strings"
	"testing"
	"testing/fstest"
)

func TestSnapshotExecPolicy(t *testing.T) {
	tests := []struct {
		name    string
		path    string
		content string
		refusal string
	}{
		{name: "no exposed policy"},
		{name: "explicit exec allowed", path: memfdPolicyPath, content: "1\n"},
		{name: "exec forbidden", path: memfdPolicyPath, content: "2\n", refusal: "vm.memfd_noexec"},
		{name: "fapolicyd marker", path: "run/fapolicyd/fapolicyd.pid", content: "123\n", refusal: "fapolicyd"},
		{name: "legacy fapolicyd marker", path: "var/run/fapolicyd.pid", content: "123\n", refusal: "fapolicyd"},
		{name: "IMA appraisal", path: imaPolicyPath, content: "measure func=BPRM_CHECK\nappraise func=BPRM_CHECK\n", refusal: "IMA"},
		{name: "IMA general appraisal", path: imaPolicyPath, content: "appraise fowner=0\n", refusal: "IMA"},
		{name: "IMA measurements and firmware", path: imaPolicyPath, content: "measure func=BPRM_CHECK\nappraise func=FIRMWARE_CHECK\n"},
		{name: "SELinux enforcing", path: seLinuxModePath, content: "1\n", refusal: "SELinux"},
		{name: "SELinux permissive", path: seLinuxModePath, content: "0\n"},
		{name: "AppArmor confined", path: appArmorProfilePath, content: "service (enforce)\n", refusal: "AppArmor"},
		{name: "AppArmor unconfined", path: appArmorProfilePath, content: "unconfined\n"},
	}
	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			host := fstest.MapFS{}
			if test.path != "" {
				host[test.path] = &fstest.MapFile{Data: []byte(test.content)}
			}
			err := checkSnapshotExecPolicy(host)
			if test.refusal == "" && err != nil {
				t.Fatal(err)
			}
			if test.refusal != "" && (err == nil || !strings.Contains(err.Error(), test.refusal)) {
				t.Fatalf("expected refusal naming %s, got %v", test.refusal, err)
			}
		})
	}
}
