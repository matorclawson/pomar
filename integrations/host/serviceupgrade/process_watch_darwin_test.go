//go:build darwin

package serviceupgrade

import (
	"os/exec"
	"testing"
	"time"
)

func TestProcessWatchDetectsExit(t *testing.T) {
	cmd := exec.Command("/bin/sleep", "30")
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() { _ = cmd.Process.Kill(); _ = cmd.Wait() }()
	w, err := watchProcess(cmd.Process.Pid)
	if err != nil {
		t.Fatal(err)
	}
	defer w.close()
	if err := w.unchanged(); err != nil {
		t.Fatal(err)
	}
	if err := cmd.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(3 * time.Second)
	for time.Now().Before(deadline) {
		if w.unchanged() != nil {
			if w.unchanged() == nil {
				t.Fatal("lost continuity reopened")
			}
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatal("process exit not observed")
}
