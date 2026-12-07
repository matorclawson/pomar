package ocilayout

import (
	"encoding/json"
	"fmt"
	"os"
	"testing"
)

func TestPortableRootMedia(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-root-media.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID, Kind  string
		MediaType string `json:"media_type"`
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			image := l.image(imageOpts{}, tarOf(t, osRelease))
			root := image
			switch c.Kind {
			case "manifest", "unsupported":
				root.MediaType = c.MediaType
			case "index":
				root = l.json(c.MediaType, index{MediaType: c.MediaType, Manifests: []Descriptor{arm64(image)}})
			default:
				t.Fatalf("unknown fixture kind %q", c.Kind)
			}
			l.root(root)
			r, err := Check(l.dir, image.Digest)
			if c.Kind == "unsupported" {
				want := fmt.Sprintf("ocilayout: the root's media type %q is not an image index or manifest", c.MediaType)
				if r != nil || err == nil || err.Error() != want {
					t.Fatalf("want refusal %q, got report %+v and error %v", want, r, err)
				}
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			if r.Root != root.Digest || r.RootMediaType != c.MediaType || r.Manifest != image.Digest {
				t.Fatalf("unexpected root or selected manifest: %+v", r)
			}
		})
	}
}
