package main

import (
	"path/filepath"
	"testing"
)

func TestDefaultInstallPrefix(t *testing.T) {
	home, root := t.TempDir(), t.TempDir()
	t.Setenv("HOME", home)

	t.Setenv("ZEO_ROOT", "")
	if got, err := defaultInstallPrefix(); err != nil || got != filepath.Join(home, ".local", "share", "pomar") {
		t.Fatalf("without ZEO_ROOT: %q, %v", got, err)
	}
	t.Setenv("ZEO_ROOT", root)
	if got, err := defaultInstallPrefix(); err != nil || got != filepath.Join(root, "bin", "pomar") {
		t.Fatalf("with ZEO_ROOT: %q, %v", got, err)
	}
	t.Setenv("ZEO_ROOT", "relative")
	if got, err := defaultInstallPrefix(); err == nil {
		t.Fatalf("relative ZEO_ROOT accepted: %q", got)
	}
}
