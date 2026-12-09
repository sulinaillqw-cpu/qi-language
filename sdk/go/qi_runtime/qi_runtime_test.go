package qi_runtime

import (
	"strings"
	"testing"
)

func TestRuleEvaluationTimeoutAndZeroLeak(t *testing.T) {
	base := LiveHandleCount()
	prog, err := Compile(`
fun calc(x: Int) -> Int { return x * 2 }
fun spin(n: Int) -> Int { let x = n
while true { x = x + 1 }
return x }
fun main() {}
`)
	if err != nil {
		t.Fatalf("compile failed: %v", err)
	}
	defer prog.Close()

	fnCalc, err := prog.Bind("calc")
	if err != nil {
		t.Fatalf("bind calc failed: %v", err)
	}
	defer fnCalc.Close()

	res, err := fnCalc.Invoke([]int{21}, 250, 500000, nil)
	if err != nil || res["value"] != float64(42) {
		t.Fatalf("unexpected calc result: %v err=%v", res, err)
	}

	fnSpin, err := prog.Bind("spin")
	if err != nil {
		t.Fatalf("bind spin failed: %v", err)
	}
	defer fnSpin.Close()

	if _, err := fnSpin.Invoke([]int{1}, 50, 50000, nil); err == nil {
		t.Fatalf("expected infinite loop to trip timeout/budget")
	}
	fnSpin.Close()
	fnCalc.Close()
	prog.Close()
	if LiveHandleCount() != base {
		t.Fatalf("leaked handles: got %d want %d", LiveHandleCount(), base)
	}
}

func TestMultiTenantSignedShadowPromoteAndAutoRollback(t *testing.T) {
	base := LiveHandleCount()
	privHex, pubHex, err := Keygen()
	if err != nil {
		t.Fatalf("keygen failed: %v", err)
	}

	artV1, err := CompileToArtifact("fun price(x: Int) -> Int { return x * 10 }\nfun main() {}", "v1.qi", "none")
	if err != nil {
		t.Fatalf("compile v1 failed: %v", err)
	}
	artV2, err := CompileToArtifact("fun price(x: Int) -> Int { return x * 9 }\nfun main() {}", "v2.qi", "none")
	if err != nil {
		t.Fatalf("compile v2 failed: %v", err)
	}
	artBad, err := CompileToArtifact("fun price(x: Int) -> Int {\nlet i = x\nwhile true { i = i + 1 }\nreturn i\n}\nfun main() {}", "bad.qi", "none")
	if err != nil {
		t.Fatalf("compile bad failed: %v", err)
	}

	envV1, err := SignArtifact(privHex, "acme", "v1", artV1)
	if err != nil {
		t.Fatalf("sign v1 failed: %v", err)
	}
	envV2, err := SignArtifact(privHex, "acme", "v2", artV2)
	if err != nil {
		t.Fatalf("sign v2 failed: %v", err)
	}
	envBad, err := SignArtifact(privHex, "acme", "v3-bad", artBad)
	if err != nil {
		t.Fatalf("sign bad failed: %v", err)
	}

	reg, err := NewRegistry()
	if err != nil {
		t.Fatalf("NewRegistry failed: %v", err)
	}
	defer reg.Close()

	if _, err := reg.DeploySignedArtifact(envV1, pubHex, "active"); err != nil {
		t.Fatalf("deploy v1 failed: %v", err)
	}
	if _, err := reg.DeploySignedArtifact(envV2, pubHex, "shadow"); err != nil {
		t.Fatalf("deploy shadow v2 failed: %v", err)
	}
	if err := reg.SetShadowConfig("acme", 100, 100000, 100); err != nil {
		t.Fatalf("set shadow config failed: %v", err)
	}

	res, err := reg.Invoke("acme", "price", []int{20}, 250, 200000, nil)
	if err != nil || res["value"] != float64(200) {
		t.Fatalf("unexpected active result: %v err=%v", res, err)
	}
	sh, ok := res["shadow"].(map[string]any)
	if !ok || sh["matched"] != false || sh["shadow_value"] != float64(180) {
		t.Fatalf("unexpected shadow comparison: %#v", res["shadow"])
	}

	// Promote shadow v2 -> active
	if _, err := reg.PromoteShadow("acme"); err != nil {
		t.Fatalf("promote shadow failed: %v", err)
	}
	res2, err := reg.Invoke("acme", "price", []int{20}, 250, 200000, nil)
	if err != nil || res2["value"] != float64(180) {
		t.Fatalf("expected promoted v2=180, got %v err=%v", res2, err)
	}

	// Enable auto-rollback and deploy defective signed .lybc -> auto-heals to v2!
	if err := reg.SetAutoRollback("acme", 2, true, true); err != nil {
		t.Fatalf("set auto-rollback failed: %v", err)
	}
	if _, err := reg.DeploySignedArtifact(envBad, pubHex, "active"); err != nil {
		t.Fatalf("deploy bad failed: %v", err)
	}
	for i := 0; i < 2; i++ {
		if _, err := reg.Invoke("acme", "price", []int{20}, 100, 20000, nil); err == nil {
			t.Fatalf("expected bad rule to trip limit on attempt %d", i)
		}
	}
	healed, err := reg.Invoke("acme", "price", []int{20}, 250, 200000, nil)
	if err != nil || healed["value"] != float64(180) {
		t.Fatalf("expected auto-healed v2=180, got %v err=%v", healed, err)
	}

	prom, err := reg.PrometheusMetrics()
	if err != nil {
		t.Fatalf("metrics failed: %v", err)
	}
	if !strings.Contains(prom, `qi_shadow_diff_total{tenant="acme"} 1`) ||
		!strings.Contains(prom, `qi_rule_auto_rollbacks_total{tenant="acme"} 1`) {
		t.Fatalf("missing expected metrics:\n%s", prom)
	}

	_, diffs, err := reg.RecentAudits(10)
	if err != nil || len(diffs) != 1 {
		t.Fatalf("expected 1 shadow diff, got len=%d err=%v", len(diffs), err)
	}

	// Zero-JSON QI_BIN_ABI_V1 & QI_JIN_POD_ABI_V1 over Go cgo
	binSrc := "@repr(c, size = 16)\nstruct Pair {\n    a: Int\n    b: Int\n}\nfun sum_pair(p: Pair) -> Int { return p.a + p.b }\nfun greet(name: String) -> String { return \"hi:\" + name }\nfun main() {}\n"
	if _, err := reg.DeploySources("t-bin", "v1", binSrc, "none", "active"); err != nil {
		t.Fatalf("deploy t-bin failed: %v", err)
	}
	gotGreet, err := reg.InvokeBin("t-bin", "greet", []any{"go"}, 100000, 1000, nil)
	if err != nil || gotGreet != "hi:go" {
		t.Fatalf("InvokeBin mismatch: got=%v err=%v", gotGreet, err)
	}
	inPod := make([]byte, 16)
	inPod[0] = 19
	inPod[8] = 23
	outPod, err := reg.InvokePod("t-bin", "sum_pair", inPod, 8, 100000, 1000, nil)
	if err != nil || len(outPod) != 8 || outPod[0] != 42 {
		t.Fatalf("InvokePod mismatch: out=%v err=%v", outPod, err)
	}

	reg.Close()
	if LiveHandleCount() != base {
		t.Fatalf("leaked handles: got %d want %d", LiveHandleCount(), base)
	}
}
