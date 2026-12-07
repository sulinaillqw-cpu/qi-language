import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.security.MessageDigest;
import java.sql.Connection;
import java.sql.PreparedStatement;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;

public final class FixtureMain {
    interface Check { void run(Map<String, Object> entry) throws Exception; }
    private final List<Object> cases = new ArrayList<>();
    private final List<Object> storageCases = new ArrayList<>();
    private int failures;
    private final Path root;
    private final Path data;

    private FixtureMain(Path root, Path data) { this.root = root; this.data = data; }

    static void require(boolean condition, String message) {
        if (!condition) throw new IllegalStateException(message);
    }

    private void run(String id, String kind, Check check) {
        long begin = System.nanoTime();
        Map<String, Object> entry = JsonCodec.map("id", id, "kind", kind, "status", "passed");
        try { check.run(entry); }
        catch (Exception error) {
            failures++;
            entry.put("status", "failed");
            entry.put("error", error.toString());
            System.err.println(id + " " + error);
        }
        entry.put("elapsed_ms", milliseconds(begin));
        cases.add(entry);
    }

    private void storage(String id, Check check) {
        Map<String, Object> detail = JsonCodec.map("id", id);
        run(id, "storage", entry -> check.run(detail));
        storageCases.add(detail);
    }

    private void expected(Object actual, Object relative) throws Exception {
        Object literal = JsonCodec.read(InspectionContract.fixturePath(root, JsonCodec.text(relative)));
        require(JsonCodec.plain(actual).equals(literal), "Actual value differs from static expected " + relative);
    }

    private static void outcome(Map<String, Object> expected, JsonCodec.Failure error, Map<String, Object> entry) {
        if (error == null) {
            require("accepted".equals(expected.get("result")), "Expected rejection, accepted input");
        } else {
            entry.put("actual_code", error.code);
            entry.put("actual_layer", error.layer);
            require("rejected".equals(expected.get("result")) && error.code.equals(expected.get("code"))
                && error.layer.equals(expected.get("layer")), "Unexpected " + error.code + " / " + error.layer
                    + ", expected " + expected);
        }
    }

    private void snapshots(List<Object> snapshots) {
        for (int index = 0; index < snapshots.size(); index++) {
            Map<String, Object> fixture = JsonCodec.object(snapshots.get(index));
            Path path = data.resolve(String.format("snapshot-%02d.sqlite3", index));
            run(JsonCodec.text(fixture.get("id")), "snapshot", entry -> {
                Map<String, Object> expectation = JsonCodec.object(fixture.get("expected"));
                SqliteStore.Stored before;
                JsonCodec.Failure rejected = null;
                try (SqliteStore store = SqliteStore.open(path, InspectionContract.empty())) {
                    before = store.load();
                    InspectionContract.Snapshot candidate = null;
                    try { candidate = InspectionContract.readSnapshot(root, JsonCodec.text(fixture.get("path"))); }
                    catch (JsonCodec.Failure error) { rejected = error; }
                    outcome(expectation, rejected, entry);
                    if (candidate != null) {
                        SqliteStore.Commit commit = store.commit(before.revision(), candidate);
                        require(commit.status().equals("committed"), "Commit failed " + commit);
                    }
                }
                try (SqliteStore reopened = SqliteStore.open(path, InspectionContract.empty())) {
                    SqliteStore.Stored actual = reopened.load();
                    if (rejected != null) require(actual.same(before), "Rejected input changed persisted state");
                    else {
                        require(actual.revision() == 1, "Snapshot import revision must increment once");
                        expected(actual.snapshot().json(), expectation.get("normalized_snapshot"));
                    }
                }
            });
        }
    }

