package agentenv

import (
	"encoding/json"
	"io"
	"os"
	"strings"
	"testing"
)

func TestContractLifecycleEvidence(t *testing.T) {
	const path = "../../contracts/v1/agent/lifecycle-evidence.json"
	file, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()

	var suite struct {
		Schema    string          `json:"schema"`
		Reference json.RawMessage `json:"go_reference"`
		Cases     []struct {
			ID     string `json:"id"`
			Method string `json:"method"`
			Params string `json:"params_utf8"`
			Want   struct {
				Params string `json:"params_utf8"`
				SHA256 string `json:"params_sha256"`
			} `json:"want"`
		} `json:"cases"`
	}
	decoder := json.NewDecoder(file)
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&suite); err != nil {
		t.Fatal(err)
	}
	if err := decoder.Decode(new(json.RawMessage)); err != io.EOF {
		t.Fatalf("trailing fixture content: %v", err)
	}
	if suite.Schema != "pomar.agent-lifecycle-evidence/v1" || len(suite.Reference) == 0 {
		t.Fatal("unexpected lifecycle evidence fixture envelope")
	}

	required := map[string]bool{
		"error-keeps-zero-code-and-false-retry":          true,
		"digest-covers-original-whitespace":              true,
		"error-omits-null-diagnostics":                   true,
		"error-omits-overflow-code-and-nonboolean-retry": true,
		"turn-start-keeps-nested-identity":               true,
		"turn-completion-keeps-status-and-identity":      true,
		"item-event-uses-existing-byte-pass-through":     true,
	}
	seen := make(map[string]bool, len(suite.Cases))
	for _, c := range suite.Cases {
		if c.ID == "" || seen[c.ID] {
			t.Fatalf("empty or duplicate case ID %q", c.ID)
		}
		seen[c.ID] = true
		delete(required, c.ID)
		t.Run(c.ID, func(t *testing.T) {
			if c.Method == "" || !json.Valid([]byte(c.Params)) || !json.Valid([]byte(c.Want.Params)) {
				t.Fatal("invalid method or parameter bytes")
			}
			got, digest := projectLifecycleEvidence(c.Method, json.RawMessage(c.Params))
			if string(got) != c.Want.Params {
				t.Error("projected parameters differ from the exact expected bytes")
			}
			if digest != c.Want.SHA256 {
				t.Errorf("parameter digest = %q, want %q", digest, c.Want.SHA256)
			}
			if c.Want.SHA256 != "" && strings.Contains(string(got), "SYNTHETIC") {
				t.Error("projection retained the synthetic private marker")
			}
		})
	}
	for id := range required {
		t.Errorf("missing required case %q", id)
	}
}
