package ocilayout

import (
	"archive/tar"
	"encoding/json"
	"maps"
	"os"
	"strings"
	"testing"
)

func TestPortableOSReleaseSelection(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-os-release-selection.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID    string
		Files []struct {
			Path, Body string
			Size       int
			Symlink    bool
		}
		Report map[string]string
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			var layers [][]byte
			for _, f := range c.Files {
				e := entry{name: f.Path, body: f.Body}
				if f.Size > 0 {
					e.body += strings.Repeat(" ", f.Size-len(e.body))
				}
				if f.Symlink {
					e.typ = tar.TypeSymlink
					e.link = "/usr/lib/os-release"
				}
				layers = append(layers, tarEntries(t, e))
			}
			img := l.image(imageOpts{}, layers...)
			l.root(img)
			report, err := Check(l.dir, img.Digest)
			if err != nil {
				t.Fatal(err)
			}
			if (report.OSRelease == nil) != (c.Report == nil) || !maps.Equal(report.OSRelease, c.Report) {
				t.Fatalf("got %#v, want %#v", report.OSRelease, c.Report)
			}
		})
	}
}
