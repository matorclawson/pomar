package seatterm

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"slices"
	"strings"
	"syscall"

	"golang.org/x/sys/unix"
)

const (
	snapshotPolicyDir       = "/etc/pomar"
	snapshotPolicyName      = "linux-snapshot-policy.json"
	snapshotPolicySchema    = "pomar.linux-snapshot-policy/v1"
	snapshotPolicyRefresh   = "pomar host check"
	linuxLSMPath            = "sys/kernel/security/lsm"
	linuxBootIDPath         = "proc/sys/kernel/random/boot_id"
	maxSnapshotPolicyRecord = 4096
)

type snapshotPolicyRecord struct {
	Schema             string            `json:"schema"`
	Boot               string            `json:"boot_id"`
	IMAActive          bool              `json:"ima_active"`
	IMASHA256          string            `json:"ima_policy_sha256,omitempty"`
	Decision           string            `json:"decision"`
	Observation        string            `json:"observation"`
	IMABasis           string            `json:"ima_basis,omitempty"`
	KernelConfigSHA256 string            `json:"kernel_config_sha256,omitempty"`
	KernelOptions      map[string]string `json:"kernel_config_options,omitempty"`
}

func snapshotPolicyHost(host fs.FS) (boot string, active bool, err error) {
	bootID, err := fs.ReadFile(host, linuxBootIDPath)
	if err != nil {
		return "", false, fmt.Errorf("read Linux boot identity: %w", err)
	}
	boot = strings.TrimSpace(string(bootID))
	if boot == "" {
		return "", false, errors.New("Linux boot identity is empty")
	}
	modules, err := fs.ReadFile(host, linuxLSMPath)
	if err != nil {
		return "", false, fmt.Errorf("read active Linux security modules: %w", err)
	}
	names := strings.Split(strings.TrimSpace(string(modules)), ",")
	for _, name := range names {
		if name == "" || strings.ContainsFunc(name, func(r rune) bool {
			return !(r >= 'a' && r <= 'z' || r >= '0' && r <= '9' || r == '_')
		}) {
			return "", false, errors.New("active Linux security module list is empty or malformed")
		}
	}
	return boot, slices.Contains(names, "ima"), nil
}

func trustedPolicyFile(info fs.FileInfo) bool {
	owner, ok := info.Sys().(*syscall.Stat_t)
	return ok && owner.Uid == 0 && owner.Nlink == 1 && info.Mode().IsRegular() && info.Mode().Perm()&0o022 == 0
}

func openSnapshotPolicyDir(create bool) (*os.File, error) {
	if create {
		if err := os.Mkdir(snapshotPolicyDir, 0o755); err != nil && !errors.Is(err, fs.ErrExist) {
			return nil, err
		}
	}
	fd, err := unix.Open(snapshotPolicyDir, unix.O_DIRECTORY|unix.O_RDONLY|unix.O_NOFOLLOW|unix.O_CLOEXEC, 0)
	if err != nil {
		return nil, err
	}
	dir := os.NewFile(uintptr(fd), snapshotPolicyDir)
	info, err := dir.Stat()
	if err == nil {
		owner, ok := info.Sys().(*syscall.Stat_t)
		if !ok || owner.Uid != 0 || info.Mode().Perm()&0o022 != 0 {
			err = errors.New("policy directory must be root-owned and cannot be writable by group or others")
		}
	}
	if err != nil {
		dir.Close()
		return nil, err
	}
	return dir, nil
}

func readSnapshotPolicyRecord() ([]byte, error) {
	dir, err := openSnapshotPolicyDir(false)
	if err != nil {
		return nil, err
	}
	defer dir.Close()
	fd, err := unix.Openat(int(dir.Fd()), snapshotPolicyName, unix.O_RDONLY|unix.O_NOFOLLOW|unix.O_CLOEXEC|unix.O_NONBLOCK, 0)
	if err != nil {
		return nil, err
	}
	file := os.NewFile(uintptr(fd), snapshotPolicyName)
	defer file.Close()
	info, err := file.Stat()
	if err != nil {
		return nil, err
	}
	if !trustedPolicyFile(info) {
		return nil, errors.New("policy record must be a root-owned regular file with one link and cannot be writable by group or others")
	}
	raw, err := io.ReadAll(io.LimitReader(file, maxSnapshotPolicyRecord+1))
	if len(raw) > maxSnapshotPolicyRecord {
		return nil, errors.New("policy record is too large")
	}
	return raw, err
}

