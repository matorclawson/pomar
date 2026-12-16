package serviceupgrade

import (
	"bytes"
	"encoding/json"
	"errors"
)

// processSample is an observation, not proof of mapped executable bytes.
type processSample struct {
	PID          int    `json:"pid"`
	UID          uint32 `json:"uid"`
	Executable   string `json:"executable"`
	Seconds      uint64 `json:"startedSeconds"`
	Microseconds uint64 `json:"startedMicroseconds"`
}

// parseProcessSample validates the fixed sample-process response. The caller
// must independently establish the helper's custody and process continuity.
func parseProcessSample(raw []byte, pid int, uid uint32, executable string) (processSample, error) {
	var out processSample
	if len(raw) == 0 || len(raw) > 4096 || pid <= 1 || uid == 0 || executable == "" || uniqueJSON(raw) != nil {
		return out, errors.New("invalid process sample binding")
	}
	var fields map[string]json.RawMessage
	if json.Unmarshal(raw, &fields) != nil {
		return out, errors.New("invalid process sample")
	}
	keys := []string{"schema", "time", "pid", "uid", "executable", "startedSeconds", "startedMicroseconds", "residentBytes", "physicalFootprintBytes", "userCPUTimeNanoseconds", "systemCPUTimeNanoseconds"}
	if len(fields) != len(keys) {
		return out, errors.New("invalid process sample fields")
	}
	for _, k := range keys {
		if fields[k] == nil || bytes.Equal(bytes.TrimSpace(fields[k]), []byte("null")) {
			return out, errors.New("missing process sample field")
		}
	}
	var schema string
	if json.Unmarshal(fields["schema"], &schema) != nil || schema != "pomar.host-process-pressure/v1" || json.Unmarshal(raw, &out) != nil || out.PID != pid || out.UID != uid || out.Executable != executable || out.Seconds == 0 || out.Microseconds >= 1000000 {
		return processSample{}, errors.New("process sample identity refused")
	}
	return out, nil
}
