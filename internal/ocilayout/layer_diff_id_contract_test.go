package ocilayout

import (
	"encoding/json"
	"errors"
	"os"
	"slices"
	"testing"
)

func TestPortableLayerDiffID(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-layer-diff-id.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID     string
		Layers []struct {
			ZeroBytes          int `json:"zero_bytes"`
			Gzip               bool
			Declared, Observed string
		}
		Refusals []string
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			var cfg config
			cfg.OS, cfg.Architecture, cfg.RootFS.Type = "linux", "arm64", "layers"
			m := manifest{MediaType: OCIManifest}
			for _, layer := range c.Layers {
				// An empty tar archive with optional trailing zero padding.
				raw := make([]byte, layer.ZeroBytes)
				media := "application/vnd.oci.image.layer.v1.tar"
				if layer.Gzip {
					raw = gz(t, raw)
					media += "+gzip"
				}
				m.Layers = append(m.Layers, l.blob(media, raw))
				cfg.RootFS.DiffIDs = append(cfg.RootFS.DiffIDs, layer.Declared)
			}
			m.Config = l.json("application/vnd.oci.image.config.v1+json", cfg)
			root := l.json(OCIManifest, m)
			l.root(root)
			r, err := Check(l.dir, root.Digest)
			if len(c.Refusals) == 0 && err != nil || len(c.Refusals) > 0 && !errors.Is(err, ErrRefused) {
				t.Fatalf("unexpected error %v", err)
			}
			if r == nil || len(r.Layers) != len(c.Layers) || !slices.Equal(r.Refusals, c.Refusals) {
				t.Fatalf("unexpected report %+v", r)
			}
			for i, layer := range r.Layers {
				if layer.DiffID != c.Layers[i].Observed || layer.Digest != m.Layers[i].Digest {
					t.Fatalf("layer %d: unexpected evidence %+v", i, layer)
				}
			}
		})
	}
}
