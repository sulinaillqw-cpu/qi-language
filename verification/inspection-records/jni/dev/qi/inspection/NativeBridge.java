package dev.qi.inspection;

public final class NativeBridge {
    static { System.loadLibrary("qi_inspection_android"); }
    public native long create(byte[] directory);
    public native byte[] submit(long handle, byte[] envelope, byte[] attachment);
    public native byte[] poll(long handle, long requestId);
    public native byte[] cancel(long handle, long requestId);
    public native void close(long handle);
}
