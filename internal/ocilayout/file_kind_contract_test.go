package ocilayout

import (
	"archive/tar"
	"encoding/json"
	"errors"
	"maps"
	"os"
	"testing"
)

func TestPortableFileKind(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-file-kind.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct{ Flag, Direct, Child string }
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.Flag, func(t *testing.T) {
			if len(c.Flag) != 1 {
				t.Fatal("expected one type byte")
			}
			const item = "opt/item"
			child, sibling := item+"/child", item+"s"
			e := entry{name: item, typ: c.Flag[0]}
			switch e.typ {
			case tar.TypeReg:
				e.body = "upper"
			case tar.TypeSymlink, tar.TypeLink:
				e.link = sibling
			}
			l := newLayout(t)
			img := l.image(imageOpts{},
				tarEntries(t, entry{name: child, body: "lower"}, entry{name: sibling, body: "lower"}),
				tarEntries(t, e))
			l.root(img)
			report, err := CheckFiles(l.dir, img.Digest, map[string]string{
				item: sum("upper"), child: sum("lower"), sibling: sum("lower"),
			})
			if !errors.Is(err, ErrRefused) {
				t.Fatalf("CheckFiles: %v", err)
			}
			got := map[string]string{}
			for _, file := range report.Files {
				got[file.Path] = file.Result
			}
			want := map[string]string{item: c.Direct, child: c.Child, sibling: "ok"}
			if !maps.Equal(got, want) {
				t.Fatalf("got %v, want %v", got, want)
			}
		})
	}
}
