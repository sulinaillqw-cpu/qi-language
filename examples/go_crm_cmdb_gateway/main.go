// High-concurrency multi-tenant Go HTTP gateway embedding Qi's deterministic
// rule engine for CRM pricing quotes and CMDB change-window compliance.
package main

import (
	"crypto/subtle"
	"encoding/json"
	"flag"
	"log"
	"net"
	"net/http"
	"os"
	"strings"

	qi "qi.dev/sdk/go/qi_runtime"
)

type Gateway struct {
	Registry     *qi.RuleRegistry
	PublicKeyHex string
	AdminToken   string
}

func (g *Gateway) requireAdmin(w http.ResponseWriter, r *http.Request) bool {
	if g.AdminToken == "" {
		return true
	}
	auth := r.Header.Get("Authorization")
	if !strings.HasPrefix(auth, "Bearer ") {
		writeJSON(w, http.StatusUnauthorized, map[string]any{"ok": false, "error": "unauthorized: Bearer admin token required"})
		return false
	}
	provided := strings.TrimPrefix(auth, "Bearer ")
	if subtle.ConstantTimeCompare([]byte(provided), []byte(g.AdminToken)) != 1 {
		writeJSON(w, http.StatusUnauthorized, map[string]any{"ok": false, "error": "unauthorized: invalid admin token"})
		return false
	}
	return true
}

func (g *Gateway) Handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("/v1/quote", g.handleQuote)
	mux.HandleFunc("/v1/cmdb/check", g.handleCmdb)
	mux.HandleFunc("/admin/deploy", g.handleDeploy)
	mux.HandleFunc("/admin/promote", g.handlePromote)
	mux.HandleFunc("/admin/rollback", g.handleRollback)
	mux.HandleFunc("/admin/shadow-diffs", g.handleShadowDiffs)
	mux.HandleFunc("/metrics", g.handleMetrics)
	return mux
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func (g *Gateway) handleQuote(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeJSON(w, http.StatusMethodNotAllowed, map[string]any{"ok": false, "error": "POST required"})
		return
	}
	var req struct {
		TenantID string         `json:"tenant_id"`
		Input    map[string]any `json:"input"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	if req.TenantID == "" {
		req.TenantID = r.Header.Get("X-Tenant-Id")
	}
	res, err := g.Registry.Invoke(req.TenantID, "eval_quote", []any{req.Input}, 250, 500000, nil)
	if err != nil {
		writeJSON(w, http.StatusUnprocessableEntity, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	writeJSON(w, http.StatusOK, res)
}

func (g *Gateway) handleCmdb(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeJSON(w, http.StatusMethodNotAllowed, map[string]any{"ok": false, "error": "POST required"})
		return
	}
	var req struct {
		TenantID string         `json:"tenant_id"`
		Input    map[string]any `json:"input"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	if req.TenantID == "" {
		req.TenantID = r.Header.Get("X-Tenant-Id")
	}
	res, err := g.Registry.Invoke(req.TenantID, "eval_cmdb", []any{req.Input}, 100, 100000, nil)
	if err != nil {
		writeJSON(w, http.StatusUnprocessableEntity, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	writeJSON(w, http.StatusOK, res)
}

func (g *Gateway) handleDeploy(w http.ResponseWriter, r *http.Request) {
	if !g.requireAdmin(w, r) {
		return
	}
	var req struct {
		Slot     string         `json:"slot"`
		Envelope map[string]any `json:"envelope"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	dep, err := g.Registry.DeploySignedArtifact(req.Envelope, g.PublicKeyHex, req.Slot)
	if err != nil {
		writeJSON(w, http.StatusForbidden, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "deployment": dep})
}

func (g *Gateway) handlePromote(w http.ResponseWriter, r *http.Request) {
	if !g.requireAdmin(w, r) {
		return
	}
	var req struct {
		TenantID string `json:"tenant_id"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	dep, err := g.Registry.PromoteShadow(req.TenantID)
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "deployment": dep})
}

func (g *Gateway) handleRollback(w http.ResponseWriter, r *http.Request) {
	if !g.requireAdmin(w, r) {
		return
	}
	var req struct {
		TenantID string `json:"tenant_id"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	dep, err := g.Registry.Rollback(req.TenantID)
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "deployment": dep})
}

func (g *Gateway) handleShadowDiffs(w http.ResponseWriter, r *http.Request) {
	if !g.requireAdmin(w, r) {
		return
	}
	_, diffs, err := g.Registry.RecentAudits(100)
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "shadow_diffs": diffs})
}

func (g *Gateway) handleMetrics(w http.ResponseWriter, r *http.Request) {
	prom, err := g.Registry.PrometheusMetrics()
	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	}
	w.Header().Set("Content-Type", "text/plain; version=0.0.4; charset=utf-8")
	_, _ = w.Write([]byte(prom))
}

func main() {
	addr := flag.String("addr", "127.0.0.1:8088", "HTTP listen address")
	pubKeyFile := flag.String("public-key", "", "Path to 64-char Ed25519 hex public key")
	adminToken := flag.String("admin-token", os.Getenv("QI_ADMIN_TOKEN"), "Bearer token protecting /admin/* endpoints (required for non-loopback bind)")
	flag.Parse()

	host, _, err := net.SplitHostPort(*addr)
	if err == nil {
		ip := net.ParseIP(host)
		isLoopback := host == "localhost" || (ip != nil && ip.IsLoopback())
		if !isLoopback && *adminToken == "" {
			log.Fatalf("non-loopback listen address %q requires --admin-token or QI_ADMIN_TOKEN", *addr)
		}
	}

	pubHex := ""
	if *pubKeyFile != "" {
		b, err := os.ReadFile(*pubKeyFile)
		if err != nil {
			log.Fatalf("cannot read public key: %v", err)
		}
		pubHex = strings.TrimSpace(string(b))
	}
	reg, err := qi.NewRegistry()
	if err != nil {
		log.Fatalf("cannot create qi registry: %v", err)
	}
	defer reg.Close()

	gw := &Gateway{Registry: reg, PublicKeyHex: pubHex, AdminToken: *adminToken}
	log.Printf("Qi Go CRM/CMDB gateway listening on http://%s", *addr)
	log.Fatal(http.ListenAndServe(*addr, gw.Handler()))
}
