package seatterm

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"

	"golang.org/x/sys/unix"
)

// checkExpectedSHA256 passes only a sealed snapshot of the verified bytes to
// exec. Holding the source descriptor would keep its inode stable while
// leaving the inode's contents writable.
func checkExpectedSHA256(cmd *exec.Cmd, path, expected string, preservesInstallPath bool) (closeAfterStart func(), err error) {
	if expected == "" {
		return nil, nil
	}
	if preservesInstallPath {
		return nil, fmt.Errorf("%s resolves resources relative to its installed location; pinning would run a snapshot from a different path", path)
	}
	if cmd.SysProcAttr != nil && cmd.SysProcAttr.Credential != nil {
		return nil, fmt.Errorf("%s cannot be pinned for launch with alternate credentials", path)
	}

	src, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer src.Close()
	info, err := src.Stat()
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, fmt.Errorf("%s isn't a regular file", path)
	}
	if info.Mode()&(os.ModeSetuid|os.ModeSetgid) != 0 {
		return nil, fmt.Errorf("%s has a set-ID mode that cannot be preserved by pinning", path)
	}
	if _, err := unix.Fgetxattr(int(src.Fd()), "security.capability", nil); err == nil {
		return nil, fmt.Errorf("%s has file capabilities that cannot be preserved by pinning", path)
	} else if !errors.Is(err, unix.ENODATA) && !errors.Is(err, unix.ENOTSUP) {
		return nil, fmt.Errorf("check original executable capabilities for %s: %w", path, err)
	}
	if err := unix.Faccessat2(int(src.Fd()), "", unix.X_OK, unix.AT_EMPTY_PATH|unix.AT_EACCESS); err != nil {
		return nil, fmt.Errorf("check original executable permissions for %s: %w", path, err)
	}

	if err := checkServiceSnapshotExecPolicy(os.DirFS("/"), readSnapshotPolicyRecord); err != nil {
		return nil, fmt.Errorf("cannot pin %s under the current Linux execution policy: %w", path, err)
	}

	fd, err := unix.MemfdCreate("pomar-executable", unix.MFD_CLOEXEC|unix.MFD_ALLOW_SEALING|unix.MFD_EXEC)
	if err != nil {
		return nil, fmt.Errorf("create executable snapshot for %s: %w", path, err)
	}
	snapshot := os.NewFile(uintptr(fd), "pomar-executable")
	defer snapshot.Close()
	if _, err := io.Copy(snapshot, src); err != nil {
		return nil, fmt.Errorf("copy executable snapshot for %s: %w", path, err)
	}
	if err := snapshot.Chmod(0o500); err != nil {
		return nil, fmt.Errorf("set executable snapshot permissions for %s: %w", path, err)
	}
	seals := unix.F_SEAL_EXEC | unix.F_SEAL_WRITE | unix.F_SEAL_SHRINK | unix.F_SEAL_GROW | unix.F_SEAL_SEAL
	if _, err := unix.FcntlInt(snapshot.Fd(), unix.F_ADD_SEALS, seals); err != nil {
		return nil, fmt.Errorf("seal executable snapshot for %s: %w", path, err)
	}

	// Reopen read-only so the child never inherits a writable descriptor.
	// ExtraFiles keep the descriptor available to an interpreted script.
	pinned, err := os.Open(fmt.Sprintf("/proc/self/fd/%d", snapshot.Fd()))
	if err != nil {
		return nil, fmt.Errorf("open sealed executable snapshot for %s: %w", path, err)
	}
	// Hash the sealed file itself so the verified object is the one executed.
	hash := sha256.New()
	if _, err := io.Copy(hash, pinned); err != nil {
		pinned.Close()
		return nil, fmt.Errorf("hash sealed executable snapshot for %s: %w", path, err)
	}
	if got := hex.EncodeToString(hash.Sum(nil)); got != expected {
		pinned.Close()
		return nil, fmt.Errorf("%s hashes to %s, not the expected %s; refusing to launch", path, got, expected)
	}
	if _, err := pinned.Seek(0, io.SeekStart); err != nil {
		pinned.Close()
		return nil, fmt.Errorf("rewind sealed executable snapshot for %s: %w", path, err)
	}
	cmd.Path = fmt.Sprintf("/proc/self/fd/%d", 3+len(cmd.ExtraFiles))
	cmd.ExtraFiles = append(cmd.ExtraFiles, pinned)
	return func() { pinned.Close() }, nil
}
