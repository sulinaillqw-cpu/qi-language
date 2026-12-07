using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.Data.Sqlite;

namespace InspectionComparison;

internal sealed class StoreError(string code, string message) : Exception(message)
{
    public string Code { get; } = code;
}

internal sealed record Stored(long Revision, Snapshot Snapshot)
{
    [JsonIgnore] public byte[] Payload { get; init; } = [];
}

internal sealed record Commit(string Status, long Revision = 0, string? Code = null, string? Message = null);

internal sealed class SqliteStore : IDisposable
{
    public static readonly JsonSerializerOptions Json = new() { PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower, WriteIndented = true };
    public string Path { get; }
    public SqliteConnection Connection { get; }

    public static SqliteConnection Connect(string path, bool readOnly)
    {
        var connection = new SqliteConnection(new SqliteConnectionStringBuilder
        {
            DataSource = System.IO.Path.GetFullPath(path),
            Mode = readOnly ? SqliteOpenMode.ReadOnly : SqliteOpenMode.ReadWriteCreate,
            Pooling = false, Cache = SqliteCacheMode.Private, DefaultTimeout = 1
        }.ToString());
        connection.Open();
        try
        {
            using var command = connection.CreateCommand();
            command.CommandTimeout = 1;
            command.CommandText = "PRAGMA busy_timeout=250";
            command.ExecuteNonQuery();
            return connection;
        }
        catch { connection.Dispose(); throw; }
    }

    private SqliteStore(string path)
    {
        Path = path;
        Connection = Connect(path, false);
    }

    public SqliteCommand Command(string sql, params (string Name, object Value)[] parameters)
    {
        var command = Connection.CreateCommand();
        command.CommandText = sql;
        command.CommandTimeout = 1;
        foreach (var (name, value) in parameters) command.Parameters.AddWithValue(name, value);
        return command;
    }

    public int Execute(string sql, params (string Name, object Value)[] parameters)
    {
        using var command = Command(sql, parameters);
        return command.ExecuteNonQuery();
    }

    public static SqliteStore Open(string path, Snapshot initial)
    {
        var payload = JsonSerializer.SerializeToUtf8Bytes(initial, Json);
        _ = Contract.SnapshotBytes(payload);
        var store = new SqliteStore(path);
        try
        {
            foreach (var sql in new[] { "PRAGMA journal_mode=DELETE", "PRAGMA synchronous=FULL", "PRAGMA foreign_keys=ON", "PRAGMA trusted_schema=OFF" }) store.Execute(sql);
            using (var check = store.Command("PRAGMA quick_check"))
                if ((string?)check.ExecuteScalar() != "ok") throw new StoreError("CorruptStorage", "quick_check failed");
            store.Execute("BEGIN IMMEDIATE");
            try
            {
                using var tables = store.Command("SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'");
                if ((long)tables.ExecuteScalar()! == 0)
                {
                    store.Execute("CREATE TABLE inspection_snapshot (slot INTEGER PRIMARY KEY CHECK(slot=1), storage_version INTEGER NOT NULL, revision INTEGER NOT NULL CHECK(revision>=0), payload BLOB NOT NULL)");
                    store.Execute("INSERT INTO inspection_snapshot VALUES(1,1,0,$payload)", ("$payload", payload));
                }
                store.Execute("COMMIT");
            }
            catch { store.Rollback(); throw; }
            _ = store.Load();
            return store;
        }
        catch { store.Dispose(); throw; }
    }

    private bool Rollback()
    {
        try { Execute("ROLLBACK"); return true; }
        catch (SqliteException) { return false; }
    }

    private static Stored Read(SqliteConnection connection)
    {
        using var count = connection.CreateCommand();
        count.CommandTimeout = 1;
        count.CommandText = "SELECT count(*) FROM inspection_snapshot";
        if ((long)count.ExecuteScalar()! != 1) throw new StoreError("InvalidStorageShape", "expected one snapshot row");
        using var length = connection.CreateCommand();
        length.CommandTimeout = 1;
        length.CommandText = "SELECT length(payload) FROM inspection_snapshot WHERE slot=1";
        var size = Convert.ToInt64(length.ExecuteScalar());
        if (size < 0 || size > 16 * 1024 * 1024) throw new StoreError("PayloadLimitExceeded", "payload exceeds 16 MiB");
        using var query = connection.CreateCommand();
        query.CommandTimeout = 1;
        query.CommandText = "SELECT storage_version,revision,payload,typeof(storage_version),typeof(revision),typeof(payload) FROM inspection_snapshot WHERE slot=1";
        using var row = query.ExecuteReader();
        if (!row.Read()) throw new StoreError("MissingSnapshot", "snapshot row missing");
        if (row.GetString(3) != "integer" || row.GetString(4) != "integer" || row.GetString(5) != "blob")
            throw new StoreError("ReadFailed", "snapshot column storage types differ from the schema contract");
        if (row.GetInt64(0) != 1) throw new StoreError("UnsupportedStorageVersion", "expected storage_version 1");
        var revision = row.GetInt64(1);
        if (revision < 0) throw new StoreError("InvalidRevision", "revision is negative");
        var payload = (byte[])row.GetValue(2);
        try { return new Stored(revision, Contract.SnapshotBytes(payload)) { Payload = payload }; }
        catch (ContractError failure) { throw new StoreError("CorruptPayload", failure.Code); }
    }

    public Stored Load() => Read(Connection);
    public static Stored IndependentRead(string path)
    {
        using var connection = Connect(path, true);
        return Read(connection);
    }

    public static bool Same(Stored first, Stored second) => first.Revision == second.Revision && first.Payload.AsSpan().SequenceEqual(second.Payload);

    public Commit Commit(long expected, Snapshot candidate)
    {
        if (expected < 0 || expected == long.MaxValue) return new("failed", Code: "RevisionExhausted");
        byte[] payload;
        try { payload = JsonSerializer.SerializeToUtf8Bytes(candidate, Json); _ = Contract.SnapshotBytes(payload); }
        catch (Exception failure) { return new("failed", Code: "EncodeFailed", Message: failure.Message); }
        try { Execute("BEGIN IMMEDIATE"); }
        catch (SqliteException failure) { return new("failed", Code: "BeginFailed", Message: failure.Message); }
        Stored original;
        try
        {
            original = Load();
            if (original.Revision != expected)
                return Rollback() ? new("conflict", original.Revision) : new("unknown", Code: "RollbackUnknown");
            if (Execute("UPDATE inspection_snapshot SET revision=$next,payload=$payload WHERE slot=1 AND revision=$expected",
                    ("$next", expected + 1), ("$payload", payload), ("$expected", expected)) != 1)
                throw new StoreError("InvalidStorageShape", "updated row count differs from one");
        }
        catch (Exception failure)
        {
            return Rollback() ? new("failed", Code: "WriteFailed", Message: failure.Message) : new("unknown", Code: "RollbackUnknown", Message: failure.Message);
        }
        try { Execute("COMMIT"); return new("committed", expected + 1); }
        catch (SqliteException failure)
        {
            var rolledBack = Rollback();
            try
            {
                var actual = IndependentRead(Path);
                if (actual.Revision == expected + 1 && actual.Payload.AsSpan().SequenceEqual(payload)) return new("committed", expected + 1);
                if (rolledBack && Same(actual, original)) return new("failed", Code: "CommitFailed", Message: failure.Message);
            }
            catch (Exception reconciliation) { return new("unknown", Code: "CommitUnknown", Message: reconciliation.Message); }
            return new("unknown", Code: "CommitUnknown", Message: failure.Message);
        }
    }

    public void Dispose() => Connection.Dispose();
}
