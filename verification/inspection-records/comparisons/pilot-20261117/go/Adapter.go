package main

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"math"
	"math/bits"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"runtime/debug"
	"strings"
	"syscall"
	"unsafe"
)

const pilotMaximumCalls = int64(10_000_000)
const pilotTimingBoundary = "prepared input through business result materialization and lightweight consumption"

type pilotClock struct {
	counter   *syscall.LazyProc
	frequency int64
}

func pilotOpenClock() (*pilotClock, error) {
	kernel32 := syscall.NewLazyDLL("kernel32.dll")
	counter := kernel32.NewProc("QueryPerformanceCounter")
	frequencyQuery := kernel32.NewProc("QueryPerformanceFrequency")
	if err := counter.Find(); err != nil {
		return nil, err
	}
	if err := frequencyQuery.Find(); err != nil {
		return nil, err
	}
	var frequency int64
	succeeded, _, callError := frequencyQuery.Call(uintptr(unsafe.Pointer(&frequency)))
	if succeeded == 0 || frequency <= 0 {
		return nil, fmt.Errorf("QueryPerformanceFrequency failed: value=%d, error=%v", frequency, callError)
	}
	return &pilotClock{counter: counter, frequency: frequency}, nil
}

func (clock *pilotClock) now() (int64, error) {
	var counter int64
	succeeded, _, callError := clock.counter.Call(uintptr(unsafe.Pointer(&counter)))
	if succeeded == 0 {
		return 0, fmt.Errorf("QueryPerformanceCounter failed: %v", callError)
	}
	return counter, nil
}

func (clock *pilotClock) elapsed(started, ended int64) (int64, int64, error) {
	if started < 0 || ended < started {
		return 0, 0, fmt.Errorf("invalid QPC interval: start=%d, end=%d", started, ended)
	}
	ticks := ended - started
	// Use a full-width intermediate so the conversion remains exact for long
	// intervals and all positive frequencies. Integer division rounds down.
	high, low := bits.Mul64(uint64(ticks), 1_000_000_000)
	if high >= uint64(clock.frequency) {
		return 0, 0, errors.New("QPC nanosecond conversion overflow")
	}
	nanoseconds, _ := bits.Div64(high, low, uint64(clock.frequency))
	if nanoseconds > math.MaxInt64 {
		return 0, 0, errors.New("QPC duration exceeds int64 nanoseconds")
	}
	return ticks, int64(nanoseconds), nil
}

func (clock *pilotClock) metadata() map[string]any {
	return map[string]any{
		"name":                           "Windows QueryPerformanceCounter",
		"counter_api":                    "kernel32.dll!QueryPerformanceCounter",
		"frequency_api":                  "kernel32.dll!QueryPerformanceFrequency",
		"frequency_hz":                   clock.frequency,
		"nanosecond_conversion":          "floor(counter_delta * 1000000000 / frequency_hz), full-width integer arithmetic",
		"tick_period_ns_numerator":       1_000_000_000,
		"tick_period_ns_denominator":     clock.frequency,
		"clock_read_overhead_subtracted": false,
		"preparation_start":              "first QPC reading after clock initialization, before command dispatch and plan/input preparation",
		"counter_origin":                 "native QPC origin retained separately for this process; elapsed values use within-process differences",
	}
}

type pilotScenario struct {
	id                 string
	state              Snapshot
	original           Snapshot
	step               map[string]any
	readSnapshot       func(string) (Snapshot, error)
	warmupIterations   int64
	batches            int64
	iterationsPerBatch int64
}

type pilotTiming struct {
	WarmupIterations   int64   `json:"warmup_iterations"`
	Batches            int64   `json:"batches"`
	IterationsPerBatch int64   `json:"iterations_per_batch"`
	BatchNS            []int64 `json:"batch_ns"`
	BatchCounterTicks  []int64 `json:"batch_counter_ticks"`
	Boundary           string  `json:"boundary"`
}

