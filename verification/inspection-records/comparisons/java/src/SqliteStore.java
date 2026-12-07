import java.nio.file.Path;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.sql.Statement;
import java.util.Arrays;
import java.util.Map;
import org.sqlite.SQLiteConfig;

final class SqliteStore implements AutoCloseable {
    static final class Failure extends Exception {
        private static final long serialVersionUID = 1L;
        final String code;
        Failure(String code, String message) { super(message); this.code = code; }
    }
    record Stored(long revision, InspectionContract.Snapshot snapshot, byte[] payload) {
        boolean same(Stored other) {
            return revision == other.revision && Arrays.equals(payload, other.payload);
        }
        Map<String, Object> json() {
            return JsonCodec.map("revision", revision, "snapshot", snapshot.json());
        }
    }
    record Commit(String status, long revision, String code, String message) {
        Map<String, Object> json() {
            return JsonCodec.map("status", status, "revision", revision, "code", code, "message", message);
        }
    }
    final Path path;
    final Connection connection;

    private SqliteStore(Path path, Connection connection) { this.path = path; this.connection = connection; }

    static Connection connect(Path path, boolean readOnly) throws SQLException {
        SQLiteConfig config = new SQLiteConfig();
        config.setReadOnly(readOnly);
        config.setBusyTimeout(250);
        return DriverManager.getConnection("jdbc:sqlite:" + path.toAbsolutePath(), config.toProperties());
    }

    static void exec(Connection connection, String sql) throws SQLException {
        try (Statement statement = connection.createStatement()) { statement.execute(sql); }
    }

    static String scalar(Connection connection, String sql) throws SQLException {
        try (Statement statement = connection.createStatement(); ResultSet result = statement.executeQuery(sql)) {
            if (!result.next()) throw new SQLException("Expected result row");
            return result.getString(1);
        }
    }

    static SqliteStore open(Path path, InspectionContract.Snapshot initial) throws Exception {
        byte[] initialBytes = JsonCodec.encode(initial.json());
        InspectionContract.restore(JsonCodec.parse(initialBytes));
        Connection connection = connect(path, false);
        try {
            exec(connection, "PRAGMA journal_mode=DELETE");
            exec(connection, "PRAGMA synchronous=FULL");
            exec(connection, "PRAGMA foreign_keys=ON");
            exec(connection, "PRAGMA trusted_schema=OFF");
            if (!"ok".equals(scalar(connection, "PRAGMA quick_check"))) {
                throw new Failure("CorruptStorage", "quick_check failed");
            }
            exec(connection, "BEGIN IMMEDIATE");
            try {
                int tables = Integer.parseInt(scalar(connection,
                    "SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'"));
                if (tables == 0) {
                    exec(connection, "CREATE TABLE inspection_snapshot (slot INTEGER PRIMARY KEY CHECK(slot=1), "
                        + "storage_version INTEGER NOT NULL, revision INTEGER NOT NULL CHECK(revision>=0), payload BLOB NOT NULL)");
                    try (PreparedStatement insert = connection.prepareStatement("INSERT INTO inspection_snapshot VALUES(1,1,0,?)")) {
                        insert.setBytes(1, initialBytes);
                        insert.executeUpdate();
                    }
                }
                exec(connection, "COMMIT");
            } catch (Exception error) {
                try { exec(connection, "ROLLBACK"); } catch (SQLException rollback) { error.addSuppressed(rollback); }
                throw error;
            }
            read(connection);
            return new SqliteStore(path, connection);
        } catch (Exception error) {
            connection.close();
            throw error;
        }
    }

