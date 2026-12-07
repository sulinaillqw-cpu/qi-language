package dev.qi.runtime;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

public final class QiRuntime {
    static {
        loadNative();
    }

    private static void loadNative() {
        String envPath = System.getenv("QI_RUNTIME_JNI_LIB");
        if (envPath != null && new File(envPath).isFile()) {
            System.load(new File(envPath).getAbsolutePath());
            return;
        }
        String os = System.getProperty("os.name", "").toLowerCase();
        String fileName = os.contains("win") ? "qi_runtime_jni.dll"
            : os.contains("mac") ? "libqi_runtime_jni.dylib"
            : "libqi_runtime_jni.so";
        File dir = new File(System.getProperty("user.dir")).getAbsoluteFile();
        while (dir != null) {
            for (String profile : new String[] { "release", "debug" }) {
                File candidate = new File(new File(new File(dir, "target"), profile), fileName);
                if (candidate.isFile()) {
                    System.load(candidate.getAbsolutePath());
                    return;
                }
            }
            dir = dir.getParentFile();
        }
        System.loadLibrary("qi_runtime_jni");
    }

    public int abiVersion() {
        return NativeBridge.abiVersion();
    }

    public long liveHandleCount() {
        return NativeBridge.liveHandleCount();
    }

    public CancelToken createCancelToken() {
        return new CancelToken();
    }

    public Program compile(String source) {
        return compile(source, "src/main.qi", "auto");
    }

    public Program compile(String source, String name, String includeStd) {
        Map<String, Object> req = new LinkedHashMap<String, Object>();
        req.put("name", name);
        req.put("source", source);
        req.put("include_std", includeStd);
        Map<String, Object> res = decode(NativeBridge.compile(encode(req)));
        if (!Boolean.TRUE.equals(res.get("ok"))) {
            throw toException(res);
        }
        long handle = ((Number) res.get("program_handle")).longValue();
        return new Program(handle);
    }

    static byte[] encode(Object val) {
        return QiJson.stringify(val).getBytes(StandardCharsets.UTF_8);
    }

    @SuppressWarnings("unchecked")
    static Map<String, Object> decode(byte[] bytes) {
        String json = new String(bytes, StandardCharsets.UTF_8);
        return (Map<String, Object>) QiJson.parse(json);
    }

    static QiException toException(Map<String, Object> payload) {
        String outcome = String.valueOf(payload.get("outcome"));
        String stage = String.valueOf(payload.get("stage"));
        String code = String.valueOf(payload.get("code"));
        String msg = String.valueOf(payload.get("message"));
        return new QiException(outcome, stage, code, msg);
    }

    public static final class QiException extends RuntimeException {
        public final String outcome;
        public final String stage;
        public final String code;

        public QiException(String outcome, String stage, String code, String message) {
            super("[" + stage + ":" + code + "] " + message);
            this.outcome = outcome;
            this.stage = stage;
            this.code = code;
        }
    }

    public static final class CancelToken implements AutoCloseable {
        private long handle;

        CancelToken() {
            this.handle = NativeBridge.createCancelToken();
            if (this.handle <= 0) {
                throw new QiException("resource_error", "init", "CancelCreateFailed", "Failed to create cancel token");
            }
        }

        public void cancel() {
            if (handle > 0) NativeBridge.cancelToken(handle);
        }

        public boolean isCancelled() {
            return handle > 0 && NativeBridge.isCancelled(handle) == 1;
        }

        @Override
        public void close() {
            if (handle > 0) {
                NativeBridge.freeCancelToken(handle);
                handle = 0;
            }
        }
    }

    public static final class BoundFunction implements AutoCloseable {
        private final long programHandle;
        private long fnHandle;

        BoundFunction(long programHandle, long fnHandle) {
            this.programHandle = programHandle;
            this.fnHandle = fnHandle;
        }

        public Map<String, Object> invoke(Object args, Long timeoutMs, Long maxInstructions, CancelToken cancelToken) {
            if (fnHandle <= 0) throw new IllegalStateException("BoundFunction is closed");
            byte[] argsBytes = encode(args == null ? Collections.emptyList() : args);
            Map<String, Object> lim = new LinkedHashMap<String, Object>();
            if (timeoutMs != null) lim.put("timeout_ms", timeoutMs);
            if (maxInstructions != null) lim.put("max_instructions", maxInstructions);
            byte[] limitsBytes = lim.isEmpty() ? new byte[0] : encode(lim);
            long cancelH = cancelToken == null ? 0L : cancelToken.handle;
            Map<String, Object> res = decode(NativeBridge.invoke(programHandle, fnHandle, argsBytes, limitsBytes, cancelH));
            if (!Boolean.TRUE.equals(res.get("ok"))) {
                throw toException(res);
            }
            return res;
        }

        @Override
        public void close() {
            if (fnHandle > 0) {
                NativeBridge.freeFunction(fnHandle);
                fnHandle = 0;
            }
        }
    }

    public static final class Program implements AutoCloseable {
        private long handle;
        private final List<BoundFunction> bound = new ArrayList<BoundFunction>();

        Program(long handle) {
            this.handle = handle;
        }

        public BoundFunction bind(String name) {
            if (handle <= 0) throw new IllegalStateException("Program is closed");
            byte[] nameBytes = name.getBytes(StandardCharsets.UTF_8);
            Map<String, Object> res = decode(NativeBridge.bindFunction(handle, nameBytes, new byte[0]));
            if (!Boolean.TRUE.equals(res.get("ok"))) {
                throw toException(res);
            }
            long fnHandle = ((Number) res.get("fn_handle")).longValue();
            BoundFunction fn = new BoundFunction(handle, fnHandle);
            bound.add(fn);
            return fn;
        }

        @Override
        public void close() {
            for (BoundFunction fn : bound) fn.close();
            bound.clear();
            if (handle > 0) {
                NativeBridge.freeProgram(handle);
                handle = 0;
            }
        }
    }
}
