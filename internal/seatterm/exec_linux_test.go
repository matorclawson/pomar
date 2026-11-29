package seatterm

import (
	"errors"
	"os"
	"os/exec"
	"strings"
	"syscall"
	"testing"

	"golang.org/x/sys/unix"
)

func TestCheckExpectedSHA256ClosesItsFileAfterStart(t *testing.T) {
	dir := t.TempDir()
	path := dir + "/prog"
	if err := os.WriteFile(path, []byte("#!/bin/sh\ntrue\n"), 0o700); err != nil {
		t.Fatal(err)
	}

	cmd := exec.Command(path)
	closeAfterStart, err := checkExpectedSHA256(cmd, path, sha256OfFile(t, path), false)
	if err != nil {
		t.Fatal(err)
	}
	if closeAfterStart == nil {
		t.Fatal("missing close callback")
	}
	if len(cmd.ExtraFiles) != 1 {
		t.Fatalf("expected exactly one ExtraFiles entry, got %d", len(cmd.ExtraFiles))
	}
	fd := cmd.ExtraFiles[0].Fd()
	seals, err := unix.FcntlInt(fd, unix.F_GET_SEALS, 0)
	if err != nil {
		t.Fatal(err)
	}
	required := unix.F_SEAL_EXEC | unix.F_SEAL_WRITE | unix.F_SEAL_GROW | unix.F_SEAL_SHRINK | unix.F_SEAL_SEAL
	if seals&required != required {
		t.Fatalf("snapshot has seals %#x, want %#x", seals, required)
	}
	flags, err := unix.FcntlInt(fd, unix.F_GETFL, 0)
	if err != nil {
		t.Fatal(err)
	}
	if flags&unix.O_ACCMODE != unix.O_RDONLY {
		t.Fatalf("snapshot descriptor has access mode %#x, want read-only", flags&unix.O_ACCMODE)
	}
	if err := cmd.Start(); err != nil {
		closeAfterStart()
		t.Fatal(err)
	}
	closeAfterStart()
	if err := cmd.Wait(); err != nil {
		t.Fatal(err)
	}

	var st syscall.Stat_t
	if err := syscall.Fstat(int(fd), &st); err != syscall.EBADF {
		t.Fatalf("parent descriptor remains open: Fstat err = %v, want EBADF", err)
	}
}

func TestCheckExpectedSHA256RefusesNonExecutableOriginal(t *testing.T) {
	path := t.TempDir() + "/prog"
	if err := os.WriteFile(path, []byte("#!/bin/sh\ntrue\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(path)
	closeAfterStart, err := checkExpectedSHA256(cmd, path, sha256OfFile(t, path), false)
	if !errors.Is(err, syscall.EACCES) || closeAfterStart != nil || cmd.Path != path || len(cmd.ExtraFiles) != 0 {
		t.Fatalf("expected an execution permission error with no launch state, got %v", err)
	}
}

func TestCheckExpectedSHA256RefusesNoexecMount(t *testing.T) {
	const mount = "/dev/shm"
	var fs unix.Statfs_t
	if err := unix.Statfs(mount, &fs); err != nil || fs.Flags&unix.ST_NOEXEC == 0 {
		t.Skip("no noexec shared-memory mount available")
	}
	dir, err := os.MkdirTemp(mount, "pomar-pin-test-")
	if err != nil {
		t.Skipf("cannot create scratch directory on noexec mount: %v", err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	path := dir + "/prog"
	if err := os.WriteFile(path, []byte("#!/bin/sh\ntrue\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(path)
	closeAfterStart, err := checkExpectedSHA256(cmd, path, sha256OfFile(t, path), false)
	if !errors.Is(err, syscall.EACCES) || closeAfterStart != nil || cmd.Path != path || len(cmd.ExtraFiles) != 0 {
		t.Fatalf("expected the noexec policy to refuse the launch, got %v", err)
	}
}

func TestCheckExpectedSHA256RefusesSetIDOriginal(t *testing.T) {
	path := t.TempDir() + "/prog"
	if err := os.WriteFile(path, []byte("#!/bin/sh\ntrue\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(path, os.ModeSetuid|0o700); err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(path)
	closeAfterStart, err := checkExpectedSHA256(cmd, path, sha256OfFile(t, path), false)
	if closeAfterStart != nil {
		closeAfterStart()
	}
	if err == nil || !strings.Contains(err.Error(), "set-ID mode") || cmd.Path != path || len(cmd.ExtraFiles) != 0 {
		t.Fatalf("expected refusal of an executable with set-ID mode, got %v", err)
	}
}

func TestCheckExpectedSHA256RefusesFileCapabilities(t *testing.T) {
	path, err := exec.LookPath("ping")
	if err != nil {
		t.Skip("no packaged capability-bearing fixture available")
	}
	if size, err := unix.Getxattr(path, "security.capability", nil); err != nil || size == 0 {
		t.Skip("packaged ping has no file capabilities")
	}

	cmd := exec.Command(path)
	closeAfterStart, err := checkExpectedSHA256(cmd, path, sha256OfFile(t, path), false)
	if closeAfterStart != nil {
		closeAfterStart()
	}
	if err == nil || !strings.Contains(err.Error(), "has file capabilities") || cmd.Path != path || len(cmd.ExtraFiles) != 0 {
		t.Fatalf("expected refusal of an executable with file capabilities, got %v", err)
	}
}