type pilotCase struct {
	ID                string      `json:"id"`
	Outcome           string      `json:"outcome"`
	Code              *string     `json:"code"`
	Layer             *string     `json:"layer"`
	State             Snapshot    `json:"state"`
	Output            any         `json:"output"`
	OldStateUnchanged bool        `json:"old_state_unchanged"`
	ConsumedChecksum  uint64      `json:"consumed_checksum"`
	Timing            pilotTiming `json:"timing"`
}

type pilotReport struct {
	SchemaVersion                int            `json:"schema_version"`
	Implementation               string         `json:"implementation"`
	Status                       string         `json:"status"`
	Runtime                      string         `json:"runtime"`
	ReadyPreparationNS           int64          `json:"ready_preparation_ns"`
	EnginePrepareNS              *int64         `json:"engine_prepare_ns"`
	Clock                        map[string]any `json:"clock"`
	PreparationStartedCounter    int64          `json:"preparation_started_counter"`
	ReadyCounter                 int64          `json:"ready_counter"`
	ReadyPreparationCounterTicks int64          `json:"ready_preparation_counter_ticks"`
	Cases                        []pilotCase    `json:"cases"`
}

func pilotAbsolute(path, name string) error {
	if !filepath.IsAbs(path) {
		return fmt.Errorf("%s must be an absolute path", name)
	}
	return nil
}

func pilotRequireAbsent(path string) error {
	_, err := os.Lstat(path)
	if err == nil {
		return fmt.Errorf("output path already exists: %s", path)
	}
	if !errors.Is(err, os.ErrNotExist) {
		return err
	}
	return nil
}

// Publish a fully written same-directory temporary file without replacing a target.
// Creating the hard link exposes the complete bytes atomically on the local filesystem.
func pilotPublishFile(temporary, destination string) error {
	file, err := os.OpenFile(temporary, os.O_RDWR, 0)
	if err != nil {
		return err
	}
	flushError := file.Sync()
	closeError := file.Close()
	if flushError != nil {
		return flushError
	}
	if closeError != nil {
		return closeError
	}
	return os.Link(temporary, destination)
}

func pilotWriteJSON(destination string, value any) error {
	encoded, err := json.MarshalIndent(value, "", "  ")
	if err != nil {
		return err
	}
	file, err := os.CreateTemp(filepath.Dir(destination), ".pilot-*.tmp")
	if err != nil {
		return err
	}
	temporary := file.Name()
	defer os.Remove(temporary)
	_, writeError := file.Write(append(encoded, '\n'))
	closeError := file.Close()
	if writeError != nil {
		return writeError
	}
	if closeError != nil {
		return closeError
	}
	return pilotPublishFile(temporary, destination)
}

func pilotFlags(command string, arguments []string, names ...string) (map[string]string, error) {
	flags := flag.NewFlagSet(command, flag.ContinueOnError)
	flags.SetOutput(io.Discard)
	values := make(map[string]*string)
	for _, name := range names {
		values[name] = flags.String(name, "", "required path")
	}
	if err := flags.Parse(arguments); err != nil {
		return nil, err
	}
	if flags.NArg() != 0 {
		return nil, fmt.Errorf("unexpected positional arguments for %s", command)
	}
	result := make(map[string]string)
	for _, name := range names {
		value := *values[name]
		if value == "" {
			return nil, fmt.Errorf("--%s is required", name)
		}
		if name == "plan" || name == "scenario" {
			if err := pilotAbsolute(value, "--"+name); err != nil {
				return nil, err
			}
		}
		absolute, err := filepath.Abs(value)
		if err != nil {
			return nil, err
		}
		result[name] = absolute
	}
	return result, nil
}

func pilotCount(object map[string]any, field string, minimum int64) (int64, error) {
	value, err := integer(object[field])
	if err != nil || value < minimum || value > pilotMaximumCalls {
		return 0, fmt.Errorf("%s must be an integer in [%d, %d]", field, minimum, pilotMaximumCalls)
	}
	return value, nil
}

