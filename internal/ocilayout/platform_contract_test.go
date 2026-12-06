package ocilayout

import (
	"encoding/json"
	"os"
	"testing"
)

func TestPortablePlatformRole(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-platform-role.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID       string
		Platform *Platform
		Role     platformRole
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			if got := classifyPlatform(c.Platform); got != c.Role {
				t.Errorf("got %q, want %q", got, c.Role)
			}
		})
	}
}
