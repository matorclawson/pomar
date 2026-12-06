package ocilayout

import (
	"encoding/json"
	"os"
	"strings"
	"testing"
)

func TestPortablePlatformRole(t *testing.T) {
	data, err := os.ReadFile("../../contracts/v1/cases/oci-platform-role.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID       string
		Platform json.RawMessage
		Role     string
	}
	if err := json.Unmarshal(data, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("invalid fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			l := newLayout(t)
			image := arm64(l.image(imageOpts{}, tarOf(t, osRelease)))
			candidate := image
			var entries []any
			switch c.Role {
			case "image":
			case "attestation", "unsupported":
				entries = append(entries, image)
				candidate = l.attestation()
			default:
				t.Fatalf("unknown fixture role %q", c.Role)
			}
			// Keep the fixture object intact until Check decodes the index.
			entries = append(entries, struct {
				Descriptor
				Platform json.RawMessage `json:"platform,omitempty"`
			}{candidate, c.Platform})
			idx := l.json(OCIIndex, map[string]any{"mediaType": OCIIndex, "manifests": entries})
			l.root(idx)
			report, err := Check(l.dir, image.Digest)
			if c.Role == "unsupported" {
				if err == nil || !strings.Contains(err.Error(), "a manifest for another platform") {
					t.Fatalf("expected unsupported-platform refusal, got %v", err)
				}
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			// The index, image manifest, config and layer are four blobs.
			// An attestation adds its manifest, config and statement.
			wantBlobs := 4
			if c.Role == "attestation" {
				wantBlobs += 3
			}
			if report.Manifest != image.Digest || report.Blobs != wantBlobs {
				t.Fatalf("selected %q, checked %d blobs; want %q and %d", report.Manifest, report.Blobs, image.Digest, wantBlobs)
			}
		})
	}
}
