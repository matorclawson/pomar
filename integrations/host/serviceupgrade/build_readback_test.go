package serviceupgrade

import (
	"strings"
	"testing"
)

func TestBuildReadbackRejectsAmbiguityAndMismatch(t *testing.T) {
	sha := strings.Repeat("a", 40)
	valid := `{"schema":"pomar.manager-build/v1","version":"v1.2.3","source":"` + sha + `"}`
	if err := checkBuildReadback([]byte(valid), "v1.2.3", sha); err != nil {
		t.Fatal(err)
	}
	for name, raw := range map[string]string{
		"duplicate":      strings.Replace(valid, `"version":"v1.2.3"`, `"version":"v1.2.3","version":"v1.2.3"`, 1),
		"case alias":     strings.Replace(valid, `"version":"v1.2.3"`, `"Version":"v1.2.3"`, 1),
		"case duplicate": strings.Replace(valid, `"version":"v1.2.3"`, `"version":"v1.2.3","Version":"v1.2.4"`, 1),
		"extra":          strings.Replace(valid, `}`, `,"extra":true}`, 1),
		"trailing":       valid + `{}`,
		"oversized":      valid + strings.Repeat(" ", 4096),
		"version":        strings.Replace(valid, "v1.2.3", "v1.2.4", 1),
		"source":         strings.Replace(valid, sha, strings.Repeat("b", 40), 1),
		"schema":         strings.Replace(valid, "/v1", "/v2", 1),
	} {
		t.Run(name, func(t *testing.T) {
			if checkBuildReadback([]byte(raw), "v1.2.3", sha) == nil {
				t.Fatal("accepted invalid readback")
			}
		})
	}
	if checkBuildReadback([]byte(valid), "unknown", sha) == nil || checkBuildReadback([]byte(valid), "v1.2.3", "") == nil {
		t.Fatal("accepted an unbound target")
	}
}