func pilotPrepareScenario(value any) (pilotScenario, error) {
	var prepared pilotScenario
	object, ok := value.(map[string]any)
	if !ok {
		return prepared, errors.New("scenario must be an object")
	}
	prepared.id, ok = object["id"].(string)
	if !ok || prepared.id == "" {
		return prepared, errors.New("scenario id must be a nonempty string")
	}
	statePath, ok := object["state_path"].(string)
	if !ok {
		return prepared, errors.New("state_path must be a string")
	}
	if err := pilotAbsolute(statePath, "state_path"); err != nil {
		return prepared, err
	}
	var err error
	prepared.state, err = ReadSnapshot(statePath)
	if err != nil {
		return prepared, fmt.Errorf("%s baseline: %w", prepared.id, err)
	}
	prepared.original = prepared.state
	prepared.original.Records = append([]Record{}, prepared.state.Records...)
	prepared.step, ok = object["step"].(map[string]any)
	if !ok {
		return prepared, errors.New("step must be an object")
	}
	operation, ok := prepared.step["operation"].(string)
	if !ok {
		return prepared, errors.New("step operation must be a string")
	}
	switch operation {
	case "add", "edit", "filter", "export", "cancel_draft":
	case "import_replace":
		path, isString := prepared.step["snapshot"].(string)
		if isString {
			if err := pilotAbsolute(path, "step.snapshot"); err != nil {
				return prepared, err
			}
			// Keep parse failures as actual input rejections. Successful JSON values
			// still pass through all original Restore validation and sorting per call.
			literal, parseError := ReadJSON(path)
			if parseError != nil {
				var contractError *ContractError
				if !errors.As(parseError, &contractError) {
					return prepared, parseError
				}
			}
			prepared.readSnapshot = func(requested string) (Snapshot, error) {
				if requested != path {
					return Snapshot{}, errors.New("unprepared import path requested")
				}
				if parseError != nil {
					return Snapshot{}, parseError
				}
				return Restore(literal)
			}
		}
	default:
		return prepared, fmt.Errorf("unsupported operation %q", operation)
	}
	if prepared.readSnapshot == nil {
		prepared.readSnapshot = func(string) (Snapshot, error) {
			return Snapshot{}, errors.New("no import snapshot was prepared")
		}
	}
	if prepared.warmupIterations, err = pilotCount(object, "warmup_iterations", 0); err != nil {
		return prepared, err
	}
	if prepared.batches, err = pilotCount(object, "batches", 1); err != nil {
		return prepared, err
	}
	if prepared.iterationsPerBatch, err = pilotCount(object, "iterations_per_batch", 1); err != nil {
		return prepared, err
	}
	// Division avoids overflow before checking the finite total-call bound.
	if prepared.batches > (pilotMaximumCalls-prepared.warmupIterations)/prepared.iterationsPerBatch {
		return prepared, fmt.Errorf("%s exceeds %d total calls", prepared.id, pilotMaximumCalls)
	}
	return prepared, nil
}

func pilotPreparePlan(path string, once bool) ([]pilotScenario, bool, error) {
	value, err := ReadJSON(path)
	if err != nil {
		return nil, false, err
	}
	object, ok := value.(map[string]any)
	if !ok || object["schema_version"] != json.Number("1") {
		return nil, false, errors.New("unsupported pilot plan schema")
	}
	handshake, ok := object["handshake"].(bool)
	if !ok {
		return nil, false, errors.New("handshake must be a boolean")
	}
	items, ok := object["scenarios"].([]any)
	if !ok || len(items) == 0 {
		return nil, false, errors.New("scenarios must be a nonempty array")
	}
	if once && (len(items) != 1 || handshake) {
		return nil, false, errors.New("once requires one scenario and handshake=false")
	}
	prepared := make([]pilotScenario, 0, len(items))
	seen := make(map[string]bool)
	for _, item := range items {
		scenario, err := pilotPrepareScenario(item)
		if err != nil {
			return nil, false, err
		}
		if seen[scenario.id] {
			return nil, false, fmt.Errorf("duplicate scenario id %q", scenario.id)
		}
		seen[scenario.id] = true
		if once && (scenario.warmupIterations != 0 || scenario.batches != 1 || scenario.iterationsPerBatch != 1) {
			return nil, false, errors.New("once requires zero warmups, one batch and one invocation")
		}
		prepared = append(prepared, scenario)
	}
	return prepared, handshake, nil
}

