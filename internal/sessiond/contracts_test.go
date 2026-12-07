package sessiond

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"sync"
	"testing"
	"time"
)

// TestContractClientCalls runs the calls of contracts/v1/session/calls.json.
func TestContractClientCalls(t *testing.T) {
	var contract struct {
		About string
		Calls []struct {
			Name, Method, Path string
			Body               *string
			Out                bool
			Socket             string
			Service            struct {
				Status    int
				Body      string
				Headers   map[string]string
				Drop      bool
				ShortBody bool `json:"short_body"`
			}
			Request *struct {
				Method, Path string
				ContentType  string `json:"content_type"`
				Body         string
			}
			Want struct {
				Result  string
				Status  int
				Kind    string
				Message string
				Out     json.RawMessage
				// Requests, when given, is how many the service saw.
				Requests *int
			}
		}
		Timeouts json.RawMessage
	}
	readContract(t, "calls.json", &contract)
	if len(contract.Calls) == 0 {
		t.Fatal("no calls")
	}
	for _, c := range contract.Calls {
		t.Run(c.Name, func(t *testing.T) {
			r := root(t)
			if err := PrepareRoot(r); err != nil {
				t.Fatal(err)
			}
			sock := filepath.Join(r, SocketName)
			var seen struct {
				sync.Mutex
				method, path, contentType, body string
				requests                        int
			}
			if c.Socket != "missing" {
				l, err := net.Listen("unix", sock)
				if err != nil {
					t.Fatal(err)
				}
				mode := os.FileMode(0o600)
				if c.Socket == "open_mode" {
					mode = 0o666
				}
				if err := os.Chmod(sock, mode); err != nil {
					t.Fatal(err)
				}
				if c.Socket == "not_listening" {
					l.(*net.UnixListener).SetUnlinkOnClose(false)
					l.Close()
				} else {
					t.Cleanup(func() { l.Close() })
					go func() {
						for {
							conn, err := l.Accept()
							if err != nil {
								return
							}
							go func() {
								defer conn.Close()
								br := bufio.NewReader(conn)
								req, err := http.ReadRequest(br)
								if err != nil {
									return
								}
								b, _ := io.ReadAll(req.Body)
								seen.Lock()
								seen.requests++
								seen.method, seen.path, seen.contentType, seen.body = req.Method, req.URL.Path, req.Header.Get("Content-Type"), string(b)
								seen.Unlock()
								switch {
								case c.Service.Drop:
								case c.Service.ShortBody:
									io.WriteString(conn, "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabcde")
								default:
									extra := ""
									for k, v := range c.Service.Headers {
										extra += k + ": " + v + "\r\n"
									}
									fmt.Fprintf(conn, "HTTP/1.1 %d %s\r\nContent-Type: application/json\r\n%sContent-Length: %d\r\n\r\n%s",
										c.Service.Status, http.StatusText(c.Service.Status), extra, len(c.Service.Body), c.Service.Body)
								}
							}()
						}
					}()
				}
			}
			var body any
			if c.Body != nil {
				body = json.RawMessage(*c.Body)
			}
			var out any
			var outMap map[string]any
			if c.Out {
				out = &outMap
			}
			err := NewClient(r).Do(c.Method, c.Path, body, out)
			var ref *Refusal
			got := ""
			switch {
			case err == nil:
				got = "ok"
			case errors.Is(err, ErrNoService):
				got = "no_service"
			case errors.Is(err, ErrNoReply):
				got = "no_reply"
			case errors.As(err, &ref):
				got = "refused"
			default:
				got = "decode_error"
			}
			if got != c.Want.Result {
				t.Fatalf("result %s (%v), want %s", got, err, c.Want.Result)
			}
			if got == "refused" && (ref.Status != c.Want.Status || ref.Kind != c.Want.Kind || ref.Error() != c.Want.Message) {
				t.Errorf("refused %d %q %q, want %d %q %q", ref.Status, ref.Kind, ref.Error(), c.Want.Status, c.Want.Kind, c.Want.Message)
			}
			if len(c.Want.Out) > 0 {
				var want map[string]any
				if err := json.Unmarshal(c.Want.Out, &want); err != nil {
					t.Fatal(err)
				}
				if !reflect.DeepEqual(outMap, want) {
					t.Errorf("out %v, want %v", outMap, want)
				}
			}
			if c.Want.Requests != nil {
				seen.Lock()
				if seen.requests != *c.Want.Requests {
					t.Errorf("the service saw %d requests, want %d", seen.requests, *c.Want.Requests)
				}
				seen.Unlock()
			}
			if c.Request != nil {
				seen.Lock()
				defer seen.Unlock()
				if seen.method != c.Request.Method || seen.path != c.Request.Path || seen.contentType != c.Request.ContentType || seen.body != c.Request.Body {
					t.Errorf("the service received %s %s %q %q", seen.method, seen.path, seen.contentType, seen.body)
				}
			}
		})
	}
	var timeouts []struct {
		Name   string
		Body   json.RawMessage
		WantMS int `json:"want_ms"`
	}
	if err := json.Unmarshal(contract.Timeouts, &timeouts); err != nil || len(timeouts) == 0 {
		t.Fatalf("timeouts: %v", err)
	}
	for _, c := range timeouts {
		var body any
		var named string
		var send struct {
			Send struct {
				ReadyWaitMS  int `json:"ready_wait_ms"`
				AcceptWaitMS int `json:"accept_wait_ms"`
			}
		}
		switch {
		case json.Unmarshal(c.Body, &named) == nil && named == "none":
		case named == "stop":
			body = StopRequest{Operation: "op"}
		case named == "send":
			body = SendRequest{Operation: "op"}
		case json.Unmarshal(c.Body, &send) == nil:
			body = SendRequest{Operation: "op", ReadyWaitMS: send.Send.ReadyWaitMS, AcceptWaitMS: send.Send.AcceptWaitMS}
		default:
			t.Fatalf("%s: no body %s", c.Name, c.Body)
		}
		if got := callTimeout(body); got != time.Duration(c.WantMS)*time.Millisecond {
			t.Errorf("%s: %s, want %dms", c.Name, got, c.WantMS)
		}
	}
}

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
