//go:build darwin

package localclient

import (
	"context"
	"errors"
	"net"
	"syscall"
	"unsafe"
)

// DialPID checks the kernel-recorded peer PID in addition to Dial's endpoint
// and UID checks. PID alone is not a process identity: callers must separately
// establish and recheck process birth and executable identity around use.
func DialPID(ctx context.Context, socket string, uid, expectedPID int) (net.Conn, error) {
	if expectedPID <= 1 {
		return nil, errors.New("invalid expected peer PID")
	}
	c, err := Dial(ctx, socket, uid)
	if err != nil {
		return nil, err
	}
	pid, err := peerPID(c)
	if err != nil || pid != expectedPID {
		c.Close()
		return nil, errors.New("kernel socket peer PID refused")
	}
	return c, nil
}

func peerPID(c net.Conn) (int, error) {
	uc, ok := c.(*net.UnixConn)
	if !ok {
		return 0, errors.New("not a Unix socket")
	}
	raw, err := uc.SyscallConn()
	if err != nil {
		return 0, err
	}
	var pid int32
	var serr error
	err = raw.Control(func(fd uintptr) {
		length := uint32(unsafe.Sizeof(pid))
		_, _, e := syscall.Syscall6(syscall.SYS_GETSOCKOPT, fd, solLocal, 2, uintptr(unsafe.Pointer(&pid)), uintptr(unsafe.Pointer(&length)), 0) // LOCAL_PEERPID
		if e != 0 || length != uint32(unsafe.Sizeof(pid)) || pid <= 1 {
			serr = errors.New("peer PID unavailable")
		}
	})
	if err != nil {
		return 0, err
	}
	return int(pid), serr
}
