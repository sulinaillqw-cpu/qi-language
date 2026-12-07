package main

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	qi "qi.dev/sdk/go/qi_runtime"
)

func postJSONAuth(t *testing.T, url, bearer string, body any) (int, map[string]any) {
	t.Helper()
	raw, err := json.Marshal(body)
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	req, err := http.NewRequest(http.MethodPost, url, bytes.NewReader(raw))
	if err != nil {
		t.Fatalf("new req %s: %v", url, err)
	}
	req.Header.Set("Content-Type", "application/json")
	if bearer != "" {
		req.Header.Set("Authorization", "Bearer "+bearer)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatalf("POST %s: %v", url, err)
	}
	defer resp.Body.Close()
	data, _ := io.ReadAll(resp.Body)
	var out map[string]any
	_ = json.Unmarshal(data, &out)
	return resp.StatusCode, out
}

func postJSON(t *testing.T, url string, body any) (int, map[string]any) {
	return postJSONAuth(t, url, "", body)
}

func TestGoMultiTenantCrmCmdbGatewayConcurrentAndShadow(t *testing.T) {
	base := qi.LiveHandleCount()
	gwDir := filepath.Join("..", "python_crm_cmdb_gateway")
	acmeV1, err := os.ReadFile(filepath.Join(gwDir, "tenant_acme_v1.qi"))
	if err != nil {
		t.Fatalf("read acme v1: %v", err)
	}
	acmeV2, err := os.ReadFile(filepath.Join(gwDir, "tenant_acme_v2.qi"))
	if err != nil {
		t.Fatalf("read acme v2: %v", err)
	}
	betaBad, err := os.ReadFile(filepath.Join(gwDir, "tenant_beta_bad.qi"))
	if err != nil {
		t.Fatalf("read beta bad: %v", err)
	}

	priv, pub, err := qi.Keygen()
	if err != nil {
		t.Fatalf("keygen: %v", err)
	}
	artV1, err := qi.CompileToArtifact(string(acmeV1), "acme_v1.qi", "auto")
	if err != nil {
		t.Fatalf("compile acme v1: %v", err)
	}
	artV2, err := qi.CompileToArtifact(string(acmeV2), "acme_v2.qi", "auto")
	if err != nil {
		t.Fatalf("compile acme v2: %v", err)
	}
	artBeta, err := qi.CompileToArtifact(string(betaBad), "beta_bad.qi", "auto")
	if err != nil {
		t.Fatalf("compile beta bad: %v", err)
	}

	envV1, _ := qi.SignArtifact(priv, "acme", "acme-v1", artV1)
	envV2, _ := qi.SignArtifact(priv, "acme", "acme-v2", artV2)
	envBeta, _ := qi.SignArtifact(priv, "beta", "beta-v1", artBeta)

	reg, err := qi.NewRegistry()
	if err != nil {
		t.Fatalf("NewRegistry: %v", err)
	}
	defer reg.Close()

	gw := &Gateway{Registry: reg, PublicKeyHex: pub, AdminToken: "go-admin-secret"}
	srv := httptest.NewServer(gw.Handler())
	defer srv.Close()

	// 0. Unauthenticated admin call rejected with 401
	if code, _ := postJSON(t, srv.URL+"/admin/deploy", map[string]any{"slot": "active", "envelope": envV1}); code != http.StatusUnauthorized {
		t.Fatalf("expected 401 for unauthenticated deploy, got %d", code)
	}

	// 1. Deploy active acme-v1, shadow acme-v2, and hostile beta-v1 over HTTP admin endpoint
	if code, body := postJSONAuth(t, srv.URL+"/admin/deploy", "go-admin-secret", map[string]any{"slot": "active", "envelope": envV1}); code != 200 {
		t.Fatalf("deploy v1 failed (%d): %v", code, body)
	}
	if code, body := postJSONAuth(t, srv.URL+"/admin/deploy", "go-admin-secret", map[string]any{"slot": "shadow", "envelope": envV2}); code != 200 {
		t.Fatalf("deploy shadow v2 failed (%d): %v", code, body)
	}
	if code, body := postJSONAuth(t, srv.URL+"/admin/deploy", "go-admin-secret", map[string]any{"slot": "active", "envelope": envBeta}); code != 200 {
		t.Fatalf("deploy beta failed (%d): %v", code, body)
	}

	quoteReq := map[string]any{
		"tenant_id": "acme",
		"input": map[string]any{
			"customer_tier":     "VIP",
			"unit_price":        "19.99",
			"quantity":          3,
			"coupon_code":       "ACME-2026",
			"now_utc":           "2026-12-07T02:00:00Z",
			"promo_expires_utc": "2026-12-31T23:59:59Z",
		},
	}
	badCmdbReq := map[string]any{
		"tenant_id": "beta",
		"input": map[string]any{
			"ticket_id":  "CHG-10001",
			"service":    "beta-web",
			"risk_score": 1,
			"now_utc":    "2026-12-07T02:00:00Z",
		},
	}

	// 2. Hammer concurrently with 8 healthy goroutines + 2 hostile beta goroutines
	var wg sync.WaitGroup
	errCh := make(chan error, 64)
	for g := 0; g < 8; g++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for i := 0; i < 10; i++ {
				code, body := postJSON(t, srv.URL+"/v1/quote", quoteReq)
				if code != 200 {
					errCh <- http.ErrHandlerTimeout
					return
				}
				val, _ := body["value"].(map[string]any)
				if val["final_total"] != "47.98" {
					t.Errorf("expected active v1 total 47.98, got %v", val["final_total"])
					return
				}
				sh, _ := body["shadow"].(map[string]any)
				if sh == nil || sh["matched"] != false {
					t.Errorf("expected shadow diff against v2, got %v", sh)
					return
				}
			}
		}()
	}
	for g := 0; g < 2; g++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for i := 0; i < 3; i++ {
				code, _ := postJSON(t, srv.URL+"/v1/cmdb/check", badCmdbReq)
				if code != http.StatusUnprocessableEntity {
					t.Errorf("expected hostile beta circuit-break 422, got %d", code)
					return
				}
			}
		}()
	}
	wg.Wait()
	close(errCh)
	for err := range errCh {
		t.Fatalf("concurrent worker error: %v", err)
	}

	// 3. Promote acme shadow v2 -> active over HTTP and confirm $44.98 immediately
	if code, body := postJSONAuth(t, srv.URL+"/admin/promote", "go-admin-secret", map[string]any{"tenant_id": "acme"}); code != 200 {
		t.Fatalf("promote failed (%d): %v", code, body)
	}
	code, afterPromote := postJSON(t, srv.URL+"/v1/quote", quoteReq)
	if code != 200 {
		t.Fatalf("post-promote quote failed: %d", code)
	}
	val, _ := afterPromote["value"].(map[string]any)
	if val["final_total"] != "44.98" {
		t.Fatalf("expected promoted v2 total 44.98, got %v", val["final_total"])
	}

	// 4. Verify /metrics exposes Prometheus counters for both tenants and shadow diffs
	mResp, err := http.Get(srv.URL + "/metrics")
	if err != nil {
		t.Fatalf("GET /metrics: %v", err)
	}
	mBytes, _ := io.ReadAll(mResp.Body)
	mResp.Body.Close()
	metricsText := string(mBytes)
	if !strings.Contains(metricsText, `qi_shadow_diff_total{tenant="acme"} 80`) ||
		!strings.Contains(metricsText, `qi_rule_calls_total{tenant="beta",outcome="limit_exceeded"} 6`) {
		t.Fatalf("unexpected Prometheus metrics:\n%s", metricsText)
	}

	srv.Close()
	reg.Close()
	if qi.LiveHandleCount() != base {
		t.Fatalf("handle leak detected: got %d want %d", qi.LiveHandleCount(), base)
	}
}
