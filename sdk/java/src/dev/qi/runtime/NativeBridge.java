package dev.qi.runtime;

public final class NativeBridge {
    static native int abiVersion();
    static native byte[] compile(byte[] reqJson);
    static native byte[] compileToArtifact(byte[] reqJson);
    static native byte[] loadArtifact(byte[] artifact);
    static native byte[] bindFunction(long programHandle, byte[] fnName, byte[] sigJson);
    static native long createCancelToken();
    static native int cancelToken(long cancelHandle);
    static native int isCancelled(long cancelHandle);
    static native int freeCancelToken(long cancelHandle);
    static native byte[] invoke(long programHandle, long fnHandle, byte[] argsJson, byte[] limitsJson, long cancelHandle);
    static native int freeProgram(long programHandle);
    static native int freeFunction(long fnHandle);
    static native long liveHandleCount();
    static native long registryCreate();
    static native byte[] registryDeploy(long regHandle, byte[] reqJson);
    static native byte[] registrySetPolicy(long regHandle, byte[] reqJson);
    static native byte[] registryRollback(long regHandle, byte[] tenantUtf8);
    static native byte[] registryInvoke(long regHandle, byte[] reqJson, long cancelHandle);
    static native byte[] registryMetrics(long regHandle);
    static native byte[] registryAudits(long regHandle, long limit);
    static native int registryFree(long regHandle);
    static native byte[] keygen();
    static native byte[] signRule(byte[] reqJson);

    private NativeBridge() {}
}
