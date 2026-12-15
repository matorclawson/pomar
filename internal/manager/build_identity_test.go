package manager

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestBuildIdentityOnlyOnOwnerSocket(t *testing.T) {
	m := &Manager{cfg: Config{BuildVersion: "1.2.3", BuildSource: "source-commit"}}
	for _, tc := range []struct {
		name   string
		full   bool
		status int
	}{
		{"owner", true, http.StatusOK}, {"control", false, http.StatusNotFound},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := httptest.NewRecorder()
			m.mux(tc.full).ServeHTTP(w, httptest.NewRequest(http.MethodGet, "/v1/build", nil))
			if w.Code != tc.status {
				t.Fatalf("status %d, want %d", w.Code, tc.status)
			}
			if tc.full {
				var got map[string]string
				if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
					t.Fatal(err)
				}
				if got["schema"] != "pomar.manager-build/v1" || got["version"] != "1.2.3" || got["source"] != "source-commit" {
					t.Fatal(got)
				}
			}
		})
	}
}
