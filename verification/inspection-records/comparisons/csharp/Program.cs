using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;

namespace InspectionComparison;

internal sealed class ContractError(string code, string layer = "business") : Exception(code)
{
    public string Code { get; } = code;
    public string Layer { get; } = layer;
}

internal sealed record Record(long Id, string Title, string Category, string Status, string Notes);
internal sealed record Draft(string Title, string Category, string Status, string Notes);
internal sealed record Snapshot(long FormatVersion, long NextId, IReadOnlyList<Record> Records);
internal sealed record Applied(Snapshot State, object? Output);

internal static class Contract
{
    private const int MaximumBytes = 16 * 1024 * 1024;
    private const int MaximumRecords = 1000;
    private static readonly UTF8Encoding StrictUtf8 = new(false, true);

    public static JsonDocument ReadJson(string path)
    {
        byte[] bytes;
        using (var input = File.OpenRead(path))
        {
            if (input.Length > MaximumBytes)
                throw new ContractError("ImportTooLarge", "input");
            using var output = new MemoryStream();
            var buffer = new byte[8192];
            int count;
            while ((count = input.Read(buffer)) != 0)
            {
                if (output.Length + count > MaximumBytes)
                    throw new ContractError("ImportTooLarge", "input");
                output.Write(buffer, 0, count);
            }
            bytes = output.ToArray();
        }
        return ParseJson(bytes);
    }

    public static JsonDocument ParseJson(byte[] bytes)
    {
        if (bytes.Length > MaximumBytes)
            throw new ContractError("ImportTooLarge", "input");
        string text;
        try { text = StrictUtf8.GetString(bytes); }
        catch (DecoderFallbackException) { throw new ContractError("InvalidUtf8", "input"); }
        ValidateEscapedScalars(text);
        JsonDocument document;
        try
        {
            document = JsonDocument.Parse(bytes, new JsonDocumentOptions { MaxDepth = 128 });
        }
        catch (JsonException) { throw new ContractError("InvalidJson", "input"); }
        try { ValidateJsonObjects(document.RootElement); }
        catch { document.Dispose(); throw; }
        return document;
    }

    private static void ValidateEscapedScalars(string text)
    {
        var inString = false;
        for (var index = 0; index < text.Length; index++)
        {
            if (text[index] == '"') { inString = !inString; continue; }
            if (!inString || text[index] != '\\')
                continue;
            index++;
            if (index >= text.Length || text[index] != 'u')
                continue;
            var scalar = Hex4(text, index + 1);
            index += 4;
            if (scalar is >= 0xD800 and <= 0xDBFF)
            {
                if (index + 6 >= text.Length || text[index + 1] != '\\' || text[index + 2] != 'u')
                    throw new ContractError("InvalidUnicodeScalar", "input");
                var low = Hex4(text, index + 3);
                if (low is < 0xDC00 or > 0xDFFF)
                    throw new ContractError("InvalidUnicodeScalar", "input");
                index += 6;
            }
            else if (scalar is >= 0xDC00 and <= 0xDFFF)
                throw new ContractError("InvalidUnicodeScalar", "input");
        }
    }

    private static int Hex4(string text, int offset)
    {
        if (offset + 4 > text.Length ||
            !int.TryParse(text.AsSpan(offset, 4), NumberStyles.AllowHexSpecifier,
                CultureInfo.InvariantCulture, out var value))
            throw new ContractError("InvalidJson", "input");
        return value;
    }

    private static void ValidateJsonObjects(JsonElement value)
    {
        if (value.ValueKind == JsonValueKind.Object)
        {
            var keys = new HashSet<string>(StringComparer.Ordinal);
            foreach (var property in value.EnumerateObject())
            {
                if (!keys.Add(property.Name))
                    throw new ContractError("DuplicateJsonKey", "input");
                ValidateJsonObjects(property.Value);
            }
        }
        else if (value.ValueKind == JsonValueKind.Array)
        {
            foreach (var child in value.EnumerateArray())
                ValidateJsonObjects(child);
        }
        else if (value.ValueKind == JsonValueKind.String)
            _ = value.GetString();
    }

