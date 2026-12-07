import java.lang.reflect.Constructor;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;

public final class LatencyProbe {
    private LatencyProbe() { }

    public static void main(String[] arguments) throws Exception {
        long entered = System.nanoTime();
        String enteredUtc = Instant.now().toString();
        if (arguments.length != 3) throw new IllegalArgumentException("manifest new-output-directory iterations");
        Path manifest = Path.of(arguments[0]).toAbsolutePath();
        Path output = Path.of(arguments[1]).toAbsolutePath();
        int count = Integer.parseInt(arguments[2]);
        if (count < 1 || count > 2) throw new IllegalArgumentException("Expected one or two iterations");
        Files.createDirectory(output);
        LatencyTrace.initialize();
        LatencyTrace.Span loading = LatencyTrace.begin("jvm.jdbc_class_initialization", "Class.forName(org.sqlite.JDBC)");
        try { Class.forName("org.sqlite.JDBC"); }
        finally { loading.close(); }
        Constructor<FixtureMain> constructor = FixtureMain.class.getDeclaredConstructor(Path.class, Path.class);
        constructor.setAccessible(true);
        Method execute = FixtureMain.class.getDeclaredMethod("execute", Path.class, Path.class);
        execute.setAccessible(true);
        List<Object> iterations = new ArrayList<>();
        for (int index = 1; index <= count; index++) {
            LatencyTrace.startIteration(index);
            Path data = output.resolve("iteration-" + index + "-data");
            Path report = output.resolve("iteration-" + index + ".json");
            Files.createDirectory(data);
            Object runner = constructor.newInstance(manifest.getParent(), data);
            LatencyTrace.Span suite = LatencyTrace.begin("suite", "iteration-" + index);
            long begin = System.nanoTime();
            int result;
            try { result = (Integer) execute.invoke(runner, manifest, report); }
            catch (InvocationTargetException error) { throw new IllegalStateException("Original fixture runner failed", error.getCause()); }
            finally { suite.close(); }
            if (result != 0) throw new IllegalStateException("Original fixture assertions failed");
            iterations.add(LatencyTrace.map("iteration", index, "report", report.toString(), "data", data.toString(),
                "fixture_execute_and_report_ms", LatencyTrace.milliseconds(System.nanoTime() - begin)));
        }
        LatencyTrace.save(output.resolve("latency-trace.json"), entered, enteredUtc, iterations);
    }
}
