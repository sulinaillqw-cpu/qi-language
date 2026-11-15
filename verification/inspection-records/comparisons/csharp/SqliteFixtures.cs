using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;

namespace InspectionComparison;

internal static class SqliteFixtures
{
    private static Snapshot Empty() => new(1, 1, Array.Empty<Record>());
    private static Snapshot Marker(string title) => new(1, 2, new[] { new Record(1, title, "设备", "open", "第一行\r\n第二行 😀") });
    private static string Encode(object value) => JsonSerializer.Serialize(value, SqliteStore.Json);
    private static byte[] ReadDatabaseBytes(string path)
    {
        using var input = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        using var output = new MemoryStream();
        input.CopyTo(output);
        return output.ToArray();
    }

    public static int Run(string manifestPath, string outputPath, string dataDirectory)
    {
        if (Directory.Exists(dataDirectory)) throw new IOException("SQLite fixture data directory already exists");
        Directory.CreateDirectory(dataDirectory);
        var started = Stopwatch.StartNew();
        var cases = new List<Dictionary<string, object?>>();
        var storage = new List<Dictionary<string, object?>>();
        using var manifest = Contract.ReadJson(manifestPath);
        var root = Path.GetDirectoryName(Path.GetFullPath(manifestPath))!;
        string Resolve(string relative)
        {
            var path = Path.GetFullPath(Path.Combine(root, relative));
            Program.Require(path.StartsWith(root + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase), "fixture path leaves root");
            return path;
        }
        void RunCase(string id, string kind, Action<Dictionary<string, object?>> verify)
        {
            var timer = Stopwatch.StartNew();
            var item = new Dictionary<string, object?> { ["id"] = id, ["kind"] = kind, ["status"] = "passed" };
            try { verify(item); }
            catch (Exception error) { item["status"] = "failed"; item["error"] = error.ToString(); Console.Error.WriteLine(id + " " + error.Message); }
            item["elapsed_ms"] = timer.Elapsed.TotalMilliseconds;
            cases.Add(item);
        }
        void RecordError(Dictionary<string, object?> item, ContractError? error)
        {
            item["actual_code"] = error?.Code;
            item["actual_layer"] = error?.Layer;
        }
        var snapshotIndex = 0;
        foreach (var fixture in manifest.RootElement.GetProperty("snapshot_cases").EnumerateArray())
        {
            var path = Path.Combine(dataDirectory, $"snapshot-{snapshotIndex++:00}.sqlite3");
            RunCase(fixture.GetProperty("id").GetString()!, "snapshot", item =>
            {
                Stored before;
                ContractError? error = null;
                Snapshot? candidate = null;
                using (var store = SqliteStore.Open(path, Empty()))
                {
                    before = store.Load();
                    try { candidate = Contract.ReadSnapshot(Resolve(fixture.GetProperty("path").GetString()!)); }
                    catch (ContractError failure) { error = failure; }
                    RecordError(item, error);
                    Program.ExpectedError(fixture.GetProperty("expected"), error);
                    if (candidate is not null)
                        Program.Require(store.Commit(before.Revision, candidate).Status == "committed", "snapshot commit failed");
                }
                using var reopened = SqliteStore.Open(path, Empty());
                var actual = reopened.Load();
                if (error is not null) Program.Require(SqliteStore.Same(before, actual), "rejected input changed payload/revision");
                else Program.EqualExpected(actual.Snapshot, Resolve(fixture.GetProperty("expected").GetProperty("normalized_snapshot").GetString()!));
            });
        }
        var suiteIndex = 0;
        var steps = 0;
        string? probePath = null;
        Stored? probe = null;
        foreach (var suite in manifest.RootElement.GetProperty("operation_suites").EnumerateArray())
        {
            var path = Path.Combine(dataDirectory, $"suite-{suiteIndex++:00}.sqlite3");
            var initial = Contract.ReadSnapshot(Resolve(suite.GetProperty("initial_snapshot").GetString()!));
            var store = SqliteStore.Open(path, initial);
            try
            {
                var index = 0;
                foreach (var step in suite.GetProperty("steps").EnumerateArray())
                {
                    steps++;
                    index++;
                    RunCase(suite.GetProperty("id").GetString() + "/" + index, "operation", item =>
                    {
                        var before = store.Load();
                        ContractError? error = null;
                        Applied? candidate = null;
                        try { candidate = Contract.Apply(before.Snapshot, step, Resolve); }
                        catch (ContractError failure) { error = failure; }
                        RecordError(item, error);
                        var expected = step.GetProperty("expected");
                        Program.ExpectedError(expected, error);
                        var mutating = step.GetProperty("operation").GetString() is "add" or "edit" or "import_replace";
                        if (candidate is not null)
                        {
                            if (mutating) Program.Require(store.Commit(before.Revision, candidate.State).Status == "committed", "operation commit failed");
                            if (expected.TryGetProperty("output", out var output)) Program.EqualExpected(candidate.Output!, Resolve(output.GetString()!));
                        }
                        var actual = SqliteStore.IndependentRead(path);
                        if (error is not null || !mutating) Program.Require(SqliteStore.Same(actual, before), "read-only/rejected operation changed persisted state");
                        else Program.Require(actual.Revision == before.Revision + 1, "revision did not increment once");
                        store.Dispose();
                        store = SqliteStore.Open(path, Empty());
                        Program.Require(SqliteStore.Same(actual, store.Load()), "reopen changed state");
                        Program.EqualExpected(actual.Snapshot, Resolve(expected.GetProperty("snapshot").GetString()!));
                        probePath = path;
                        probe = actual;
                    });
                }
            }
            finally { store.Dispose(); }
        }
        void StorageCase(string id, Action<Dictionary<string, object?>> verify)
        {
            var detail = new Dictionary<string, object?> { ["id"] = id };
            RunCase(id, "storage", _ => verify(detail));
            storage.Add(detail);
        }
        StorageCase("commit-busy-preserves-old-store-and-retries", detail =>
        {
            var path = Path.Combine(dataDirectory, "busy.sqlite3");
            using var store = SqliteStore.Open(path, Empty());
            var before = store.Load();
            var originalFile = ReadDatabaseBytes(path);
            using var reader = SqliteStore.Connect(path, true);
            using (var begin = reader.CreateCommand()) { begin.CommandText = "BEGIN"; begin.ExecuteNonQuery(); }
            using (var select = reader.CreateCommand()) { select.CommandText = "SELECT payload FROM inspection_snapshot"; _ = select.ExecuteScalar(); }
            var draft = Marker("重试草稿😀");
            var draftBefore = Encode(draft);
            var timer = Stopwatch.StartNew();
            var failed = store.Commit(before.Revision, draft);
            detail["failed_commit"] = failed;
            detail["failed_elapsed_ms"] = timer.Elapsed.TotalMilliseconds;
            Program.Require(failed.Status == "failed" && failed.Code == "CommitFailed", "expected real COMMIT Busy failure");
            Program.Require(SqliteStore.Same(before, SqliteStore.IndependentRead(path)), "failed commit changed old payload/revision");
            Program.Require(originalFile.AsSpan().SequenceEqual(ReadDatabaseBytes(path)), "failed commit changed database bytes");
            Program.Require(Encode(draft) == draftBefore, "failed commit changed draft fields");
            using (var release = reader.CreateCommand()) { release.CommandText = "ROLLBACK"; release.ExecuteNonQuery(); }
            var retry = store.Commit(before.Revision, draft);
            detail["retry"] = retry;
            Program.Require(retry.Status == "committed" && retry.Revision == before.Revision + 1, "retry did not commit once");
            Program.Require(Encode(SqliteStore.IndependentRead(path).Snapshot) == draftBefore, "retried draft fields differ");
        });
        StorageCase("two-instances-conflict-reload-retry", detail =>
        {
            var path = Path.Combine(dataDirectory, "conflict.sqlite3");
            using var first = SqliteStore.Open(path, Empty());
            using var second = SqliteStore.Open(path, Empty());
            Program.Require(first.Commit(0, Marker("实例A")).Status == "committed", "first commit failed");
            var before = first.Load();
            var stale = second.Commit(0, Marker("实例B"));
            detail["stale_commit"] = stale;
            Program.Require(stale.Status == "conflict" && stale.Revision == 1, "stale revision was accepted");
            Program.Require(SqliteStore.Same(before, SqliteStore.IndependentRead(path)), "stale writer changed database");
            var reloaded = second.Load();
            var retry = second.Commit(reloaded.Revision, Marker("实例B"));
            detail["retry"] = retry;
            Program.Require(retry.Status == "committed" && retry.Revision == 2, "reload/retry failed");
        });
        foreach (var kind in new[] { "version", "payload" })
            StorageCase("reject-corrupt-storage-" + kind, detail =>
            {
                var path = Path.Combine(dataDirectory, "corrupt-" + kind + ".sqlite3");
                using (var store = SqliteStore.Open(path, Empty()))
                {
                    if (kind == "version") store.Execute("UPDATE inspection_snapshot SET storage_version=2");
                    else store.Execute("UPDATE inspection_snapshot SET payload=$payload", ("$payload", new byte[] { (byte)'{' }));
                }
                var before = File.ReadAllBytes(path);
                StoreError? rejection = null;
                try { using var reopened = SqliteStore.Open(path, Empty()); }
                catch (StoreError error) { rejection = error; }
                Program.Require(rejection?.Code == (kind == "version" ? "UnsupportedStorageVersion" : "CorruptPayload"), "wrong storage rejection");
                var after = File.ReadAllBytes(path);
                Program.Require(before.AsSpan().SequenceEqual(after), "rejected storage was rewritten");
                detail["code"] = rejection!.Code;
                detail["file_sha256"] = Convert.ToHexString(SHA256.HashData(after)).ToLowerInvariant();
            });
        Program.Require(probePath is not null && probe is not null, "restart probe was not produced");
        using var connection = SqliteStore.Connect(probePath!, true);
        using var version = connection.CreateCommand();
        version.CommandText = "SELECT sqlite_version()";
        var failures = cases.Count(item => (string?)item["status"] == "failed");
        var report = new { requirements_version = 385, change_event = 384, implementation = "C#",
            status = failures == 0 ? "passed" : "failed", runtime = RuntimeInformation.FrameworkDescription,
            provider = "Microsoft.Data.Sqlite 9.0.13", sqlite_version = version.ExecuteScalar(), busy_timeout_ms = 250,
            provider_command_timeout_seconds = 1, scope = "strict fixtures and SQLite persistence; reopen, Busy reconciliation, revision conflict",
            snapshot_cases = snapshotIndex, operation_suites = suiteIndex, operation_steps = steps,
            storage_cases = storage, failures, cases, elapsed_ms = started.Elapsed.TotalMilliseconds,
            restart_probe_database = probePath, restart_probe_expected = probe };
        using (var output = new FileStream(outputPath, FileMode.CreateNew, FileAccess.Write)) JsonSerializer.Serialize(output, report, SqliteStore.Json);
        Console.WriteLine(Encode(new { report.status, report.snapshot_cases, report.operation_steps, storage_cases = storage.Count, failures }));
        return failures == 0 ? 0 : 1;
    }
}
