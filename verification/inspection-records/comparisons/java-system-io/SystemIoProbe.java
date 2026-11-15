import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import jdk.jfr.Configuration;
import jdk.jfr.Recording;

public final class SystemIoProbe {
    private SystemIoProbe() { }

    private static Object invoke(Method method, Object runner, Object... values) throws Exception {
        try { return method.invoke(runner, values); }
        catch (InvocationTargetException error) { throw new IllegalStateException("Original fixture assertions failed", error.getCause()); }
    }

    private static void save(Path path, Object value) throws Exception {
        Files.write(path, JsonCodec.encode(value), StandardOpenOption.CREATE_NEW);
    }

    public static void main(String[] arguments) throws Exception {
        if (arguments.length == 2 && arguments[0].equals("check-config")) {
            Configuration config = Configuration.create(Path.of(arguments[1]));
            if (!config.getSettings().containsKey("qi.SqlIoStage#enabled")) throw new IllegalStateException("Missing SQL JFR event");
            System.out.println("validated JFR settings " + config.getSettings().size());
            return;
        }
        if (arguments.length != 8) throw new IllegalArgumentException("manifest output config recording-or-off prefix-count repeats prefix-or-full data-root");
        long mainBegin = System.nanoTime();
        String entered = Instant.now().toString();
        Path manifest = Path.of(arguments[0]).toAbsolutePath();
        Path output = Path.of(arguments[1]).toAbsolutePath();
        Path dataRoot = Path.of(arguments[7]).toAbsolutePath();
        Path config = Path.of(arguments[2]).toAbsolutePath();
        int prefixCount = Integer.parseInt(arguments[4]);
        int repeats = Integer.parseInt(arguments[5]);
        if (prefixCount < 1 || prefixCount > 74 || repeats < 1 || repeats > 3) throw new IllegalArgumentException("Out of diagnostic range");
        boolean full = arguments[6].equals("full");
        if (!full && !arguments[6].equals("prefix")) throw new IllegalArgumentException("Expected prefix or full");
        Files.createDirectory(output);
        Files.createDirectory(dataRoot);
        Recording recording = null;
        long recordingBegin = System.nanoTime();
        double startRecordingMs = 0;
        if (!arguments[3].equals("off")) {
            recording = new Recording(Configuration.create(config));
            recording.setName("qi-system-io-394");
            recording.setToDisk(true);
            recording.start();
            startRecordingMs = LatencyTrace.milliseconds(System.nanoTime() - recordingBegin);
        }
        LatencyTrace.initialize();
        LatencyTrace.Span loading = LatencyTrace.begin("jvm.jdbc_class_initialization", "Class.forName(org.sqlite.JDBC)");
        try { Class.forName("org.sqlite.JDBC"); }
        finally { loading.close(); }
        Map<String, Object> sourceManifest = JsonCodec.object(JsonCodec.read(manifest));
        List<Object> snapshots = JsonCodec.array(sourceManifest.get("snapshot_cases"));
        Constructor<FixtureMain> constructor = FixtureMain.class.getDeclaredConstructor(Path.class, Path.class);
        constructor.setAccessible(true);
        Method snapshotMethod = FixtureMain.class.getDeclaredMethod("snapshots", List.class);
        snapshotMethod.setAccessible(true);
        Method execute = FixtureMain.class.getDeclaredMethod("execute", Path.class, Path.class);
        execute.setAccessible(true);
        Field failureField = FixtureMain.class.getDeclaredField("failures");
        failureField.setAccessible(true);
        Field casesField = FixtureMain.class.getDeclaredField("cases");
        casesField.setAccessible(true);
        List<Object> reports = new ArrayList<>();
        List<Object> iterations = new ArrayList<>();
        for (int index = 1; index <= repeats; index++) {
            LatencyTrace.startIteration(index);
            Path data = dataRoot.resolve("iteration-" + index + "-data");
            Files.createDirectory(data);
            Object runner = constructor.newInstance(manifest.getParent(), data);
            String beginUtc = Instant.now().toString();
            LatencyTrace.Span measured = LatencyTrace.begin(full ? "suite" : "prefix", "iteration-" + index);
            long begin = System.nanoTime();
            try {
                if (full) {
                    if ((Integer) invoke(execute, runner, manifest, output.resolve("iteration-" + index + ".json")) != 0) {
                        throw new IllegalStateException("Full fixture assertions failed");
                    }
                } else invoke(snapshotMethod, runner, snapshots.subList(0, prefixCount));
            } finally { measured.close(); }
            double elapsed = LatencyTrace.milliseconds(System.nanoTime() - begin);
            int failures = failureField.getInt(runner);
            if (failures != 0) throw new IllegalStateException("Original fixture failures " + failures);
            Object cases = casesField.get(runner);
            reports.add(LatencyTrace.map("requirements_version", 394, "change_event", 392, "status", "passed",
                "iteration", index, "mode", full ? "full" : "prefix", "case_count", full ? 103 : prefixCount,
                "failures", failures, "measured_started_utc", beginUtc, "measured_completed_utc", Instant.now().toString(),
                "measured_wall_ms", elapsed, "cases", cases, "data", data.toString()));
            iterations.add(LatencyTrace.map("iteration", index, "data", data.toString(), "measured_wall_ms", elapsed));
        }
        long stopBegin = System.nanoTime();
        if (recording != null) {
            recording.stop();
            recording.dump(Path.of(arguments[3]));
            recording.close();
        }
        double stopAndDumpMs = recording == null ? 0 : LatencyTrace.milliseconds(System.nanoTime() - stopBegin);
        for (int index = 0; index < reports.size(); index++) {
            save(output.resolve("measured-" + (index + 1) + ".json"), reports.get(index));
        }
        LatencyTrace.save(output.resolve("sql-trace.json"), mainBegin, entered, iterations);
        save(output.resolve("probe-result.json"), LatencyTrace.map("requirements_version", 394, "change_event", 392,
            "status", "passed", "entered_main_utc", entered, "completed_utc", Instant.now().toString(),
            "recording_start_ms", startRecordingMs, "recording_stop_and_dump_ms", stopAndDumpMs,
            "recording", arguments[3], "mode", arguments[6], "iterations", iterations));
    }
}
