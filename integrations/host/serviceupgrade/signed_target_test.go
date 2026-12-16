package serviceupgrade

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/json"
	"strings"
	"testing"

	"github.com/rodriveracom/pomar/integrations/releasefeed"
	"github.com/rodriveracom/pomar/internal/distribution"
)

type signedSource struct{ e releasefeed.Entry }

func (s signedSource) Lookup(context.Context, uint64) (releasefeed.Entry, error) { return s.e, nil }

func TestSignedTargetInspectionRefusesUntrustedOrDifferentBindings(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	pin := strings.Repeat("a", 64)
	commit := strings.Repeat("b", 40)
	target := Build{Pin: commit, HostPin: commit, Binaries: map[string]FilePin{"pomar": {SHA256: pin, Bytes: 7}, "pomar-host": {SHA256: pin, Bytes: 7}}}
	m := distribution.Manifest{Schema: distribution.Schema, Version: "v0.1.0", Commit: commit, Platform: "darwin-arm64", MinimumMacOS: "26", Files: map[string]distribution.File{}}
	for _, n := range distribution.Files {
		m.Files[n] = distribution.File{SHA256: pin, Size: 7, Mode: 0755}
	}
	raw, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	sign := func(b []byte) releasefeed.Entry {
		e := releasefeed.Entry{Producer: "fixture", Sequence: 4, IssuedAt: 1, ExpiresAt: 2, Manifest: b}
		payload, e2 := releasefeed.SigningBytes(e)
		if e2 != nil {
			t.Fatal(e2)
		}
		e.Signature = ed25519.Sign(priv, payload)
		return e
	}
	trust := releasefeed.Trust{Producer: "fixture", PublicKey: pub}
	got, err := inspectSignedTarget(context.Background(), signedSource{sign(raw)}, trust, 4, target)
	if err != nil || got.Version != m.Version {
		t.Fatalf("valid signed inspection: %v", err)
	}
	cases := map[string]func() (releasefeed.Entry, releasefeed.Trust, uint64, Build){
		"signature": func() (releasefeed.Entry, releasefeed.Trust, uint64, Build) {
			e := sign(raw)
			e.Signature[0] ^= 1
			return e, trust, 4, target
		},
		"producer": func() (releasefeed.Entry, releasefeed.Trust, uint64, Build) {
			return sign(raw), releasefeed.Trust{Producer: "other", PublicKey: pub}, 4, target
		},
		"sequence": func() (releasefeed.Entry, releasefeed.Trust, uint64, Build) { return sign(raw), trust, 5, target },
		"host source": func() (releasefeed.Entry, releasefeed.Trust, uint64, Build) {
			v := target
			v.HostPin = strings.Repeat("c", 40)
			return sign(raw), trust, 4, v
		},
		"binary bytes": func() (releasefeed.Entry, releasefeed.Trust, uint64, Build) {
			v := target
			v.Binaries = map[string]FilePin{"pomar": {SHA256: pin, Bytes: 8}, "pomar-host": {SHA256: pin, Bytes: 7}}
			return sign(raw), trust, 4, v
		},
		"duplicate": func() (releasefeed.Entry, releasefeed.Trust, uint64, Build) {
			v := bytes.Replace(raw, []byte(`"schema":`), []byte(`"schema":"pomar.release/v3","schema":`), 1)
			return sign(v), trust, 4, target
		},
		"case alias": func() (releasefeed.Entry, releasefeed.Trust, uint64, Build) {
			v := bytes.Replace(raw, []byte(`"source_commit":`), []byte(`"Source_commit":`), 1)
			return sign(v), trust, 4, target
		},
	}
	for name, tc := range cases {
		t.Run(name, func(t *testing.T) {
			e, tr, n, b := tc()
			if _, err := inspectSignedTarget(context.Background(), signedSource{e}, tr, n, b); err == nil {
				t.Fatal("accepted invalid binding")
			}
		})
	}
}
