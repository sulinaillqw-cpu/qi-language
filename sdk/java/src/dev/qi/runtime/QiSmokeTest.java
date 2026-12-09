package dev.qi.runtime;

import java.util.Arrays;
import java.util.Map;

public final class QiSmokeTest {
    public static void main(String[] args) {
        QiRuntime rt = new QiRuntime();
        if (rt.abiVersion() != 1) throw new AssertionError("Expected ABI v1");
        long baseHandles = rt.liveHandleCount();

        String source =
            "import qi_std.decimal as dec\n" +
            "fun quote(price: String, qty: Int) -> String {\n" +
            "    match dec.parse(price) {\n" +
            "        dec.DecimalResult::Ok(p) => {\n" +
            "            match dec.from_int(qty, 0) {\n" +
            "                dec.DecimalResult::Ok(q) => {\n" +
            "                    match dec.mul(p, q, 2, dec.RoundingMode::HalfEven) {\n" +
            "                        dec.DecimalResult::Ok(t) => { return dec.to_string(t) }\n" +
            "                        _ => { return \"ERR\" }\n" +
            "                    }\n" +
            "                }\n" +
            "                _ => { return \"ERR\" }\n" +
            "            }\n" +
            "        }\n" +
            "        _ => { return \"ERR\" }\n" +
            "    }\n" +
            "}\n" +
            "fun spin(n: Int) -> Int { let x = n\nwhile true { x = x + 1 }\nreturn x }\n" +
            "fun main() {}\n";

        try (QiRuntime.Program prog = rt.compile(source);
             QiRuntime.BoundFunction quote = prog.bind("quote");
             QiRuntime.BoundFunction spin = prog.bind("spin")) {

            Map<String, Object> ok = quote.invoke(Arrays.asList("24.50", 3L), 50L, 500000L, null);
            if (!"73.50".equals(ok.get("value"))) {
                throw new AssertionError("Unexpected quote value: " + ok.get("value"));
            }

            boolean tripped = false;
            try {
                spin.invoke(Arrays.asList(1L), 2L, 500000L, null);
            } catch (QiRuntime.QiException ex) {
                if ("limit_exceeded".equals(ex.outcome)) tripped = true;
            }
            if (!tripped) throw new AssertionError("Infinite loop did not trip limit_exceeded");

            try (QiRuntime.CancelToken tok = rt.createCancelToken()) {
                tok.cancel();
                boolean cancelled = false;
                try {
                    quote.invoke(Arrays.asList("1.00", 1L), 100L, 100000L, tok);
                } catch (QiRuntime.QiException ex) {
                    if ("cancelled".equals(ex.outcome)) cancelled = true;
                }
                if (!cancelled) throw new AssertionError("CancelToken did not cancel invocation");
            }
        }

        for (int i = 0; i < 100; i++) {
            try (QiRuntime.Program p = rt.compile("fun inc(x: Int) -> Int { return x + 1 }\nfun main() {}");
                 QiRuntime.BoundFunction f = p.bind("inc")) {
                Map<String, Object> res = f.invoke(Arrays.asList((long) i), 20L, 100000L, null);
                long val = ((Number) res.get("value")).longValue();
                if (val != i + 1L) throw new AssertionError("Cycle mismatch");
            }
        }

        // Full multi-tenant signed .lybc zero-compile hot-swap + tamper rejection + health auto-rollback
        Map<String, Object> keys = rt.keygen();
        String privHex = String.valueOf(keys.get("private_pkcs8_hex"));
        String pubHex = String.valueOf(keys.get("public_key_hex"));

        byte[] v1Art = rt.compileToArtifact(
            "import qi_std.decimal as dec\n" +
            "fun quote(price: String, qty: Int) -> String {\n" +
            "    match dec.parse(price) {\n" +
            "        dec.DecimalResult::Ok(p) => {\n" +
            "            match dec.from_int(qty, 0) {\n" +
            "                dec.DecimalResult::Ok(q) => {\n" +
            "                    match dec.mul(p, q, 2, dec.RoundingMode::HalfEven) {\n" +
            "                        dec.DecimalResult::Ok(t) => { return dec.to_string(t) }\n" +
            "                        _ => { return \"ERR\" }\n" +
            "                    }\n" +
            "                }\n" +
            "                _ => { return \"ERR\" }\n" +
            "            }\n" +
            "        }\n" +
            "        _ => { return \"ERR\" }\n" +
            "    }\n" +
            "}\n" +
            "fun main() {}\n"
        );
        byte[] badArt = rt.compileToArtifact(
            "fun quote(price: String, qty: Int) -> String {\n" +
            "    let x = qty\n" +
            "    while true { x = x + 1 }\n" +
            "    return price\n" +
            "}\n" +
            "fun main() {}\n",
            "bad.qi",
            "none"
        );

        Map<String, Object> envV1 = rt.signArtifact(privHex, "bank-java", "lybc-v1", v1Art);
        Map<String, Object> envBad = rt.signArtifact(privHex, "bank-java", "lybc-v2-bad", badArt);

        try (QiRuntime.RuleRegistry reg = rt.createRegistry()) {
            // Tamper rejection
            Map<String, Object> tampered = new java.util.LinkedHashMap<String, Object>(envV1);
            String origPayload = String.valueOf(envV1.get("payload_utf8"));
            tampered.put("payload_utf8", (origPayload.startsWith("ff") ? "00" : "ff") + origPayload.substring(2));
            boolean tamperRejected = false;
            try {
                reg.deploySignedArtifact(tampered, pubHex);
            } catch (QiRuntime.QiException ex) {
                tamperRejected = true;
            }
            if (!tamperRejected) throw new AssertionError("Tampered signed artifact was not rejected");

            reg.setAutoRollback("bank-java", 2L, true, true);
            reg.deploySignedArtifact(envV1, pubHex);
            Map<String, Object> r1 = reg.invoke("bank-java", "quote", Arrays.asList("19.99", 3L), 50L, 500000L, null);
            if (!"59.97".equals(r1.get("value"))) throw new AssertionError("Unexpected v1 registry result: " + r1);

            // Deploy defective v2 -> 2 consecutive 2ms timeouts trigger automatic health rollback to lybc-v1
            reg.deploySignedArtifact(envBad, pubHex);
            for (int attempt = 0; attempt < 2; attempt++) {
                boolean hit = false;
                try {
                    reg.invoke("bank-java", "quote", Arrays.asList("19.99", 3L), 2L, 50000L, null);
                } catch (QiRuntime.QiException ex) {
                    if ("limit_exceeded".equals(ex.outcome)) hit = true;
                }
                if (!hit) throw new AssertionError("Expected limit_exceeded on defective v2 attempt " + attempt);
            }

            // Next call self-heals automatically on restored lybc-v1!
            Map<String, Object> recovered = reg.invoke("bank-java", "quote", Arrays.asList("19.99", 3L), 50L, 500000L, null);
            if (!"lybc-v1".equals(recovered.get("rule_version")) || !"59.97".equals(recovered.get("value"))) {
                throw new AssertionError("Auto-rollback failed: " + recovered);
            }
            String prom = reg.prometheusMetrics();
            if (!prom.contains("qi_rule_auto_rollbacks_total{tenant=\"bank-java\"} 1")) {
                throw new AssertionError("Missing auto-rollback Prometheus metric:\n" + prom);
            }
            if (reg.recentAudits(10).isEmpty()) {
                throw new AssertionError("Expected non-empty audit events");
            }

            // Shadow Dual-Run parity over JNI: deploy v2 shadow, verify diff, promote atomically
            reg.deployShadow("bank-java", "lybc-v2-shadow",
                "fun quote(price: String, qty: Int) -> String { return \"55.00\" }\nfun main() {}", "none");
            reg.setShadowConfig("bank-java", 100, 100000L, 100L);
            Map<String, Object> shCall = reg.invoke("bank-java", "quote", Arrays.asList("19.99", 3L), 250L, 500000L, null);
            if (!"59.97".equals(shCall.get("value"))) {
                throw new AssertionError("Shadow run altered active result: " + shCall);
            }
            @SuppressWarnings("unchecked")
            Map<String, Object> shMeta = (Map<String, Object>) shCall.get("shadow");
            if (shMeta == null || Boolean.TRUE.equals(shMeta.get("matched")) || !"55.00".equals(shMeta.get("shadow_value"))) {
                throw new AssertionError("Unexpected JNI shadow diff: " + shMeta);
            }
            if (reg.recentShadowDiffs(10).isEmpty()) {
                throw new AssertionError("Expected JNI shadow diff record");
            }
            reg.promoteShadow("bank-java");
            Map<String, Object> promoted = reg.invoke("bank-java", "quote", Arrays.asList("19.99", 3L), 250L, 500000L, null);
            if (!"55.00".equals(promoted.get("value"))) {
                throw new AssertionError("Promote shadow failed over JNI: " + promoted);
            }

            // Zero-JSON QI_BIN_ABI_V1 over JNI
            Object binQuote = reg.invokeBin("bank-java", "quote", Arrays.asList("19.99", 3L), 500000L, 250L, null);
            if (!"55.00".equals(binQuote)) {
                throw new AssertionError("Unexpected JNI invokeBin result: " + binQuote);
            }
        }

        // Zero-JSON QI_JIN_POD_ABI_V1 over JNI
        try (QiRuntime.Program podProg = rt.compile("@repr(c, size = 16)\nstruct Pair {\n    a: Int\n    b: Int\n}\nfun sum_pair(p: Pair) -> Int { return p.a + p.b }\nfun main() {}", "pod.qi", "none");
             QiRuntime.BoundFunction sumFn = podProg.bind("sum_pair")) {
            int[] layout = sumFn.podLayout();
            if (layout[0] != 16 || layout[1] != 8) {
                throw new AssertionError("Unexpected JNI POD layout: " + Arrays.toString(layout));
            }
            java.nio.ByteBuffer inBb = java.nio.ByteBuffer.allocate(16).order(java.nio.ByteOrder.LITTLE_ENDIAN);
            inBb.putLong(19L).putLong(23L);
            byte[] outBytes = sumFn.invokePod(inBb.array(), 8, 100000L, 1000L, null);
            long sum = java.nio.ByteBuffer.wrap(outBytes).order(java.nio.ByteOrder.LITTLE_ENDIAN).getLong();
            if (sum != 42L) {
                throw new AssertionError("Unexpected JNI invokePod sum: " + sum);
            }
        }

        long finalHandles = rt.liveHandleCount();
        if (finalHandles != baseHandles) {
            throw new AssertionError("Handle leak: base=" + baseHandles + " final=" + finalHandles);
        }
        System.out.println("JAVA_JNI_SDK_OK abi=" + rt.abiVersion() + " live_handles=" + finalHandles);
    }
}
