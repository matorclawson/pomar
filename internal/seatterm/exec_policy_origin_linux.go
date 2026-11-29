package seatterm

import (
	"compress/gzip"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"strings"
)

const runningKernelConfig = "proc/config.gz"
const maxRunningKernelConfig = 4 << 20

var requiredIMAKernelOptions = [...]string{"CONFIG_IMA_APPRAISE", "CONFIG_IMA_ARCH_POLICY"}

func readIMAKernelOrigin(host fs.FS) (digest string, options map[string]string, err error) {
	file, err := host.Open(runningKernelConfig)
	if err != nil {
		return "", nil, fmt.Errorf("open the running kernel config /%s: %w", runningKernelConfig, err)
	}
	defer file.Close()
	config, err := gzip.NewReader(file)
	if err != nil {
		return "", nil, fmt.Errorf("decode the running kernel config /%s: %w", runningKernelConfig, err)
	}
	defer config.Close()
	data, err := io.ReadAll(io.LimitReader(config, maxRunningKernelConfig+1))
	if err != nil {
		return "", nil, fmt.Errorf("read the running kernel config /%s: %w", runningKernelConfig, err)
	}
	if len(data) > maxRunningKernelConfig {
		return "", nil, errors.New("running kernel config exceeds the size limit")
	}
	sum := sha256.Sum256(data)
	digest = hex.EncodeToString(sum[:])
	options = make(map[string]string, len(requiredIMAKernelOptions))
	for line := range strings.SplitSeq(string(data), "\n") {
		for _, key := range requiredIMAKernelOptions {
			var value string
			if line == "# "+key+" is not set" {
				value = "n"
			} else if v, ok := strings.CutPrefix(line, key+"="); ok {
				value = v
			} else {
				continue
			}
			if _, found := options[key]; found {
				return digest, options, fmt.Errorf("running kernel config repeats %s", key)
			}
			options[key] = value
		}
	}
	for _, key := range requiredIMAKernelOptions {
		if options[key] != "n" {
			return digest, options, fmt.Errorf("running kernel config does not prove %s disabled", key)
		}
	}
	return digest, options, nil
}