func pilotConsume(state Snapshot, output any) uint64 {
	var outputCount int
	switch value := output.(type) {
	case []Record:
		outputCount = len(value)
	case Snapshot:
		outputCount = len(value.Records)
	}
	return uint64(state.NextID) + uint64(len(state.Records)) + uint64(outputCount)
}

func pilotRunScenario(scenario *pilotScenario, clock *pilotClock) (pilotCase, error) {
	result := pilotCase{
		ID:      scenario.id,
		Outcome: "accepted",
		Timing: pilotTiming{
			WarmupIterations:   scenario.warmupIterations,
			Batches:            scenario.batches,
			IterationsPerBatch: scenario.iterationsPerBatch,
			BatchNS:            make([]int64, 0, scenario.batches),
			BatchCounterTicks:  make([]int64, 0, scenario.batches),
			Boundary:           pilotTimingBoundary,
		},
	}
	var operationError error
	invoke := func(iterations int64) {
		for index := int64(0); index < iterations; index++ {
			result.State, result.Output, operationError = Apply(scenario.state, scenario.step, scenario.readSnapshot)
			result.ConsumedChecksum += pilotConsume(result.State, result.Output)
		}
	}
	checkCall := func() error {
		if !reflect.DeepEqual(scenario.state, scenario.original) {
			return fmt.Errorf("%s mutated its fixed baseline", scenario.id)
		}
		if operationError != nil {
			var contractError *ContractError
			if !errors.As(operationError, &contractError) {
				return operationError
			}
		}
		return nil
	}
	invoke(scenario.warmupIterations)
	if err := checkCall(); err != nil {
		return result, err
	}
	for batch := int64(0); batch < scenario.batches; batch++ {
		began, err := clock.now()
		if err != nil {
			return result, err
		}
		invoke(scenario.iterationsPerBatch)
		ended, err := clock.now()
		if err != nil {
			return result, err
		}
		ticks, elapsed, err := clock.elapsed(began, ended)
		if err != nil {
			return result, err
		}
		result.Timing.BatchNS = append(result.Timing.BatchNS, elapsed)
		result.Timing.BatchCounterTicks = append(result.Timing.BatchCounterTicks, ticks)
		if err := checkCall(); err != nil {
			return result, err
		}
	}
	result.OldStateUnchanged = reflect.DeepEqual(scenario.state, scenario.original)
	if operationError != nil {
		var contractError *ContractError
		if !errors.As(operationError, &contractError) {
			return result, operationError
		}
		result.Outcome = "rejected"
		result.Code = &contractError.Code
		result.Layer = &contractError.Layer
	}
	return result, nil
}

func pilotEvent(writer *bufio.Writer, event any) error {
	if err := json.NewEncoder(writer).Encode(event); err != nil {
		return err
	}
	return writer.Flush()
}

func pilotAwait(reader *bufio.Reader, expected string) error {
	line, err := reader.ReadString('\n')
	if err != nil {
		return fmt.Errorf("await %s: %w", expected, err)
	}
	if strings.TrimRight(line, "\r\n") != expected {
		return fmt.Errorf("expected %q handshake line", expected)
	}
	return nil
}

