package ocilayout

import (
	"archive/tar"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"os"
	"slices"
	"testing"
)

func TestPortableListedMarkerUpdate(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-listed-marker-update.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID, Flag, Body, Target, Marker, Child string
		Refusal                               *string
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	const target, marker = "opt/item", "opt/.wh.item"
	const child = marker + "/child"
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			if len(c.Flag) != 1 {
				t.Fatal("expected one decoded type byte")
			}
			upper := entry{name: marker, typ: c.Flag[0], body: c.Body}
			if upper.typ == tar.TypeSymlink {
				upper.link = target
			}
			l := newLayout(t)
			img := l.image(imageOpts{}, tarEntries(t, entry{name: target, body: "lower"}, entry{name: child, body: "lower"}), tarEntries(t, upper))
			l.root(img)
			r, err := CheckFiles(l.dir, img.Digest, map[string]string{
				target: sum("lower"), child: sum("lower"), marker: sum(c.Body),
			})
			if !errors.Is(err, ErrRefused) {
				t.Fatalf("CheckFiles: %v", err)
			}
			want := map[string]string{target: c.Target, marker: c.Marker, child: c.Child}
			got := map[string]string{}
			for _, f := range r.Files {
				got[f.Path] = f.Result
			}
			var refusals []string
			if c.Refusal != nil {
				refusals = append(refusals, *c.Refusal)
			}
			bad := 0
			for _, result := range want {
				if result != "ok" {
					bad++
				}
			}
			if bad > 0 {
				refusals = append(refusals, fmt.Sprintf("%d of 3 listed files are not as listed (see files)", bad))
			}
			if !maps.Equal(got, want) || !slices.Equal(r.Refusals, refusals) {
				t.Fatalf("got %v, %v; want %v, %v", got, r.Refusals, want, refusals)
			}
		})
	}
}
