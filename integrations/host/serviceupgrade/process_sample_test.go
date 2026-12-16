package serviceupgrade

import (
	"strings"
	"testing"
)

func TestProcessSampleBinding(t *testing.T) {
	valid := `{"schema":"pomar.host-process-pressure/v1","time":"now","pid":123,"uid":410,"executable":"/fixed/pomar","startedSeconds":1234,"startedMicroseconds":5678,"residentBytes":0,"physicalFootprintBytes":0,"userCPUTimeNanoseconds":0,"systemCPUTimeNanoseconds":0}`
	sample, err := parseProcessSample([]byte(valid), 123, 410, "/fixed/pomar")
	if err != nil || sample.Microseconds != 5678 {
		t.Fatalf("sample: %+v %v", sample, err)
	}
	for name, raw := range map[string]string{
		"duplicate":   strings.Replace(valid, `"pid":123`, `"pid":123,"pid":123`, 1),
		"case alias":  strings.Replace(valid, `"uid":410`, `"UID":410`, 1),
		"wrong pid":   strings.Replace(valid, `"pid":123`, `"pid":124`, 1),
		"wrong uid":   strings.Replace(valid, `"uid":410`, `"uid":411`, 1),
		"wrong path":  strings.Replace(valid, `/fixed/pomar`, `/other`, 1),
		"bad birth":   strings.Replace(valid, `"startedSeconds":1234`, `"startedSeconds":0`, 1),
		"null micros": strings.Replace(valid, `"startedMicroseconds":5678`, `"startedMicroseconds":null`, 1),
		"bad micros":  strings.Replace(valid, `"startedMicroseconds":5678`, `"startedMicroseconds":1000000`, 1),
		"trailing":    valid + `{}`,
	} {
		t.Run(name, func(t *testing.T) {
			if _, err := parseProcessSample([]byte(raw), 123, 410, "/fixed/pomar"); err == nil {
				t.Fatal("invalid sample accepted")
			}
		})
	}
}
