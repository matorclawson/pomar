package agentenv

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

type lifecycleEvidenceCase struct {
	ID     string `json:"id"`
	Method string `json:"method"`
	Params string `json:"params_utf8"`
	Want   struct {
		Params string `json:"params_utf8"`
		SHA256 string `json:"params_sha256"`
	} `json:"want"`
}

func loadLifecycleEvidenceCases(t *testing.T) []lifecycleEvidenceCase {
	t.Helper()
	const path = "../../contracts/v1/agent/lifecycle-evidence.json"
	file, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()

	var suite struct {
		Schema    string                  `json:"schema"`
		Reference json.RawMessage         `json:"go_reference"`
		Cases     []lifecycleEvidenceCase `json:"cases"`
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
	return suite.Cases
}

func TestContractLifecycleEvidence(t *testing.T) {
	required := map[string]bool{
		"error-keeps-zero-code-and-false-retry":          true,
		"digest-covers-original-whitespace":              true,
		"error-omits-null-diagnostics":                   true,
		"error-omits-overflow-code-and-nonboolean-retry": true,
		"turn-start-keeps-nested-identity":               true,
		"turn-completion-keeps-status-and-identity":      true,
		"item-event-uses-existing-byte-pass-through":     true,
	}
	cases := loadLifecycleEvidenceCases(t)
	seen := make(map[string]bool, len(cases))
	for _, c := range cases {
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

type lifecycleEvidenceActor struct{ *fixtureActor }

func (a lifecycleEvidenceActor) Call(ctx context.Context, method string, args any) (json.RawMessage, error) {
	switch method {
	case "thread/start":
		return json.RawMessage(`{"thread":{"id":"t"}}`), nil
	case "turn/start":
		return json.RawMessage(`{"turn":{"id":"u"}}`), nil
	default:
		return a.fixtureActor.Call(ctx, method, args)
	}
}

func TestContractLifecycleEvidenceReopens(t *testing.T) {
	const operation = "lifecycle-evidence"
	cases := make(map[string]lifecycleEvidenceCase)
	for _, c := range loadLifecycleEvidenceCases(t) {
		cases[c.ID] = c
	}
	wanted := []lifecycleEvidenceCase{
		cases["error-keeps-zero-code-and-false-retry"],
		cases["turn-completion-keeps-status-and-identity"],
	}
	for _, c := range wanted {
		if c.ID == "" || c.Want.SHA256 == "" {
			t.Fatal("missing native lifecycle fixture input")
		}
	}

	dir := filepath.Join(t.TempDir(), "journal")
	writer, err := Open(dir, "environment", "session", "actor-one")
	if err != nil {
		t.Fatal(err)
	}
	defer writer.Close()
	broker := NewBroker(writer, t.TempDir())
	broker.Actor = lifecycleEvidenceActor{actorFixture()}
	if _, err := broker.Submit(Task{OperationID: operation, Incarnation: "actor-one", Text: "fixture"}); err != nil {
		t.Fatal(err)
	}
	for _, c := range wanted {
		if err := broker.Observe(Message{Method: c.Method, Params: json.RawMessage(c.Params)}); err != nil {
			t.Fatal(err)
		}
	}
	checkCompletion := func(store *Store) {
		t.Helper()
		if op := store.Snapshot().Operations[operation]; op.State != "finished" || op.TurnID != "u" || op.Completion != "failed" {
			t.Fatal("fixture operation lost its terminal result")
		}
	}
	checkCompletion(writer)
	get := func(b *Broker, path string) []byte {
		t.Helper()
		r := httptest.NewRecorder()
		b.Handler().ServeHTTP(r, httptest.NewRequest(http.MethodGet, path, nil))
		if r.Code != http.StatusOK || bytes.Contains(r.Body.Bytes(), []byte("SYNTHETIC")) {
			t.Fatalf("%s returned HTTP %d or retained the private marker", path, r.Code)
		}
		return r.Body.Bytes()
	}
	checkEvents := func(b *Broker, path string, after int) {
		t.Helper()
		var page struct {
			Last   int     `json:"last_sequence"`
			Next   int     `json:"next_cursor"`
			Gap    *bool   `json:"gap"`
			Events []Event `json:"events"`
		}
		if err := json.Unmarshal(get(b, path), &page); err != nil {
			t.Fatal(err)
		}
		if page.Last != len(wanted) || page.Next != len(wanted) || page.Gap == nil || *page.Gap || len(page.Events) != len(wanted)-after {
			t.Fatalf("%s returned the wrong cursor or event count", path)
		}
		for i, event := range page.Events {
			want := wanted[after+i]
			if event.Sequence != uint64(after+i+1) || event.Incarnation != "actor-one" ||
				event.Method != want.Method || event.ParamsSHA256 != want.Want.SHA256 || string(event.Params) != want.Want.Params {
				t.Fatalf("%s returned different retained evidence for %s", path, want.ID)
			}
		}
	}
	checkEvents(broker, "/v1/events", 0)
	get(broker, "/v1/session")
	disk, err := os.ReadFile(filepath.Join(dir, "session.json"))
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(disk, []byte("SYNTHETIC")) {
		t.Fatal("journal retained the private marker")
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}

	reader, err := Open(dir, "environment", "session", "actor-two")
	if err != nil {
		t.Fatal(err)
	}
	defer reader.Close()
	reopened := NewBroker(reader, t.TempDir())
	checkEvents(reopened, "/v1/events?after=1", 1)
	checkEvents(reopened, "/v1/events", 0)
	checkCompletion(reader)
}