    private static void RequireKeys(JsonElement value, params string[] expected)
    {
        if (value.ValueKind != JsonValueKind.Object)
            throw new ContractError("InvalidShape", "input");
        var keys = value.EnumerateObject().Select(property => property.Name).ToHashSet(StringComparer.Ordinal);
        if (!keys.SetEquals(expected))
            throw new ContractError("InvalidShape", "input");
    }

    private static long Integer(JsonElement value)
    {
        if (value.ValueKind != JsonValueKind.Number || !value.TryGetInt64(out var result))
            throw new ContractError("InvalidInteger", "input");
        return result;
    }

    private static string Text(JsonElement value)
    {
        if (value.ValueKind != JsonValueKind.String)
            throw new ContractError("InvalidType", "input");
        return value.GetString()!;
    }

    private static string Field(JsonElement value, string name, int maximum, bool required)
    {
        var text = Text(value.GetProperty(name));
        var invalid = text.EnumerateRunes().Count() > maximum || text.Contains('\0');
        if (required)
            invalid |= text.Length == 0 || text.Trim(' ', '\t').Length == 0 || text.Contains('\r') || text.Contains('\n');
        if (invalid)
            throw new ContractError(name switch
            {
                "title" => "InvalidTitle",
                "category" => "InvalidCategory",
                "notes" => "InvalidNotes",
                _ => throw new InvalidOperationException("Unknown contract field")
            });
        return text;
    }

    private static Draft DraftFields(JsonElement value)
    {
        var title = Field(value, "title", 120, true);
        var category = Field(value, "category", 40, true);
        var notes = Field(value, "notes", 2000, false);
        var status = value.GetProperty("status");
        if (status.ValueKind != JsonValueKind.String || status.GetString() is not ("open" or "resolved"))
            throw new ContractError("InvalidStatus", "input");
        return new Draft(title, category, status.GetString()!, notes);
    }

    private static Draft ReadDraft(JsonElement value)
    {
        RequireKeys(value, "title", "category", "status", "notes");
        return DraftFields(value);
    }

    public static Snapshot ReadSnapshot(string path)
    {
        using var document = ReadJson(path);
        return SnapshotValue(document.RootElement);
    }

    public static Snapshot SnapshotBytes(byte[] bytes)
    {
        using var document = ParseJson(bytes);
        return SnapshotValue(document.RootElement);
    }

    private static Snapshot SnapshotValue(JsonElement value)
    {
        RequireKeys(value, "format_version", "next_id", "records");
        if (Integer(value.GetProperty("format_version")) != 1)
            throw new ContractError("UnsupportedFormatVersion", "input");
        var next = Integer(value.GetProperty("next_id"));
        if (next <= 0)
            throw new ContractError("InvalidNextId");
        var items = value.GetProperty("records");
        if (items.ValueKind != JsonValueKind.Array)
            throw new ContractError("InvalidType", "input");
        if (items.GetArrayLength() > MaximumRecords)
            throw new ContractError("RecordLimitExceeded");
        var records = new List<Record>();
        var ids = new HashSet<long>();
        foreach (var item in items.EnumerateArray())
        {
            RequireKeys(item, "id", "title", "category", "status", "notes");
            var id = Integer(item.GetProperty("id"));
            if (id <= 0 || id == long.MaxValue)
                throw new ContractError("InvalidId");
            var draft = DraftFields(item);
            if (!ids.Add(id))
                throw new ContractError("DuplicateId");
            records.Add(new Record(id, draft.Title, draft.Category, draft.Status, draft.Notes));
        }
        if (records.Any(record => record.Id >= next))
            throw new ContractError("InvalidNextId");
        return new Snapshot(1, next, records.OrderBy(record => record.Id).ToArray());
    }

