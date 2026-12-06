package ocilayout

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

func TestPortableReportReference(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-report-reference.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID, Expected string
		Annotations  map[string]string
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			d := l.image(imageOpts{}, tarOf(t, osRelease))
			d.Annotations = c.Annotations
			top, err := json.Marshal(index{MediaType: OCIIndex, Manifests: []Descriptor{d}})
			if err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(l.dir, "index.json"), top, 0600); err != nil {
				t.Fatal(err)
			}
			report, err := Check(l.dir, d.Digest)
			if err != nil {
				t.Fatal(err)
			}
			if report.Reference != c.Expected {
				t.Fatalf("reference = %q, want %q", report.Reference, c.Expected)
			}
		})
	}
}
