package serviceupgrade

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"

	"github.com/rodriveracom/pomar/integrations/releasefeed"
	"github.com/rodriveracom/pomar/internal/distribution"
)

// inspectSignedTarget compares one owner-key-verified feed entry to the fixed
// upgrade target. It is historical inspection only: it does not check the
// activation window or anti-rollback state, authenticate mapped processes or
// authorize a service transition.
func inspectSignedTarget(ctx context.Context, src releasefeed.Source, trust releasefeed.Trust, seq uint64, target Build) (distribution.Manifest, error) {
	var out distribution.Manifest
	entry, err := releasefeed.Read(ctx, src, trust, seq)
	if err != nil {
		return out, err
	}
	if len(entry.Manifest) > 64<<10 || uniqueJSON(entry.Manifest) != nil {
		return out, errors.New("ambiguous release manifest")
	}
	var fields map[string]json.RawMessage
	keys := []string{"schema", "version", "source_commit", "platform", "minimum_macos", "files"}
	if json.Unmarshal(entry.Manifest, &fields) != nil || len(fields) != len(keys) {
		return out, errors.New("invalid release fields")
	}
	for _, k := range keys {
		if fields[k] == nil || bytes.Equal(bytes.TrimSpace(fields[k]), []byte("null")) {
			return out, errors.New("missing release field")
		}
	}
	var files map[string]map[string]json.RawMessage
	if json.Unmarshal(fields["files"], &files) != nil || len(files) != len(distribution.Files) {
		return out, errors.New("invalid release files")
	}
	for _, name := range distribution.Files {
		f := files[name]
		if len(f) != 3 || f["sha256"] == nil || f["size"] == nil || f["mode"] == nil {
			return out, errors.New("invalid release file fields")
		}
		for _, k := range []string{"sha256", "size", "mode"} {
			if bytes.Equal(bytes.TrimSpace(f[k]), []byte("null")) {
				return out, errors.New("null release file field")
			}
		}
	}
	d := json.NewDecoder(bytes.NewReader(entry.Manifest))
	d.DisallowUnknownFields()
	if d.Decode(&out) != nil || d.Decode(new(any)) != io.EOF || out.Schema != distribution.Schema || out.Platform != "darwin-arm64" || out.MinimumMacOS != "26" || !distribution.ValidIdentity(out.Version, out.Commit) || out.Commit != target.Pin || target.Pin != target.HostPin || len(target.Binaries) != len(binaries) {
		return distribution.Manifest{}, errors.New("release target identity differs")
	}
	for _, name := range distribution.Files {
		f := out.Files[name]
		if !hex64.MatchString(f.SHA256) || f.Size <= 0 || f.Mode > 0777 {
			return distribution.Manifest{}, errors.New("invalid release file binding")
		}
	}
	for _, name := range binaries {
		f, ok := out.Files["bin/"+name]
		pin, exists := target.Binaries[name]
		if !ok || !exists || !validFile(pin, 512<<20) || f.SHA256 != pin.SHA256 || f.Size != pin.Bytes {
			return distribution.Manifest{}, errors.New("release binary binding differs")
		}
	}
	return out, nil
}
