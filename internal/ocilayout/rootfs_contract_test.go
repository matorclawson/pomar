package ocilayout

import (
	"encoding/json"
	"fmt"
	"os"
	"testing"
)

func TestPortableRootFS(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-rootfs.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID, Type string
		DiffIDs  int `json:"diff_ids"`
		Layers   int
		Valid    bool
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			raw := tarOf(t, osRelease)
			var cfg config
			cfg.OS, cfg.Architecture = "linux", "arm64"
			cfg.RootFS.Type = c.Type
			for range c.DiffIDs {
				cfg.RootFS.DiffIDs = append(cfg.RootFS.DiffIDs, digest(raw))
			}
			m := manifest{MediaType: OCIManifest, Config: l.json("application/vnd.oci.image.config.v1+json", cfg)}
			for range c.Layers {
				m.Layers = append(m.Layers, l.blob("application/vnd.oci.image.layer.v1.tar", raw))
			}
			root := l.json(OCIManifest, m)
			l.root(root)
			report, err := Check(l.dir, root.Digest)
			if c.Valid {
				if err != nil || report == nil || len(report.Layers) != c.Layers {
					t.Fatalf("unexpected report %+v, error %v", report, err)
				}
				return
			}
			want := fmt.Sprintf("ocilayout: the config names %d diff IDs (rootfs type %q) for %d layers", c.DiffIDs, c.Type, c.Layers)
			if report != nil || err == nil || err.Error() != want {
				t.Fatalf("want error %q, got %+v, %v", want, report, err)
			}
		})
	}
}
