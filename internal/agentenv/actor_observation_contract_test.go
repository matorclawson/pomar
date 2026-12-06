package agentenv

import (
	"encoding/json"
	"os"
	"testing"
)

// The fixture owner is the store in t.TempDir. No harness or provider runs.
func TestPortableActorObservations(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/cases/actor-observations.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		ID     string
		Status string `json:"terminal_status"`
		Steps  []struct {
			Method, State, Completion string
			Acknowledged              bool
		}
	}
	if err := json.Unmarshal(raw, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("fixtures: %v", err)
	}
	for _, c := range cases {
		t.Run(c.ID, func(t *testing.T) {
			store := newStore(t)
			task := Task{OperationID: "task", Incarnation: "actor-one", Text: "fixture"}
			if _, dispatch, err := store.Begin(task); err != nil || !dispatch {
				t.Fatalf("begin: %v %v", dispatch, err)
			}
			if err := store.Thread("actor-one", "thread"); err != nil {
				t.Fatal(err)
			}
			for _, step := range c.Steps {
				switch step.Method {
				case "accept":
					err = store.Accepted("actor-one", "task", "turn")
				case "turn/started", "turn/completed":
					turn := map[string]string{"id": "turn"}
					if step.Method == "turn/completed" {
						turn["status"] = c.Status
					}
					params, e := json.Marshal(map[string]any{"threadId": "thread", "turn": turn})
					if e != nil {
						t.Fatal(e)
					}
					err = store.Observe("actor-one", step.Method, nil, params)
				default:
					t.Fatalf("unknown fixture step %q", step.Method)
				}
				if err != nil {
					t.Fatal(err)
				}
				got := store.Snapshot().Operations["task"]
				if got.State != step.State || got.ActorAcknowledged != step.Acknowledged || got.Completion != step.Completion {
					t.Fatalf("%s: state=%q acknowledged=%v completion=%q", step.Method, got.State, got.ActorAcknowledged, got.Completion)
				}
			}
		})
	}
}
