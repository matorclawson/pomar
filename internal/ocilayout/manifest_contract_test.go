package ocilayout

import (
	"encoding/json"
	"os"
	"reflect"
	"strings"
	"testing"
)

func TestPortableFilesManifest(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/cases/image-files-manifest.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		Root, Manifest string
		Files          map[string]string
	}
	if err := json.Unmarshal(raw, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("fixtures: %v", err)
	}
	for i, c := range cases {
		got, err := ParseFilesManifest(strings.NewReader(c.Manifest), c.Root)
		if (err != nil) != (c.Files == nil) || !reflect.DeepEqual(got, c.Files) {
			t.Errorf("case %d: %v %v", i, got, err)
		}
	}
}