func pilotRunPlan(command string, arguments []string, clock *pilotClock, started int64) error {
	once := command == "once"
	planFlag := "plan"
	if once {
		planFlag = "scenario"
	}
	options, err := pilotFlags(command, arguments, planFlag, "output")
	if err != nil {
		return err
	}
	output := options["output"]
	if err := pilotRequireAbsent(output); err != nil {
		return err
	}
	if !once {
		if err := os.Mkdir(output, 0755); err != nil {
			return err
		}
		output = filepath.Join(output, "result.json")
	}
	scenarios, handshake, err := pilotPreparePlan(options[planFlag], once)
	if err != nil {
		return err
	}
	ready, err := clock.now()
	if err != nil {
		return err
	}
	preparationTicks, preparationNS, err := clock.elapsed(started, ready)
	if err != nil {
		return err
	}
	report := pilotReport{
		SchemaVersion:                1,
		Implementation:               "go",
		Status:                       "passed",
		Runtime:                      runtime.Version(),
		ReadyPreparationNS:           preparationNS,
		Clock:                        clock.metadata(),
		PreparationStartedCounter:    started,
		ReadyCounter:                 ready,
		ReadyPreparationCounterTicks: preparationTicks,
		Cases:                        make([]pilotCase, 0, len(scenarios)),
	}
	writer := bufio.NewWriter(os.Stdout)
	reader := bufio.NewReader(os.Stdin)
	if err := pilotEvent(writer, map[string]any{
		"event": "ready", "implementation": "go",
		"ready_preparation_ns": report.ReadyPreparationNS, "engine_prepare_ns": nil,
		"clock": report.Clock, "preparation_started_counter": started, "ready_counter": ready,
		"ready_preparation_counter_ticks": preparationTicks,
	}); err != nil {
		return err
	}
	if handshake {
		if err := pilotAwait(reader, "start"); err != nil {
			return err
		}
	}
	for index := range scenarios {
		result, err := pilotRunScenario(&scenarios[index], clock)
		if err != nil {
			return err
		}
		report.Cases = append(report.Cases, result)
	}
	if err := pilotWriteJSON(output, report); err != nil {
		return err
	}
	if err := pilotEvent(writer, map[string]any{
		"event": "done", "implementation": "go", "status": report.Status, "result_path": output,
	}); err != nil {
		return err
	}
	if handshake {
		return pilotAwait(reader, "exit")
	}
	return nil
}

func pilotFixtures(arguments []string) (int, error) {
	if len(arguments) != 2 {
		return 1, errors.New("fixtures requires an absolute manifest and a new result file")
	}
	if err := pilotAbsolute(arguments[0], "manifest"); err != nil {
		return 1, err
	}
	output, err := filepath.Abs(arguments[1])
	if err != nil {
		return 1, err
	}
	if err := pilotRequireAbsent(output); err != nil {
		return 1, err
	}
	temporary, err := os.CreateTemp(filepath.Dir(output), ".pilot-fixtures-*.tmp")
	if err != nil {
		return 1, err
	}
	temporaryPath := temporary.Name()
	defer os.Remove(temporaryPath)
	if err := temporary.Close(); err != nil {
		return 1, err
	}
	code := runFixtures(arguments[0], temporaryPath)
	info, err := os.Stat(temporaryPath)
	if err != nil {
		return 1, err
	}
	if info.Size() == 0 {
		return 1, errors.New("original fixture runner did not produce a report")
	}
	return code, pilotPublishFile(temporaryPath, output)
}

func pilotSQLiteProvider() (string, error) {
	info, ok := debug.ReadBuildInfo()
	if !ok {
		return "", errors.New("Go build information is unavailable")
	}
	for _, dependency := range info.Deps {
		if dependency.Path == "modernc.org/sqlite" {
			if dependency.Replace != nil {
				return dependency.Replace.Path + " " + dependency.Replace.Version, nil
			}
			return dependency.Path + " " + dependency.Version, nil
		}
	}
	return "", errors.New("modernc.org/sqlite was absent from actual build information")
}

