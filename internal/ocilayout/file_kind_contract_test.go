package ocilayout

import (
	"archive/tar"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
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

func TestPortableTarKindLabels(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-tar-kind-labels.json")
	if err != nil {
		t.Fatal(err)
	}
	var labels []string
	if err := json.Unmarshal(data, &labels); err != nil || len(labels) != 256 {
		t.Fatalf("invalid byte table: %v", err)
	}
	for flag, expected := range labels {
		if got := tarKind(byte(flag)); got != expected {
			t.Errorf("flag %d: got %q, want %q", flag, got, expected)
		}
	}
}

func TestPortableTarLegacyFlag(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-tar-legacy-flag.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		Name          string
		Flag, Decoded byte
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		// Build a V7 header directly because tar.Writer normalizes legacy flags.
		var block [512]byte
		copy(block[:100], c.Name)
		copy(block[148:156], "        ")
		block[156] = c.Flag
		var checksum int
		for _, b := range block {
			checksum += int(b)
		}
		copy(block[148:156], fmt.Sprintf("%06o\x00 ", checksum))
		hdr, err := tar.NewReader(bytes.NewReader(block[:])).Next()
		if err != nil {
			t.Fatal(err)
		}
		if hdr.Typeflag != c.Decoded {
			t.Errorf("%s flag %d: got %d, want %d", c.Name, c.Flag, hdr.Typeflag, c.Decoded)
		}
	}
}
