package sessiond

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"testing"
)

// readContract reads one of contracts/v1/session/'s files into v, refusing a
// member it doesn't know.
func readContract(t *testing.T, name string, v any) {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join("../../contracts/v1/session", name))
	if err != nil {
		t.Fatal(err)
	}
	d := json.NewDecoder(bytes.NewReader(raw))
	d.DisallowUnknownFields()
	if err := d.Decode(v); err != nil {
		t.Fatal(err)
	}
}

// TestContractSessionView runs contracts/v1/session/view.json.
func TestContractSessionView(t *testing.T) {
	var contract struct {
		About string
		Cases []struct {
			Name, Input string
			Want        struct {
				Rule   string
				Fields json.RawMessage
			}
		}
	}
	readContract(t, "view.json", &contract)
	if len(contract.Cases) == 0 {
		t.Fatal("no cases")
	}
	for _, c := range contract.Cases {
		var v SessionView
		rule := ""
		if err := json.Unmarshal([]byte(c.Input), &v); err != nil {
			rule = "bad_field"
		}
		var exit any
		if v.ExitCode != nil {
			exit = *v.ExitCode
		}
		var viewers any
		if v.Viewers != nil {
			list := []any{}
			for _, w := range v.Viewers {
				list = append(list, w)
			}
			viewers = list
		}
		var held any
		if v.HeldOperations != nil {
			list := []any{}
			for _, h := range v.HeldOperations {
				list = append(list, map[string]any{"id": h.ID, "age_seconds": h.AgeSecs})
			}
			held = list
		}
		projected := map[string]any{
			"id": v.ID, "name": v.Name, "kind": v.Kind, "running": v.Running, "exit_code": exit,
			"last_output": v.LastOutput, "cols": v.Cols, "rows": v.Rows, "controller": v.Controller,
			"epoch": v.Epoch, "viewers": viewers, "program": v.Program, "dir": v.Dir,
			"agent": map[string]any{
				"state": v.Agent.State, "detail": v.Agent.Detail, "seen": v.Agent.Seen,
				"seq": v.Agent.Seq, "state_seq": v.Agent.StateSeq, "accepted_input": v.Agent.Accepted,
			},
			"host": v.Host, "uid": v.UID, "user": v.User, "generation": v.Generation,
			"outcome": v.Outcome, "state_channel": v.StateChannel, "held_operations": held,
		}
		// both sides as plain JSON values, numbers kept exact
		var got, want any
		b, _ := json.Marshal(projected)
		decode := func(raw []byte, into *any) error {
			d := json.NewDecoder(bytes.NewReader(raw))
			d.UseNumber()
			return d.Decode(into)
		}
		if err := decode(b, &got); err != nil {
			t.Fatalf("%s: %v", c.Name, err)
		}
		if err := decode(c.Want.Fields, &want); err != nil {
			t.Fatalf("%s: %v", c.Name, err)
		}
		if rule != c.Want.Rule || !reflect.DeepEqual(got, want) {
			t.Errorf("%s: rule %q, read %s; want %q and %s", c.Name, rule, b, c.Want.Rule, c.Want.Fields)
		}
	}
}
