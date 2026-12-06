package ocilayout

import (
	"encoding/hex"
	"encoding/json"
	"os"
	"testing"
)

func TestPortableOSRelease(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/cases/oci-os-release.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID       string
		Text     *string
		InputHex string            `json:"input_hex"`
		Expected map[string]string `json:"expected_hex"`
	}
	if err := json.Unmarshal(raw, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			var input []byte
			if c.Text != nil {
				input = []byte(*c.Text)
			} else {
				b, err := hex.DecodeString(c.InputHex)
				if err != nil {
					t.Fatal(err)
				}
				input = b
			}
			got := parseOSRelease(input)
			if len(got) != len(c.Expected) {
				t.Fatalf("got %d fields, want %d", len(got), len(c.Expected))
			}
			for field, want := range c.Expected {
				value, ok := got[field]
				if !ok || hex.EncodeToString([]byte(value)) != want {
					t.Errorf("field %s: got %x, want %s", field, value, want)
				}
			}
		})
	}
}
