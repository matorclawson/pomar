package seatterm

import (
	"errors"
	"fmt"
	"io/fs"
	"strings"

	"golang.org/x/sys/unix"
)

const (
	memfdPolicyPath     = "proc/sys/vm/memfd_noexec"
	seLinuxModePath     = "sys/fs/selinux/enforce"
	appArmorProfilePath = "proc/self/attr/apparmor/current"
	imaPolicyPath       = "sys/kernel/security/ima/policy"
)

// checkSnapshotExecPolicy refuses visible policies that require an original
// executable or forbid executable memfds. These interfaces are scoped to
// what the service can observe in its own namespaces.
func checkSnapshotExecPolicy(host fs.FS) error {
	return assessSnapshotExecPolicy(host, checkIMAAppraisal)
}

func assessSnapshotExecPolicy(host fs.FS, checkIMA func([]byte, error) error) error {
	policy, err := fs.ReadFile(host, memfdPolicyPath)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return fmt.Errorf("cannot read vm.memfd_noexec: %w", err)
	}
	if err == nil {
		switch value := strings.TrimSpace(string(policy)); value {
		case "0", "1": // MFD_EXEC is explicit even when the default is no-exec.
		default:
			return fmt.Errorf("vm.memfd_noexec=%q does not allow executable snapshots", value)
		}
	}

	for _, marker := range []string{"run/fapolicyd/fapolicyd.pid", "var/run/fapolicyd.pid"} {
		if _, err := fs.Stat(host, marker); err == nil {
			return fmt.Errorf("fapolicyd runtime marker /%s is present", marker)
		} else if !errors.Is(err, fs.ErrNotExist) {
			return fmt.Errorf("cannot rule out fapolicyd using /%s: %w", marker, err)
		}
	}

	policy, err = fs.ReadFile(host, imaPolicyPath)
	if err := checkIMA(policy, err); err != nil {
		return err
	}

	policy, err = fs.ReadFile(host, seLinuxModePath)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return fmt.Errorf("cannot read SELinux enforcement mode: %w", err)
	}
	if err == nil && strings.TrimSpace(string(policy)) != "0" {
		return errors.New("SELinux is enforcing or has an unknown enforcement mode")
	}

	policy, err = fs.ReadFile(host, appArmorProfilePath)
	// Kernels can expose the proc entry without an active AppArmor module.
	if err != nil && !errors.Is(err, fs.ErrNotExist) && !errors.Is(err, unix.EINVAL) {
		return fmt.Errorf("cannot read the service AppArmor profile: %w", err)
	}
	if err == nil && strings.TrimSpace(string(policy)) != "unconfined" {
		return errors.New("the service has a confined or unknown AppArmor profile")
	}
	return nil
}

func checkIMAAppraisal(policy []byte, err error) error {
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return fmt.Errorf("cannot read the IMA appraisal policy: %w", err)
	}
	if imaAppraisesExecutables(string(policy)) {
		return errors.New("IMA appraises executables")
	}
	return nil
}

func imaAppraisesExecutables(policy string) bool {
	for line := range strings.SplitSeq(policy, "\n") {
		fields := strings.Fields(line)
		if len(fields) == 0 || fields[0] != "appraise" {
			continue
		}
		var hook string
		for _, field := range fields[1:] {
			if value, ok := strings.CutPrefix(field, "func="); ok {
				hook = value
				break
			}
		}
		switch hook {
		case "MODULE_CHECK", "FIRMWARE_CHECK", "KEXEC_KERNEL_CHECK", "KEXEC_INITRAMFS_CHECK", "POLICY_CHECK":
			// These rules do not appraise a userspace program.
		default:
			return true
		}
	}
	return false
}
