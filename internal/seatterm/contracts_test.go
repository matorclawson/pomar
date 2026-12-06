package seatterm

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"os"
	"slices"
	"strings"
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

// takingWriter takes at most the next count of each write call.
type takingWriter struct {
	takes []int
	got   bytes.Buffer
	over  bool
}

func (w *takingWriter) Write(p []byte) (int, error) {
	if len(w.takes) == 0 {
		w.over = true
		return 0, errors.New("one write too many")
	}
	n := min(w.takes[0], len(p))
	w.takes = w.takes[1:]
	w.got.Write(p[:n])
	return n, nil
}

// frameRule names this implementation's refusal. Contracts carry the rule,
// never the text; only this runner reads the text.
func frameRule(err error) string {
	switch {
	case err == io.EOF:
		return "end"
	case errors.Is(err, io.ErrUnexpectedEOF):
		return "truncated"
	case errors.Is(err, io.ErrShortWrite):
		return "short_write"
	}
	m := err.Error()
	for _, r := range []struct{ text, rule string }{
		{"payload too large", "too_large"},
		{"too long", "too_large"},
		{"unknown frame type", "unknown_type"},
		{"a close frame carries nothing", "close_not_empty"},
		{"a resize frame carries", "bad_resize"},
		{"is out of bounds", "out_of_bounds"},
		{"isn't one JSON object", "bad_meta"},
	} {
		if strings.Contains(m, r.text) {
			return r.rule
		}
	}
	return "unnamed: " + m
}

func TestContractTerminalFrames(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/terminal/frames.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases struct {
		Decode []struct {
			Name    string
			Readers []int
			Input   contractBytes
			Want    struct {
				Kind, Rule string
				Payload    contractBytes
				Left       int
			}
		}
		Encode []struct {
			Name, Kind string
			Payload    contractBytes
			Want       struct {
				Rule  string
				Bytes contractBytes
			}
		}
		Writes []struct {
			Name, Kind string
			Payload    contractBytes
			Takes      []int
			Want       struct {
				Rule    string
				Written contractBytes
			}
		}
		Messages []struct {
			Name, Kind string
			Message    json.RawMessage
			Want       struct {
				Rule  string
				Bytes contractBytes
			}
		}
	}
	d := json.NewDecoder(bytes.NewReader(raw))
	d.DisallowUnknownFields()
	if err := d.Decode(&cases); err != nil {
		t.Fatal(err)
	}
	if len(cases.Decode) == 0 || len(cases.Encode) == 0 || len(cases.Writes) == 0 || len(cases.Messages) == 0 {
		t.Fatal("a section of the contract is empty")
	}
	readers := map[int]func(io.Reader) (byte, []byte, error){1: ReadFrame, 2: ReadFrameV2}
	for _, c := range cases.Decode {
		if len(c.Readers) == 0 {
			t.Errorf("%s: no reader", c.Name)
		}
		for _, v := range c.Readers {
			read := readers[v]
			if read == nil {
				t.Fatalf("%s: no version %d", c.Name, v)
			}
			in := bytes.NewReader(c.Input)
			kind, payload, err := read(in)
			if c.Want.Rule != "" || err != nil {
				got := ""
				if err != nil {
					got = frameRule(err)
				}
				if got != c.Want.Rule || in.Len() != c.Want.Left {
					t.Errorf("%s (version %d): rule %q leaving %d, want %q leaving %d", c.Name, v, got, in.Len(), c.Want.Rule, c.Want.Left)
				}
				continue
			}
			if string(kind) != c.Want.Kind || !slices.Equal(payload, []byte(c.Want.Payload)) || in.Len() != c.Want.Left {
				t.Errorf("%s (version %d): kind %q, %d payload bytes, %d left", c.Name, v, kind, len(payload), in.Len())
			}
		}
	}
	for _, c := range cases.Encode {
		var out bytes.Buffer
		err := WriteFrame(&out, c.Kind[0], c.Payload)
		if c.Want.Rule != "" || err != nil {
			got := ""
			if err != nil {
				got = frameRule(err)
			}
			if got != c.Want.Rule || out.Len() != 0 {
				t.Errorf("%s: rule %q with %d bytes written, want %q", c.Name, got, out.Len(), c.Want.Rule)
			}
		} else if !bytes.Equal(out.Bytes(), c.Want.Bytes) {
			t.Errorf("%s: wrote %x", c.Name, out.Bytes())
		}
	}
	for _, c := range cases.Writes {
		out := &takingWriter{takes: c.Takes}
		got := ""
		if err := WriteFrame(out, c.Kind[0], c.Payload); err != nil {
			got = frameRule(err)
		}
		if got != c.Want.Rule || !bytes.Equal(out.got.Bytes(), c.Want.Written) || out.over || len(out.takes) != 0 {
			t.Errorf("%s: rule %q, took %x, %d calls unmade, too many %t", c.Name, got, out.got.Bytes(), len(out.takes), out.over)
		}
	}
	for _, c := range cases.Messages {
		var v any
		switch c.Kind[0] {
		case Control:
			v = &ControlMsg{}
		case Presence:
			v = &PresenceMsg{}
		case State:
			v = &AgentState{}
		default:
			t.Fatalf("%s: no message of kind %q", c.Name, c.Kind)
		}
		md := json.NewDecoder(bytes.NewReader(c.Message))
		md.DisallowUnknownFields()
		if err := md.Decode(v); err != nil {
			t.Fatalf("%s: %v", c.Name, err)
		}
		var out bytes.Buffer
		err := WriteMeta(&out, c.Kind[0], v)
		if c.Want.Rule != "" || err != nil {
			got := ""
			if err != nil {
				got = frameRule(err)
			}
			if got != c.Want.Rule || out.Len() != 0 {
				t.Errorf("%s: rule %q with %d bytes written, want %q", c.Name, got, out.Len(), c.Want.Rule)
			}
		} else if !bytes.Equal(out.Bytes(), c.Want.Bytes) {
			t.Errorf("%s: wrote %q", c.Name, out.Bytes())
		}
	}
}

func TestContractMetaDecode(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/terminal/meta-decode.json")
	if err != nil {
		t.Fatal(err)
	}
	var contract struct {
		About string
		Cases []struct {
			Name, Kind, Input string
			Want              struct {
				Rule  string
				Bytes contractBytes
			}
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
		var v any
		switch c.Kind[0] {
		case Control:
			v = &ControlMsg{}
		case Presence:
			v = &PresenceMsg{}
		case State:
			v = &AgentState{}
		default:
			t.Fatalf("%s: no message of kind %q", c.Name, c.Kind)
		}
		// the frame check comes first, so a bad_field is never invalid JSON
		in := append([]byte{c.Kind[0], byte(len(c.Input) >> 8), byte(len(c.Input))}, c.Input...)
		if _, _, err := ReadFrameV2(bytes.NewReader(in)); err != nil {
			t.Fatalf("%s: the input is not a frame: %v", c.Name, err)
		}
		rule := ""
		if err := json.Unmarshal([]byte(c.Input), v); err != nil {
			rule = "bad_field"
		}
		var out bytes.Buffer
		if err := WriteMeta(&out, c.Kind[0], v); err != nil {
			t.Fatalf("%s: %v", c.Name, err)
		}
		if rule != c.Want.Rule || !bytes.Equal(out.Bytes(), c.Want.Bytes) {
			t.Errorf("%s: rule %q, read as %q, want %q and %x", c.Name, rule, out.Bytes(), c.Want.Rule, []byte(c.Want.Bytes))
		}
	}
}
