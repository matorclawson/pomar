package capacity

import (
	"encoding/json"
	"errors"
	"os"
	"testing"

	"github.com/rodriveracom/pomar/internal/hostpolicy"
)

func TestPortableDiskAllowance(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/cases/disk-allowance.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID, Source, Code string
		Used, Available  int64
		Shared           bool
		Percent          int
		Expected         *struct {
			Floor, Allowance int64
			Percent          int
			Source           string
		}
	}
	if err := json.Unmarshal(raw, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			d := Disk{Used: c.Used, Avail: c.Available, Shared: c.Shared, FillLimit: hostpolicy.DiskLimit{Percent: c.Percent, Source: c.Source}}
			got, err := Evaluate(CI, nil, Host{CPUSlots: 16, MemoryBytes: 48 * GiB}, d)
			if c.Expected == nil {
				var refusal DiskCounterError
				if !errors.As(err, &refusal) || string(refusal) != c.Code || err.Error() != "capacity: invalid host or disk counters" {
					t.Fatalf("got %v (%q), want %q", err, refusal, c.Code)
				}
				return
			}
			if err != nil || c.Code != "ok" {
				t.Fatalf("expected success, got %v; fixture code %q", err, c.Code)
			}
			want := c.Expected
			if got.DiskFloor != want.Floor || got.DiskAllowance != want.Allowance || got.FillLimit.Percent != want.Percent || got.FillLimit.Source != want.Source {
				t.Errorf("floor %d, allowance %d, limit %+v; want %+v", got.DiskFloor, got.DiskAllowance, got.FillLimit, want)
			}
		})
	}
}
