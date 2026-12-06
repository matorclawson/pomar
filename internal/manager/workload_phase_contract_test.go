package manager

import (
	"encoding/json"
	"os"
	"testing"
)

func TestPortableWorkloadPhase(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/cases/manager-workload-phase.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID       string
		Window   string
		Partial  bool
		Expected *WorkloadPhase
	}
	if err := json.Unmarshal(raw, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			got := workloadPhase([]byte(c.Window), c.Partial)
			if got == nil || c.Expected == nil {
				if got != c.Expected {
					t.Fatalf("got %+v, want %+v", got, c.Expected)
				}
				return
			}
			if *got != *c.Expected {
				t.Fatalf("got %+v, want %+v", got, c.Expected)
			}
		})
	}
}
