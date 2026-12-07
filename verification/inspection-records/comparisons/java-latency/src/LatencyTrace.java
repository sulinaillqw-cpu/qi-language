import java.lang.management.ManagementFactory;
import java.lang.management.ThreadMXBean;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.time.Instant;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

final class LatencyTrace {
    private static final ThreadMXBean THREADS = ManagementFactory.getThreadMXBean();
    private static final long ORIGIN = System.nanoTime();
    private static final Deque<Span> STACK = new ArrayDeque<>();
    private static final List<Object> EVENTS = new ArrayList<>();
    private static int nextId;
    private static int iteration;
    private static String caseId;

    private LatencyTrace() { }

    static final class Span {
        final int id = ++nextId;
        final Integer parentId = STACK.isEmpty() ? null : STACK.peek().id;
        final String phase;
        final String detail;
        final String associatedCase = caseId;
        final int associatedIteration = iteration;
        final long begin = System.nanoTime();
        final long cpu = cpuTime();
        long children;
        long childrenCpu;

        Span(String phase, String detail) {
            this.phase = phase;
            this.detail = detail;
        }

        void close() {
            long endCpu = cpuTime();
            long elapsed = System.nanoTime() - begin;
            if (STACK.pop() != this) throw new IllegalStateException("Unbalanced diagnostic span");
            long elapsedCpu = cpu < 0 || endCpu < 0 ? -1 : endCpu - cpu;
            if (!STACK.isEmpty()) {
                STACK.peek().children += elapsed;
                if (elapsedCpu >= 0) STACK.peek().childrenCpu += elapsedCpu;
            }
            EVENTS.add(map("id", id, "parent_id", parentId, "iteration", associatedIteration,
                "case_id", associatedCase, "phase", phase, "detail", detail,
                "start_offset_ms", milliseconds(begin - ORIGIN), "wall_ms", milliseconds(elapsed),
                "self_wall_ms", milliseconds(Math.max(0, elapsed - children)),
                "thread_cpu_ms", elapsedCpu < 0 ? null : milliseconds(elapsedCpu),
                "self_thread_cpu_ms", elapsedCpu < 0 ? null : milliseconds(Math.max(0, elapsedCpu - childrenCpu))));
        }
    }

    private static long cpuTime() {
        return THREADS.isCurrentThreadCpuTimeSupported() ? THREADS.getCurrentThreadCpuTime() : -1;
    }

    static void initialize() {
        if (THREADS.isThreadCpuTimeSupported() && !THREADS.isThreadCpuTimeEnabled()) {
            THREADS.setThreadCpuTimeEnabled(true);
        }
    }

    static Span begin(String phase, String detail) {
        Span span = new Span(phase, detail);
        STACK.push(span);
        return span;
    }

    static void startIteration(int value) { iteration = value; }

    static void enterCase(String id, String kind) {
        if (caseId != null) throw new IllegalStateException("Nested diagnostic case");
        caseId = id;
        begin("case." + kind, id);
    }

    static void leaveCase() {
        STACK.peek().close();
        caseId = null;
    }

    static double milliseconds(long nanos) { return nanos / 1_000_000.0; }

    static Map<String, Object> map(Object... items) {
        Map<String, Object> result = new LinkedHashMap<>();
        for (int index = 0; index < items.length; index += 2) result.put((String) items[index], items[index + 1]);
        return result;
    }

    static void save(Path path, long mainBegin, String enteredUtc, List<Object> iterations) throws Exception {
        if (!STACK.isEmpty()) throw new IllegalStateException("Unclosed diagnostic spans");
        List<Object> gc = new ArrayList<>();
        for (var collector : ManagementFactory.getGarbageCollectorMXBeans()) {
            gc.add(map("name", collector.getName(), "collection_count", collector.getCollectionCount(),
                "collection_time_ms", collector.getCollectionTime()));
        }
        Object processCpu = ProcessHandle.current().info().totalCpuDuration()
            .map(duration -> (Object) (duration.toNanos() / 1_000_000.0)).orElse(null);
        Map<String, Object> result = map("requirements_version", 391, "change_event", 389,
            "status", "passed", "entered_main_utc", enteredUtc, "trace_completed_utc", Instant.now().toString(),
            "main_to_trace_write_ms", milliseconds(System.nanoTime() - mainBegin),
            "jvm_uptime_ms", ManagementFactory.getRuntimeMXBean().getUptime(),
            "process_cpu_ms", processCpu, "thread_cpu_supported", THREADS.isCurrentThreadCpuTimeSupported(),
            "thread_cpu_enabled", THREADS.isThreadCpuTimeEnabled(), "gc", gc,
            "iterations", iterations, "events", EVENTS,
            "measurement_scope", "Nested span self time includes diagnostic bookkeeping and untraced work. Trace serialization follows measured fixture execution.");
        long serializeBegin = System.nanoTime();
        byte[] encoded = JsonCodec.encode(result);
        double serializeMs = milliseconds(System.nanoTime() - serializeBegin);
        long writeBegin = System.nanoTime();
        Files.write(path, encoded, StandardOpenOption.CREATE_NEW);
        double writeMs = milliseconds(System.nanoTime() - writeBegin);
        Files.write(path.resolveSibling("latency-overhead.json"), JsonCodec.encode(map(
            "trace_bytes", encoded.length, "trace_serialize_ms", serializeMs,
            "trace_file_write_ms", writeMs, "trace_output_ms", serializeMs + writeMs,
            "scope", "One final trace JSON serialization and Files.write. Sidecar serialization and OS durable flush are outside this timing.")),
            StandardOpenOption.CREATE_NEW);
    }
}
