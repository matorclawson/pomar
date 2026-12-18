package termstate

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"testing"
)

// contractBytes is bytes as contracts/v1 writes them: parts joined in order,
// each a hex string or one byte repeated.
type contractBytes []byte

func (c *contractBytes) UnmarshalJSON(b []byte) error {
	var parts []json.RawMessage
	if err := json.Unmarshal(b, &parts); err != nil {
		return err
	}
	out := []byte{}
	for _, p := range parts {
		var s string
		if json.Unmarshal(p, &s) == nil {
			d, err := hex.DecodeString(s)
			if err != nil {
				return err
			}
			out = append(out, d...)
			continue
		}
		var r struct {
			Repeat string
			Count  int
		}
		if err := json.Unmarshal(p, &r); err != nil {
			return err
		}
		d, err := hex.DecodeString(r.Repeat)
		if err != nil || len(d) != 1 || r.Count < 1 {
			return errors.New("a repeat is one byte, at least once")
		}
		out = append(out, bytes.Repeat(d, r.Count)...)
	}
	*c = out
	return nil
}

// TestContractHeld runs contracts/v1/terminal/held.json.
func TestContractHeld(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/terminal/held.json")
	if err != nil {
		t.Fatal(err)
	}
	var contract struct {
		About string
		Cases []struct {
			Name   string
			Chunks []contractBytes
			Want   [][2]json.RawMessage
		}
	}
	d := json.NewDecoder(bytes.NewReader(raw))
	d.DisallowUnknownFields()
	if err := d.Decode(&contract); err != nil {
		t.Fatal(err)
	}
	if len(contract.Cases) == 0 {
		t.Fatal("no cases")
	}
	for _, c := range contract.Cases {
		if len(c.Chunks) != len(c.Want) || len(c.Chunks) == 0 {
			t.Fatalf("%s: %d chunks, %d answers", c.Name, len(c.Chunks), len(c.Want))
		}
		term := New(80, 24, 0)
		for i, chunk := range c.Chunks {
			term.Feed(chunk)
			n, ok := term.Held()
			var wantN int
			var wantOK bool
			if json.Unmarshal(c.Want[i][0], &wantN) != nil || json.Unmarshal(c.Want[i][1], &wantOK) != nil {
				t.Fatalf("%s: answer %d is not [number, flag]", c.Name, i)
			}
			if n != wantN || ok != wantOK {
				t.Errorf("%s: after chunk %d holds %d, exact %t; want %d, %t", c.Name, i, n, ok, wantN, wantOK)
			}
		}
	}
}
