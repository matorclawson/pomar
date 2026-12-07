package ocilayout

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"testing"
)

func TestPortableManifestPin(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-manifest-pin.json")
	if err != nil {
		t.Fatal(err)
	}
	var fixture struct {
		Config, Manifest, Selected string
		Cases                      []struct{ ID, Pin, Outcome string }
	}
	if err := json.Unmarshal(data, &fixture); err != nil || len(fixture.Cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	l := newLayout(t)
	l.blob("application/vnd.oci.image.config.v1+json", []byte(fixture.Config))
	image := l.blob(OCIManifest, []byte(fixture.Manifest))
	if image.Digest != fixture.Selected {
		t.Fatal("fixture manifest digest mismatch")
	}
	l.root(l.json(OCIIndex, index{MediaType: OCIIndex, Manifests: []Descriptor{arm64(image)}}))
	for _, c := range fixture.Cases {
		t.Run(c.ID, func(t *testing.T) {
			dir := l.dir
			if c.Outcome == "invalid" {
				dir = filepath.Join(l.dir, "missing")
			}
			r, err := CheckFiles(dir, c.Pin, nil)
			switch c.Outcome {
			case "invalid":
				want := fmt.Sprintf("ocilayout: the pin %q is not a sha256 digest", c.Pin)
				if r != nil || err == nil || err.Error() != want {
					t.Fatalf("want early pin error %q, got %+v, %v", want, r, err)
				}
			case "matched":
				if err != nil || r == nil || r.Manifest != fixture.Selected || len(r.Refusals) != 0 {
					t.Fatalf("unexpected report %+v, err %v", r, err)
				}
			case "refused":
				reason := fmt.Sprintf("the linux/arm64 manifest is %s, not the pinned %s", fixture.Selected, c.Pin)
				if !errors.Is(err, ErrRefused) || r == nil || r.Manifest != fixture.Selected || !slices.Equal(r.Refusals, []string{reason}) {
					t.Fatalf("unexpected report %+v, err %v", r, err)
				}
			default:
				t.Fatalf("unknown outcome %q", c.Outcome)
			}
		})
	}
}
