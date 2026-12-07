package ocilayout

import (
	"encoding/json"
	"fmt"
	"os"
	"testing"
)

func TestPortableLayerMedia(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-layer-media.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct{ ID, Media, Encoding string }
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			raw := tarOf(t, osRelease)
			stored := raw
			switch c.Encoding {
			case "gzip":
				stored = gz(t, raw)
			case "tar", "unsupported":
			default:
				t.Fatalf("unknown fixture encoding %q", c.Encoding)
			}
			var cfg config
			cfg.OS, cfg.Architecture, cfg.RootFS.Type = "linux", "arm64", "layers"
			cfg.RootFS.DiffIDs = []string{digest(raw)}
			layer := l.blob(c.Media, stored)
			root := l.json(OCIManifest, manifest{MediaType: OCIManifest, Config: l.json("application/vnd.oci.image.config.v1+json", cfg), Layers: []Descriptor{layer}})
			l.root(root)
			r, err := Check(l.dir, root.Digest)
			if c.Encoding == "unsupported" {
				want := fmt.Sprintf("ocilayout: layer media type %q is not checked here (uncompressed or gzip only)", c.Media)
				if r != nil || err == nil || err.Error() != want {
					t.Fatalf("want %q, got report %+v, err %v", want, r, err)
				}
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			if len(r.Layers) != 1 || r.Layers[0].Digest != layer.Digest || r.Layers[0].DiffID != digest(raw) || r.Layers[0].MediaType != c.Media {
				t.Fatalf("unexpected layers %+v", r.Layers)
			}
		})
	}
}
