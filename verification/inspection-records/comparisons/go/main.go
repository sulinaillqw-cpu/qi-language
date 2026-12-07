package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"time"
)

type CaseResult struct {
	ID          string  `json:"id"`
	Kind        string  `json:"kind"`
	Status      string  `json:"status"`
	ElapsedMS   float64 `json:"elapsed_ms"`
	ActualCode  string  `json:"actual_code,omitempty"`
	ActualLayer string  `json:"actual_layer,omitempty"`
	Error       string  `json:"error,omitempty"`
}

func fixturePath(root, relative string) (string, error) {
	path := filepath.Join(root, filepath.FromSlash(relative))
	part, err := filepath.Rel(root, path)
	if err != nil || part == ".." || strings.HasPrefix(part, ".."+string(filepath.Separator)) || filepath.IsAbs(part) {
		return "", fmt.Errorf("fixture path leaves root %q", relative)
	}
	return path, nil
}

func plain(value any) any {
	encoded, err := json.Marshal(value)
	if err != nil {
		panic(err)
	}
	decoded, err := ParseJSON(encoded)
	if err != nil {
		panic(err)
	}
	return decoded
}

func checkOutcome(expected map[string]any, err error, result *CaseResult) error {
	if err == nil {
		if expected["result"] != "accepted" {
			return errors.New("expected rejection, operation accepted")
		}
		return nil
	}
	var contract *ContractError
	if !errors.As(err, &contract) {
		return err
	}
	result.ActualCode = contract.Code
	result.ActualLayer = contract.Layer
	if expected["result"] != "rejected" || expected["code"] != contract.Code || expected["layer"] != contract.Layer {
		return fmt.Errorf("unexpected %s, expected %v", err, expected)
	}
	return nil
}

