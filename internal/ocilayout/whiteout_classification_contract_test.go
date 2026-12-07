package ocilayout

import (
	"archive/tar"
	"encoding/json"
	"errors"
	"os"
	"slices"
	"testing"
)

func TestPortableWhiteoutClassification(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-whiteout-classification.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID, Path, Flag, Body, Kind, Listed string
		Removed                            bool
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			if len(c.Flag) != 1 {
				t.Fatal("expected one decoded type byte")
			}
			target := c.Listed
			upper := entry{name: c.Path, typ: c.Flag[0], body: c.Body}
			if upper.typ == tar.TypeSymlink || upper.typ == tar.TypeLink {
				upper.link = target
			}
			l := newLayout(t)
			img := l.image(imageOpts{}, tarEntries(t, entry{name: target, body: "lower"}), tarEntries(t, upper))
			l.root(img)
			report, err := CheckFiles(l.dir, img.Digest, map[string]string{target: sum("lower")})
			result := "ok"
			var refusals []string
			switch c.Kind {
			case "ordinary", "valid":
			case "invalid":
				refusals = []string{c.Path + " is named as a whiteout but is not an empty regular file"}
			default:
				t.Fatalf("unknown fixture kind %q", c.Kind)
			}
			if c.Removed {
				result = "missing"
				refusals = append(refusals, "1 of 1 listed files are not as listed (see files)")
			}
			if (len(refusals) == 0 && err != nil) || (len(refusals) != 0 && !errors.Is(err, ErrRefused)) {
				t.Fatalf("CheckFiles: %v", err)
			}
			if !slices.Equal(report.Refusals, refusals) || len(report.Files) != 1 || report.Files[0].Path != target || report.Files[0].Result != result {
				t.Fatalf("files %v, refusals %v; want %s, %v", report.Files, report.Refusals, result, refusals)
			}
		})
	}
}
