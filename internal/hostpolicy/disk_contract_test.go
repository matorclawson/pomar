package hostpolicy

import (
	"encoding/hex"
	"encoding/json"
	"os"
	"testing"
)

func TestPortableDiskFillLimit(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/disk-fill-limit.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		InputHex string `json:"input_hex"`
		Percent  int    `json:"percent"`
		Accepted bool   `json:"accepted"`
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		input, err := hex.DecodeString(c.InputHex)
		if err != nil {
			t.Fatal(err)
		}
		want := DiskLimit{Percent: c.Percent, Source: "policy"}
		if !c.Accepted {
			want.Source = "built-in default (policy invalid)"
		}
		if got := parseDiskLimit("policy", input); got != want {
			t.Errorf("%x: got %+v, want %+v", input, got, want)
		}
	}
}
