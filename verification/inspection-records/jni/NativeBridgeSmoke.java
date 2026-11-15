import dev.qi.inspection.NativeBridge;
import java.nio.charset.StandardCharsets;

public final class NativeBridgeSmoke {
    private static byte[] utf8(String text) {
        return text.getBytes(StandardCharsets.UTF_8);
    }

    static String finish(NativeBridge bridge, long handle, long requestId) throws Exception {
        long deadline = System.nanoTime() + 20_000_000_000L;
        while (System.nanoTime() < deadline) {
            String response = new String(bridge.poll(handle, requestId), StandardCharsets.UTF_8);
            if (!response.contains("\"outcome\":\"pending\"")) return response;
            Thread.sleep(10);
        }
        throw new AssertionError("native request did not complete");
    }

    public static void main(String[] arguments) throws Exception {
        NativeBridge bridge = new NativeBridge();
        long handle = bridge.create(utf8(arguments[0]));
        String add = "{\"protocol_version\":1,\"request_id\":1,\"operation\":\"add\","
            + "\"draft\":{\"title\":\"JNI中文😀\",\"category\":\"设备\",\"notes\":\"第一行\\r\\n第二行\"}}";
        bridge.submit(handle, utf8(add), new byte[0]);
        String committed = finish(bridge, handle, 1);
        if (!committed.contains("\"outcome\":\"committed\"") || !committed.contains("JNI中文😀"))
            throw new AssertionError(committed);
        bridge.close(handle);
        boolean staleRejected = false;
        try { bridge.poll(handle, 1); }
        catch (RuntimeException expected) { staleRejected = true; }
        if (!staleRejected) throw new AssertionError("closed native handle remained usable");
        long reopened = bridge.create(utf8(arguments[0]));
        String query = "{\"protocol_version\":1,\"request_id\":1,\"operation\":\"query\","
            + "\"query\":{\"title_contains\":\"JNI\",\"category\":null,\"status\":null}}";
        bridge.submit(reopened, utf8(query), new byte[0]);
        String view = finish(bridge, reopened, 1);
        if (!view.contains("\"outcome\":\"view\"") || !view.contains("JNI中文😀"))
            throw new AssertionError(view);
        if (arguments.length > 1) {
            bridge.submit(reopened, utf8("{\"protocol_version\":1,\"request_id\":2,\"operation\":\"export\"}"), new byte[0]);
            String exported = finish(bridge, reopened, 2);
            if (!exported.contains("\"outcome\":\"export\"")) throw new AssertionError(exported);
            java.nio.file.Files.write(java.nio.file.Path.of(arguments[1]), utf8(exported));
        }
        boolean invalidRejected = false;
        try {
            bridge.submit(reopened, utf8("{\"protocol_version\":1,\"request_id\":0,\"operation\":\"export\"}"), new byte[0]);
        } catch (RuntimeException expected) { invalidRejected = true; }
        if (!invalidRejected) throw new AssertionError("invalid native request was accepted");
        bridge.close(reopened);
        System.out.println("PASS JNI UTF8, save/reopen, request validation and stale-handle rejection");
    }
}