    private Map<String, Object> operations(List<Object> suites) throws Exception {
        Path probePath = null;
        SqliteStore.Stored probe = null;
        int count = 0;
        for (int index = 0; index < suites.size(); index++) {
            Map<String, Object> suite = JsonCodec.object(suites.get(index));
            Path path = data.resolve(String.format("suite-%02d.sqlite3", index));
            try (SqliteStore initial = SqliteStore.open(path,
                InspectionContract.readSnapshot(root, JsonCodec.text(suite.get("initial_snapshot"))))) {
                initial.load();
            }
            List<Object> steps = JsonCodec.array(suite.get("steps"));
            for (int stepIndex = 0; stepIndex < steps.size(); stepIndex++) {
                count++;
                Map<String, Object> step = JsonCodec.object(steps.get(stepIndex));
                String id = suite.get("id") + "/" + String.format("%02d", stepIndex + 1) + "/" + step.get("operation");
                run(id, "operation", entry -> {
                    Map<String, Object> expectation = JsonCodec.object(step.get("expected"));
                    SqliteStore.Stored before;
                    InspectionContract.Applied applied = null;
                    JsonCodec.Failure rejected = null;
                    Object draftBefore = JsonCodec.plain(step);
                    try (SqliteStore store = SqliteStore.open(path, InspectionContract.empty())) {
                        before = store.load();
                        try { applied = InspectionContract.apply(before.snapshot(), step, root); }
                        catch (JsonCodec.Failure error) { rejected = error; }
                        outcome(expectation, rejected, entry);
                        if (applied != null && applied.mutating()) {
                            SqliteStore.Commit commit = store.commit(before.revision(), applied.snapshot());
                            require(commit.status().equals("committed"), "Operation commit failed " + commit);
                        }
                        if (applied != null && expectation.containsKey("output")) {
                            expected(applied.output(), expectation.get("output"));
                        }
                        SqliteStore.Stored independent = SqliteStore.independentRead(path);
                        if (applied == null || !applied.mutating()) {
                            require(independent.same(before), "Rejected or read-only operation changed store");
                        } else require(independent.revision() == before.revision() + 1, "Mutation revision mismatch");
                        require(draftBefore.equals(JsonCodec.plain(step)), "Operation changed input draft");
                    }
                    try (SqliteStore reopened = SqliteStore.open(path, InspectionContract.empty())) {
                        expected(reopened.load().snapshot().json(), expectation.get("snapshot"));
                    }
                });
            }
            probePath = path;
            probe = SqliteStore.independentRead(path);
        }
        return JsonCodec.map("operation_steps", count, "restart_probe_database", probePath.toString(),
            "restart_probe_expected", probe.json());
    }

    private static InspectionContract.Snapshot marker(String title) {
        return new InspectionContract.Snapshot(2, List.of(new InspectionContract.Record(1,
            new InspectionContract.Draft(title, "设备", "open", "第一行\r\n第二行 😀"))));
    }

    private void storage() {
        storage("commit-busy-preserves-old-store-and-retries", detail -> {
            Path path = data.resolve("busy.sqlite3");
            try (SqliteStore store = SqliteStore.open(path, InspectionContract.empty());
                 Connection reader = SqliteStore.connect(path, true)) {
                SqliteStore.Stored before = store.load();
                byte[] beforeFile = Files.readAllBytes(path);
                SqliteStore.exec(reader, "BEGIN");
                SqliteStore.read(reader);
                InspectionContract.Snapshot draft = marker("重试草稿😀");
                byte[] originalDraft = JsonCodec.encode(draft.json());
                long begin = System.nanoTime();
                SqliteStore.Commit failed = store.commit(before.revision(), draft);
                detail.put("failed_elapsed_ms", milliseconds(begin));
                detail.put("failed_commit", failed.json());
                require("failed".equals(failed.status()) && "CommitFailed".equals(failed.code()),
                    "Expected actual Busy COMMIT failure " + failed);
                require(failed.message().contains("SQLITE_BUSY"), "Native Busy code absent " + failed.message());
                require(SqliteStore.independentRead(path).same(before), "Rollback changed old payload/revision");
                require(Arrays.equals(beforeFile, Files.readAllBytes(path)), "Rollback changed database bytes");
                require(Arrays.equals(originalDraft, JsonCodec.encode(draft.json())), "Failure changed draft");
                detail.put("old_payload_revision_and_database_bytes_preserved", true);
                detail.put("draft_preserved", true);
                SqliteStore.exec(reader, "ROLLBACK");
                SqliteStore.Commit retry = store.commit(before.revision(), draft);
                detail.put("retry", retry.json());
                require(retry.status().equals("committed") && retry.revision() == before.revision() + 1,
                    "Same draft retry failed " + retry);
                require(SqliteStore.independentRead(path).snapshot().equals(draft), "Retry fields differ");
            }
        });
        storage("two-instances-conflict-reload-retry", detail -> {
            Path path = data.resolve("conflict.sqlite3");
            try (SqliteStore first = SqliteStore.open(path, InspectionContract.empty());
                 SqliteStore second = SqliteStore.open(path, InspectionContract.empty())) {
                long staleRevision = second.load().revision();
                require(first.commit(0, marker("实例A")).status().equals("committed"), "First commit failed");
                SqliteStore.Stored before = first.load();
                SqliteStore.Commit stale = second.commit(staleRevision, marker("实例B"));
                detail.put("stale_commit", stale.json());
                require(stale.status().equals("conflict") && stale.revision() == 1
                    && SqliteStore.independentRead(path).same(before), "Stale writer changed store");
                SqliteStore.Commit retry = second.commit(second.load().revision(), marker("实例B"));
                detail.put("retry", retry.json());
                require(retry.status().equals("committed") && retry.revision() == 2, "Reload/retry failed");
                require(SqliteStore.independentRead(path).snapshot().equals(marker("实例B")), "Retry data mismatch");
            }
        });
        for (String kind : List.of("version", "payload")) {
            storage("reject-corrupt-storage-" + kind, detail -> {
                Path path = data.resolve("corrupt-" + kind + ".sqlite3");
                String expectedCode = kind.equals("version") ? "UnsupportedStorageVersion" : "CorruptPayload";
                try (SqliteStore store = SqliteStore.open(path, InspectionContract.empty())) {
                    if (kind.equals("version")) SqliteStore.exec(store.connection,
                        "UPDATE inspection_snapshot SET storage_version=2");
                    else try (PreparedStatement update = store.connection.prepareStatement("UPDATE inspection_snapshot SET payload=?")) {
                        update.setBytes(1, new byte[] {'{'});
                        update.executeUpdate();
                    }
                }
                byte[] before = Files.readAllBytes(path);
                try (SqliteStore ignored = SqliteStore.open(path, InspectionContract.empty())) {
                    ignored.load();
                    throw new IllegalStateException("Invalid storage accepted");
                } catch (SqliteStore.Failure error) {
                    require(expectedCode.equals(error.code), "Wrong storage error " + error.code);
                    detail.put("code", error.code);
                }
                byte[] after = Files.readAllBytes(path);
                require(Arrays.equals(before, after), "Rejected database bytes changed");
                detail.put("file_bytes_preserved", true);
                detail.put("file_sha256", sha256(after));
            });
        }
    }

