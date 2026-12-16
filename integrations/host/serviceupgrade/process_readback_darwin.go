//go:build darwin

package serviceupgrade

import (
	"context"
	"errors"
	"strconv"
)

// observeManagerBuild is a diagnostic building block only. It does not prove
// the mapped image matches the pinned binary or authenticate the expected
// release metadata. It must not authorize opening admission.
func (n *Native) observeManagerBuild(ctx context.Context, version, source string) error {
	build := n.M.Target
	target := true
	if n.rollback {
		build = n.M.Baseline
		target = false
	}
	helper := bindir + "/pomar-host"
	sample := func(pid int) (processSample, error) {
		if _, err := pinnedFile(helper, build.Binaries["pomar-host"]); err != nil {
			return processSample{}, err
		}
		if err := n.signature(ctx, helper, "pomar-host", target); err != nil {
			return processSample{}, err
		}
		raw, err := command(ctx, nil, "/usr/bin/sudo", "-n", "-u", "_pomar", "-H", helper, "sample-process", "--pid", strconv.Itoa(pid), "--samples", "1")
		if err != nil {
			return processSample{}, err
		}
		if _, err := pinnedFile(helper, build.Binaries["pomar-host"]); err != nil {
			return processSample{}, err
		}
		return parseProcessSample(raw, pid, n.M.OwnerUID, bindir+"/pomar")
	}
	pid, birth, err := n.process(ctx)
	if err != nil {
		return err
	}
	before, err := sample(pid)
	if err != nil {
		return err
	}
	watch, err := watchProcess(pid)
	if err != nil {
		return err
	}
	defer watch.close()
	registered, err := sample(pid)
	if err != nil || before != registered || watch.unchanged() != nil {
		return errors.New("manager identity changed during watch registration")
	}
	if err := readBuildPeer(ctx, ownerSocket, int(n.M.OwnerUID), pid, version, source); err != nil {
		return err
	}
	after, err := sample(pid)
	if err != nil || before != after {
		return errors.New("manager identity changed during build readback")
	}
	endPID, endBirth, err := n.process(ctx)
	if err != nil || endPID != pid || endBirth != birth || watch.unchanged() != nil {
		return errors.New("manager continuity unavailable")
	}
	return nil
}
