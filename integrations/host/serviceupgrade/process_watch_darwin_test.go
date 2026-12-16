//go:build darwin

package serviceupgrade

import (
	"bufio"
	"io"
	"os"
	"os/exec"
	"syscall"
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

func TestProcessWatchDetectsExec(t *testing.T) {
	cmd := exec.Command("/bin/sh", "-c", "printf 'ready\\n'; read line; exec /bin/sleep 30")
	in, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	out, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() { _ = cmd.Process.Kill(); _ = cmd.Wait() }()
	line, err := bufio.NewReader(out).ReadString('\n')
	if err != nil || line != "ready\n" {
		t.Fatalf("child readiness: %q %v", line, err)
	}
	w, err := watchProcess(cmd.Process.Pid)
	if err != nil {
		t.Fatal(err)
	}
	defer w.close()
	if err := w.unchanged(); err != nil {
		t.Fatal(err)
	}
	if _, err := io.WriteString(in, "continue\n"); err != nil {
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
	t.Fatal("process exec not observed")
}

func TestProcessWatchRefusesLostMonitor(t *testing.T) {
	w, err := watchProcess(os.Getpid())
	if err != nil {
		t.Fatal(err)
	}
	if err := syscall.Close(w.fd); err != nil {
		t.Fatal(err)
	}
	if w.unchanged() == nil || w.unchanged() == nil {
		t.Fatal("lost monitor accepted")
	}
}

func TestProcessWatchCloseStaysRefused(t *testing.T) {
	w, err := watchProcess(os.Getpid())
	if err != nil {
		t.Fatal(err)
	}
	if err := w.close(); err != nil {
		t.Fatal(err)
	}
	if w.unchanged() == nil {
		t.Fatal("closed watch accepted")
	}
}
