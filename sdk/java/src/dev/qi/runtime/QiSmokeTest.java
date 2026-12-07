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

        long finalHandles = rt.liveHandleCount();
        if (finalHandles != baseHandles) {
            throw new AssertionError("Handle leak: base=" + baseHandles + " final=" + finalHandles);
        }
        System.out.println("JAVA_JNI_SDK_OK abi=" + rt.abiVersion() + " live_handles=" + finalHandles);
    }
}