    public static Applied Apply(Snapshot state, JsonElement step, Func<string, string> resolve)
    {
        var operation = step.GetProperty("operation").GetString();
        switch (operation)
        {
            case "filter":
                var query = step.GetProperty("query");
                var title = Text(query.GetProperty("title_contains"));
                var category = query.GetProperty("category");
                var status = query.GetProperty("status");
                var filtered = state.Records.Where(record =>
                    record.Title.Contains(title, StringComparison.Ordinal) &&
                    (category.ValueKind == JsonValueKind.Null || record.Category == Text(category)) &&
                    (status.ValueKind == JsonValueKind.Null || record.Status == Text(status))).ToArray();
                return new Applied(state, filtered);
            case "export":
                return new Applied(state, state);
            case "cancel_draft":
                return new Applied(state, null);
            case "import_replace":
                return new Applied(ReadSnapshot(resolve(step.GetProperty("snapshot").GetString()!)), null);
            case "add":
            case "edit":
                var draft = ReadDraft(step.GetProperty("draft"));
                var records = state.Records.ToList();
                var next = state.NextId;
                if (operation == "add")
                {
                    if (records.Count >= MaximumRecords)
                        throw new ContractError("RecordLimitExceeded");
                    if (next == long.MaxValue)
                        throw new ContractError("IdExhausted");
                    records.Add(new Record(next, draft.Title, draft.Category, "open", draft.Notes));
                    next++;
                }
                else
                {
                    var id = Integer(step.GetProperty("id"));
                    var index = records.FindIndex(record => record.Id == id);
                    if (index < 0)
                        throw new ContractError("RecordNotFound");
                    records[index] = new Record(id, draft.Title, draft.Category, draft.Status, draft.Notes);
                }
                return new Applied(new Snapshot(1, next, records.OrderBy(record => record.Id).ToArray()), null);
            default:
                throw new InvalidOperationException("Unknown fixture operation " + operation);
        }
    }
}

