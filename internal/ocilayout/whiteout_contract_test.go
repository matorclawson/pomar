package ocilayout

import (
	"encoding/json"
	"errors"
	"os"
	"testing"
)

func TestPortableWhiteout(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-whiteout.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID, Marker, Path  string
		Removed, Recreate bool
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			layers := [][]byte{
				tarEntries(t, entry{name: c.Path, body: "lower"}),
				tarEntries(t, entry{name: c.Marker}),
			}
			check := func(body string, missing bool) {
				t.Helper()
				img := l.image(imageOpts{}, layers...)
				l.root(img)
				r, err := CheckFiles(l.dir, img.Digest, map[string]string{c.Path: sum(body)})
				result := "ok"
				if missing {
					result = "missing"
				}
				if (missing && !errors.Is(err, ErrRefused)) || (!missing && err != nil) {
					t.Fatalf("CheckFiles: %v", err)
				}
				if len(r.Files) != 1 || r.Files[0].Path != c.Path || r.Files[0].Result != result {
					t.Fatalf("files %v, want %s for %s", r.Files, result, c.Path)
				}
			}
			check("lower", c.Removed)
			if c.Recreate {
				layers = append(layers, tarEntries(t, entry{name: c.Path, body: "upper"}))
				check("upper", false)
			}
		})
	}
}
