//go:build darwin

package serviceupgrade

import (
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"time"

	"github.com/rodriveracom/pomar/internal/localclient"
)

// readBuildPeer ties the response to the checked connection. The caller must
// independently establish process birth, executable and target authority and
// recheck continuity around this call; a PID alone is insufficient.
func readBuildPeer(ctx context.Context, socket string, uid, pid int, version, source string) error {
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	tr := &http.Transport{DisableKeepAlives: true, MaxResponseHeaderBytes: 32768,
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			return localclient.DialPID(ctx, socket, uid, pid)
		}}
	defer tr.CloseIdleConnections()
	client := &http.Client{Transport: tr, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, "http://localhost/v1/build", nil)
	if err != nil {
		return err
	}
	resp, err := client.Do(req)
	if err != nil {
		return errors.New("manager build connection refused")
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return errors.New("manager build response refused")
	}
	raw, err := io.ReadAll(io.LimitReader(resp.Body, 4097))
	if err != nil {
		return errors.New("manager build response unavailable")
	}
	return checkBuildReadback(raw, version, source)
}
