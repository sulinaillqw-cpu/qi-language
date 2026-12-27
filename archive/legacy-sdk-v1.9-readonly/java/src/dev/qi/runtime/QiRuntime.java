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

    public RuleRegistry createRegistry() {
        return new RuleRegistry();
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

    public byte[] compileToArtifact(String source) {
        return compileToArtifact(source, "src/main.qi", "auto");
    }

    public byte[] compileToArtifact(String source, String name, String includeStd) {
        Map<String, Object> req = new LinkedHashMap<String, Object>();
        req.put("name", name);
        req.put("source", source);
        req.put("include_std", includeStd);
        Map<String, Object> res = decode(NativeBridge.compileToArtifact(encode(req)));
        if (!Boolean.TRUE.equals(res.get("ok"))) {
            throw toException(res);
        }
        return fromHex(String.valueOf(res.get("artifact_hex")));
    }

    public Program loadArtifact(byte[] artifactBytes) {
        Map<String, Object> res = decode(NativeBridge.loadArtifact(artifactBytes));
        if (!Boolean.TRUE.equals(res.get("ok"))) {
            throw toException(res);
        }
        long handle = ((Number) res.get("program_handle")).longValue();
        return new Program(handle);
    }

    public Map<String, Object> keygen() {
        Map<String, Object> res = decode(NativeBridge.keygen());
        if (!Boolean.TRUE.equals(res.get("ok"))) {
            throw toException(res);
        }
        return res;
    }

    @SuppressWarnings("unchecked")
    public Map<String, Object> signRule(
            String privatePkcs8Hex,
            String tenantId,
            String ruleVersion,
            String payloadUtf8,
            String payloadKind) {
        Map<String, Object> req = new LinkedHashMap<String, Object>();
        req.put("private_pkcs8_hex", privatePkcs8Hex);
        req.put("tenant_id", tenantId);
        req.put("rule_version", ruleVersion);
        req.put("payload_kind", payloadKind);
        req.put("payload_utf8", payloadUtf8);
        Map<String, Object> res = decode(NativeBridge.signRule(encode(req)));
        if (!Boolean.TRUE.equals(res.get("ok"))) {
            throw toException(res);
        }
        return (Map<String, Object>) res.get("envelope");
    }

    public Map<String, Object> signArtifact(
            String privatePkcs8Hex,
            String tenantId,
            String ruleVersion,
            byte[] artifactBytes) {
        return signRule(privatePkcs8Hex, tenantId, ruleVersion, toHex(artifactBytes), "artifact_hex");
    }

    static String toHex(byte[] bytes) {
        char[] hex = "0123456789abcdef".toCharArray();
        char[] out = new char[bytes.length * 2];
        for (int i = 0; i < bytes.length; i++) {
            int v = bytes[i] & 0xFF;
            out[i * 2] = hex[v >>> 4];
            out[i * 2 + 1] = hex[v & 0x0F];
        }
        return new String(out);
    }

    static byte[] fromHex(String hex) {
        int len = hex.length();
        byte[] out = new byte[len / 2];
        for (int i = 0; i < len; i += 2) {
            out[i / 2] = (byte) ((Character.digit(hex.charAt(i), 16) << 4)
                    + Character.digit(hex.charAt(i + 1), 16));
        }
        return out;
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

        public int[] podLayout() {
            if (fnHandle <= 0) throw new IllegalStateException("BoundFunction is closed");
            byte[] raw = NativeBridge.functionPodLayout(fnHandle);
            java.nio.ByteBuffer bb = java.nio.ByteBuffer.wrap(raw).order(java.nio.ByteOrder.LITTLE_ENDIAN);
            int rc = bb.getInt();
            if (rc != 0) throw new QiException("invalid_input", "pod", "QI_POD_" + rc, "pod layout failed (" + rc + ")");
            return new int[] { bb.getInt(), bb.getInt() };
        }

        public byte[] invokePod(byte[] inBytes, int outCap, long maxInstructions, long timeoutMs, CancelToken cancelToken) {
            if (fnHandle <= 0) throw new IllegalStateException("BoundFunction is closed");
            long cancelH = cancelToken == null ? 0L : cancelToken.handle;
            byte[] framed = NativeBridge.invokePod(fnHandle, inBytes, outCap, maxInstructions, timeoutMs, cancelH);
            int rc = framed[0] & 0xFF;
            if (rc != 0) throw new QiException("source_failure", "pod", "QI_POD_" + rc, "invokePod failed (" + rc + ")");
            return java.util.Arrays.copyOfRange(framed, 1, framed.length);
        }

        public Object invokeBin(List<?> args, long maxInstructions, long timeoutMs, CancelToken cancelToken) {
            if (fnHandle <= 0) throw new IllegalStateException("BoundFunction is closed");
            byte[] frame = QiWire.encodeArgs(args);
            long cancelH = cancelToken == null ? 0L : cancelToken.handle;
            byte[] resp = NativeBridge.invokeBin(fnHandle, frame, maxInstructions, timeoutMs, cancelH);
            return QiWire.decodeResponse(resp);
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

    public static final class RuleRegistry implements AutoCloseable {
        private long handle;

        RuleRegistry() {
            this.handle = NativeBridge.registryCreate();
            if (this.handle <= 0) {
                throw new QiException("resource_error", "init", "RegistryCreateFailed", "Failed to create registry");
            }
        }

        @SuppressWarnings("unchecked")
        public Map<String, Object> deploy(String tenantId, String ruleVersion, String source, String includeStd) {
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("mode", "sources");
            req.put("tenant_id", tenantId);
            req.put("rule_version", ruleVersion);
            req.put("name", "src/main.qi");
            req.put("source", source);
            req.put("include_std", includeStd == null ? "auto" : includeStd);
            Map<String, Object> res = decode(NativeBridge.registryDeploy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return (Map<String, Object>) res.get("deployment");
        }

        @SuppressWarnings("unchecked")
        public Map<String, Object> deploySigned(Map<String, Object> envelope, String trustedPublicKeyHex, String includeStd) {
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("mode", "signed_sources");
            req.put("envelope", envelope);
            req.put("trusted_public_key_hex", trustedPublicKeyHex);
            req.put("include_std", includeStd == null ? "auto" : includeStd);
            Map<String, Object> res = decode(NativeBridge.registryDeploy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return (Map<String, Object>) res.get("deployment");
        }

        @SuppressWarnings("unchecked")
        public Map<String, Object> deployArtifact(String tenantId, String ruleVersion, byte[] artifactBytes) {
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("mode", "artifact_hex");
            req.put("tenant_id", tenantId);
            req.put("rule_version", ruleVersion);
            req.put("artifact_hex", toHex(artifactBytes));
            Map<String, Object> res = decode(NativeBridge.registryDeploy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return (Map<String, Object>) res.get("deployment");
        }

        @SuppressWarnings("unchecked")
        public Map<String, Object> deploySignedArtifact(Map<String, Object> envelope, String trustedPublicKeyHex) {
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("mode", "signed_artifact");
            req.put("envelope", envelope);
            req.put("trusted_public_key_hex", trustedPublicKeyHex);
            Map<String, Object> res = decode(NativeBridge.registryDeploy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return (Map<String, Object>) res.get("deployment");
        }

        @SuppressWarnings("unchecked")
        public Map<String, Object> deployShadow(String tenantId, String ruleVersion, String source, String includeStd) {
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("mode", "sources");
            req.put("slot", "shadow");
            req.put("tenant_id", tenantId);
            req.put("rule_version", ruleVersion);
            req.put("name", "src/main.qi");
            req.put("source", source);
            req.put("include_std", includeStd == null ? "auto" : includeStd);
            Map<String, Object> res = decode(NativeBridge.registryDeploy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return (Map<String, Object>) res.get("deployment");
        }

        @SuppressWarnings("unchecked")
        public Map<String, Object> deployShadowSignedArtifact(Map<String, Object> envelope, String trustedPublicKeyHex) {
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("mode", "signed_artifact");
            req.put("slot", "shadow");
            req.put("envelope", envelope);
            req.put("trusted_public_key_hex", trustedPublicKeyHex);
            Map<String, Object> res = decode(NativeBridge.registryDeploy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return (Map<String, Object>) res.get("deployment");
        }

        public Map<String, Object> setShadowConfig(String tenantId, int samplePercent, Long maxInstructions, Long timeoutMs) {
            Map<String, Object> shadow = new LinkedHashMap<String, Object>();
            shadow.put("sample_percent", samplePercent);
            if (maxInstructions != null) shadow.put("max_instructions", maxInstructions);
            if (timeoutMs != null) shadow.put("timeout_ms", timeoutMs);
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("tenant_id", tenantId);
            req.put("shadow", shadow);
            Map<String, Object> res = decode(NativeBridge.registrySetPolicy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return res;
        }

        @SuppressWarnings("unchecked")
        public Map<String, Object> promoteShadow(String tenantId) {
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("mode", "promote_shadow");
            req.put("tenant_id", tenantId);
            Map<String, Object> res = decode(NativeBridge.registryDeploy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return (Map<String, Object>) res.get("deployment");
        }

        public boolean clearShadow(String tenantId) {
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("mode", "clear_shadow");
            req.put("tenant_id", tenantId);
            Map<String, Object> res = decode(NativeBridge.registryDeploy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return Boolean.TRUE.equals(res.get("cleared"));
        }

        public Map<String, Object> setAutoRollback(
                String tenantId,
                long maxConsecutiveFailures,
                boolean rollbackOnLimitExceeded,
                boolean rollbackOnSourceFailure) {
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("tenant_id", tenantId);
            req.put("max_consecutive_failures", maxConsecutiveFailures);
            req.put("rollback_on_limit_exceeded", rollbackOnLimitExceeded);
            req.put("rollback_on_source_failure", rollbackOnSourceFailure);
            Map<String, Object> res = decode(NativeBridge.registrySetPolicy(handle, encode(req)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return res;
        }

        @SuppressWarnings("unchecked")
        public Map<String, Object> rollback(String tenantId) {
            Map<String, Object> res = decode(NativeBridge.registryRollback(handle, tenantId.getBytes(StandardCharsets.UTF_8)));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return (Map<String, Object>) res.get("deployment");
        }

        public Map<String, Object> invoke(
                String tenantId,
                String fnName,
                Object args,
                Long timeoutMs,
                Long maxInstructions,
                CancelToken cancelToken) {
            Map<String, Object> lim = new LinkedHashMap<String, Object>();
            if (timeoutMs != null) lim.put("timeout_ms", timeoutMs);
            if (maxInstructions != null) lim.put("max_instructions", maxInstructions);
            Map<String, Object> req = new LinkedHashMap<String, Object>();
            req.put("tenant_id", tenantId);
            req.put("function", fnName);
            req.put("args", args == null ? Collections.emptyList() : args);
            req.put("limits", lim);
            long cancelH = cancelToken == null ? 0L : cancelToken.handle;
            Map<String, Object> res = decode(NativeBridge.registryInvoke(handle, encode(req), cancelH));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return res;
        }

        public byte[] invokePod(String tenantId, String fnName, byte[] inBytes, int outCap, long maxInstructions, long timeoutMs, CancelToken cancelToken) {
            long cancelH = cancelToken == null ? 0L : cancelToken.handle;
            byte[] framed = NativeBridge.registryInvokePod(
                handle,
                tenantId.getBytes(StandardCharsets.UTF_8),
                fnName.getBytes(StandardCharsets.UTF_8),
                inBytes,
                outCap,
                maxInstructions,
                timeoutMs,
                cancelH
            );
            int rc = framed[0] & 0xFF;
            if (rc != 0) throw new QiException("source_failure", "pod", "QI_POD_" + rc, "registryInvokePod failed (" + rc + ")");
            return java.util.Arrays.copyOfRange(framed, 1, framed.length);
        }

        public Object invokeBin(String tenantId, String fnName, List<?> args, long maxInstructions, long timeoutMs, CancelToken cancelToken) {
            byte[] frame = QiWire.encodeArgs(args);
            long cancelH = cancelToken == null ? 0L : cancelToken.handle;
            byte[] resp = NativeBridge.registryInvokeBin(
                handle,
                tenantId.getBytes(StandardCharsets.UTF_8),
                fnName.getBytes(StandardCharsets.UTF_8),
                frame,
                maxInstructions,
                timeoutMs,
                cancelH
            );
            return QiWire.decodeResponse(resp);
        }

        public String prometheusMetrics() {
            Map<String, Object> res = decode(NativeBridge.registryMetrics(handle));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return String.valueOf(res.get("prometheus"));
        }

        @SuppressWarnings("unchecked")
        public List<Map<String, Object>> recentAudits(int limit) {
            Map<String, Object> res = decode(NativeBridge.registryAudits(handle, limit));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            return (List<Map<String, Object>>) res.get("audits");
        }

        @SuppressWarnings("unchecked")
        public List<Map<String, Object>> recentShadowDiffs(int limit) {
            Map<String, Object> res = decode(NativeBridge.registryAudits(handle, limit));
            if (!Boolean.TRUE.equals(res.get("ok"))) throw toException(res);
            Object diffs = res.get("shadow_diffs");
            return diffs == null ? Collections.<Map<String, Object>>emptyList() : (List<Map<String, Object>>) diffs;
        }

        @Override
        public void close() {
            if (handle > 0) {
                NativeBridge.registryFree(handle);
                handle = 0;
            }
        }
    }
}
