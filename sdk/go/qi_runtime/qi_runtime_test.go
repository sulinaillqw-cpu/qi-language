package qi_runtime

import "testing"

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

	res, err := fnCalc.Invoke([]int{21}, 50, 500000, nil)
	if err != nil || res["value"] != float64(42) {
		t.Fatalf("unexpected calc result: %v err=%v", res, err)
	}

	fnSpin, err := prog.Bind("spin")
	if err != nil {
		t.Fatalf("bind spin failed: %v", err)
	}
	defer fnSpin.Close()

	if _, err := fnSpin.Invoke([]int{1}, 2, 500000, nil); err == nil {
		t.Fatalf("expected infinite loop to trip timeout/budget")
	}
	fnSpin.Close()
	fnCalc.Close()
	prog.Close()
	if LiveHandleCount() != base {
		t.Fatalf("leaked handles: got %d want %d", LiveHandleCount(), base)
	}
}