func runFixtures(manifestPath, resultPath string) int {
	started := time.Now()
	manifestRaw, err := ReadJSON(manifestPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	manifest, ok := manifestRaw.(map[string]any)
	if !ok || manifest["fixture_format_version"] != json.Number("1") {
		fmt.Fprintln(os.Stderr, "unsupported manifest")
		return 1
	}
	root := filepath.Dir(manifestPath)
	readLiteral := func(relative string) (any, error) {
		path, err := fixturePath(root, relative)
		if err != nil {
			return nil, err
		}
		return ReadJSON(path)
	}
	readSnapshot := func(relative string) (Snapshot, error) {
		value, err := readLiteral(relative)
		if err != nil {
			return Snapshot{}, err
		}
		return Restore(value)
	}
	results := []CaseResult{}
	finish := func(result CaseResult, began time.Time, failure error) {
		result.ElapsedMS = float64(time.Since(began).Nanoseconds()) / 1e6
		result.Status = "passed"
		if failure != nil {
			result.Status = "failed"
			result.Error = failure.Error()
		}
		results = append(results, result)
	}
	cases := manifest["snapshot_cases"].([]any)
	for _, item := range cases {
		began := time.Now()
		fixture := item.(map[string]any)
		result := CaseResult{ID: fixture["id"].(string), Kind: "snapshot"}
		expected := fixture["expected"].(map[string]any)
		actual, operationError := readSnapshot(fixture["path"].(string))
		failure := checkOutcome(expected, operationError, &result)
		if failure == nil && operationError == nil {
			literal, err := readLiteral(expected["normalized_snapshot"].(string))
			failure = err
			if err == nil && !reflect.DeepEqual(plain(actual), literal) {
				failure = errors.New("normalized snapshot differs from static expected")
			}
		}
		finish(result, began, failure)
	}
	steps := 0
	suites := manifest["operation_suites"].([]any)
	for _, item := range suites {
		suite := item.(map[string]any)
		state, err := readSnapshot(suite["initial_snapshot"].(string))
		if err != nil {
			finish(CaseResult{ID: suite["id"].(string), Kind: "suite-initial"}, time.Now(), err)
			continue
		}
		for index, item := range suite["steps"].([]any) {
			steps++
			began := time.Now()
			step := item.(map[string]any)
			result := CaseResult{ID: fmt.Sprintf("%s/%02d/%s", suite["id"], index+1, step["operation"]), Kind: "operation"}
			expected := step["expected"].(map[string]any)
			before := plain(state)
			candidate, output, operationError := Apply(state, step, readSnapshot)
			failure := checkOutcome(expected, operationError, &result)
			if operationError == nil {
				state = candidate
				if outputPath, exists := expected["output"].(string); exists && failure == nil {
					literal, err := readLiteral(outputPath)
					failure = err
					if err == nil && !reflect.DeepEqual(plain(output), literal) {
						failure = errors.New("output differs from static expected")
					}
				}
			} else if !reflect.DeepEqual(before, plain(state)) {
				failure = errors.New("rejected operation mutated committed state")
			}
			if failure == nil {
				literal, err := readLiteral(expected["snapshot"].(string))
				failure = err
				if err == nil && !reflect.DeepEqual(plain(state), literal) {
					failure = errors.New("committed state differs from static expected")
				}
			}
			finish(result, began, failure)
		}
	}
	failures := 0
	for _, result := range results {
		if result.Status != "passed" {
			failures++
			fmt.Fprintln(os.Stderr, result.ID, result.Error)
		}
	}
	status := "passed"
	if failures > 0 {
		status = "failed"
	}
	report := map[string]any{"implementation": "Go", "status": status, "scope": "strict snapshot codec and in-memory business operations", "runtime": runtime.Version(), "os": runtime.GOOS, "arch": runtime.GOARCH, "started_utc": started.UTC().Format(time.RFC3339Nano), "elapsed_ms": float64(time.Since(started).Nanoseconds()) / 1e6, "snapshot_cases": len(cases), "operation_suites": len(suites), "operation_steps": steps, "failures": failures, "cases": results}
	encoded, _ := json.MarshalIndent(report, "", "  ")
	if err := os.WriteFile(resultPath, append(encoded, '\n'), 0644); err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	fmt.Printf("%s Go %d snapshots, %d suites, %d steps, %d failures\n", strings.ToUpper(status), len(cases), len(suites), steps, failures)
	if failures > 0 {
		return 1
	}
	return 0
}

func main() {
	if len(os.Args) == 5 && os.Args[1] == "sqlite-fixtures" {
		manifest, err := filepath.Abs(os.Args[2])
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		os.Exit(runSQLiteFixtures(manifest, os.Args[3], os.Args[4]))
	}
	if len(os.Args) == 4 && os.Args[1] == "sqlite-inspect" {
		stored, err := IndependentRead(os.Args[2])
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		data, err := json.MarshalIndent(stored, "", "  ")
		if err == nil {
			err = os.WriteFile(os.Args[3], append(data, '\n'), 0644)
		}
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	if len(os.Args) == 4 && os.Args[1] == "fixtures" {
		manifest, err := filepath.Abs(os.Args[2])
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		os.Exit(runFixtures(manifest, os.Args[3]))
	}
	if len(os.Args) == 3 && os.Args[1] == "validate" {
		state, err := ReadSnapshot(os.Args[2])
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		json.NewEncoder(os.Stdout).Encode(state)
		return
	}
	if len(os.Args) == 4 && os.Args[1] == "apply" {
		state, err := ReadSnapshot(os.Args[2])
		if err == nil {
			var raw any
			raw, err = ReadJSON(os.Args[3])
			if err == nil {
				step, ok := raw.(map[string]any)
				if !ok {
					err = invalid("InvalidShape")
				} else {
					var output any
					state, output, err = Apply(state, step, ReadSnapshot)
					if err == nil {
						json.NewEncoder(os.Stdout).Encode(map[string]any{"snapshot": state, "output": output})
						return
					}
				}
			}
		}
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	fmt.Fprintln(os.Stderr, "usage: inspection-go fixtures <manifest> <result> | validate <snapshot> | apply <snapshot> <step.json>")
	os.Exit(2)
}