func acceptSnapshotPolicyRecord(host fs.FS, read func() ([]byte, error)) error {
	raw, err := read()
	if err != nil {
		return err
	}
	var record snapshotPolicyRecord
	if err := json.Unmarshal(raw, &record); err != nil {
		return err
	}
	boot, active, err := snapshotPolicyHost(host)
	if err != nil {
		return err
	}
	if record.Schema != snapshotPolicySchema || record.Boot != boot || record.IMAActive != active {
		return errors.New("policy record does not match this boot and active IMA state")
	}
	if record.Decision != "allow" {
		return fmt.Errorf("reviewed host policy refuses pinned launch: %s", record.Observation)
	}
	if !active {
		return errors.New("policy record does not identify a reviewed active IMA policy")
	}
	switch record.IMABasis {
	case "policy-read":
		if !validSnapshotPolicyDigest(record.IMASHA256) {
			return errors.New("policy record lacks the reviewed active IMA policy digest")
		}
	case "origin-inferred":
		if !validSnapshotPolicyDigest(record.KernelConfigSHA256) {
			return errors.New("policy record lacks the running kernel config digest")
		}
		for _, key := range requiredIMAKernelOptions {
			if record.KernelOptions[key] != "n" {
				return fmt.Errorf("policy record does not prove %s disabled", key)
			}
		}
	default:
		return errors.New("policy record lacks a recognized IMA evidence basis")
	}
	return nil
}

func validSnapshotPolicyDigest(value string) bool {
	digest, err := hex.DecodeString(value)
	return err == nil && len(digest) == sha256.Size
}

func checkServiceSnapshotExecPolicy(host fs.FS, readRecord func() ([]byte, error)) error {
	return assessSnapshotExecPolicy(host, func(policy []byte, err error) error {
		if errors.Is(err, fs.ErrNotExist) {
			_, active, probeErr := snapshotPolicyHost(host)
			if probeErr != nil {
				return fmt.Errorf("cannot establish active IMA state: %w; have the host administrator run %q", probeErr, snapshotPolicyRefresh)
			}
			if !active {
				return nil
			}
		} else if !errors.Is(err, fs.ErrPermission) {
			return checkIMAAppraisal(policy, err)
		}
		if err := acceptSnapshotPolicyRecord(host, readRecord); err != nil {
			return fmt.Errorf("IMA policy is unreadable and its review record is unusable: %w; have the host administrator run %q", err, snapshotPolicyRefresh)
		}
		return nil
	})
}

func reviewSnapshotExecPolicy(host fs.FS) (snapshotPolicyRecord, error) {
	boot, active, refusal := snapshotPolicyHost(host)
	record := snapshotPolicyRecord{Schema: snapshotPolicySchema, Boot: boot, IMAActive: active,
		Decision: "allow", Observation: "no incompatible execution policy observed"}
	if refusal == nil {
		refusal = assessSnapshotExecPolicy(host, func(policy []byte, err error) error {
			if active && err != nil {
				if !errors.Is(err, fs.ErrPermission) && !errors.Is(err, fs.ErrNotExist) {
					return fmt.Errorf("read active IMA policy: %w", err)
				}
				record.IMABasis = "origin-inferred"
				configDigest, options, originErr := readIMAKernelOrigin(host)
				record.KernelConfigSHA256 = configDigest
				record.KernelOptions = options
				if originErr != nil {
					return fmt.Errorf("read active IMA policy: %v; origin check: %w", err, originErr)
				}
				record.Observation = "the running kernel configuration excludes IMA appraisal and architecture policy"
				return nil
			}
			if active {
				record.IMABasis = "policy-read"
				digest := sha256.Sum256(policy)
				record.IMASHA256 = hex.EncodeToString(digest[:])
			}
			return checkIMAAppraisal(policy, err)
		})
	}
	if refusal != nil {
		record.Decision = "refuse"
		record.Observation = refusal.Error()
	}

	return record, refusal
}

// RefreshSnapshotExecPolicy writes the root-authorized Linux host check result.
// The live service still checks the policies available under its credentials.
func RefreshSnapshotExecPolicy() error {
	if os.Geteuid() != 0 {
		return errors.New("Linux host check must be run by the host administrator")
	}
	record, refusal := reviewSnapshotExecPolicy(os.DirFS("/"))

	dir, err := openSnapshotPolicyDir(true)
	if err != nil {
		return err
	}
	defer dir.Close()
	tmp, err := os.CreateTemp(snapshotPolicyDir, ".linux-snapshot-policy-")
	if err != nil {
		return err
	}
	defer os.Remove(tmp.Name())
	defer tmp.Close()
	if err := json.NewEncoder(tmp).Encode(record); err != nil {
		return err
	}
	if err := tmp.Chmod(0o644); err != nil {
		return err
	}
	if err := tmp.Sync(); err != nil {
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	if err := os.Rename(tmp.Name(), snapshotPolicyDir+"/"+snapshotPolicyName); err != nil {
		return err
	}
	if err := dir.Sync(); err != nil {
		return err
	}
	return refusal
}
