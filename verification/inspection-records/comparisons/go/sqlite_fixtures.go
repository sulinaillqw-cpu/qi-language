package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"time"
)

func requireStorage(ok bool, message string) error {
	if !ok {
		return fmt.Errorf("%s", message)
	}
	return nil
}

func emptySnapshot() Snapshot { return Snapshot{1, 1, []Record{}} }
func markerSnapshot(title string) Snapshot {
	return Snapshot{1, 2, []Record{{ID: 1, Draft: Draft{Title: title, Category: "设备", Status: "open", Notes: "第一行\r\n第二行 😀"}}}}
}

func runSQLiteFixtures(manifestPath, resultPath, dataDirectory string) int {
	started := time.Now()
	if err := os.Mkdir(dataDirectory, 0755); err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	value, err := ReadJSON(manifestPath)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	manifest := value.(map[string]any)
	root := filepath.Dir(manifestPath)
	readLiteral := func(relative string) (any, error) {
		path, err := fixturePath(root, relative)
		if err != nil {
			return nil, err
		}
		return ReadJSON(path)
	}
	readSnapshot := func(relative string) (Snapshot, error) {
		literal, err := readLiteral(relative)
		if err != nil {
			return Snapshot{}, err
		}
		return Restore(literal)
	}
	results := []CaseResult{}
	storageCases := []map[string]any{}
	run := func(id, kind string, verify func(*CaseResult) error) {
		begin := time.Now()
		entry := CaseResult{ID: id, Kind: kind, Status: "passed"}
		if err := verify(&entry); err != nil {
			entry.Status = "failed"
			entry.Error = err.Error()
			fmt.Fprintln(os.Stderr, id, err)
		}
		entry.ElapsedMS = float64(time.Since(begin).Nanoseconds()) / 1e6
		results = append(results, entry)
	}
	compareExpected := func(actual any, relative string) error {
		literal, err := readLiteral(relative)
		if err != nil {
			return err
		}
		return requireStorage(reflect.DeepEqual(plain(actual), literal), "persisted value differs from static expected")
	}
	for index, item := range manifest["snapshot_cases"].([]any) {
		fixture := item.(map[string]any)
		run(fixture["id"].(string), "snapshot", func(entry *CaseResult) error {
			path := filepath.Join(dataDirectory, fmt.Sprintf("snapshot-%02d.sqlite3", index))
			store, err := OpenStore(path, emptySnapshot())
			if err != nil {
				return err
			}
			before, err := store.Load()
			if err != nil {
				store.Close()
				return err
			}
			candidate, operationError := readSnapshot(fixture["path"].(string))
			expected := fixture["expected"].(map[string]any)
			failure := checkOutcome(expected, operationError, entry)
			if failure == nil && operationError == nil {
				commit := store.Commit(before.Revision, candidate)
				failure = requireStorage(commit.Status == "committed", fmt.Sprint(commit))
			}
			store.Close()
			reopened, err := OpenStore(path, emptySnapshot())
			if err != nil {
				return err
			}
			defer reopened.Close()
			actual, err := reopened.Load()
			if err != nil {
				return err
			}
			if failure != nil {
				return failure
			}
			if operationError != nil {
				return requireStorage(sameStored(before, actual), "rejected input changed persisted payload/revision")
			}
			return compareExpected(actual.Snapshot, expected["normalized_snapshot"].(string))
		})
	}
	operationSteps := 0
	var probePath string
	var probe Stored
	for index, item := range manifest["operation_suites"].([]any) {
		suite := item.(map[string]any)
		initial, err := readSnapshot(suite["initial_snapshot"].(string))
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			return 1
		}
		path := filepath.Join(dataDirectory, fmt.Sprintf("suite-%02d.sqlite3", index))
		store, err := OpenStore(path, initial)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			return 1
		}
		for stepIndex, raw := range suite["steps"].([]any) {
			operationSteps++
			step := raw.(map[string]any)
			run(fmt.Sprintf("%s/%02d/%s", suite["id"], stepIndex+1, step["operation"]), "operation", func(entry *CaseResult) error {
				before, err := store.Load()
				if err != nil {
					return err
				}
				candidate, output, operationError := Apply(before.Snapshot, step, readSnapshot)
				expected := step["expected"].(map[string]any)
				failure := checkOutcome(expected, operationError, entry)
				mutating := step["operation"] == "add" || step["operation"] == "edit" || step["operation"] == "import_replace"
				if operationError == nil && mutating {
					commit := store.Commit(before.Revision, candidate)
					if commit.Status != "committed" {
						return fmt.Errorf("commit: %v", commit)
					}
				}
				if failure == nil && operationError == nil {
					if outputPath, ok := expected["output"].(string); ok {
						failure = compareExpected(output, outputPath)
					}
				}
				actual, err := IndependentRead(path)
				if err != nil {
					return err
				}
				if operationError != nil || !mutating {
					if !sameStored(actual, before) {
						return fmt.Errorf("rejected/read-only operation changed persisted state")
					}
				} else if actual.Revision != before.Revision+1 {
					return fmt.Errorf("mutation did not increment revision once")
				}
				store.Close()
				store, err = OpenStore(path, emptySnapshot())
				if err != nil {
					return err
				}
				reopened, err := store.Load()
				if err != nil {
					return err
				}
				if !sameStored(actual, reopened) {
					return fmt.Errorf("reopen changed committed state")
				}
				probePath = path
				probe = reopened
				if failure != nil {
					return failure
				}
				return compareExpected(actual.Snapshot, expected["snapshot"].(string))
			})
		}
		store.Close()
	}
	storageRun := func(id string, verify func(map[string]any) error) {
		detail := map[string]any{"id": id}
		run(id, "storage", func(_ *CaseResult) error { return verify(detail) })
		storageCases = append(storageCases, detail)
	}
	storageRun("commit-busy-preserves-old-store-and-retries", func(detail map[string]any) error {
		path := filepath.Join(dataDirectory, "busy.sqlite3")
		store, err := OpenStore(path, emptySnapshot())
		if err != nil {
			return err
		}
		defer store.Close()
		before, err := store.Load()
		if err != nil {
			return err
		}
		originalFile, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		db, reader, err := openConnection(path, true)
		if err != nil {
			return err
		}
		defer db.Close()
		defer reader.Close()
		if _, err = reader.ExecContext(context.Background(), "BEGIN"); err != nil {
			return err
		}
		if _, err = readStored(reader); err != nil {
			return err
		}
		candidate := markerSnapshot("重试草稿😀")
		candidateBefore := plain(candidate)
		begin := time.Now()
		failed := store.Commit(before.Revision, candidate)
		detail["failed_commit"] = failed
		detail["failed_elapsed_ms"] = float64(time.Since(begin).Nanoseconds()) / 1e6
		if failed.Status != "failed" || failed.Code != "CommitFailed" {
			return fmt.Errorf("expected real Busy COMMIT failure: %v", failed)
		}
		actual, err := IndependentRead(path)
		if err != nil {
			return err
		}
		fileAfter, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		if !sameStored(before, actual) || !bytes.Equal(originalFile, fileAfter) || !reflect.DeepEqual(candidateBefore, plain(candidate)) {
			return fmt.Errorf("busy failure changed store or draft")
		}
		if _, err = reader.ExecContext(context.Background(), "ROLLBACK"); err != nil {
			return err
		}
		retried := store.Commit(before.Revision, candidate)
		detail["retry"] = retried
		if retried.Status != "committed" || retried.Revision != before.Revision+1 {
			return fmt.Errorf("retry failed: %v", retried)
		}
		actual, err = IndependentRead(path)
		if err != nil {
			return err
		}
		return requireStorage(reflect.DeepEqual(plain(actual.Snapshot), plain(candidate)), "retried draft fields differ")
	})
	storageRun("two-instances-conflict-reload-retry", func(detail map[string]any) error {
		path := filepath.Join(dataDirectory, "conflict.sqlite3")
		a, err := OpenStore(path, emptySnapshot())
		if err != nil {
			return err
		}
		defer a.Close()
		b, err := OpenStore(path, emptySnapshot())
		if err != nil {
			return err
		}
		defer b.Close()
		first := a.Commit(0, markerSnapshot("实例A"))
		if first.Status != "committed" {
			return fmt.Errorf("%v", first)
		}
		before, err := a.Load()
		if err != nil {
			return err
		}
		stale := b.Commit(0, markerSnapshot("实例B"))
		detail["stale_commit"] = stale
		actual, err := IndependentRead(path)
		if err != nil {
			return err
		}
		if stale.Status != "conflict" || stale.Revision != 1 || !sameStored(actual, before) {
			return fmt.Errorf("stale writer changed store")
		}
		reloaded, err := b.Load()
		if err != nil {
			return err
		}
		retry := b.Commit(reloaded.Revision, markerSnapshot("实例B"))
		detail["retry"] = retry
		return requireStorage(retry.Status == "committed" && retry.Revision == 2, "reload/retry failed")
	})
	for _, kind := range []string{"version", "payload"} {
		storageRun("reject-corrupt-storage-"+kind, func(detail map[string]any) error {
			path := filepath.Join(dataDirectory, "corrupt-"+kind+".sqlite3")
			store, err := OpenStore(path, emptySnapshot())
			if err != nil {
				return err
			}
			expected := "CorruptPayload"
			if kind == "version" {
				_, err = store.exec("UPDATE inspection_snapshot SET storage_version=2")
				expected = "UnsupportedStorageVersion"
			} else {
				_, err = store.exec("UPDATE inspection_snapshot SET payload=?", []byte("{"))
			}
			store.Close()
			if err != nil {
				return err
			}
			before, err := os.ReadFile(path)
			if err != nil {
				return err
			}
			reopened, rejection := OpenStore(path, emptySnapshot())
			if reopened != nil {
				reopened.Close()
			}
			after, err := os.ReadFile(path)
			if err != nil {
				return err
			}
			failure, ok := rejection.(*StoreError)
			if !ok || failure.Code != expected {
				return fmt.Errorf("expected %s, got %v", expected, rejection)
			}
			detail["code"] = failure.Code
			detail["file_sha256"] = fmt.Sprintf("%x", sha256.Sum256(after))
			return requireStorage(bytes.Equal(before, after), "rejected storage was rewritten")
		})
	}
	failures := 0
	for _, entry := range results {
		if entry.Status != "passed" {
			failures++
		}
	}
	status := "passed"
	if failures > 0 {
		status = "failed"
	}
	db, conn, err := openConnection(probePath, true)
	var sqliteVersion string
	if err == nil {
		err = conn.QueryRowContext(context.Background(), "SELECT sqlite_version()").Scan(&sqliteVersion)
		conn.Close()
		db.Close()
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	report := map[string]any{"requirements_version": 385, "change_event": 384, "implementation": "Go", "status": status,
		"scope":   "strict fixtures and SQLite persistence; close/reopen, Busy reconciliation, stale revision conflict",
		"runtime": runtime.Version(), "provider": "modernc.org/sqlite v1.40.1", "sqlite_version": sqliteVersion, "busy_timeout_ms": 250,
		"snapshot_cases": len(manifest["snapshot_cases"].([]any)), "operation_suites": len(manifest["operation_suites"].([]any)), "operation_steps": operationSteps,
		"storage_cases": storageCases, "failures": failures, "cases": results, "elapsed_ms": float64(time.Since(started).Nanoseconds()) / 1e6,
		"restart_probe_database": probePath, "restart_probe_expected": probe}
	data, _ := json.MarshalIndent(report, "", "  ")
	if err = os.WriteFile(resultPath, append(data, '\n'), 0644); err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	fmt.Printf("%s Go SQLite 74 snapshots / %d steps / %d storage cases / %d failures\n", status, operationSteps, len(storageCases), failures)
	if failures > 0 {
		return 1
	}
	return 0
}
