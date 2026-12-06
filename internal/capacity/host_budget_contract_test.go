package capacity

import (
	"encoding/json"
	"errors"
	"os"
	"testing"
)

func TestPortableHostBudget(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/host-budget.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID, Code                     string
		Hardware, Available, Request [2]int64
		Error                        *string
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid host budget fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			h := HostFrom(int(c.Hardware[0]), c.Hardware[1])
			if h != (Host{CPUSlots: int(c.Available[0]), MemoryBytes: c.Available[1]}) {
				t.Fatalf("host after reserve: %+v", h)
			}
			got, err := h.WithBudget(int(c.Request[0]), c.Request[1])
			if c.Code != "ok" {
				var budgetErr *BudgetError
				if !errors.As(err, &budgetErr) || budgetErr.Code != c.Code || c.Error == nil {
					t.Fatalf("budget refusal: got %v; want code %q", err, c.Code)
				}
				if err == nil || err.Error() != *c.Error || got != (Host{}) {
					t.Fatalf("got %+v, %v; want %s", got, err, *c.Error)
				}
				return
			}
			if c.Error != nil || err != nil || got != (Host{CPUSlots: int(c.Request[0]), MemoryBytes: c.Request[1], Budget: true}) {
				t.Fatalf("budget: %+v, %v", got, err)
			}
		})
	}
}