    static double milliseconds(long begin) { return (System.nanoTime() - begin) / 1_000_000.0; }
    static String sha256(byte[] bytes) throws Exception {
        return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(bytes));
    }
    static void save(Path path, Object value) throws Exception {
        Files.write(path, JsonCodec.encode(value), StandardOpenOption.CREATE_NEW);
    }

    private int execute(Path manifestPath, Path output) throws Exception {
        long begin = System.nanoTime();
        Map<String, Object> manifest = JsonCodec.object(JsonCodec.read(manifestPath));
        List<Object> snapshots = JsonCodec.array(manifest.get("snapshot_cases"));
        List<Object> suites = JsonCodec.array(manifest.get("operation_suites"));
        snapshots(snapshots);
        Map<String, Object> operationSummary = operations(suites);
        storage();
        String sqliteVersion;
        try (Connection connection = SqliteStore.connect(Path.of((String) operationSummary.get("restart_probe_database")), true)) {
            sqliteVersion = SqliteStore.scalar(connection, "SELECT sqlite_version()");
        }
        Map<String, Object> report = JsonCodec.map("requirements_version", 388, "change_event", 386,
            "implementation", "Java", "status", failures == 0 ? "passed" : "failed",
            "scope", "Strict JSON and independent business operations with SQLite persistence",
            "runtime", System.getProperty("java.runtime.version"), "vendor", System.getProperty("java.vendor"),
            "provider", "org.xerial:sqlite-jdbc:3.50.3.0", "sqlite_version", sqliteVersion,
            "busy_timeout_ms", 250, "statement_query_timeout_seconds", 0,
            "snapshot_cases", snapshots.size(), "operation_suites", suites.size(),
            "storage_cases", storageCases, "cases", cases, "case_count", cases.size(),
            "failures", failures, "elapsed_ms", milliseconds(begin));
        report.putAll(operationSummary);
        save(output, report);
        System.out.println(report.get("status") + " Java SQLite " + snapshots.size() + " snapshots / "
            + operationSummary.get("operation_steps") + " steps / 4 storage cases / " + failures + " failures");
        return failures == 0 ? 0 : 1;
    }

    public static void main(String[] arguments) throws Exception {
        Class.forName("org.sqlite.JDBC");
        if (arguments.length == 3 && arguments[0].equals("sqlite-inspect")) {
            Path path = Path.of(arguments[1]);
            try (Connection connection = SqliteStore.connect(path, true)) {
                Map<String, Object> result = JsonCodec.map("status", "passed", "stored", SqliteStore.read(connection).json(),
                    "quick_check", SqliteStore.scalar(connection, "PRAGMA quick_check"),
                    "sqlite_version", SqliteStore.scalar(connection, "SELECT sqlite_version()"));
                save(Path.of(arguments[2]), result);
            }
        } else if (arguments.length == 4 && arguments[0].equals("sqlite-fixtures")) {
            Path manifest = Path.of(arguments[1]).toAbsolutePath();
            Path data = Path.of(arguments[3]).toAbsolutePath();
            Files.createDirectory(data);
            System.exit(new FixtureMain(manifest.getParent(), data).execute(manifest, Path.of(arguments[2])));
        } else throw new IllegalArgumentException("sqlite-fixtures manifest output new-data-directory | sqlite-inspect database output");
    }
}
