import dev.qi.inspection.NativeBridge;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.regex.Pattern;

public final class NativeBridgeImportSmoke {
    public static void main(String[] arguments) throws Exception {
        NativeBridge bridge = new NativeBridge();
        long handle = bridge.create(arguments[0].getBytes(StandardCharsets.UTF_8));
        try {
            String previewRequest = "{\"protocol_version\":1,\"request_id\":1,\"operation\":\"preview_import\"}";
            bridge.submit(handle, previewRequest.getBytes(StandardCharsets.UTF_8), Files.readAllBytes(Path.of(arguments[1])));
            String preview = NativeBridgeSmoke.finish(bridge, handle, 1);
            if (!preview.contains("\"outcome\":\"import_preview\"")) throw new AssertionError(preview);
            var match = Pattern.compile("\"preview_id\":(\\d+)").matcher(preview);
            if (!match.find()) throw new AssertionError(preview);
            String restore = "{\"protocol_version\":1,\"request_id\":2,\"operation\":\"import_replace\",\"preview_id\":" + match.group(1) + "}";
            bridge.submit(handle, restore.getBytes(StandardCharsets.UTF_8), new byte[0]);
            String committed = NativeBridgeSmoke.finish(bridge, handle, 2);
            if (!committed.contains("\"outcome\":\"committed\"")) throw new AssertionError(committed);
            Files.write(Path.of(arguments[2]), committed.getBytes(StandardCharsets.UTF_8));
        } finally {
            bridge.close(handle);
        }
        System.out.println("PASS Windows native import of cross-platform JSON");
    }
}
