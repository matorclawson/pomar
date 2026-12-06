package ocilayout

import (
	"encoding/json"
	"errors"
	"os"
	"slices"
	"testing"
)

func TestPortableConfigEnv(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-config-env.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID                     string
		Entries, Env, Refusals []string
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			m := l.image(imageOpts{env: c.Entries}, tarOf(t, osRelease))
			l.root(m)
			report, err := Check(l.dir, m.Digest)
			if len(c.Refusals) == 0 && err != nil || len(c.Refusals) > 0 && !errors.Is(err, ErrRefused) {
				t.Fatalf("unexpected check result: %v", err)
			}
			if report == nil || report.Env == nil || !slices.Equal(report.Env, c.Env) || !slices.Equal(report.Refusals, c.Refusals) {
				t.Fatal("config environment or refusals differ from fixture")
			}
		})
	}
}
