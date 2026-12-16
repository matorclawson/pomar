//go:build darwin

package serviceupgrade

import (
	"errors"
	"syscall"
)

// processWatch observes exit and exec after registration. It is not birth,
// executable, peer or launchd authentication; callers must bind those
// independently before and after any use, and fail closed on uncertainty.
type processWatch struct {
	fd      int
	changed bool
}

func watchProcess(pid int) (*processWatch, error) {
	if pid <= 1 {
		return nil, errors.New("invalid process to watch")
	}
	fd, err := syscall.Kqueue()
	if err != nil {
		return nil, err
	}
	syscall.CloseOnExec(fd)
	change := syscall.Kevent_t{Ident: uint64(pid), Filter: syscall.EVFILT_PROC, Flags: syscall.EV_ADD | syscall.EV_ENABLE | syscall.EV_CLEAR, Fflags: syscall.NOTE_EXIT | syscall.NOTE_EXEC}
	if _, err = syscall.Kevent(fd, []syscall.Kevent_t{change}, nil, nil); err != nil {
		syscall.Close(fd)
		return nil, errors.New("process watch registration refused")
	}
	return &processWatch{fd: fd}, nil
}

// unchanged is an instant observation, not a promise of future continuity.
func (w *processWatch) unchanged() error {
	if w.changed {
		return errors.New("process continuity already lost")
	}
	var events [1]syscall.Kevent_t
	zero := syscall.Timespec{}
	n, err := syscall.Kevent(w.fd, nil, events[:], &zero)
	if err != nil || n != 0 {
		w.changed = true
		return errors.New("process continuity unavailable or changed")
	}
	return nil
}

func (w *processWatch) close() error {
	w.changed = true
	if w.fd < 0 {
		return errors.New("process watch already closed")
	}
	fd := w.fd
	w.fd = -1
	return syscall.Close(fd)
}