func pilotStorageInfo(arguments []string) error {
	options, err := pilotFlags("storage-info", arguments, "data", "output")
	if err != nil {
		return err
	}
	if err := pilotRequireAbsent(options["output"]); err != nil {
		return err
	}
	if err := os.Mkdir(options["data"], 0755); err != nil {
		return err
	}
	path := filepath.Join(options["data"], "inspection.sqlite3")
	store, err := OpenStore(path, emptySnapshot())
	if err != nil {
		return err
	}
	initial, err := store.Load()
	if err != nil {
		store.Close()
		return err
	}
	candidate := markerSnapshot("pilot storage probe")
	committed := store.Commit(initial.Revision, candidate)
	if committed.Status != "committed" {
		store.Close()
		return fmt.Errorf("storage probe commit: %v", committed)
	}
	beforeClose, err := store.Load()
	store.Close()
	if err != nil {
		return err
	}
	reopened, err := OpenStore(path, emptySnapshot())
	if err != nil {
		return err
	}
	defer reopened.Close()
	actual, err := reopened.Load()
	if err != nil {
		return err
	}
	if !sameStored(beforeClose, actual) || !reflect.DeepEqual(actual.Snapshot, candidate) || actual.Revision != initial.Revision+1 {
		return errors.New("storage close/reopen changed candidate, payload or revision")
	}
	provider, err := pilotSQLiteProvider()
	if err != nil {
		return err
	}
	ctx := context.Background()
	var sqliteVersion, sqliteSourceID string
	if err := reopened.conn.QueryRowContext(ctx, "SELECT sqlite_version(), sqlite_source_id()").Scan(&sqliteVersion, &sqliteSourceID); err != nil {
		return err
	}
	report := map[string]any{
		"schema_version": 1, "implementation": "go", "status": "passed",
		"runtime": runtime.Version(), "provider": provider,
		"sqlite_version": sqliteVersion, "sqlite_source_id": sqliteSourceID,
		"database":                     path,
		"observation_connection":       "current reopened production SQLiteStore.conn",
		"command_timeout_ms":           nil,
		"command_timeout_source":       "original sqlite_store.go uses context.Background() without a deadline",
		"production_connection_source": "comparisons/go/sqlite_store.go: openConnection and OpenStore, copied with original bytes",
		"initial_revision":             initial.Revision, "revision": actual.Revision,
		"snapshot": actual.Snapshot, "payload": string(actual.Payload),
		"payload_base64":           base64.StdEncoding.EncodeToString(actual.Payload),
		"payload_sha256":           fmt.Sprintf("%x", sha256.Sum256(actual.Payload)),
		"reopen_payload_unchanged": bytes.Equal(beforeClose.Payload, actual.Payload),
		"commit":                   committed,
	}
	for _, pragma := range []string{"journal_mode", "synchronous", "foreign_keys", "trusted_schema", "busy_timeout", "page_size", "cache_size", "quick_check"} {
		var value any
		if err := reopened.conn.QueryRowContext(ctx, "PRAGMA "+pragma).Scan(&value); err != nil {
			return err
		}
		if text, ok := value.([]byte); ok {
			value = string(text)
		}
		report[pragma] = value
	}
	if report["quick_check"] != "ok" {
		return fmt.Errorf("quick_check returned %v", report["quick_check"])
	}
	var storageVersion int64
	if err := reopened.conn.QueryRowContext(ctx, "SELECT storage_version FROM inspection_snapshot WHERE slot=1").Scan(&storageVersion); err != nil {
		return err
	}
	report["storage_version"] = storageVersion
	rows, err := reopened.conn.QueryContext(ctx, "PRAGMA compile_options")
	if err != nil {
		return err
	}
	compileOptions := []string{}
	for rows.Next() {
		var option string
		if err := rows.Scan(&option); err != nil {
			rows.Close()
			return err
		}
		compileOptions = append(compileOptions, option)
	}
	rowError := rows.Err()
	closeError := rows.Close()
	if rowError != nil {
		return rowError
	}
	if closeError != nil {
		return closeError
	}
	report["compile_options"] = compileOptions
	return pilotWriteJSON(options["output"], report)
}

func pilotDispatch(arguments []string, clock *pilotClock, started int64) (int, error) {
	if len(arguments) == 0 {
		return 1, errors.New("expected fixtures, resident, once or storage-info")
	}
	switch arguments[0] {
	case "fixtures":
		return pilotFixtures(arguments[1:])
	case "resident", "once":
		return 0, pilotRunPlan(arguments[0], arguments[1:], clock, started)
	case "storage-info":
		return 0, pilotStorageInfo(arguments[1:])
	default:
		return 1, fmt.Errorf("unknown pilot command %q", arguments[0])
	}
}

func main() {
	clock, err := pilotOpenClock()
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	started, err := clock.now()
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	code, err := pilotDispatch(os.Args[1:], clock, started)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	if code != 0 {
		os.Exit(code)
	}
}