    static Stored read(Connection connection) throws Exception {
        if (!"1".equals(scalar(connection, "SELECT count(*) FROM inspection_snapshot"))) {
            throw new Failure("InvalidStorageShape", "Expected exactly one row");
        }
        try (Statement statement = connection.createStatement(); ResultSet result = statement.executeQuery(
            "SELECT slot,storage_version,revision,length(payload),typeof(storage_version),typeof(revision),typeof(payload) "
                + "FROM inspection_snapshot")) {
            if (!result.next() || result.getLong(1) != 1 || !"integer".equals(result.getString(5))
                || !"integer".equals(result.getString(6)) || !"blob".equals(result.getString(7))) {
                throw new Failure("InvalidStorageShape", "Invalid storage types or slot");
            }
            if (result.getLong(2) != 1) throw new Failure("UnsupportedStorageVersion", "Expected version 1");
            if (result.getLong(3) < 0) throw new Failure("InvalidRevision", "Negative revision");
            if (result.getLong(4) < 0 || result.getLong(4) > JsonCodec.MAX_BYTES) {
                throw new Failure("PayloadLimitExceeded", "Payload exceeds 16 MiB");
            }
        }
        try (Statement statement = connection.createStatement(); ResultSet result = statement.executeQuery(
            "SELECT revision,payload FROM inspection_snapshot WHERE slot=1")) {
            if (!result.next()) throw new Failure("InvalidStorageShape", "Missing slot");
            long revision = result.getLong(1);
            byte[] payload = result.getBytes(2);
            try {
                return new Stored(revision, InspectionContract.restore(JsonCodec.parse(payload)), payload);
            } catch (JsonCodec.Failure error) {
                throw new Failure("CorruptPayload", error.code);
            }
        }
    }

    Stored load() throws Exception { return read(connection); }

    static Stored independentRead(Path path) throws Exception {
        try (Connection connection = connect(path, true)) { return read(connection); }
    }

    private Commit rollback(String code, Exception error) {
        try { exec(connection, "ROLLBACK"); }
        catch (SQLException rollback) { return new Commit("unknown", 0, "RollbackUnknown", rollback.toString()); }
        return new Commit("failed", 0, code, error.toString());
    }

    Commit commit(long expected, InspectionContract.Snapshot candidate) {
        if (expected < 0 || expected == Long.MAX_VALUE) return new Commit("failed", 0, "RevisionExhausted", "Cannot increment revision");
        byte[] payload;
        try {
            payload = JsonCodec.encode(candidate.json());
            InspectionContract.restore(JsonCodec.parse(payload));
        } catch (Exception error) {
            return new Commit("failed", 0, "EncodeFailed", error.toString());
        }
        try { exec(connection, "BEGIN IMMEDIATE"); }
        catch (SQLException error) { return new Commit("failed", 0, "BeginFailed", error.toString()); }
        Stored original;
        try { original = load(); }
        catch (Exception error) { return rollback("ReadFailed", error); }
        if (original.revision() != expected) {
            Commit rolledBack = rollback("Conflict", new Exception("Stale revision"));
            if (!rolledBack.status().equals("failed")) return rolledBack;
            return new Commit("conflict", original.revision(), null, null);
        }
        try (PreparedStatement update = connection.prepareStatement(
            "UPDATE inspection_snapshot SET revision=?,payload=? WHERE slot=1 AND revision=?")) {
            update.setLong(1, expected + 1);
            update.setBytes(2, payload);
            update.setLong(3, expected);
            if (update.executeUpdate() != 1) throw new SQLException("CAS did not update exactly one row");
        } catch (SQLException error) { return rollback("WriteFailed", error); }
        try {
            exec(connection, "COMMIT");
            return new Commit("committed", expected + 1, null, null);
        } catch (SQLException error) {
            boolean rolledBack = false;
            try { exec(connection, "ROLLBACK"); rolledBack = true; } catch (SQLException ignored) { }
            try {
                Stored actual = independentRead(path);
                if (actual.revision() == expected + 1 && Arrays.equals(actual.payload(), payload)) {
                    return new Commit("committed", expected + 1, null, null);
                }
                if (rolledBack && actual.same(original)) return new Commit("failed", 0, "CommitFailed", error.toString());
            } catch (Exception readError) { error.addSuppressed(readError); }
            return new Commit("unknown", 0, "CommitUnknown", error.toString());
        }
    }

    public void close() throws SQLException { connection.close(); }
}
