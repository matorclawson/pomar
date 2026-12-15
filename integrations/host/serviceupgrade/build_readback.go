package serviceupgrade

import (
	"bytes"
	"encoding/json"
	"errors"
	"io"
)

// checkBuildReadback compares a bounded manager response with an independently
// established target. It does not authenticate the connection or the target.
func checkBuildReadback(raw []byte, version, source string) error {
	if len(raw) == 0 || len(raw) > 4096 || version == "" || version == "unknown" || !hex40.MatchString(source) || uniqueJSON(raw) != nil {
		return errors.New("invalid manager build readback or target")
	}
	var fields map[string]json.RawMessage
	if json.Unmarshal(raw, &fields) != nil || len(fields) != 3 || fields["schema"] == nil || fields["version"] == nil || fields["source"] == nil {
		return errors.New("invalid manager build readback fields")
	}
	var got struct {
		Schema  string `json:"schema"`
		Version string `json:"version"`
		Source  string `json:"source"`
	}
	d := json.NewDecoder(bytes.NewReader(raw))
	d.DisallowUnknownFields()
	if d.Decode(&got) != nil || d.Decode(new(any)) != io.EOF || got.Schema != "pomar.manager-build/v1" || got.Version != version || got.Source != source {
		return errors.New("manager build readback differs from target")
	}
	return nil
}
