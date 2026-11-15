package dev.qi.inspection.test

import android.app.Instrumentation
import android.os.Bundle
import android.os.SystemClock
import dev.qi.inspection.NativeBridge
import org.json.JSONObject
import java.io.File
import java.util.UUID

/** Exercises the packaged JNI library on Android using isolated synthetic data. */
class BridgeInstrumentation : Instrumentation() {
    private var crossDevice = false
    override fun onCreate(arguments: Bundle?) {
        super.onCreate(arguments)
        crossDevice = arguments?.getString("cross_device") == "1"
        start()
    }

    override fun onStart() {
        try {
            verifyBridge()
            if (crossDevice) verifyCrossDevice()
            finish(0, Bundle().apply {
                putString("stream", "PASS Android JNI UTF8, persistence, preview binding, export and stale handles\n")
            })
        } catch (error: Throwable) {
            finish(1, Bundle().apply { putString("stream", error.stackTraceToString()) })
        }
    }

    private fun verifyCrossDevice() {
        val input = File(targetContext.filesDir, "cross-input.json").readBytes()
        val original = JSONObject(input.toString(Charsets.UTF_8)).getJSONArray("records").getJSONObject(0)
        val directory = File(targetContext.cacheDir, "cross-verification-" + UUID.randomUUID())
        val handle = NativeBridge.create(directory.absolutePath.toByteArray(Charsets.UTF_8))
        var requestId = 0L
        fun request(operation: String, attachment: ByteArray = byteArrayOf(), fill: (JSONObject) -> Unit = {}): JSONObject {
            requestId += 1
            val envelope = JSONObject().put("protocol_version", 1).put("request_id", requestId).put("operation", operation)
            fill(envelope)
            NativeBridge.submit(handle, envelope.toString().toByteArray(Charsets.UTF_8), attachment)
            val deadline = SystemClock.elapsedRealtime() + 60_000
            while (SystemClock.elapsedRealtime() < deadline) {
                val response = JSONObject(NativeBridge.poll(handle, requestId).toString(Charsets.UTF_8))
                if (response.getString("outcome") != "pending") return response
                SystemClock.sleep(10)
            }
            error("Cross-platform request exceeded deadline")
        }
        try {
            val preview = request("preview_import", input)
            check(preview.getString("outcome") == "import_preview") { preview.toString() }
            val restored = request("import_replace") { it.put("preview_id", preview.getJSONObject("preview").getLong("preview_id")) }
            check(restored.getString("outcome") == "committed") { restored.toString() }
            val record = restored.getJSONObject("snapshot").getJSONArray("records").getJSONObject(0)
            check(record.getString("title") == "JNI中文😀")
            check(record.getString("notes") == original.getString("notes"))
            val edited = request("edit") {
                it.put("id", record.getLong("id"))
                it.put("draft", JSONObject().put("title", "安卓回传😀").put("category", record.getString("category"))
                    .put("notes", record.getString("notes") + "\nAndroid").put("status", "resolved"))
            }
            check(edited.getString("outcome") == "committed") { edited.toString() }
            val exported = request("export")
            check(exported.getString("outcome") == "export") { exported.toString() }
            File(targetContext.filesDir, "cross-output.json").writeBytes(exported.getJSONObject("snapshot").toString().toByteArray(Charsets.UTF_8))
        } finally {
            NativeBridge.close(handle)
        }
    }

    private fun verifyBridge() {
        val directory = File(targetContext.cacheDir, "jni-verification-" + UUID.randomUUID())
        var handle = NativeBridge.create(directory.absolutePath.toByteArray(Charsets.UTF_8))
        var requestId = 0L
        fun request(operation: String, attachment: ByteArray = byteArrayOf(), fill: (JSONObject) -> Unit = {}): JSONObject {
            requestId += 1
            val envelope = JSONObject().put("protocol_version", 1).put("request_id", requestId).put("operation", operation)
            fill(envelope)
            NativeBridge.submit(handle, envelope.toString().toByteArray(Charsets.UTF_8), attachment)
            val deadline = SystemClock.elapsedRealtime() + 60_000
            while (SystemClock.elapsedRealtime() < deadline) {
                val response = JSONObject(NativeBridge.poll(handle, requestId).toString(Charsets.UTF_8))
                if (response.getString("outcome") != "pending") return response
                SystemClock.sleep(10)
            }
            error("Android native request exceeded deadline")
        }
        try {
            val committed = request("add") {
                it.put("draft", JSONObject().put("title", "安卓巡检😀").put("category", "设备").put("notes", "第一行\r\n第二行"))
            }
            check(committed.getString("outcome") == "committed") { committed.toString() }
            val snapshot = request("export").getJSONObject("snapshot")
            check(snapshot.getInt("format_version") == 1)
            check(snapshot.getJSONArray("records").getJSONObject(0).getString("notes") == "第一行\r\n第二行")
            val originalHandle = handle
            NativeBridge.close(handle)
            handle = 0L
            var staleRejected = false
            try { NativeBridge.poll(originalHandle, requestId) }
            catch (_: RuntimeException) { staleRejected = true }
            check(staleRejected)
            handle = NativeBridge.create(directory.absolutePath.toByteArray(Charsets.UTF_8))
            requestId = 0
            val view = request("query") {
                it.put("query", JSONObject().put("title_contains", "巡检").put("category", JSONObject.NULL).put("status", JSONObject.NULL))
            }
            check(view.getString("outcome") == "view") { view.toString() }
            check(view.getJSONArray("records").getJSONObject(0).getString("title") == "安卓巡检😀")
            val bytes = snapshot.toString().toByteArray(Charsets.UTF_8)
            val preview = request("preview_import", bytes)
            check(preview.getString("outcome") == "import_preview") { preview.toString() }
            val previewId = preview.getJSONObject("preview").getLong("preview_id")
            // The worker owns the preview candidate after submit.
            bytes.fill(0)
            val restored = request("import_replace") { it.put("preview_id", previewId) }
            check(restored.getString("outcome") == "committed") { restored.toString() }
            val record = restored.getJSONObject("snapshot").getJSONArray("records").getJSONObject(0)
            check(record.getString("title") == "安卓巡检😀")
            check(record.getString("status") == "open")
            var malformedRejected = false
            try {
                NativeBridge.submit(handle, "{\"protocol_version\":1,\"request_id\":0,\"operation\":\"export\"}".toByteArray(), byteArrayOf())
            } catch (_: RuntimeException) { malformedRejected = true }
            check(malformedRejected)
        } finally {
            if (handle != 0L) NativeBridge.close(handle)
        }
    }
}
