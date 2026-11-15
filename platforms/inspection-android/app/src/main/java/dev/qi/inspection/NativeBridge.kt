package dev.qi.inspection

object NativeBridge {
    init { System.loadLibrary("qi_inspection_android") }
    external fun create(directory: ByteArray): Long
    external fun submit(handle: Long, envelope: ByteArray, attachment: ByteArray): ByteArray
    external fun poll(handle: Long, requestId: Long): ByteArray
    external fun cancel(handle: Long, requestId: Long): ByteArray
    external fun close(handle: Long)
}
