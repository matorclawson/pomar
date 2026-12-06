package ocilayout

import (
	"encoding/json"
	"errors"
	"os"
	"testing"
)

func TestPortableConfigPlatform(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-config-platform.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID       string
		Platform Platform
		Name     string
		Refusal  *string
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			m := l.image(imageOpts{platform: &c.Platform}, tarOf(t, osRelease))
			l.root(m)
			report, err := Check(l.dir, m.Digest)
			if report == nil || report.Platform != c.Name {
				t.Fatalf("want platform %q, got report %+v, err %v", c.Name, report, err)
			}
			if c.Refusal == nil {
				if err != nil || len(report.Refusals) != 0 {
					t.Fatalf("unexpected refusals %q, err %v", report.Refusals, err)
				}
				return
			}
			if !errors.Is(err, ErrRefused) || len(report.Refusals) != 1 || report.Refusals[0] != *c.Refusal {
				t.Fatalf("want refusal %q, got %q, err %v", *c.Refusal, report.Refusals, err)
			}
		})
	}
}
