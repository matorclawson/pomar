package main

import (
	"encoding/json"
	"os"
	"testing"
)

func TestPortableListenAddress(t *testing.T) {
	raw, err := os.ReadFile("../../contracts/v1/cases/shim-address.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		Address  string
		Accepted bool
	}
	if err := json.Unmarshal(raw, &cases); err != nil || len(cases) == 0 {
		t.Fatalf("fixtures: %v", err)
	}
	for _, c := range cases {
		if err := checkLoopback(c.Address); (err == nil) != c.Accepted {
			t.Errorf("%q: %v", c.Address, err)
		}
	}
}