internal static class Program
{
    private static readonly JsonSerializerOptions Json = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        WriteIndented = true
    };

    internal static void Require(bool condition, string message)
    {
        if (!condition)
            throw new InvalidOperationException(message);
    }

    internal static bool SameJson(JsonElement first, JsonElement second)
    {
        if (first.ValueKind != second.ValueKind)
            return false;
        return first.ValueKind switch
        {
            JsonValueKind.Object => first.EnumerateObject().Count() == second.EnumerateObject().Count() &&
                first.EnumerateObject().All(property => second.TryGetProperty(property.Name, out var value) && SameJson(property.Value, value)),
            JsonValueKind.Array => first.GetArrayLength() == second.GetArrayLength() &&
                first.EnumerateArray().Zip(second.EnumerateArray()).All(pair => SameJson(pair.First, pair.Second)),
            JsonValueKind.String => first.GetString() == second.GetString(),
            JsonValueKind.Number => first.GetRawText() == second.GetRawText(),
            JsonValueKind.True or JsonValueKind.False => first.GetBoolean() == second.GetBoolean(),
            JsonValueKind.Null => true,
            _ => false
        };
    }

    internal static void EqualExpected(object actual, string expectedPath)
    {
        using var expected = Contract.ReadJson(expectedPath);
        Require(SameJson(JsonSerializer.SerializeToElement(actual, Json), expected.RootElement),
            "state or output differs from independent static expected JSON");
    }

    internal static void ExpectedError(JsonElement expected, ContractError? actual)
    {
        if (actual is null)
            Require(expected.GetProperty("result").GetString() == "accepted", "invalid input was accepted");
        else
        {
            Require(expected.GetProperty("result").GetString() == "rejected", "unexpected " + actual.Code);
            Require(expected.GetProperty("code").GetString() == actual.Code, "error code differs, actual " + actual.Code);
            Require(expected.GetProperty("layer").GetString() == actual.Layer, "error layer differs, actual " + actual.Layer);
        }
    }

    private static int RunFixtures(string manifestPath, string outputPath)
    {
        var started = Stopwatch.StartNew();
        using var manifest = Contract.ReadJson(manifestPath);
        Require(manifest.RootElement.GetProperty("fixture_format_version").GetInt32() == 1, "unsupported manifest");
        var root = Path.GetDirectoryName(Path.GetFullPath(manifestPath))!;
        string Resolve(string relative)
        {
            var path = Path.GetFullPath(Path.Combine(root, relative));
            Require(path.StartsWith(root + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase),
                "fixture leaves its root");
            return path;
        }
        var cases = new List<object>();
        var failures = new List<string>();
        void Run(string id, string kind, Func<ContractError?> verify)
        {
            var timer = Stopwatch.StartNew();
            try
            {
                var error = verify();
                cases.Add(new { id, kind, status = "passed", elapsed_ms = timer.Elapsed.TotalMilliseconds,
                    actual_code = error?.Code, actual_layer = error?.Layer });
            }
            catch (Exception error)
            {
                failures.Add(id + ": " + error.Message);
                cases.Add(new { id, kind, status = "failed", elapsed_ms = timer.Elapsed.TotalMilliseconds, message = error.Message });
            }
        }
        var snapshots = manifest.RootElement.GetProperty("snapshot_cases");
        foreach (var item in snapshots.EnumerateArray())
        {
            Run(item.GetProperty("id").GetString()!, "snapshot", () =>
            {
                ContractError? error = null;
                Snapshot? state = null;
                try { state = Contract.ReadSnapshot(Resolve(item.GetProperty("path").GetString()!)); }
                catch (ContractError failure) { error = failure; }
                var expected = item.GetProperty("expected");
                ExpectedError(expected, error);
                if (state is not null)
                    EqualExpected(state, Resolve(expected.GetProperty("normalized_snapshot").GetString()!));
                return error;
            });
        }
        var suites = manifest.RootElement.GetProperty("operation_suites");
        var operations = 0;
        foreach (var suite in suites.EnumerateArray())
        {
            var state = Contract.ReadSnapshot(Resolve(suite.GetProperty("initial_snapshot").GetString()!));
            var index = 0;
            foreach (var step in suite.GetProperty("steps").EnumerateArray())
            {
                operations++;
                index++;
                Run(suite.GetProperty("id").GetString() + ":" + index, "operation", () =>
                {
                    var before = JsonSerializer.Serialize(state, Json);
                    var expected = step.GetProperty("expected");
                    ContractError? error = null;
                    Applied? applied = null;
                    try { applied = Contract.Apply(state, step, Resolve); }
                    catch (ContractError failure) { error = failure; }
                    ExpectedError(expected, error);
                    if (applied is not null)
                    {
                        state = applied.State;
                        if (expected.TryGetProperty("output", out var output))
                            EqualExpected(applied.Output!, Resolve(output.GetString()!));
                    }
                    else
                        Require(JsonSerializer.Serialize(state, Json) == before, "rejection mutated committed state");
                    EqualExpected(state, Resolve(expected.GetProperty("snapshot").GetString()!));
                    return error;
                });
            }
        }
        var report = new
        {
            implementation = "C#", status = failures.Count == 0 ? "passed" : "failed",
            runtime = RuntimeInformation.FrameworkDescription, elapsed_ms = started.Elapsed.TotalMilliseconds,
            scope = "strict JSON and in-memory business against shared static fixtures",
            snapshot_cases = snapshots.GetArrayLength(), operation_suites = suites.GetArrayLength(),
            operation_steps = operations, failures = failures.Count, errors = failures, cases
        };
        using (var output = new FileStream(outputPath, FileMode.CreateNew, FileAccess.Write))
            JsonSerializer.Serialize(output, report, Json);
        Console.WriteLine(JsonSerializer.Serialize(new { report.implementation, report.status,
            report.snapshot_cases, report.operation_suites, report.operation_steps, report.elapsed_ms }, Json));
        return failures.Count == 0 ? 0 : 1;
    }

    public static int Main(string[] arguments)
    {
        Console.OutputEncoding = new UTF8Encoding(false);
        if (arguments.Length == 4 && arguments[0] == "sqlite-fixtures")
        {
            try { return SqliteFixtures.Run(arguments[1], arguments[2], arguments[3]); }
            catch (Exception error) { Console.Error.WriteLine(error); return 1; }
        }
        if (arguments.Length == 3 && arguments[0] == "sqlite-inspect")
        {
            try
            {
                var stored = SqliteStore.IndependentRead(arguments[1]);
                using var output = new FileStream(arguments[2], FileMode.CreateNew, FileAccess.Write);
                JsonSerializer.Serialize(output, stored, Json);
                return 0;
            }
            catch (Exception error) { Console.Error.WriteLine(error); return 1; }
        }
        if (arguments.Length != 3 || arguments[0] != "fixtures")
        {
            Console.Error.WriteLine("Usage: InspectionComparison fixtures manifest.json new-result.json");
            return 2;
        }
        try { return RunFixtures(arguments[1], arguments[2]); }
        catch (Exception error) { Console.Error.WriteLine(error); return 1; }
    }
}
