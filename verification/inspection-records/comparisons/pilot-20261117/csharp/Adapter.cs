using System.Diagnostics;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Microsoft.Data.Sqlite;

namespace InspectionComparison;

// This is wiring around the original Contract and SqliteStore. The active copy
// of Program.cs differs only in SnapshotValue's private -> internal visibility.
internal static class Adapter
{
    private const long MaximumCallsPerScenario = 10_000_000;
    private const long MaximumCallsPerPlan = 20_000_000;
    private const string Boundary = "prepared input through business result materialization and lightweight consumption";
    private static readonly JsonSerializerOptions Json = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        WriteIndented = true
    };
    private static readonly JsonSerializerOptions EventJson = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower
    };

    private sealed record InputIdentity(string Path, long Bytes, string Sha256);
    private sealed record Prepared(string Id, Snapshot Base, string BaseBefore, JsonElement Step,
        JsonElement? Import, ContractError? ImportInputError, int Warmup, int Batches, int Iterations);
    private sealed record Observed(Snapshot State, object? Output, ContractError? Error);

    public static int Main(string[] arguments)
    {
        Console.OutputEncoding = new UTF8Encoding(false);
        Console.InputEncoding = new UTF8Encoding(false);
        try
        {
            if (arguments.Length == 3 && arguments[0] == "fixtures")
            {
                Absolute(arguments[1]);
                NewFile(arguments[2]);
                return Program.Main(arguments);
            }
            if (arguments.Length == 5 && arguments[0] == "resident" &&
                arguments[1] == "--plan" && arguments[3] == "--output")
                return RunPlan(arguments[2], arguments[4], once: false);
            if (arguments.Length == 5 && arguments[0] == "once" &&
                arguments[1] == "--scenario" && arguments[3] == "--output")
                return RunPlan(arguments[2], arguments[4], once: true);
            if (arguments.Length == 5 && arguments[0] == "storage-info" &&
                arguments[1] == "--data" && arguments[3] == "--output")
                return StorageInfo(arguments[2], arguments[4]);
            Console.Error.WriteLine("Usage: fixtures <absolute-manifest> <new-result> | resident --plan <absolute-plan> --output <new-directory> | once --scenario <absolute-plan> --output <new-result> | storage-info --data <new-directory> --output <new-result>");
            return 2;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error);
            return 1;
        }
    }

    private static string Absolute(string path)
    {
        Program.Require(Path.IsPathFullyQualified(path), "path must be absolute: " + path);
        return Path.GetFullPath(path);
    }

    private static string NewFile(string path)
    {
        path = Absolute(path);
        Program.Require(!File.Exists(path) && !Directory.Exists(path), "output already exists: " + path);
        return path;
    }

    private static InputIdentity Identify(string path)
    {
        path = Absolute(path);
        using var stream = File.OpenRead(path);
        return new InputIdentity(path, stream.Length, Convert.ToHexString(SHA256.HashData(stream)).ToLowerInvariant());
    }

    private static void AtomicJson(string path, object value)
    {
        NewFile(path);
        var parent = Path.GetDirectoryName(path)!;
        Directory.CreateDirectory(parent);
        var temporary = Path.Combine(parent, "." + Path.GetFileName(path) + "." + Guid.NewGuid().ToString("N") + ".tmp");
        using (var stream = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None))
        {
            JsonSerializer.Serialize(stream, value, Json);
            stream.Flush(flushToDisk: true);
        }
        File.Move(temporary, path, overwrite: false);
    }

    private static void Event(object value)
    {
        Console.WriteLine(JsonSerializer.Serialize(value, EventJson));
        Console.Out.Flush();
    }

    private static long Nanoseconds(long ticks) =>
        checked((long)(((Int128)ticks * 1_000_000_000) / Stopwatch.Frequency));

    private static int Integer(JsonElement value, string name, bool allowZero = false)
    {
        var result = value.GetProperty(name).GetInt32();
        Program.Require(result >= (allowZero ? 0 : 1), name + " must be " + (allowZero ? "nonnegative" : "positive"));
        return result;
    }

    private static int RunPlan(string planPath, string outputPath, bool once)
    {
        var preparationStarted = Stopwatch.GetTimestamp();
        planPath = Absolute(planPath);
        outputPath = Absolute(outputPath);
        if (once) NewFile(outputPath);
        else Program.Require(!Directory.Exists(outputPath) && !File.Exists(outputPath), "output directory already exists");

        var identities = new Dictionary<string, InputIdentity>(StringComparer.OrdinalIgnoreCase);
        void Remember(string path)
        {
            path = Absolute(path);
            if (!identities.ContainsKey(path)) identities.Add(path, Identify(path));
        }
        Remember(planPath);
        using var plan = Contract.ReadJson(planPath);
        var root = plan.RootElement;
        Program.Require(root.GetProperty("schema_version").GetInt32() == 1, "unsupported plan schema");
        var handshake = root.GetProperty("handshake").GetBoolean();
        var scenarios = root.GetProperty("scenarios");
        Program.Require(scenarios.ValueKind == JsonValueKind.Array && scenarios.GetArrayLength() is > 0 and <= 1000,
            "plan must contain 1..1000 scenarios");
        if (once) Program.Require(!handshake && scenarios.GetArrayLength() == 1, "once requires handshake=false and exactly one scenario");
        var prepared = new List<Prepared>();
        var ids = new HashSet<string>(StringComparer.Ordinal);
        long totalCalls = 0;
        foreach (var scenario in scenarios.EnumerateArray())
        {
            var id = scenario.GetProperty("id").GetString()!;
            Program.Require(!string.IsNullOrEmpty(id) && ids.Add(id), "scenario IDs must be nonempty and unique");
            var warmup = Integer(scenario, "warmup_iterations", allowZero: true);
            var batches = Integer(scenario, "batches");
            var iterations = Integer(scenario, "iterations_per_batch");
            var calls = checked((long)batches * iterations + warmup);
            totalCalls = checked(totalCalls + calls);
            Program.Require(calls <= MaximumCallsPerScenario && totalCalls <= MaximumCallsPerPlan,
                "plan exceeds finite call bounds (10,000,000/scenario; 20,000,000/plan)");
            if (once) Program.Require(warmup == 0 && batches == 1 && iterations == 1, "once requires 0 warmup, 1 batch, 1 iteration");
            var statePath = Absolute(scenario.GetProperty("state_path").GetString()!);
            Remember(statePath);
            var state = Contract.ReadSnapshot(statePath);
            var step = scenario.GetProperty("step").Clone();
            var operation = step.GetProperty("operation").GetString();
            Program.Require(operation is "add" or "edit" or "filter" or "export" or "import_replace" or "cancel_draft", "unsupported scenario operation");
            JsonElement? import = null;
            ContractError? importInputError = null;
            if (operation == "import_replace")
            {
                var importPath = Absolute(step.GetProperty("snapshot").GetString()!);
                Remember(importPath);
                try
                {
                    using var document = Contract.ReadJson(importPath);
                    import = document.RootElement.Clone();
                }
                catch (ContractError error) { importInputError = error; }
            }
            prepared.Add(new Prepared(id, state, JsonSerializer.Serialize(state, Json), step,
                import, importInputError, warmup, batches, iterations));
        }
        var resultPath = once ? outputPath : Path.Combine(outputPath, "result.json");
        if (!once) Directory.CreateDirectory(outputPath);
        var readyTimestamp = Stopwatch.GetTimestamp();
        var readyNs = Nanoseconds(readyTimestamp - preparationStarted);
        Event(new { @event = "ready", implementation = "csharp", ready_preparation_ns = readyNs,
            engine_prepare_ns = (long?)null, stopwatch_frequency = Stopwatch.Frequency,
            monotonic_timestamp = readyTimestamp });
        if (handshake) Program.Require(Console.ReadLine() == "start", "expected start handshake");

        var cases = new List<object>();
        var passed = true;
        foreach (var scenario in prepared)
        {
            ulong checksum = 0;
            Observed? last = null;
            void Call()
            {
                last = Invoke(scenario);
                checksum = unchecked(checksum + (ulong)last.State.NextId +
                    (ulong)last.State.Records.Count + (ulong)OutputCount(last.Output));
            }
            bool BaseUnchanged() => JsonSerializer.Serialize(scenario.Base, Json) == scenario.BaseBefore;

            for (var index = 0; index < scenario.Warmup; index++) Call();
            var oldStateUnchanged = BaseUnchanged();
            var batchTicks = new long[scenario.Batches];
            var batchNs = new long[scenario.Batches];
            for (var batch = 0; batch < scenario.Batches; batch++)
            {
                var started = Stopwatch.GetTimestamp();
                for (var index = 0; index < scenario.Iterations; index++) Call();
                var elapsed = Stopwatch.GetTimestamp() - started;
                batchTicks[batch] = elapsed;
                batchNs[batch] = Nanoseconds(elapsed);
                oldStateUnchanged &= BaseUnchanged();
            }
            var result = last ?? throw new InvalidOperationException("no scenario invocation occurred");
            // The controller owns the independent expected results and compares
            // every state/output field after the adapter has stopped timing.
            passed &= oldStateUnchanged;
            cases.Add(new
            {
                id = scenario.Id, outcome = result.Error is null ? "accepted" : "rejected",
                code = result.Error?.Code, layer = result.Error?.Layer, state = result.State, output = result.Output,
                old_state_unchanged = oldStateUnchanged, consumed_checksum = checksum,
                import_preparation_diagnostic = scenario.ImportInputError is null ? null : new
                { code = scenario.ImportInputError.Code, layer = scenario.ImportInputError.Layer,
                    origin = "original Contract.ReadJson during preparation; cached diagnostic rethrown per invocation" },
                timing = new { warmup_iterations = scenario.Warmup, batches = scenario.Batches,
                    iterations_per_batch = scenario.Iterations, batch_ns = batchNs,
                    batch_stopwatch_ticks = batchTicks, boundary = Boundary }
            });
        }
        var report = new
        {
            schema_version = 1, implementation = "csharp", status = passed ? "passed" : "failed",
            runtime = RuntimeInformation.FrameworkDescription,
            ready_preparation_ns = readyNs, engine_prepare_ns = (long?)null,
            stopwatch_frequency = Stopwatch.Frequency, stopwatch_is_high_resolution = Stopwatch.IsHighResolution,
            preparation_started_timestamp = preparationStarted, ready_timestamp = readyTimestamp,
            maximum_calls_per_scenario = MaximumCallsPerScenario, maximum_calls_per_plan = MaximumCallsPerPlan,
            input_identities = identities.Values.ToArray(), cases
        };
        AtomicJson(resultPath, report);
        var doneTimestamp = Stopwatch.GetTimestamp();
        Event(new { @event = "done", implementation = "csharp", status = report.status,
            result_path = resultPath, monotonic_timestamp = doneTimestamp,
            stopwatch_frequency = Stopwatch.Frequency });
        if (handshake) Program.Require(Console.ReadLine() == "exit", "expected exit handshake");
        return passed ? 0 : 1;
    }

    private static Observed Invoke(Prepared scenario)
    {
        try
        {
            Applied applied;
            if (scenario.Step.GetProperty("operation").GetString() == "import_replace")
            {
                if (scenario.ImportInputError is not null) throw scenario.ImportInputError;
                applied = new Applied(Contract.SnapshotValue(scenario.Import!.Value), null);
            }
            else
                applied = Contract.Apply(scenario.Base, scenario.Step, Absolute);
            // Contract eagerly constructs all state/output records and arrays.
            return new Observed(applied.State, applied.Output, null);
        }
        catch (ContractError error) { return new Observed(scenario.Base, null, error); }
    }

    private static int OutputCount(object? output) => output switch
    {
        null => 0,
        Snapshot snapshot => snapshot.Records.Count,
        IReadOnlyCollection<Record> records => records.Count,
        _ => throw new InvalidOperationException("unexpected unmaterialized business output")
    };

    private static object ObserveStore(SqliteStore store)
    {
        object? Scalar(string sql)
        {
            using var command = store.Command(sql);
            Program.Require(command.CommandTimeout == 1, "original store command timeout changed");
            return command.ExecuteScalar();
        }
        var options = new List<string>();
        using (var command = store.Command("PRAGMA compile_options"))
        using (var rows = command.ExecuteReader())
            while (rows.Read()) options.Add(rows.GetString(0));
        using var timeoutProbe = store.Command("PRAGMA busy_timeout");
        var observedBusyTimeout = timeoutProbe.ExecuteScalar();
        var stored = store.Load();
        var quickCheck = Scalar("PRAGMA quick_check");
        Program.Require((string?)quickCheck == "ok", "actual SQLite quick_check failed");
        var storageVersion = Scalar("SELECT storage_version FROM inspection_snapshot WHERE slot=1");
        Program.Require(Convert.ToInt64(storageVersion) == 1, "actual storage version differs");
        return new
        {
            connection_observation = "current connection owned by original SqliteStore; queries use original Store.Command",
            sqlite_version = Scalar("SELECT sqlite_version()"), sqlite_source_id = Scalar("SELECT sqlite_source_id()"),
            compile_options = options,
            journal_mode = Scalar("PRAGMA journal_mode"), synchronous = Scalar("PRAGMA synchronous"),
            foreign_keys = Scalar("PRAGMA foreign_keys"), trusted_schema = Scalar("PRAGMA trusted_schema"),
            busy_timeout = observedBusyTimeout, page_size = Scalar("PRAGMA page_size"), cache_size = Scalar("PRAGMA cache_size"),
            provider_command_timeout_seconds = timeoutProbe.CommandTimeout,
            connection_default_timeout_seconds = store.Connection.DefaultTimeout,
            source_configured_busy_timeout_ms = 250,
            busy_timeout_observation_note = "Actual native PRAGMA read on the Store connection using a CommandTimeout=1 command; provider command execution may affect the native busy handler",
            storage_version = storageVersion,
            revision = stored.Revision, payload = stored.Snapshot,
            payload_utf8 = Encoding.UTF8.GetString(stored.Payload),
            payload_base64 = Convert.ToBase64String(stored.Payload),
            payload_sha256 = Convert.ToHexString(SHA256.HashData(stored.Payload)).ToLowerInvariant(),
            quick_check = quickCheck
        };
    }

    private static bool SameFields(Snapshot first, Snapshot second) =>
        first.FormatVersion == second.FormatVersion && first.NextId == second.NextId &&
        first.Records.Count == second.Records.Count &&
        first.Records.Zip(second.Records).All(pair =>
            pair.First.Id == pair.Second.Id && pair.First.Title == pair.Second.Title &&
            pair.First.Category == pair.Second.Category && pair.First.Status == pair.Second.Status &&
            pair.First.Notes == pair.Second.Notes);

    private static int StorageInfo(string dataDirectory, string outputPath)
    {
        dataDirectory = Absolute(dataDirectory);
        outputPath = NewFile(outputPath);
        Program.Require(!Directory.Exists(dataDirectory) && !File.Exists(dataDirectory), "storage data directory already exists");
        Directory.CreateDirectory(dataDirectory);
        var database = Path.Combine(dataDirectory, "inspection.sqlite3");
        var initial = new Snapshot(1, 1, Array.Empty<Record>());
        var originalBefore = JsonSerializer.Serialize(initial, Json);
        using var draft = JsonDocument.Parse("""{"operation":"add","draft":{"title":"先导持久化检查😀","category":"设备","status":"open","notes":"第一行\r\n第二行"}}""");
        var candidate = Contract.Apply(initial, draft.RootElement, Absolute).State;
        var expectedPayload = JsonSerializer.SerializeToUtf8Bytes(candidate, SqliteStore.Json);
        Commit commit;
        object current;
        Stored committed;
        using (var store = SqliteStore.Open(database, initial))
        {
            var before = store.Load();
            Program.Require(before.Revision == 0 && SameFields(before.Snapshot, initial), "new database initial state differs");
            commit = store.Commit(before.Revision, candidate);
            Program.Require(commit.Status == "committed" && commit.Revision == 1, "original Store commit failed");
            committed = store.Load();
            Program.Require(committed.Revision == 1 && SameFields(committed.Snapshot, candidate), "committed fields differ");
            Program.Require(committed.Payload.AsSpan().SequenceEqual(expectedPayload), "committed complete payload differs");
            current = ObserveStore(store);
        }
        object reopenedObservation;
        using (var reopened = SqliteStore.Open(database, initial))
        {
            var actual = reopened.Load();
            Program.Require(actual.Revision == 1 && SameFields(actual.Snapshot, candidate), "reopened fields differ");
            Program.Require(SqliteStore.Same(committed, actual), "reopened revision/full payload differs");
            reopenedObservation = ObserveStore(reopened);
        }
        Program.Require(JsonSerializer.Serialize(initial, Json) == originalBefore, "original state changed");
        var assembly = typeof(SqliteConnection).Assembly;
        var report = new
        {
            schema_version = 1, implementation = "csharp", status = "passed",
            runtime = RuntimeInformation.FrameworkDescription,
            provider = "Microsoft.Data.Sqlite", provider_dependency_version = "9.0.13",
            provider_assembly_version = assembly.GetName().Version?.ToString(),
            provider_informational_version = assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion,
            database_path = database, commit,
            candidate, commit_connection = current, reopened_connection = reopenedObservation,
            reopen_field_by_field_equal = true, full_payload_bytes_equal = true, old_state_unchanged = true,
            original_store_configuration_source = "comparisons/csharp/SqliteStore.cs: Connect and Command"
        };
        AtomicJson(outputPath, report);
        return 0;
    }
}
