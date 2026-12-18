package capacity

import (
	"encoding/json"
	"os"
	"testing"

	"github.com/rodriveracom/pomar/internal/hostpolicy"
)

func TestPortableDiskAllowance(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/disk-allowance.json")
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
	if err := json.Unmarshal(data, &cases); err != nil {
		t.Fatal(err)
	}
	if len(cases) == 0 {
		t.Fatal("empty disk allowance contract")
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			disk := Disk{
				Used: c.Used, Avail: c.Available, Shared: c.Shared,
				FillLimit: hostpolicy.DiskLimit{Percent: c.Percent, Source: c.Source},
			}
			got, err := Evaluate(CI, nil, Host{CPUSlots: 16, MemoryBytes: 48 * GiB}, disk)
			switch c.Code {
			case "disk_invalid_counters", "disk_total_overflow":
				// Both refusals have the same diagnostic in the Go manager.
				if c.Expected != nil || err == nil || err.Error() != "capacity: invalid host or disk counters" {
					t.Fatalf("expected %s refusal with the existing Go diagnostic, got %v", c.Code, err)
				}
			case "ok":
				if err != nil || c.Expected == nil {
					t.Fatalf("expected a successful observation and a fixture result, got %v", err)
				}
				want := c.Expected
				wantLimit := hostpolicy.DiskLimit{Percent: want.Percent, Source: want.Source}
				if got.DiskFloor != want.Floor || got.DiskAllowance != want.Allowance || got.FillLimit != wantLimit {
					t.Errorf("floor %d, allowance %d, limit %+v; want floor %d, allowance %d, limit %+v",
						got.DiskFloor, got.DiskAllowance, got.FillLimit, want.Floor, want.Allowance, wantLimit)
				}
			default:
				t.Fatalf("unknown fixture code %q", c.Code)
			}
		})
	}
}
